//! A real database queue and worker on SQLite: release, backoff and `Retry-After`, the final failed job, a stalled
//! delivery listener, a push that fails, and stored payloads the decoder refuses.

mod common;

use std::net::{IpAddr, Ipv4Addr};

use common::{Capture, TOKEN, configure};
use laravel::db;
use laravel::event::Event as Listened;
use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel_meta_capi::{Error, Event, EventsFailed, EventsSent, Field, MetaCapi, UserData, hash};
use serde_json::{Value, json};

const SENTINEL_EMAIL: &str = "Sentinel@Example.com";
const SENTINEL_PHONE: &str = "+1 650 555 0100";
const SENTINEL_DIGITS: &str = "16505550100";
const SENTINEL_META_TEXT: &str = "sentinel-meta-text";
const IP: &str = "203.0.113.7";
const FBC: &str = "fb.1.1554763741205.AbCdEf";

laravel::db::migrations!(fn migrations = "tests/migrations");

fn on_sqlite() -> ApplicationBuilder {
    // Under `target/tmp`, which `cargo clean` removes, not the system temp directory.
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("meta-capi-worker-{}.sqlite", laravel::str::uuid()));
    configure()
        .with_envs([
            ("QUEUE_CONNECTION", "database".to_owned()),
            ("DB_CONNECTION", "sqlite".to_owned()),
            ("DATABASE_URL", format!("sqlite://{}?mode=rwc", path.display())),
        ])
        .with_migrations(migrations())
        .refresh_database()
}

fn create() -> Application {
    on_sqlite().create()
}

fn event() -> Event {
    Event::new("Lead")
        .event_source_url("https://shop.example.com/checkout")
        .user_data(
            UserData::new()
                .email(SENTINEL_EMAIL)
                .phone(SENTINEL_PHONE)
                .client_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)))
                .client_user_agent("Mozilla/5.0")
                .fbc(FBC),
        )
}

async fn count(table: &str) -> i64 {
    let count = match table {
        "jobs" => db::query!("SELECT COUNT(*) FROM jobs").scalar::<i64>().await,
        _ => db::query!("SELECT COUNT(*) FROM failed_jobs").scalar::<i64>().await,
    };
    count.unwrap().unwrap_or(0)
}

async fn work(app: &Application) {
    app.command("queue:work --stop-when-empty").await.assert_exit_code(0);
}

/// Asserts that `text` holds none of the sentinels, ignoring case.
fn assert_clean(text: &str, sentinels: &[&str]) {
    let lower = text.to_lowercase();
    for sentinel in sentinels {
        assert!(!lower.contains(&sentinel.to_lowercase()), "{sentinel}: {text}");
    }
}

#[laravel::test(app = create)]
async fn a_worker_retries_after_each_backoff_then_fails_the_job(app: Application) {
    app.freeze_time();
    let (capture, _guard) = Capture::start();
    let delivery = laravel::event::fake();
    let meta_error = client::response()
        .status(503)
        .json(json!({ "error": { "message": SENTINEL_META_TEXT, "code": 2, "is_transient": true } }));
    let http = client::fake()
        .with("graph.facebook.com/*", meta_error)
        .prevent_stray_requests();

    let capi = app.resolve::<MetaCapi>().await;
    capi.send([event()]).await.unwrap();
    http.assert_nothing_sent();
    assert_eq!(count("jobs").await, 1);
    let payload = db::query!("SELECT payload FROM jobs")
        .scalar::<String>()
        .await
        .unwrap()
        .unwrap();
    assert!(
        payload.contains(&hash(Field::Email, SENTINEL_EMAIL).unwrap()),
        "{payload}"
    );
    assert_clean(&payload, &[SENTINEL_EMAIL, SENTINEL_PHONE, SENTINEL_DIGITS]);

    work(&app).await;
    http.assert_sent_count(1);
    // Each backoff holds the job until its last second, then lets the next attempt run.
    for (attempt, delay) in [(2, 10), (3, 60), (4, 300)] {
        app.travel((delay - 1).seconds());
        work(&app).await;
        http.assert_sent_count(attempt - 1);
        app.travel(1.seconds());
        work(&app).await;
        http.assert_sent_count(attempt);
    }

    let bodies: Vec<Value> = http.sent().iter().map(|request| request.json().unwrap()).collect();
    let first = &bodies[0]["data"][0];
    assert!(first["event_time"].is_i64(), "{first}");
    for body in &bodies {
        assert_eq!(body["data"][0]["event_id"], first["event_id"]);
        assert_eq!(body["data"][0]["event_time"], first["event_time"]);
    }
    let retries: Vec<bool> = delivery
        .dispatched::<EventsFailed>()
        .iter()
        .map(|failed| failed.will_retry)
        .collect();
    assert_eq!(retries, [true, true, true, false]);

    assert_eq!((count("jobs").await, count("failed_jobs").await), (0, 1));
    let rows = db::query!("SELECT payload, error FROM failed_jobs")
        .select()
        .await
        .unwrap();
    let failed_payload: String = rows[0].try_get("payload").unwrap();
    let failed_error: String = rows[0].try_get("error").unwrap();
    assert!(failed_error.contains("code 2"), "{failed_error}");
    let sentinels = [
        SENTINEL_EMAIL,
        SENTINEL_PHONE,
        SENTINEL_DIGITS,
        TOKEN,
        SENTINEL_META_TEXT,
    ];
    assert_clean(&failed_payload, &sentinels);
    assert_clean(&failed_error, &sentinels);
    capture.assert_holds_but_not("meta-capi.send-events", &sentinels);
}

/// Meta answers a rate limit with a 4xx status and need not set `is_transient`. A `Retry-After` that is
/// invalid or shorter than the backoff leaves the backoff as it is.
#[laravel::test(app = create)]
async fn a_worker_retries_a_rate_limited_job_until_meta_accepts_it(app: Application) {
    app.freeze_time();
    let delivery = laravel::event::fake();
    let capi = app.resolve::<MetaCapi>().await;
    capi.send([event()]).await.unwrap();

    for (code, retry_after, delay) in [(32, "soon", 10), (613, "30", 60), (80_004, "-600", 300)] {
        let http = client::fake()
            .with(
                "graph.facebook.com/*",
                client::response()
                    .status(400)
                    .header("Retry-After", retry_after)
                    .json(json!({ "error": { "message": SENTINEL_META_TEXT, "code": code } })),
            )
            .prevent_stray_requests();
        work(&app).await;
        http.assert_sent_count(1);
        app.travel((delay - 1).seconds());
        work(&app).await;
        http.assert_sent_count(1);
        assert_eq!((count("jobs").await, count("failed_jobs").await), (1, 0), "code {code}");
        app.travel(1.seconds());
    }

    let http = client::fake()
        .with("graph.facebook.com/*", json!({ "events_received": 1 }))
        .prevent_stray_requests();
    work(&app).await;
    http.assert_sent_count(1);
    assert_eq!((count("jobs").await, count("failed_jobs").await), (0, 0));
    let retries: Vec<bool> = delivery
        .dispatched::<EventsFailed>()
        .iter()
        .map(|failed| failed.will_retry)
        .collect();
    assert_eq!(retries, [true, true, true]);
    delivery.assert_dispatched_times::<EventsSent>(1);
}

/// Meta asks for a longer wait than each backoff, then for one longer than the package allows.
#[laravel::test(app = create)]
async fn a_worker_waits_as_long_as_retry_after_asks_up_to_an_hour(app: Application) {
    app.freeze_time();
    let (capture, _guard) = Capture::start();
    let delivery = laravel::event::fake();
    let capi = app.resolve::<MetaCapi>().await;
    capi.send([event()]).await.unwrap();

    for (retry_after, delay) in [("1200", 1200), ("1800", 1800), ("86400", 3600)] {
        let http = client::fake()
            .with(
                "graph.facebook.com/*",
                client::response()
                    .status(400)
                    .header("Retry-After", retry_after)
                    .json(json!({ "error": { "message": SENTINEL_META_TEXT, "code": 80_004 } })),
            )
            .prevent_stray_requests();
        work(&app).await;
        http.assert_sent_count(1);
        app.travel((delay - 1).seconds());
        work(&app).await;
        http.assert_sent_count(1);
        assert_eq!(
            (count("jobs").await, count("failed_jobs").await),
            (1, 0),
            "{retry_after}"
        );
        app.travel(1.seconds());
    }

    // The last try fails with Meta's error, whatever the header asks for.
    let http = client::fake()
        .with(
            "graph.facebook.com/*",
            client::response().status(429).header("Retry-After", "1200"),
        )
        .prevent_stray_requests();
    work(&app).await;
    http.assert_sent_count(1);
    assert_eq!((count("jobs").await, count("failed_jobs").await), (0, 1));
    let error = db::query!("SELECT error FROM failed_jobs")
        .scalar::<String>()
        .await
        .unwrap()
        .unwrap();
    assert!(error.contains("Meta answered with HTTP 429"), "{error}");
    let retries: Vec<bool> = delivery
        .dispatched::<EventsFailed>()
        .iter()
        .map(|failed| failed.will_retry)
        .collect();
    assert_eq!(retries, [true, true, true, false]);
    capture.assert_holds_but_not("the job waits as Meta's Retry-After asks", &[SENTINEL_META_TEXT, TOKEN]);
}

fn with_a_stalled_listener() -> Application {
    on_sqlite()
        .with_events(|events, _| {
            events.listen(async |_: Listened<EventsSent>| -> laravel::Result<()> {
                laravel::task::sleep(60.seconds()).await;
                Ok(())
            });
        })
        .create()
}

#[laravel::test(app = with_a_stalled_listener)]
async fn a_stalled_listener_costs_no_second_post(app: Application) {
    app.freeze_time();
    let (capture, _guard) = Capture::start();
    let http = client::fake()
        .with("graph.facebook.com/*", json!({ "events_received": 1 }))
        .prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    capi.send([event()]).await.unwrap();

    let started = std::time::Instant::now();
    work(&app).await;
    // The listener is cut off at five seconds, not earlier, and well before its own sixty.
    let elapsed = started.elapsed();
    assert!((5..8).contains(&elapsed.as_secs()), "{elapsed:?}");
    http.assert_sent_count(1);
    assert_eq!((count("jobs").await, count("failed_jobs").await), (0, 0));
    capture.assert_holds_but_not("did not finish in five seconds", &[]);

    app.travel(10.minutes());
    work(&app).await;
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn a_failing_push_reports_the_events_already_queued(app: Application) {
    app.freeze_time();
    let http = client::fake().prevent_stray_requests();
    db::query!(
        "CREATE TRIGGER jobs_full BEFORE INSERT ON jobs WHEN (SELECT COUNT(*) FROM jobs) >= 1 BEGIN SELECT RAISE(ABORT, 'the queue is full'); END"
    )
    .statement()
    .await
    .unwrap();

    let capi = app.resolve::<MetaCapi>().await;
    let error = capi.send((0..3000).map(|_| event())).await.unwrap_err();
    let Error::Queue { queued, error } = error else {
        panic!("{error:?}")
    };
    assert_eq!(queued, 1000);
    assert!(!error.is::<Error>(), "a failed push is not the job's error");
    assert_eq!(count("jobs").await, 1);
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn the_queue_decoder_does_not_echo_a_raw_value(app: Application) {
    app.freeze_time();
    let (capture, _guard) = Capture::start();
    let http = client::fake().prevent_stray_requests();
    let capi = app.resolve::<MetaCapi>().await;
    for _ in 0..3 {
        capi.send([event()]).await.unwrap();
    }

    // Each stored payload gets one value the setters would never store.
    let ids = db::query!("SELECT id FROM jobs ORDER BY id")
        .select_as::<i64>()
        .await
        .unwrap();
    let hashes = format!("[\"{}\"]", hash(Field::Email, SENTINEL_EMAIL).unwrap());
    let raw = format!("\"{SENTINEL_EMAIL}\"");
    let (first, second, third) = (ids[0], ids[1], ids[2]);
    let changed = [
        db::query!("UPDATE jobs SET payload = replace(payload, {hashes}, {raw}) WHERE id = {first}")
            .update()
            .await,
        db::query!("UPDATE jobs SET payload = replace(payload, {IP}, {SENTINEL_EMAIL}) WHERE id = {second}")
            .update()
            .await,
        db::query!("UPDATE jobs SET payload = replace(payload, {FBC}, {SENTINEL_EMAIL}) WHERE id = {third}")
            .update()
            .await,
    ];
    assert!(changed.iter().all(|rows| matches!(rows, Ok(1))), "{changed:?}");
    let stored = db::query!("SELECT payload FROM jobs")
        .select_as::<String>()
        .await
        .unwrap();
    assert!(
        stored.iter().all(|payload| payload.contains(SENTINEL_EMAIL)),
        "{stored:?}"
    );

    work(&app).await;
    http.assert_nothing_sent();
    assert_eq!((count("jobs").await, count("failed_jobs").await), (0, 3));
    let errors = db::query!("SELECT error FROM failed_jobs ORDER BY id")
        .select_as::<String>()
        .await
        .unwrap();
    let messages = [
        "a hashed field holds a value that is not a hash",
        "client_ip_address is not an IP address",
        "fbp or fbc is not a valid cookie value",
    ];
    for (error, message) in errors.iter().zip(messages) {
        assert!(error.ends_with(message), "{error}");
        assert_clean(error, &[SENTINEL_EMAIL]);
    }
    capture.assert_holds_but_not("couldn't be decoded", &[SENTINEL_EMAIL]);
}
