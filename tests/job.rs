//! `send` end to end on the `sync` queue: the request, a chunk that fails, and delivery listeners
//! that fail or panic without changing how the job settles.

mod common;

use std::sync::Mutex;

use common::{Capture, configure};
use laravel::container::Inject;
use laravel::event::Event as Listened;
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel_meta_capi::{Error, Event, EventsFailed, EventsSent, MetaCapi, UserData};
use serde_json::json;

fn event() -> Event {
    Event::new("Lead")
        .event_source_url("https://shop.example.com/checkout")
        .user_data(
            UserData::new()
                .email("person@example.com")
                .client_user_agent("Mozilla/5.0"),
        )
}

fn events(count: usize) -> Vec<Event> {
    (0..count).map(|_| event()).collect()
}

fn with_a_route() -> Application {
    configure()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get(
                    "/track",
                    async |capi: Inject<MetaCapi>| -> laravel::Result<&'static str> {
                        capi.send([event()]).await?;
                        Ok("sent")
                    },
                );
            });
        })
        .create()
}

#[laravel::test(app = with_a_route)]
async fn a_route_that_sends_posts_once(app: Application) {
    let http = client::fake()
        .with("graph.facebook.com/*", json!({ "events_received": 1 }))
        .prevent_stray_requests();
    app.get("/track").await.assert_ok();
    http.assert_sent_count(1);
    let body: serde_json::Value = http.sent()[0].json().unwrap();
    assert_eq!(body["data"][0]["event_name"], "Lead");
}

static FAILED: Mutex<Vec<bool>> = Mutex::new(Vec::new());

fn with_a_recording_listener() -> Application {
    configure()
        .with_events(|events, _| {
            events.listen(async |event: Listened<EventsFailed>| -> laravel::Result<()> {
                FAILED.lock().unwrap().push(event.will_retry);
                Ok(())
            });
        })
        .create()
}

#[laravel::test(app = with_a_recording_listener)]
async fn on_sync_a_failed_chunk_counts_as_queued_and_stops_the_rest(app: Application) {
    let capi = app.resolve::<MetaCapi>().await;
    for (answer, transient) in [(503, true), (400, false)] {
        FAILED.lock().unwrap().clear();
        let http = client::fake()
            .with(
                "graph.facebook.com/*",
                client::sequence().push(json!({ "events_received": 1000 })).push(answer),
            )
            .prevent_stray_requests();

        let error = capi.send(events(3000)).await.unwrap_err();
        let Error::Queue { queued, error } = error else {
            panic!("{error:?}")
        };
        assert_eq!(queued, 2000, "the chunk sync ran counts as queued");
        let job_error = error.downcast_ref::<Error>();
        assert!(
            matches!(job_error, Some(Error::Http { status }) if *status == answer),
            "{job_error:?}"
        );
        assert_eq!(job_error.unwrap().is_transient(), transient);
        http.assert_sent_count(2);
        assert_eq!(*FAILED.lock().unwrap(), [false], "sync never retries");
    }
}

fn with_failing_listeners() -> Application {
    configure()
        .with_events(|events, _| {
            events.listen(async |_: Listened<EventsSent>| -> laravel::Result<()> {
                Err(laravel::abort_with(500, "the status row could not be written"))
            });
            events.listen(async |_: Listened<EventsFailed>| -> laravel::Result<()> {
                Err(laravel::abort_with(500, "the status row could not be written"))
            });
        })
        .create()
}

#[laravel::test(app = with_failing_listeners)]
async fn a_failing_sent_listener_does_not_fail_the_job(app: Application) {
    let (capture, _guard) = Capture::start();
    let http = client::fake()
        .with("graph.facebook.com/*", json!({ "events_received": 1 }))
        .prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    capi.send([event()]).await.unwrap();
    http.assert_sent_count(1);
    let text = capture.text();
    assert!(
        text.lines()
            .any(|line| line.contains("a delivery listener failed") && line.contains("job::EventsSent")),
        "{text}"
    );
}

#[laravel::test(app = with_failing_listeners)]
async fn a_failing_failed_listener_does_not_change_a_permanent_failure(app: Application) {
    let (capture, _guard) = Capture::start();
    let http = client::fake()
        .with("graph.facebook.com/*", 400)
        .prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    let error = capi.send([event()]).await.unwrap_err();
    let Error::Queue { queued: 1, error } = error else {
        panic!("{error:?}")
    };
    assert!(matches!(
        error.downcast_ref::<Error>(),
        Some(Error::Http { status: 400 })
    ));
    http.assert_sent_count(1);
    let text = capture.text();
    assert!(
        text.lines()
            .any(|line| line.contains("a delivery listener failed") && line.contains("job::EventsFailed")),
        "{text}"
    );
}

fn with_a_panicking_listener() -> Application {
    configure()
        .with_events(|events, _| {
            events.listen(async |_: Listened<EventsSent>| -> laravel::Result<()> {
                panic!("the status writer panicked")
            });
        })
        .create()
}

#[laravel::test(app = with_a_panicking_listener)]
async fn a_panicking_listener_does_not_fail_the_job(app: Application) {
    let (capture, _guard) = Capture::start();
    let http = client::fake()
        .with("graph.facebook.com/*", json!({ "events_received": 1 }))
        .prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    capi.send([event()]).await.unwrap();
    http.assert_sent_count(1);
    capture.assert_holds_but_not("a delivery listener panicked", &[]);
}
