//! The `meta-capi:test` command: the code it uses, the cases it refuses and what it prints.

mod common;

use common::{PIXEL_ID, TOKEN, configure, create};
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel_meta_capi::{Event, MetaCapi, UserData};
use serde_json::{Value, json};

fn accepted() -> client::HttpFake {
    client::fake()
        .with(
            "graph.facebook.com/*",
            json!({ "events_received": 1, "fbtrace_id": "trace-1" }),
        )
        .prevent_stray_requests()
}

/// A website event that passes every check.
fn event() -> Event {
    Event::new("Lead")
        .event_source_url("https://shop.example.com/checkout")
        .user_data(
            UserData::new()
                .email("person@example.com")
                .client_user_agent("Mozilla/5.0"),
        )
}

/// Asserts that neither output holds the access token.
fn assert_no_token(result: &laravel::testing::TestCommandResult) {
    assert!(!result.output().contains(TOKEN), "{}", result.output());
    assert!(!result.error_output().contains(TOKEN), "{}", result.error_output());
}

#[laravel::test(app = create)]
async fn it_sends_one_test_event_with_the_code(app: Application) {
    let http = accepted();
    let result = app.command("meta-capi:test --code TEST1").await;
    result
        .assert_successful()
        .assert_error_output_contains("Meta received 1 event(s) for pixel 123 on v27.0 (fbtrace_id trace-1).");
    assert_no_token(&result);

    http.assert_sent_count(1);
    let request = &http.sent()[0];
    assert_eq!(
        request.url(),
        format!("https://graph.facebook.com/v27.0/{PIXEL_ID}/events")
    );
    let body: Value = request.json().unwrap();
    assert_eq!(body["access_token"], TOKEN);
    assert_eq!(body["test_event_code"], "TEST1");
    let data = body["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["event_name"], "TestEvent");
    assert_eq!(data[0]["action_source"], "system_generated");
    assert_eq!(
        data[0]["user_data"],
        json!({ "external_id": [laravel_meta_capi::hash(laravel_meta_capi::Field::ExternalId, "laravel-meta-capi-test").unwrap()] })
    );
}

#[laravel::test(app = create)]
async fn the_code_applies_to_its_one_request(app: Application) {
    let http = accepted();
    app.command("meta-capi:test --code TEST1").await.assert_successful();
    app.resolve::<MetaCapi>().await.send_now([event()]).await.unwrap();
    let body: Value = http.sent()[1].json().unwrap();
    assert!(body.get("test_event_code").is_none(), "{body}");
}

fn with_a_configured_code() -> Application {
    configure().with_envs([("META_CAPI_TEST_EVENT_CODE", "TEST9")]).create()
}

#[laravel::test(app = with_a_configured_code)]
async fn it_uses_the_configured_code_and_later_sends_keep_it(app: Application) {
    let http = accepted();
    app.command("meta-capi:test").await.assert_successful();
    app.command("meta-capi:test --code TEST1").await.assert_successful();
    app.resolve::<MetaCapi>().await.send_now([event()]).await.unwrap();

    let codes: Vec<Value> = http
        .sent()
        .iter()
        .map(|request| request.json::<Value>().unwrap()["test_event_code"].clone())
        .collect();
    assert_eq!(codes, [json!("TEST9"), json!("TEST1"), json!("TEST9")]);
}

#[laravel::test(app = create)]
async fn it_refuses_a_missing_or_blank_code(app: Application) {
    let http = accepted();
    for command in [
        "meta-capi:test",
        "meta-capi:test --code ''",
        "meta-capi:test --code '   '",
        "meta-capi:test --code=",
    ] {
        app.command(command)
            .await
            .assert_exit_code(1)
            .assert_error_output_contains("Give a test event code with --code or META_CAPI_TEST_EVENT_CODE.");
    }
    http.assert_nothing_sent();
}

#[laravel::test(app = with_a_configured_code)]
async fn a_blank_code_does_not_fall_back_to_the_configured_one(app: Application) {
    let http = accepted();
    for command in [
        "meta-capi:test --code ''",
        "meta-capi:test --code '   '",
        "meta-capi:test --code=",
    ] {
        app.command(command).await.assert_exit_code(1);
    }
    http.assert_nothing_sent();
}

fn disabled() -> Application {
    configure().with_envs([("META_CAPI_ENABLED", "false")]).create()
}

#[laravel::test(app = disabled)]
async fn it_refuses_to_run_when_the_package_is_disabled(app: Application) {
    let http = accepted();
    let result = app.command("meta-capi:test --code TEST1").await;
    result
        .assert_exit_code(1)
        .assert_error_output_contains("The Conversions API is disabled");
    assert_no_token(&result);
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn it_takes_no_email(app: Application) {
    let http = accepted();
    app.command("meta-capi:test --code TEST1 --email person@example.com")
        .await
        .assert_failed();
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn a_meta_error_exits_1_without_meta_text_or_the_token(app: Application) {
    let _http = client::fake()
        .with(
            "graph.facebook.com/*",
            client::response().status(400).json(json!({ "error": {
                "message": "sentinel-meta-text",
                "type": "OAuthException",
                "code": 190,
                "fbtrace_id": "trace-2",
            }})),
        )
        .prevent_stray_requests();
    let result = app.command("meta-capi:test --code TEST1").await;
    result
        .assert_exit_code(1)
        .assert_error_output_contains("The test event was not sent: Meta rejected the request")
        .assert_error_output_missing("sentinel-meta-text");
    assert_no_token(&result);
}

#[laravel::test(app = create)]
async fn a_trace_id_that_is_free_text_is_not_printed(app: Application) {
    let _http = client::fake()
        .with(
            "graph.facebook.com/*",
            json!({ "events_received": 1, "fbtrace_id": "free text sentinel" }),
        )
        .prevent_stray_requests();
    app.command("meta-capi:test --code TEST1")
        .await
        .assert_successful()
        .assert_error_output_contains("Meta received 1 event(s) for pixel 123 on v27.0.")
        .assert_error_output_missing("sentinel");
}
