//! The service that sends events, its fake, and the one request to Meta that both delivery paths
//! share.

use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use laravel::http::client::{self, Client, reqwest};
use laravel::time::{ToSpan, fmt::rfc2822};
use serde::{Deserialize, Serialize};

use crate::config::MetaCapiConfig;
use crate::error::{ApiError, Error, TransportError};
use crate::event::Event;
use crate::job::SendEvents;

/// The most events Meta accepts in one request.
const MAX_EVENTS: usize = 1000;

/// Sends events to the Conversions API. Take it as `Inject<MetaCapi>`.
///
/// The service provider builds the live service from the settings. Tests swap in
/// [`MetaCapi::fake`].
#[derive(Debug)]
pub struct MetaCapi {
    inner: Inner,
}

#[derive(Debug)]
#[expect(clippy::large_enum_variant, reason = "one service per application")]
enum Inner {
    Live {
        config: MetaCapiConfig,
        origin: reqwest::Url,
        client: Client,
    },
    Fake(Mutex<Vec<Event>>),
}

/// Meta's answer to an accepted request.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Response {
    /// The number of events Meta received.
    pub events_received: u64,
    /// Meta's trace ID.
    pub fbtrace_id: Option<String>,
    /// Meta's messages; empty when Meta sends none. `Debug` shows only their count.
    pub messages: Vec<String>,
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("events_received", &self.events_received)
            .field("fbtrace_id", &self.fbtrace_id)
            .field("messages", &self.messages.len())
            .finish()
    }
}

/// The request body. A struct, so the bytes keep the field order whatever serde_json's features.
#[derive(Serialize)]
struct Body<'a> {
    /// In the body, because proxies and access logs record a URL.
    access_token: &'a str,
    data: &'a [Event],
    #[serde(skip_serializing_if = "Option::is_none")]
    test_event_code: Option<&'a str>,
}

/// The body of a 2xx answer.
#[derive(Deserialize)]
struct Receipt {
    events_received: u64,
    #[serde(default)]
    fbtrace_id: Option<String>,
    #[serde(default)]
    messages: Vec<String>,
}

/// The `error` object of a Graph API error body, as Meta names its keys.
#[derive(Deserialize)]
struct GraphError {
    code: i64,
    #[serde(default)]
    error_subcode: Option<i64>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    fbtrace_id: Option<String>,
    #[serde(default)]
    is_transient: bool,
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct GraphErrorBody {
    error: GraphError,
}

/// A request that failed, and how long Meta's `Retry-After` header asks to wait before another one.
#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) error: Error,
    pub(crate) retry_after: Option<Duration>,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self {
            error,
            retry_after: None,
        }
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        failure.error
    }
}

impl MetaCapi {
    /// The live service, from settings that pass the checks.
    pub(crate) fn new(config: MetaCapiConfig) -> laravel::Result<Self> {
        let origin = config.check().map_err(|message| laravel::abort_with(500, message))?;
        // No redirect is followed, so the token and customer data go nowhere else, and the
        // queued job's tries are the only retries. Plain `http` (only allowed on loopback) skips the
        // environment's proxy, which would see the token and the body in plaintext.
        let plain = origin.scheme() == "http";
        let client = Client::new().configure_transport(move |transport| {
            let transport = transport
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never());
            if plain { transport.no_proxy() } else { transport }
        });
        Ok(Self {
            inner: Inner::Live { config, origin, client },
        })
    }

    /// A service that records events and sends nothing. Use with `app.swap(MetaCapi::fake())`.
    ///
    /// It runs the checks of the live service, so an event `send` would refuse is not recorded.
    #[must_use]
    pub fn fake() -> Self {
        Self {
            inner: Inner::Fake(Mutex::default()),
        }
    }

    /// Validates the events and queues them, at most `batch_size` per job.
    ///
    /// When the package is disabled the events are validated and dropped. On the `sync` queue
    /// connection each job runs once inside this call.
    ///
    /// Inside a database transaction each prepared dispatch waits for the commit, also on `sync`.
    /// This call then returns `Ok` before anything is queued. A push that fails after the commit is
    /// returned by the commit as the cause of the framework's `AfterCommitError`, without a count.
    /// A dispatch that cannot be prepared (for example an unknown queue connection) still returns
    /// [`Error::Queue`] at once.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for the first event that fails a check, before anything is queued.
    /// [`Error::Queue`] when a dispatch fails (inside a transaction, only when it cannot be
    /// prepared). The failed chunk starts at `events[queued]` and can be queued all the same when the
    /// connection to the queue broke. Later chunks are not dispatched. On `sync` its `error` is the
    /// failed job's [`Error`], and `queued` counts the failed chunk too.
    pub async fn send(&self, events: impl IntoIterator<Item = Event>) -> Result<(), Error> {
        let events = prepare(events)?;
        if events.is_empty() {
            return Ok(());
        }
        match &self.inner {
            Inner::Fake(sent) => {
                lock(sent).extend(events);
                Ok(())
            }
            Inner::Live { config, .. } => match (&config.pixel_id, config.is_enabled()) {
                (Some(pixel_id), true) => queue(config, pixel_id, &events).await,
                _ => {
                    tracing::debug!(
                        count = events.len(),
                        "meta-capi: the package is disabled, so the events are not sent"
                    );
                    Ok(())
                }
            },
        }
    }

    /// Validates the events and posts them in one request. At most 1,000 events.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] and [`Error::BatchTooLarge`] before anything is sent,
    /// [`Error::Disabled`] when the package is disabled, and Meta's answer or the transport
    /// failure otherwise ([`Error::is_transient`] tells which are worth another attempt).
    pub async fn send_now(&self, events: impl IntoIterator<Item = Event>) -> Result<Response, Error> {
        let events = prepare(events)?;
        if events.is_empty() {
            return Ok(Response {
                events_received: 0,
                fbtrace_id: None,
                messages: Vec::new(),
            });
        }
        if events.len() > MAX_EVENTS {
            return Err(Error::BatchTooLarge { len: events.len() });
        }
        match &self.inner {
            Inner::Fake(sent) => {
                let count = events.len();
                lock(sent).extend(events);
                Ok(Response {
                    events_received: count as u64,
                    fbtrace_id: None,
                    messages: Vec::new(),
                })
            }
            Inner::Live { config, .. } => match (&config.pixel_id, config.is_enabled()) {
                (Some(pixel_id), true) => Ok(self
                    .deliver(pixel_id, &events, config.test_event_code.as_deref())
                    .await?),
                _ => Err(Error::Disabled),
            },
        }
    }

    /// Validates `event` and posts it with `test_event_code` for this one request. The settings
    /// keep their own code. For the test command.
    pub(crate) async fn send_test(&self, event: Event, test_event_code: &str) -> Result<Response, Error> {
        let events = prepare([event])?;
        match self.enabled_config().and_then(|config| config.pixel_id.as_deref()) {
            Some(pixel_id) => Ok(self.deliver(pixel_id, &events, Some(test_event_code)).await?),
            None => Err(Error::Disabled),
        }
    }

    /// The settings of a live service that is enabled; `None` for a disabled service or the fake.
    pub(crate) fn enabled_config(&self) -> Option<&MetaCapiConfig> {
        match &self.inner {
            Inner::Live { config, .. } if config.is_enabled() => Some(config),
            _ => None,
        }
    }

    /// Posts `events` to `pixel_id` in one request and classifies Meta's answer.
    pub(crate) async fn deliver(
        &self,
        pixel_id: &str,
        events: &[Event],
        test_event_code: Option<&str>,
    ) -> Result<Response, Failure> {
        let Inner::Live { config, origin, client } = &self.inner else {
            return Err(Error::Disabled.into());
        };
        let Some(access_token) = config.access_token.as_deref() else {
            return Err(Error::Disabled.into());
        };
        // The origin plus three path segments: nothing in the settings can move the path.
        let mut url = origin.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments
                .pop_if_empty()
                .extend([config.api_version.as_str(), pixel_id, "events"]);
        }
        let body = Body {
            access_token,
            data: events,
            test_event_code,
        };

        // Streamed, so the status is known before the body: a body that breaks off after a 2xx is
        // `Unconfirmed`, not a transport error. One deadline bounds the whole exchange.
        let mut status = None;
        let mut wait = None;
        let exchange = laravel::task::timeout(10.seconds(), async {
            let streamed = client
                .post(String::from(url))
                .json(&body)
                .timeout(10.seconds())
                .stream()
                .await?;
            status = Some(streamed.status().as_u16());
            wait = streamed.header("retry-after").and_then(retry_after);
            streamed.into_response().await
        })
        .await;

        let outcome = match (exchange, status) {
            (Ok(Ok(response)), _) => classify(response.status().as_u16(), Some(response.bytes()), events.len()),
            (_, Some(status)) => classify(status, None, events.len()),
            (Ok(Err(error)), None) => Err(Error::Transport(transport_error(&error))),
            (Err(_elapsed), None) => Err(Error::Transport(TransportError::Timeout)),
        };
        outcome.map_err(|error| Failure {
            error,
            retry_after: wait,
        })
    }

    /// The events the fake recorded, in the order they were sent.
    ///
    /// # Panics
    ///
    /// On the live service.
    #[must_use]
    #[track_caller]
    pub fn sent(&self) -> Vec<Event> {
        match &self.inner {
            Inner::Fake(sent) => lock(sent).clone(),
            Inner::Live { .. } => panic!("MetaCapi::sent needs MetaCapi::fake()"),
        }
    }

    /// Asserts that at least one recorded event matches `predicate`.
    ///
    /// # Panics
    ///
    /// When none does, and on the live service.
    #[track_caller]
    pub fn assert_sent(&self, predicate: impl Fn(&Event) -> bool) {
        assert!(
            self.sent().iter().any(predicate),
            "no event that was sent matches the predicate"
        );
    }

    /// Asserts that no recorded event matches `predicate`.
    ///
    /// # Panics
    ///
    /// When one does, and on the live service.
    #[track_caller]
    pub fn assert_not_sent(&self, predicate: impl Fn(&Event) -> bool) {
        assert!(
            !self.sent().iter().any(predicate),
            "an event that was sent matches the predicate"
        );
    }

    /// Asserts that `count` events were recorded.
    ///
    /// # Panics
    ///
    /// When another number was, and on the live service.
    #[track_caller]
    pub fn assert_sent_count(&self, count: usize) {
        let sent = self.sent().len();
        assert_eq!(sent, count, "{sent} events were sent, not {count}");
    }

    /// Asserts that no event was recorded.
    ///
    /// # Panics
    ///
    /// When one was, and on the live service.
    #[track_caller]
    pub fn assert_nothing_sent(&self) {
        let sent = self.sent().len();
        assert_eq!(sent, 0, "{sent} events were sent, not none");
    }
}

fn lock(sent: &Mutex<Vec<Event>>) -> std::sync::MutexGuard<'_, Vec<Event>> {
    sent.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Collects the events, stamps the ones without a time and validates each.
fn prepare(events: impl IntoIterator<Item = Event>) -> Result<Vec<Event>, Error> {
    let mut events: Vec<Event> = events.into_iter().collect();
    if events.is_empty() {
        return Ok(events);
    }
    let now = laravel::now().timestamp().as_second();
    for (index, event) in events.iter_mut().enumerate() {
        event.event_time.get_or_insert(now);
        event.validate(now).map_err(|reason| Error::Invalid { index, reason })?;
    }
    Ok(events)
}

/// Dispatches one job per chunk of `batch_size` events, in order, and stops at the first dispatch
/// that fails.
async fn queue(config: &MetaCapiConfig, pixel_id: &str, events: &[Event]) -> Result<(), Error> {
    let mut queued = 0;
    for chunk in events.chunks(config.batch_size) {
        let mut dispatch = SendEvents {
            pixel_id: pixel_id.to_owned(),
            events: chunk.to_vec(),
        }
        .dispatch();
        if let Some(connection) = &config.queue_connection {
            dispatch = dispatch.on_connection(connection);
        }
        if let Some(queue) = &config.queue {
            dispatch = dispatch.on_queue(queue);
        }
        if let Err(error) = dispatch.await {
            // The package's own error means the sync connection ran the chunk and it failed: it
            // was attempted, so it counts. Any other error is a push that failed.
            if error.downcast_ref::<Error>().is_some() {
                queued += chunk.len();
            }
            return Err(Error::Queue { queued, error });
        }
        queued += chunk.len();
    }
    Ok(())
}

/// Why a request that got no status failed: it timed out, it could not connect, or it was never
/// sent.
fn transport_error(error: &client::Error) -> TransportError {
    match error {
        client::Error::Connection(error) if error.is_timeout() => TransportError::Timeout,
        client::Error::Connection(_) => TransportError::Connect,
        _ => TransportError::Other,
    }
}

/// The wait a `Retry-After` value asks for: whole seconds, or an HTTP date read against the
/// application's clock. `None` for any other value and for a date in the past.
fn retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        // Only a number too large for `u64` fails here.
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let date = rfc2822::DateTimeParser::new().parse_timestamp(value).ok()?;
    Duration::try_from(date.duration_since(laravel::now().timestamp())).ok()
}

/// Meta's answer, from its status and the body when it was read to its end.
fn classify(status: u16, body: Option<&[u8]>, sent: usize) -> Result<Response, Error> {
    if (200..300).contains(&status) {
        let Some(receipt) = body.and_then(|body| serde_json::from_slice::<Receipt>(body).ok()) else {
            return Err(Error::Unconfirmed { status });
        };
        if receipt.events_received < sent as u64 {
            return Err(Error::NotReceived {
                sent,
                received: receipt.events_received,
                fbtrace_id: receipt.fbtrace_id,
            });
        }
        return Ok(Response {
            events_received: receipt.events_received,
            fbtrace_id: receipt.fbtrace_id,
            messages: receipt.messages,
        });
    }
    match body.and_then(|body| serde_json::from_slice::<GraphErrorBody>(body).ok()) {
        Some(GraphErrorBody { error }) => Err(Error::Api(ApiError {
            status,
            code: error.code,
            subcode: error.error_subcode,
            kind: error.kind,
            fbtrace_id: error.fbtrace_id,
            is_transient: error.is_transient,
            message: error.message,
        })),
        None => Err(Error::Http { status }),
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use laravel::testing::prelude::*;

    use super::*;

    fn create() -> Application {
        Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .create()
    }

    #[laravel::test(app = create)]
    async fn a_client_error_without_a_status_is_labelled_by_its_kind(_app: Application) {
        // The kernel accepts the connection, and nothing answers it.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let loopback = Client::new().configure_transport(|transport| transport.no_proxy());
        let timed_out = loopback.get(&url).timeout(200.milliseconds()).await.unwrap_err();
        assert_eq!(transport_error(&timed_out), TransportError::Timeout, "{timed_out:?}");

        let _http = client::fake().with("*", client::failed_connection());
        let failed = client::get(&url).await.unwrap_err();
        assert_eq!(transport_error(&failed), TransportError::Connect, "{failed:?}");
    }
}
