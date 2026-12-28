//! The queued request to Meta and the delivery events it reports.

use std::time::Duration;

use laravel::config::queue::ConnectionConfig;
use laravel::container::Inject;
use laravel::prelude::*;
use laravel::queue::{Attempt, Job, Queueable, job};

use crate::client::{Failure, MetaCapi};
use crate::error::Error;
use crate::event::{Event, InvalidEvent};

/// The job's tries. `#[job]` takes only a literal, so a test ties this constant to it.
pub(crate) const TRIES: u32 = 4;

/// The longest wait `Retry-After` can ask for, as in the Go package.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

/// One request to Meta, queued. Crate-private: applications call `MetaCapi::send`.
#[derive(Debug, Queueable)]
pub(crate) struct SendEvents {
    pub(crate) pixel_id: String,
    pub(crate) events: Vec<Event>,
}

#[job(name = "meta-capi.send-events", tries = 4, backoff = [10.seconds(), 1.minutes(), 5.minutes()], timeout = 30.seconds())]
impl SendEvents {
    async fn handle(self, capi: Inject<MetaCapi>, attempt: &Attempt) -> laravel::Result<()> {
        let Self { pixel_id, events } = self;
        let Some(config) = capi.enabled_config() else {
            notify(failed(&events, &Error::Disabled, false)).await;
            attempt.delete();
            return Ok(());
        };
        if config.pixel_id.as_deref() != Some(pixel_id.as_str()) {
            notify(failed(&events, &Error::PixelChanged, false)).await;
            attempt.fail(Error::PixelChanged);
            return Ok(());
        }

        let now = laravel::now().timestamp().as_second();
        let (stale, events): (Vec<Event>, Vec<Event>) = events
            .into_iter()
            .partition(|event| event.validate(now) == Err(InvalidEvent::TooOld));
        if !stale.is_empty() {
            tracing::warn!(
                count = stale.len(),
                "meta-capi: events older than Meta accepts were taken out of the request"
            );
            notify(failed(&stale, &InvalidEvent::TooOld, false)).await;
            if events.is_empty() {
                return Ok(());
            }
        }

        match capi
            .deliver(&pixel_id, &events, config.test_event_code.as_deref())
            .await
        {
            Ok(response) => {
                notify(EventsSent {
                    event_ids: event_ids(&events),
                    events_received: response.events_received,
                    fbtrace_id: response.fbtrace_id,
                })
                .await;
                Ok(())
            }
            Err(Failure { error, retry_after }) if error.is_transient() => {
                // The sync connection runs one attempt and never retries.
                let on_sync = matches!(
                    laravel::config().queue.connections.get(attempt.connection()),
                    Some(ConnectionConfig::Sync)
                );
                let will_retry = attempt.number() < TRIES && !on_sync;
                notify(failed(&events, &error, will_retry)).await;
                if will_retry && let Some(wait) = wait_beyond_backoff(retry_after, attempt.number()) {
                    // A released job is not a failed one to the worker, so its retry warning does
                    // not appear.
                    tracing::warn!(
                        attempt = attempt.number(),
                        retry_in_seconds = wait.as_secs(),
                        %error,
                        "meta-capi: the request failed and the job waits as Meta's Retry-After asks"
                    );
                    attempt.release(wait);
                    return Ok(());
                }
                Err(error.into())
            }
            Err(Failure { error, .. }) => {
                notify(failed(&events, &error, false)).await;
                attempt.fail(error);
                Ok(())
            }
        }
    }
}

/// The wait `Retry-After` asks for, at most [`MAX_RETRY_AFTER`], when it is longer than the backoff
/// after this attempt. Otherwise `None`: the worker applies the backoff to a failed attempt itself.
fn wait_beyond_backoff(retry_after: Option<Duration>, attempt: u32) -> Option<Duration> {
    let wait = retry_after?.min(MAX_RETRY_AFTER);
    let delays = SendEvents::options().backoff;
    let backoff = delays.get(attempt.saturating_sub(1) as usize).or(delays.last());
    backoff.is_none_or(|backoff| wait > **backoff).then_some(wait)
}

/// Meta accepted these events.
#[derive(Debug, Clone, laravel::event::Event)]
pub struct EventsSent {
    /// The `event_id` of each event, in the order sent.
    pub event_ids: Vec<String>,
    /// Meta's `events_received`.
    pub events_received: u64,
    /// Meta's trace ID.
    pub fbtrace_id: Option<String>,
}

/// An attempt to send these events failed.
#[derive(Debug, Clone, laravel::event::Event)]
pub struct EventsFailed {
    /// The `event_id` of each event this report covers: the attempted batch, or the events removed
    /// as too old. After a short receipt (Meta received some, not all) Meta gives no per-event
    /// outcome, so the IDs of the whole batch are here, also those Meta accepted.
    pub event_ids: Vec<String>,
    /// Why. It holds no user data and no free text from Meta. It shows Meta's trace ID when it has
    /// the form of one.
    pub error: String,
    /// Whether the queue will try these events again.
    pub will_retry: bool,
}

fn event_ids(events: &[Event]) -> Vec<String> {
    events.iter().map(|event| event.event_id.clone()).collect()
}

fn failed(events: &[Event], error: &dyn std::error::Error, will_retry: bool) -> EventsFailed {
    EventsFailed {
        event_ids: event_ids(events),
        error: error.to_string(),
        will_retry,
    }
}

/// Dispatches a delivery event, best effort: a listener's error, panic or stall is logged and
/// never changes how the job settles.
async fn notify<E: Send + Sync + 'static>(event: E) {
    let event_type = std::any::type_name::<E>();
    let mut listeners = laravel::task::spawn(laravel::event::dispatch(event));
    match laravel::task::timeout(5.seconds(), &mut listeners).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(error))) => tracing::warn!(event_type, %error, "meta-capi: a delivery listener failed"),
        Ok(Err(_panic)) => tracing::warn!(event_type, "meta-capi: a delivery listener panicked"),
        Err(_elapsed) => {
            listeners.abort();
            tracing::warn!(
                event_type,
                "meta-capi: a delivery listener did not finish in five seconds"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use laravel::queue;
    use laravel::testing::prelude::*;
    use serde_json::json;

    use super::*;
    use crate::normalize::{Field, hash};
    use crate::user_data::UserData;

    const SENTINEL_EMAIL: &str = "Sentinel@Example.com";
    const SENTINEL_PHONE: &str = "+1 650 555 0100";
    const SENTINEL_DIGITS: &str = "16505550100";

    fn configure() -> laravel::foundation::ApplicationBuilder {
        Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_providers(|providers| {
                providers.add(crate::MetaCapiServiceProvider);
            })
            .with_envs([
                ("META_CAPI_PIXEL_ID", "123"),
                ("META_CAPI_ACCESS_TOKEN", "sentinel-token"),
            ])
    }

    fn create() -> Application {
        configure().create()
    }

    /// `app.job(..)` runs on the default connection, so this one retries; no database is touched.
    fn on_database() -> Application {
        configure().with_envs([("QUEUE_CONNECTION", "database")]).create()
    }

    /// A website event at `time` that passes every check.
    fn event_at(time: i64) -> Event {
        Event::new("Lead")
            .event_time(time)
            .event_source_url("https://shop.example.com/checkout")
            .user_data(
                UserData::new()
                    .email(SENTINEL_EMAIL)
                    .phone(SENTINEL_PHONE)
                    .client_user_agent("Mozilla/5.0"),
            )
    }

    fn now() -> i64 {
        laravel::now().timestamp().as_second()
    }

    fn job(pixel_id: &str, events: Vec<Event>) -> SendEvents {
        SendEvents {
            pixel_id: pixel_id.to_owned(),
            events,
        }
    }

    fn graph_error(status: u16, code: i64) -> client::FakeHandler {
        client::response()
            .status(status)
            .json(json!({ "error": { "message": "sentinel-meta-text", "code": code } }))
            .into()
    }

    #[test]
    fn the_attribute_and_the_constant_agree() {
        assert_eq!(<SendEvents as Job>::options().tries, Some(TRIES));
    }

    #[laravel::test(app = create)]
    async fn send_queues_one_job_per_batch(app: Application) {
        app.freeze_time();
        let queue = queue::fake();
        let capi = app.resolve::<MetaCapi>().await;
        capi.send((0..2500).map(|_| event_at(now()))).await.unwrap();

        queue.assert_pushed_times::<SendEvents>(3);
        let pushed = queue.pushed::<SendEvents>();
        let sizes: Vec<usize> = pushed.iter().map(|pushed| pushed.job().events.len()).collect();
        assert_eq!(sizes, [1000, 1000, 500]);
        assert!(pushed.iter().all(|pushed| pushed.job().pixel_id == "123"));
        assert!(pushed.iter().all(|pushed| pushed.queue() == "default"));
    }

    fn with_queue_settings() -> Application {
        configure()
            .with_envs([
                ("META_CAPI_QUEUE_CONNECTION", "database"),
                ("META_CAPI_QUEUE", "meta"),
                ("META_CAPI_BATCH_SIZE", "2"),
            ])
            .create()
    }

    #[laravel::test(app = with_queue_settings)]
    async fn send_uses_the_configured_connection_queue_and_batch_size(app: Application) {
        app.freeze_time();
        let queue = queue::fake();
        let capi = app.resolve::<MetaCapi>().await;
        capi.send((0..3).map(|_| event_at(now()))).await.unwrap();

        queue.assert_pushed_times::<SendEvents>(2);
        queue.assert_pushed_where::<SendEvents>(|pushed| {
            pushed.connection() == "database" && pushed.queue() == "meta" && pushed.job().events.len() == 2
        });
        queue.assert_pushed_where::<SendEvents>(|pushed| pushed.job().events.len() == 1);
    }

    fn disabled() -> Application {
        configure().with_envs([("META_CAPI_ENABLED", "false")]).create()
    }

    #[laravel::test(app = disabled)]
    async fn a_disabled_send_queues_nothing(app: Application) {
        app.freeze_time();
        let queue = queue::fake();
        let capi = app.resolve::<MetaCapi>().await;
        capi.send([event_at(now())]).await.unwrap();
        queue.assert_nothing_pushed();
    }

    #[laravel::test(app = create)]
    async fn a_queued_job_holds_no_raw_email_or_phone(app: Application) {
        app.freeze_time();
        let queue = queue::fake();
        let capi = app.resolve::<MetaCapi>().await;
        capi.send([event_at(now())]).await.unwrap();

        let pushed = queue.pushed::<SendEvents>();
        let job = pushed[0].job();
        let stored = serde_json::to_string(&json!({ "pixel_id": job.pixel_id, "events": job.events })).unwrap();
        let email_hash = hash(Field::Email, SENTINEL_EMAIL).unwrap();
        assert!(stored.contains(&email_hash), "the payload holds the hash: {stored}");
        for text in [stored, format!("{job:?}")] {
            let lower = text.to_lowercase();
            for sentinel in [SENTINEL_EMAIL, SENTINEL_PHONE, SENTINEL_DIGITS] {
                assert!(!lower.contains(&sentinel.to_lowercase()), "{sentinel}: {text}");
            }
        }
    }

    #[laravel::test(app = create)]
    async fn success_dispatches_events_sent(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let http = client::fake()
            .with(
                "graph.facebook.com/*",
                json!({ "events_received": 2, "fbtrace_id": "trace-1" }),
            )
            .prevent_stray_requests();
        let batch = vec![event_at(now()), event_at(now())];
        let ids: Vec<String> = batch.iter().map(|event| event.event_id.clone()).collect();

        app.job(job("123", batch)).await.assert_succeeded();
        http.assert_sent_count(1);
        events.assert_dispatched_times::<EventsSent>(1);
        events.assert_dispatched_where::<EventsSent>(|sent| {
            sent.event_ids == ids && sent.events_received == 2 && sent.fbtrace_id.as_deref() == Some("trace-1")
        });
        events.assert_not_dispatched::<EventsFailed>();
    }

    #[laravel::test(app = on_database)]
    async fn a_transient_error_is_retried_until_the_last_try(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let http = client::fake()
            .with("graph.facebook.com/*", 503)
            .prevent_stray_requests();

        app.job(job("123", vec![event_at(now())]))
            .await
            .assert_failed_with::<Error>();
        events.assert_dispatched_where::<EventsFailed>(|failed| {
            failed.will_retry && failed.error == "Meta answered with HTTP 503"
        });
        app.job(job("123", vec![event_at(now())]))
            .attempt(TRIES)
            .await
            .assert_failed_with::<Error>();
        events.assert_dispatched_where::<EventsFailed>(|failed| !failed.will_retry);
        events.assert_dispatched_times::<EventsFailed>(2);
        http.assert_sent_count(2);
    }

    #[laravel::test(app = create)]
    async fn a_transient_error_on_sync_is_not_announced_as_a_retry(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let _http = client::fake()
            .with("graph.facebook.com/*", 503)
            .prevent_stray_requests();
        app.job(job("123", vec![event_at(now())]))
            .await
            .assert_failed_with::<Error>();
        events.assert_dispatched_times::<EventsFailed>(1);
        events.assert_not_dispatched_where::<EventsFailed>(|failed| failed.will_retry);
    }

    /// Runs a job as `attempt` against Meta's `response` with a `Retry-After` header.
    async fn run_with_retry_after(
        app: &Application,
        response: client::FakeResponse,
        retry_after: &str,
        attempt: u32,
    ) -> laravel::testing::TestJobResult {
        let _http = client::fake()
            .with("graph.facebook.com/*", response.header("Retry-After", retry_after))
            .prevent_stray_requests();
        app.job(job("123", vec![event_at(now())])).attempt(attempt).await
    }

    fn http_date(seconds_from_now: i64) -> String {
        let at = laravel::now().timestamp() + laravel::time::SignedDuration::from_secs(seconds_from_now);
        at.strftime("%a, %d %b %Y %H:%M:%S GMT").to_string()
    }

    #[laravel::test(app = on_database)]
    async fn retry_after_longer_than_the_backoff_sets_the_wait(app: Application) {
        app.travel_to("2026-12-28T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
        for (retry_after, attempt, seconds) in [
            ("11", 1, 11),
            (" 120 ", 2, 120),
            ("301", 3, 301),
            ("3600", 1, 3600),
            ("3601", 1, 3600),
            ("99999999999999999999999999", 1, 3600),
            (http_date(90).as_str(), 1, 90),
            (http_date(86_400).as_str(), 1, 3600),
        ] {
            let result = run_with_retry_after(&app, client::response().status(503), retry_after, attempt).await;
            result.assert_released_after(seconds.seconds());
        }
    }

    #[laravel::test(app = on_database)]
    async fn retry_after_is_read_from_every_answer_that_is_retried(app: Application) {
        app.freeze_time();
        for response in [
            client::response().status(408),
            client::response().status(429),
            client::response().status(500),
            client::response().json(json!({ "events_received": 0 })),
            client::response().status(400).json(json!({ "error": { "code": 613 } })),
            client::response().status(403).json(json!({ "error": { "code": 368 } })),
        ] {
            let result = run_with_retry_after(&app, response, "120", 1).await;
            result.assert_released_after(120.seconds());
        }
    }

    /// The attempt fails, so the worker waits for the backoff of the `#[job]` attribute.
    #[laravel::test(app = on_database)]
    async fn a_short_or_invalid_retry_after_keeps_the_backoff(app: Application) {
        app.freeze_time();
        for (retry_after, attempt) in [
            ("0", 1),
            ("10", 1),
            ("60", 2),
            ("300", 3),
            ("", 1),
            ("soon", 1),
            ("-600", 1),
            ("+600", 1),
            ("600.5", 1),
            (http_date(-600).as_str(), 1),
        ] {
            let result = run_with_retry_after(&app, client::response().status(503), retry_after, attempt).await;
            result.assert_failed_with::<Error>();
        }
    }

    #[laravel::test(app = on_database)]
    async fn retry_after_does_not_retry_a_permanent_error_or_the_last_try(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let permanent = client::response().status(400).json(json!({ "error": { "code": 100 } }));
        run_with_retry_after(&app, permanent, "120", 1)
            .await
            .assert_failed_with::<Error>();
        let throttled = client::response().status(429);
        run_with_retry_after(&app, throttled, "120", TRIES)
            .await
            .assert_failed_with::<Error>();
        events.assert_dispatched_times::<EventsFailed>(2);
        events.assert_not_dispatched_where::<EventsFailed>(|failed| failed.will_retry);
    }

    #[laravel::test(app = create)]
    async fn retry_after_on_sync_still_returns_the_error(app: Application) {
        app.freeze_time();
        run_with_retry_after(&app, client::response().status(429), "120", 1)
            .await
            .assert_failed_with::<Error>();
    }

    #[laravel::test(app = on_database)]
    async fn a_permanent_error_fails_the_job_at_once(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let http = client::fake()
            .with("graph.facebook.com/*", graph_error(400, 100))
            .prevent_stray_requests();
        let result = app.job(job("123", vec![event_at(now())])).await;
        result.assert_failed_with::<Error>();
        let error = result.error().and_then(|error| error.downcast_ref::<Error>());
        assert!(matches!(error, Some(Error::Api(api)) if api.code == 100), "{error:?}");
        events.assert_dispatched_times::<EventsFailed>(1);
        events.assert_dispatched_where::<EventsFailed>(|failed| {
            !failed.will_retry && !failed.error.contains("sentinel-meta-text")
        });
        http.assert_sent_count(1);
    }

    #[laravel::test(app = create)]
    async fn stale_events_are_taken_out_and_reported(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let http = client::fake()
            .with("graph.facebook.com/*", json!({ "events_received": 1 }))
            .prevent_stray_requests();
        let stale = event_at(now() - 7 * 86_400 - 1);
        let fresh = event_at(now() - 7 * 86_400);
        let (stale_id, fresh_id) = (stale.event_id.clone(), fresh.event_id.clone());

        app.job(job("123", vec![stale, fresh])).await.assert_succeeded();
        http.assert_sent_count(1);
        let body: serde_json::Value = http.sent()[0].json().unwrap();
        assert_eq!(body["data"].as_array().unwrap().len(), 1);
        assert_eq!(body["data"][0]["event_id"], fresh_id.as_str());
        events.assert_dispatched_where::<EventsFailed>(|failed| {
            failed.event_ids == [stale_id.clone()] && !failed.will_retry
        });
        events.assert_dispatched_where::<EventsSent>(|sent| sent.event_ids == [fresh_id.clone()]);
    }

    #[laravel::test(app = create)]
    async fn all_stale_makes_no_request(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let http = client::fake().prevent_stray_requests();
        app.job(job("123", vec![event_at(now() - 8 * 86_400)]))
            .await
            .assert_succeeded();
        http.assert_nothing_sent();
        events.assert_dispatched_times::<EventsFailed>(1);
        events.assert_not_dispatched::<EventsSent>();
    }

    fn without_pixel_id() -> Application {
        Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_providers(|providers| {
                providers.add(crate::MetaCapiServiceProvider);
            })
            .with_envs([("META_CAPI_ACCESS_TOKEN", "sentinel-token")])
            .create()
    }

    async fn assert_deleted_as_disabled(app: &Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let http = client::fake().prevent_stray_requests();
        app.job(job("123", vec![event_at(now())])).await.assert_deleted();
        http.assert_nothing_sent();
        events.assert_dispatched_times::<EventsFailed>(1);
        events.assert_dispatched_where::<EventsFailed>(|failed| {
            !failed.will_retry && failed.error == Error::Disabled.to_string()
        });
    }

    #[laravel::test(app = disabled)]
    async fn a_disabled_job_deletes_itself(app: Application) {
        assert_deleted_as_disabled(&app).await;
    }

    #[laravel::test(app = without_pixel_id)]
    async fn removing_the_pixel_id_disables_and_does_not_fail_as_pixel_changed(app: Application) {
        assert_deleted_as_disabled(&app).await;
    }

    #[laravel::test(app = create)]
    async fn a_job_run_against_the_fake_takes_the_disabled_path(app: Application) {
        app.swap(MetaCapi::fake());
        assert_deleted_as_disabled(&app).await;
    }

    #[laravel::test(app = create)]
    async fn another_pixel_id_fails_the_job_without_a_request(app: Application) {
        app.freeze_time();
        let events = laravel::event::fake();
        let http = client::fake().prevent_stray_requests();
        let result = app.job(job("456", vec![event_at(now())])).await;
        let error = result.error().and_then(|error| error.downcast_ref::<Error>());
        assert!(matches!(error, Some(Error::PixelChanged)), "{error:?}");
        http.assert_nothing_sent();
        events.assert_dispatched_where::<EventsFailed>(|failed| {
            !failed.will_retry && failed.error == Error::PixelChanged.to_string()
        });
    }
}
