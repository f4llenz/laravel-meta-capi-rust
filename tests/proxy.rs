//! A plain `http` loopback base URL does not go through the environment's proxy. The test starts
//! the servers, then runs its client part in a child process with the proxy variables set.

mod common;

use std::process::Command;

use common::configure;
use laravel::http::client;
use laravel_meta_capi::{Event, MetaCapi, UserData};
use serde_json::json;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn ok_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "events_received": 1 })))
        .mount(&server)
        .await;
    server
}

/// Set in the child process to the target's base URL.
const CHILD_TARGET: &str = "META_CAPI_PROXY_TEST_TARGET";

#[laravel::test]
async fn a_plain_loopback_base_url_skips_the_environment_proxy() {
    if let Ok(base) = std::env::var(CHILD_TARGET) {
        return send_one(&base).await;
    }
    let (target, proxy) = (ok_server().await, ok_server().await);
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "a_plain_loopback_base_url_skips_the_environment_proxy",
        "--nocapture",
    ]);
    for name in ["NO_PROXY", "no_proxy", "ALL_PROXY", "all_proxy", "REQUEST_METHOD"] {
        child.env_remove(name);
    }
    child
        .env("HTTP_PROXY", proxy.uri())
        .env("http_proxy", proxy.uri())
        .env(CHILD_TARGET, target.uri());
    let output = child.output().unwrap();
    assert!(output.status.success(), "{output:?}");

    assert!(
        proxy.received_requests().await.unwrap().is_empty(),
        "the proxy saw the request"
    );
    assert_eq!(target.received_requests().await.unwrap().len(), 1);
}

async fn send_one(base: &str) {
    let app = configure().with_envs([("META_CAPI_BASE_URL", base)]).create();
    let response = app
        .scope(async || {
            let _http = client::fake()
                .prevent_stray_requests()
                .allow_stray_requests([format!("{base}/*")]);
            let time = laravel::now().timestamp().as_second();
            let event = Event::new("Lead")
                .event_time(time)
                .event_source_url("https://shop.example.com/checkout")
                .user_data(
                    UserData::new()
                        .email("person@example.com")
                        .client_user_agent("Mozilla/5.0"),
                );
            let capi = laravel::resolve::<MetaCapi>().await.unwrap();
            capi.send_now([event]).await
        })
        .await;
    assert_eq!(response.unwrap().events_received, 1);
}
