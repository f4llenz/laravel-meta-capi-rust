//! The bytes on the wire, against a local mock server and a raw loopback socket: URL, query, body,
//! redirects, and a 2xx whose body breaks off or stalls.

mod common;

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use common::{TOKEN, configure};
use laravel::http::client;
use laravel_meta_capi::{Error, Event, MetaCapi, Response, UserData};
use serde_json::json;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn event(time: i64) -> Event {
    Event::new("Lead")
        .event_id("order-1")
        .event_time(time)
        .event_source_url("https://shop.example.com/checkout")
        .user_data(
            UserData::new()
                .email("person@example.com")
                .client_user_agent("Mozilla/5.0"),
        )
}

/// One `send_now` from an application whose base URL is `base`, with stray requests allowed only
/// to `allowed`.
async fn send_now(base: &str, allowed: &[String]) -> Result<Response, Error> {
    let app = configure().with_envs([("META_CAPI_BASE_URL", base)]).create();
    app.scope(async || {
        let _http = client::fake()
            .prevent_stray_requests()
            .allow_stray_requests(allowed.to_vec());
        let time = laravel::now().timestamp().as_second();
        let capi = laravel::resolve::<MetaCapi>().await.unwrap();
        capi.send_now([event(time)]).await
    })
    .await
}

async fn ok_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "events_received": 1 })))
        .mount(&server)
        .await;
    server
}

#[laravel::test]
async fn the_request_on_the_wire() {
    let server = ok_server().await;
    let allowed = [format!("{}/*", server.uri())];
    let response = send_now(&server.uri(), &allowed).await.unwrap();
    assert_eq!(response.events_received, 1);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(request.url.path(), "/v27.0/123/events");
    assert_eq!(request.url.query(), Some("access_token=sentinel-token"));
    assert_eq!(request.headers.get("content-type").unwrap(), "application/json");
    let sent: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    let time = sent["data"][0]["event_time"].as_i64().unwrap();
    let em = "542d240129883c019e106e3b1b2d3f3cb3537c43c425364de8e951d5a3083345";
    let expected = format!(
        r#"{{"data":[{{"event_name":"Lead","event_id":"order-1","event_time":{time},"action_source":"website","event_source_url":"https://shop.example.com/checkout","user_data":{{"em":["{em}"],"client_user_agent":"Mozilla/5.0"}}}}]}}"#
    );
    assert_eq!(String::from_utf8(request.body.clone()).unwrap(), expected);
    assert!(!String::from_utf8_lossy(&request.body).contains(TOKEN));
}

#[laravel::test]
async fn a_trailing_slash_on_the_base_url_changes_nothing() {
    let server = ok_server().await;
    let allowed = [format!("{}/*", server.uri())];
    send_now(&format!("{}/", server.uri()), &allowed).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.path(), "/v27.0/123/events");
    assert_eq!(requests[0].url.query(), Some("access_token=sentinel-token"));
}

#[laravel::test]
async fn a_base_url_with_a_path_query_or_fragment_does_not_boot() {
    let server = ok_server().await;
    for suffix in ["/proxy", "/?region=us", "/#label"] {
        let app = configure()
            .with_envs([("META_CAPI_BASE_URL", format!("{}{suffix}", server.uri()))])
            .create();
        let error = app.boot().await.unwrap_err().to_string();
        assert!(error.contains("META_CAPI_BASE_URL"), "{suffix}: {error}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[laravel::test]
async fn a_redirect_is_not_followed() {
    let target = ok_server().await;
    let redirecting = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", format!("{}/v27.0/123/events", target.uri())),
        )
        .mount(&redirecting)
        .await;
    let allowed = [format!("{}/*", redirecting.uri()), format!("{}/*", target.uri())];
    let error = send_now(&redirecting.uri(), &allowed).await.unwrap_err();
    assert!(matches!(error, Error::Http { status: 302 }), "{error:?}");
    assert!(!error.is_transient());
    assert_eq!(redirecting.received_requests().await.unwrap().len(), 1);
    assert!(target.received_requests().await.unwrap().is_empty());
}

/// A loopback server that reads one request head, writes `head`, then runs `after` on the socket.
fn serve(head: &'static str, after: impl FnOnce(TcpStream) + Send + 'static) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut received = Vec::new();
        let mut byte = [0];
        while !received.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            received.push(byte[0]);
        }
        socket.write_all(head.as_bytes()).unwrap();
        after(socket);
    });
    (base, server)
}

const OK_100: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{";

#[laravel::test]
async fn a_2xx_whose_body_breaks_off_is_unconfirmed() {
    let (base, server) = serve(OK_100, drop);
    let error = send_now(&base, &[format!("{base}/*")]).await.unwrap_err();
    server.join().unwrap();
    assert!(matches!(error, Error::Unconfirmed { status: 200 }), "{error:?}");
    assert!(!error.is_transient());
}

#[laravel::test]
async fn a_2xx_whose_body_stalls_is_unconfirmed_at_the_deadline() {
    let (base, server) = serve(OK_100, |socket| {
        std::thread::sleep(Duration::from_secs(12));
        drop(socket);
    });
    let started = Instant::now();
    let error = send_now(&base, &[format!("{base}/*")]).await.unwrap_err();
    let elapsed = started.elapsed();
    assert!(matches!(error, Error::Unconfirmed { status: 200 }), "{error:?}");
    assert!(!error.is_transient());
    assert!(
        (Duration::from_secs(9)..Duration::from_secs(12)).contains(&elapsed),
        "{elapsed:?}"
    );
    server.join().unwrap();
}

#[laravel::test]
async fn a_2xx_whose_body_drips_is_cut_off_by_the_one_deadline() {
    // A byte every half second never trips the wait for the next part of the body.
    let (base, server) = serve(OK_100, |mut socket| {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(500));
            if socket.write_all(b" ").is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let error = send_now(&base, &[format!("{base}/*")]).await.unwrap_err();
    let elapsed = started.elapsed();
    assert!(matches!(error, Error::Unconfirmed { status: 200 }), "{error:?}");
    assert!(
        (Duration::from_secs(9)..Duration::from_secs(12)).contains(&elapsed),
        "{elapsed:?}"
    );
    server.join().unwrap();
}

#[laravel::test]
async fn an_error_status_whose_body_breaks_off_keeps_its_status() {
    let (base, server) = serve("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 100\r\n\r\n{", drop);
    let error = send_now(&base, &[format!("{base}/*")]).await.unwrap_err();
    server.join().unwrap();
    assert!(matches!(error, Error::Http { status: 503 }), "{error:?}");
    assert!(error.is_transient());
}
