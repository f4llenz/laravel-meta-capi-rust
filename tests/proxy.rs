//! A plain `http` loopback base URL does not go through the environment's proxy. The only test in
//! this binary, because it sets the process environment.

mod common;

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

#[laravel::test]
async fn a_plain_loopback_base_url_skips_the_environment_proxy() {
    let (target, proxy) = (ok_server().await, ok_server().await);
    // SAFETY: no other test runs in this binary, and the transport reads the proxy settings when
    // the first request is sent, after this.
    unsafe {
        for name in ["NO_PROXY", "no_proxy", "ALL_PROXY", "all_proxy", "REQUEST_METHOD"] {
            std::env::remove_var(name);
        }
        std::env::set_var("HTTP_PROXY", proxy.uri());
        std::env::set_var("http_proxy", proxy.uri());
    }

    let base = target.uri();
    let app = configure().with_envs([("META_CAPI_BASE_URL", base.as_str())]).create();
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
    assert!(
        proxy.received_requests().await.unwrap().is_empty(),
        "the proxy saw the request"
    );
    assert_eq!(target.received_requests().await.unwrap().len(), 1);
}
