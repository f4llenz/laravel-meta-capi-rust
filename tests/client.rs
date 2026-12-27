//! `send_now` and `send`: the request, every outcome Meta's answer can have, the checks before
//! sending, the disabled service and the fake.

mod common;

use std::io::Read as _;
use std::net::TcpListener;
use std::time::Duration;

use common::{Capture, TOKEN, configure, create};
use laravel::http::client::{self, FakeHandler};
use laravel::testing::prelude::*;
use laravel_meta_capi::{Error, Event, InvalidEvent, MetaCapi, Response, TransportError, UserData};
use serde_json::{Value, json};

const SENTINEL_EMAIL: &str = "Sentinel@Example.com";
const SENTINEL_PHONE: &str = "+1 650 555 0100";
const SENTINEL_DIGITS: &str = "16505550100";
const SENTINEL_META_TEXT: &str = "sentinel-meta-text";
const ENDPOINT: &str = "https://graph.facebook.com/v27.0/123/events";

/// A website event that passes every check, with the sentinel email and phone.
fn event() -> Event {
    Event::new("Lead")
        .event_source_url("https://shop.example.com/checkout")
        .user_data(
            UserData::new()
                .email(SENTINEL_EMAIL)
                .phone(SENTINEL_PHONE)
                .client_user_agent("Mozilla/5.0"),
        )
}

fn events(count: usize) -> Vec<Event> {
    let event = event();
    vec![event; count]
}

/// Asserts that neither the error's `Display` nor its `Debug` holds a secret or Meta's text.
fn assert_clean(error: &Error) {
    for text in [error.to_string(), format!("{error:?}")] {
        let lower = text.to_lowercase();
        for sentinel in [TOKEN, SENTINEL_META_TEXT, SENTINEL_EMAIL, SENTINEL_DIGITS] {
            assert!(!lower.contains(&sentinel.to_lowercase()), "{text}");
        }
    }
}

/// A Graph API error body.
fn graph_error(status: u16, code: i64, is_transient: bool) -> FakeHandler {
    client::response()
        .status(status)
        .json(json!({ "error": {
            "message": SENTINEL_META_TEXT,
            "type": "OAuthException",
            "code": code,
            "error_subcode": 2_804_003,
            "is_transient": is_transient,
            "fbtrace_id": "trace-1",
        }}))
        .into()
}

#[laravel::test(app = create)]
async fn send_now_posts_the_events_to_the_pixel(app: Application) {
    app.freeze_time();
    let now = laravel::now().timestamp().as_second();
    let http = client::fake()
        .with(
            "graph.facebook.com/*",
            json!({ "events_received": 2, "messages": ["ok"], "fbtrace_id": "trace-1" }),
        )
        .prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    let timed = event().event_time(now - 60);
    let response = capi.send_now([event(), timed.clone()]).await.unwrap();

    assert_eq!(response.events_received, 2);
    assert_eq!(response.fbtrace_id.as_deref(), Some("trace-1"));
    assert_eq!(response.messages, ["ok"]);
    let debug = format!("{response:?}");
    assert!(!debug.contains("\"ok\""), "{debug}");
    http.assert_sent_count(1);
    let request = &http.sent()[0];
    assert_eq!(request.method(), "POST");
    assert_eq!(request.url(), ENDPOINT);
    assert!(request.has_header("content-type", "application/json"));
    let body: Value = request.json().unwrap();
    assert_eq!(body["access_token"], TOKEN);
    assert_eq!(body.as_object().unwrap().len(), 2, "no test_event_code: {body}");
    assert_eq!(body["data"][0]["event_time"], now, "stamped at the frozen time");
    assert_eq!(
        body["data"][1],
        serde_json::to_value(&timed).unwrap(),
        "a set time is kept"
    );
    assert_eq!(body["data"][0]["user_data"]["em"].as_array().unwrap().len(), 1);
}

fn with_a_test_code() -> Application {
    configure().with_envs([("META_CAPI_TEST_EVENT_CODE", "TEST1")]).create()
}

#[laravel::test(app = with_a_test_code)]
async fn the_configured_test_code_is_in_the_body(app: Application) {
    let http = client::fake()
        .with("graph.facebook.com/*", json!({ "events_received": 1 }))
        .prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    let response = capi.send_now([event()]).await.unwrap();
    assert_eq!(response.messages, Vec::<String>::new(), "no messages is empty");
    let body: Value = http.sent()[0].json().unwrap();
    assert_eq!(body["test_event_code"], "TEST1");
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
}

/// The result of one `send_now` of `count` events that Meta answers with `answer`.
async fn answer(capi: &MetaCapi, answer: impl Into<FakeHandler>, count: usize) -> Result<Response, Error> {
    let http = client::fake()
        .with("graph.facebook.com/*", answer)
        .prevent_stray_requests();
    let result = capi.send_now(events(count)).await;
    http.assert_sent_count(1);
    result
}

#[laravel::test(app = create)]
async fn a_2xx_is_a_success_only_with_a_full_count(app: Application) {
    let capi = app.resolve::<MetaCapi>().await;

    let response = answer(&capi, json!({ "events_received": 2 }), 2).await.unwrap();
    assert_eq!(
        (response.events_received, response.fbtrace_id, response.messages.len()),
        (2, None, 0)
    );
    let response = answer(&capi, json!({ "events_received": 3 }), 2).await.unwrap();
    assert_eq!(response.events_received, 3);
    let created = client::response().status(201).json(json!({ "events_received": 2 }));
    assert_eq!(answer(&capi, created, 2).await.unwrap().events_received, 2);

    let error = answer(&capi, json!({ "events_received": 0, "fbtrace_id": "trace-1" }), 2)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, Error::NotReceived { sent: 2, received: 0, fbtrace_id: Some(id) } if id == "trace-1"),
        "{error:?}"
    );
    assert!(error.is_transient());

    let error = answer(&capi, json!({ "events_received": 1 }), 2).await.unwrap_err();
    assert!(
        matches!(
            error,
            Error::NotReceived {
                sent: 2,
                received: 1,
                ..
            }
        ),
        "{error:?}"
    );
    assert!(!error.is_transient());

    let unreadable: [FakeHandler; 9] = [
        200.into(),
        "not json".into(),
        json!([1, 2]).into(),
        json!({ "fbtrace_id": "trace-1" }).into(),
        json!({ "events_received": "2" }).into(),
        json!({ "events_received": -1 }).into(),
        json!({ "events_received": 2.5 }).into(),
        json!({ "events_received": 2, "messages": "ok" }).into(),
        client::response().status(202).into(),
    ];
    for body in unreadable {
        let error = answer(&capi, body, 2).await.unwrap_err();
        assert!(matches!(error, Error::Unconfirmed { status: 200 | 202 }), "{error:?}");
        assert!(!error.is_transient());
        assert_clean(&error);
    }
}

#[laravel::test(app = create)]
async fn a_graph_error_is_classified_by_its_fields_then_its_status(app: Application) {
    let (capture, _guard) = Capture::start();
    let capi = app.resolve::<MetaCapi>().await;
    let cases = [
        // `is_transient: true` wins over a permanent code and a 4xx status.
        (400, 100, true, true),
        (400, 1, false, true),
        (400, 2, false, true),
        (400, 4, false, true),
        (400, 17, false, true),
        (400, 341, false, true),
        (400, 368, false, true),
        (500, 368, false, true),
        // Rate limits: Pages, custom, and the business use case family.
        (400, 32, false, true),
        (403, 32, false, true),
        (400, 613, false, true),
        (400, 80_000, false, true),
        (400, 80_004, false, true),
        (400, 80_014, false, true),
        (400, 79_999, false, false),
        (400, 80_015, false, false),
        // Permanent codes stay permanent on a 5xx.
        (400, 3, false, false),
        (500, 3, false, false),
        (400, 10, false, false),
        (500, 10, false, false),
        (400, 100, false, false),
        (500, 100, false, false),
        (400, 190, false, false),
        (500, 190, false, false),
        (400, 200, false, false),
        (503, 250, false, false),
        (400, 299, false, false),
        (500, 299, false, false),
        (400, 803, false, false),
        (500, 803, false, false),
        // Any other code: by status.
        (400, 999, false, false),
        (403, 999, false, false),
        (408, 999, false, true),
        (429, 999, false, true),
        (503, 999, false, true),
    ];
    for (status, code, is_transient, transient) in cases {
        let error = answer(&capi, graph_error(status, code, is_transient), 1)
            .await
            .unwrap_err();
        let Error::Api(api) = &error else {
            panic!("{status} {code}: {error:?}");
        };
        assert_eq!((api.status, api.code, api.is_transient), (status, code, is_transient));
        assert_eq!(error.is_transient(), transient, "{status} {code} {is_transient}");
        assert_clean(&error);
    }

    let error = answer(&capi, graph_error(400, 190, false), 1).await.unwrap_err();
    let Error::Api(api) = error else { unreachable!() };
    let expected = "HTTP 400, code 190, subcode 2804003 (fbtrace_id trace-1)";
    assert_eq!(api.to_string(), expected);
    assert_eq!(api.subcode, Some(2_804_003));
    assert_eq!(api.kind.as_deref(), Some("OAuthException"));
    assert_eq!(api.fbtrace_id.as_deref(), Some("trace-1"));
    assert_eq!(api.message, SENTINEL_META_TEXT, "the message stays readable");
    assert!(!format!("{api:?}").contains(SENTINEL_META_TEXT));
    assert_eq!(
        Error::Api(api.clone()).to_string(),
        format!("Meta rejected the request: {expected}")
    );
    capture.assert_holds_but_not(
        "POST https://graph.facebook.com/v27.0/123/events 400",
        &[TOKEN, SENTINEL_META_TEXT, SENTINEL_EMAIL, SENTINEL_DIGITS],
    );
}

#[laravel::test(app = create)]
async fn a_status_without_a_graph_error_is_classified_by_the_status(app: Application) {
    let capi = app.resolve::<MetaCapi>().await;
    let cases: [(FakeHandler, u16, bool); 8] = [
        (302.into(), 302, false),
        (400.into(), 400, false),
        (408.into(), 408, true),
        (429.into(), 429, true),
        (500.into(), 500, true),
        (503.into(), 503, true),
        (client::response().status(502).body("<html>").into(), 502, true),
        // An `error` object without a code is not a Graph error.
        (
            client::response()
                .status(400)
                .json(json!({ "error": { "message": SENTINEL_META_TEXT } }))
                .into(),
            400,
            false,
        ),
    ];
    for (answer_with, status, transient) in cases {
        let error = answer(&capi, answer_with, 1).await.unwrap_err();
        assert!(matches!(error, Error::Http { status: s } if s == status), "{error:?}");
        assert_eq!(error.is_transient(), transient, "{status}");
        assert_clean(&error);
    }
}

#[laravel::test(app = create)]
async fn no_status_is_a_transport_error_without_the_client_text(app: Application) {
    let (capture, _guard) = Capture::start();
    let capi = app.resolve::<MetaCapi>().await;

    let error = answer(&capi, client::failed_connection(), 1).await.unwrap_err();
    assert!(matches!(error, Error::Transport(TransportError::Connect)), "{error:?}");
    assert!(error.is_transient());
    assert_clean(&error);

    // A stray request: the fake's own error text holds the URL with the token.
    let http = client::fake().prevent_stray_requests();
    let error = capi.send_now([event()]).await.unwrap_err();
    assert!(matches!(error, Error::Transport(TransportError::Other)), "{error:?}");
    assert!(!error.is_transient());
    assert_eq!(
        error.to_string(),
        "the request to Meta failed: the request could not be sent"
    );
    assert_clean(&error);
    http.assert_nothing_sent();

    // The framework logs the failed connection (with the query string stripped) and writes no
    // line for the stray request, so the first line is the proof that the capture records.
    capture.assert_holds_but_not(
        "POST https://graph.facebook.com/v27.0/123/events failed",
        &[TOKEN, SENTINEL_EMAIL, SENTINEL_DIGITS],
    );
}

/// An application whose base URL is a loopback server that accepts one connection, reads the
/// request head and never answers.
fn silent_server() -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(11))).unwrap();
        let mut buffer = [0; 4096];
        while socket.read(&mut buffer).is_ok_and(|read| read > 0) {}
    });
    (base, server)
}

#[laravel::test]
async fn no_status_within_the_deadline_is_a_timeout() {
    let (base, server) = silent_server();
    let app = configure().with_envs([("META_CAPI_BASE_URL", base.as_str())]).create();
    let started = std::time::Instant::now();
    let error = app
        .scope(async || {
            let _http = client::fake()
                .prevent_stray_requests()
                .allow_stray_requests([format!("{base}/*")]);
            let capi = laravel::resolve::<MetaCapi>().await.unwrap();
            capi.send_now([event()]).await.unwrap_err()
        })
        .await;
    let elapsed = started.elapsed();
    assert!(matches!(error, Error::Transport(TransportError::Timeout)), "{error:?}");
    assert!(error.is_transient());
    assert!(
        (Duration::from_secs(9)..Duration::from_secs(13)).contains(&elapsed),
        "{elapsed:?}"
    );
    drop(app);
    server.join().unwrap();
}

#[laravel::test(app = create)]
async fn events_are_checked_before_anything_is_sent(app: Application) {
    let http = client::fake().prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;

    let mut nameless = event();
    nameless.event_name = String::new();
    let error = capi.send_now([event(), event(), nameless.clone()]).await.unwrap_err();
    assert!(
        matches!(
            error,
            Error::Invalid {
                index: 2,
                reason: InvalidEvent::EmptyName
            }
        ),
        "{error:?}"
    );
    assert_eq!(error.to_string(), "event 2 is invalid: the event name is blank");
    let error = capi.send([event(), nameless]).await.unwrap_err();
    assert!(matches!(error, Error::Invalid { index: 1, .. }), "{error:?}");

    let error = capi.send_now(events(1001)).await.unwrap_err();
    assert!(matches!(error, Error::BatchTooLarge { len: 1001 }), "{error:?}");
    assert!(!error.is_transient());

    let response = capi.send_now(Vec::new()).await.unwrap();
    assert_eq!(response.events_received, 0);
    capi.send(Vec::new()).await.unwrap();
    http.assert_nothing_sent();
}

fn disabled() -> Application {
    configure().with_envs([("META_CAPI_ENABLED", "false")]).create()
}

#[laravel::test(app = disabled)]
async fn a_disabled_service_checks_the_events_and_sends_nothing(app: Application) {
    let (capture, _guard) = Capture::start();
    let http = client::fake().prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;

    let error = capi.send_now([event()]).await.unwrap_err();
    assert!(matches!(error, Error::Disabled), "{error:?}");
    assert!(!error.is_transient());
    capi.send([event()]).await.unwrap();
    let mut nameless = event();
    nameless.event_name = String::new();
    assert!(matches!(
        capi.send([nameless]).await,
        Err(Error::Invalid { index: 0, .. })
    ));
    http.assert_nothing_sent();
    capture.assert_holds_but_not("the package is disabled", &[TOKEN, SENTINEL_EMAIL, SENTINEL_DIGITS]);
}

fn without_credentials() -> Application {
    configure()
        .with_envs([("META_CAPI_PIXEL_ID", ""), ("META_CAPI_ACCESS_TOKEN", "")])
        .create()
}

#[laravel::test(app = without_credentials)]
async fn a_service_without_credentials_is_disabled(app: Application) {
    let http = client::fake().prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    assert!(matches!(capi.send_now([event()]).await, Err(Error::Disabled)));
    capi.send([event()]).await.unwrap();
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn the_fake_records_what_the_live_service_would_send(app: Application) {
    app.freeze_time();
    let now = laravel::now().timestamp().as_second();
    let http = client::fake().prevent_stray_requests();
    let fake = app.swap(MetaCapi::fake());
    let capi = app.resolve::<MetaCapi>().await;

    fake.assert_nothing_sent();
    capi.send([event().event_id("order-1")]).await.unwrap();
    let response = capi
        .send_now([event().event_id("order-2"), event().event_id("order-3")])
        .await
        .unwrap();
    assert_eq!(response.events_received, 2);

    fake.assert_sent_count(3);
    fake.assert_sent(|event| event.event_id == "order-2");
    fake.assert_not_sent(|event| event.event_id == "order-4");
    assert!(fake.sent().iter().all(|event| event.event_time == Some(now)));
    assert_eq!(fake.sent()[0].event_id, "order-1");

    // What the live service refuses, the fake refuses and does not record.
    let mut nameless = event();
    nameless.event_name = String::new();
    assert!(matches!(
        capi.send([nameless.clone()]).await,
        Err(Error::Invalid { index: 0, .. })
    ));
    assert!(matches!(
        capi.send_now([nameless]).await,
        Err(Error::Invalid { index: 0, .. })
    ));
    assert!(matches!(
        capi.send_now(events(1001)).await,
        Err(Error::BatchTooLarge { len: 1001 })
    ));
    assert_eq!(capi.send_now(Vec::new()).await.unwrap().events_received, 0);
    capi.send(Vec::new()).await.unwrap();
    fake.assert_sent_count(3);
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
#[should_panic(expected = "no event that was sent matches the predicate")]
async fn assert_sent_fails_without_a_match(app: Application) {
    let fake = app.swap(MetaCapi::fake());
    fake.send([event()]).await.unwrap();
    fake.assert_sent(|event| event.event_name == "Purchase");
}

#[laravel::test(app = create)]
#[should_panic(expected = "an event that was sent matches the predicate")]
async fn assert_not_sent_fails_on_a_match(app: Application) {
    let fake = app.swap(MetaCapi::fake());
    fake.send([event()]).await.unwrap();
    fake.assert_not_sent(|event| event.event_name == "Lead");
}

#[laravel::test(app = create)]
#[should_panic(expected = "1 events were sent, not 2")]
async fn assert_sent_count_fails_on_another_count(app: Application) {
    let fake = app.swap(MetaCapi::fake());
    fake.send([event()]).await.unwrap();
    fake.assert_sent_count(2);
}

#[laravel::test(app = create)]
#[should_panic(expected = "1 events were sent, not none")]
async fn assert_nothing_sent_fails_after_a_send(app: Application) {
    let fake = app.swap(MetaCapi::fake());
    fake.send([event()]).await.unwrap();
    fake.assert_nothing_sent();
}

#[laravel::test(app = create)]
#[should_panic(expected = "MetaCapi::sent needs MetaCapi::fake()")]
async fn the_live_service_has_no_records(app: Application) {
    let capi = app.resolve::<MetaCapi>().await;
    let _ = capi.sent();
}

#[laravel::test(app = create)]
async fn error_text_holds_no_free_text_from_meta(app: Application) {
    let capi = app.resolve::<MetaCapi>().await;
    let free = "free text with a sentinel@example.test";
    let long = "a".repeat(65);
    for trace in [free, long.as_str()] {
        let graph = client::response().status(400).json(json!({ "error": {
            "code": 100, "type": free, "fbtrace_id": trace,
        }}));
        let error = answer(&capi, graph, 1).await.unwrap_err();
        assert_eq!(error.to_string(), "Meta rejected the request: HTTP 400, code 100");
        let Error::Api(api) = error else { unreachable!() };
        assert_eq!(
            (api.kind.as_deref(), api.fbtrace_id.as_deref()),
            (Some(free), Some(trace))
        );

        let error = answer(&capi, json!({ "events_received": 0, "fbtrace_id": trace }), 2)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Meta received 0 of 2 events");
    }

    let error = answer(&capi, json!({ "events_received": 0, "fbtrace_id": "A-z_9" }), 2)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Meta received 0 of 2 events (fbtrace_id A-z_9)");
    let error = answer(&capi, json!({ "events_received": 0 }), 2).await.unwrap_err();
    assert_eq!(error.to_string(), "Meta received 0 of 2 events");
}
