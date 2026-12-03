//! The cookie middleware over HTTP, the `MetaCookies` handler argument and `Event::for_request`.

mod common;

use common::configure;
use laravel::cookie::EncryptCookies;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_meta_capi::{CaptureMetaCookies, Event, MetaCookies, UserData};

const FBP: &str = "fb.1.1596403881668.1116446470";
const NOW_MS: i64 = 1_700_000_000_123;

fn routes(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder.with_routing(|routing, _| {
        routing.web(|route| {
            route.get("/landing", async |cookies: MetaCookies, request: Request| {
                Json(json!({
                    "argument": cookies,
                    "from_request": MetaCookies::from_request(&request),
                    "raw": request.cookie("_fbp"),
                }))
            });
            route.get("/event", async |request: Request| {
                Json(Event::new("Lead").for_request(&request))
            });
            route.get("/event-preset", async |request: Request| {
                let user_data = UserData::new()
                    .client_ip([203, 0, 113, 9].into())
                    .client_user_agent("Preset/1")
                    .fbp("fb.1.1.preset")
                    .fbc("fb.1.1.presetclick");
                let event = Event::new("Lead")
                    .event_source_url("https://preset.example/page?keep=1")
                    .referrer_url("https://preset.example/from?keep=1")
                    .user_data(user_data);
                Json(event.for_request(&request))
            });
        });
        routing.api(|route| {
            route.get("/landing", async |cookies: MetaCookies, request: Request| {
                Json(json!({
                    "argument": cookies,
                    "from_request": MetaCookies::from_request(&request),
                    "raw": request.cookie("_fbp"),
                }))
            });
        });
    })
}

fn app(envs: &[(&str, &str)]) -> Application {
    routes(configure().with_envs(envs.iter().copied())).create()
}

fn write_app() -> Application {
    app(&[("META_CAPI_COOKIES", "write")])
}

/// The raw `Set-Cookie` header the response sends for `name`.
fn set_cookie(response: &TestResponse, name: &str) -> Option<String> {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .find(|value| value.starts_with(&format!("{name}=")))
}

fn assert_no_meta_cookie(response: &TestResponse) {
    assert_eq!(set_cookie(response, "_fbc"), None);
    assert_eq!(set_cookie(response, "_fbp"), None);
}

#[laravel::test]
async fn read_mode_captures_but_sets_nothing() {
    let app = app(&[]);
    let response = app
        .get("/landing?fbclid=AbC")
        .header("host", "www.example.com")
        .header("cookie", format!("_fbp={FBP}"))
        .await;
    response.assert_ok();
    assert_no_meta_cookie(&response);
    let body = response.json();
    assert_eq!(body["argument"]["fbp"], FBP);
    let fbc = body["argument"]["fbc"].as_str().unwrap();
    assert!(fbc.starts_with("fb.1.") && fbc.ends_with(".AbC"), "{fbc}");
    assert_eq!(body["from_request"], body["argument"]);
    assert_eq!(
        body["raw"],
        json!(null),
        "EncryptCookies drops the plain cookie for the handler"
    );

    let response = app.get("/landing").header("host", "www.example.com").await;
    assert_no_meta_cookie(&response);
    assert_eq!(response.json()["argument"], json!({ "fbp": null, "fbc": null }));
}

#[laravel::test(app = write_app)]
async fn write_mode_sets_both_cookies_plain_on_the_registrable_domain(app: Application) {
    app.travel_to(Timestamp::from_millisecond(NOW_MS).unwrap());
    let response = app
        .get("/landing?fbclid=AbC")
        .header("host", "shop.example.co.uk:8443")
        .await;
    response.assert_ok();

    let fbc = set_cookie(&response, "_fbc").unwrap();
    let fbp = set_cookie(&response, "_fbp").unwrap();
    let headers = [&fbc, &fbp];
    assert!(fbc.starts_with(&format!("_fbc=fb.2.{NOW_MS}.AbC;")), "{fbc}");
    assert!(fbp.starts_with(&format!("_fbp=fb.2.{NOW_MS}.")), "{fbp}");
    for header in headers {
        for attribute in ["Path=/", "Domain=example.co.uk", "Max-Age=7776000", "SameSite=Lax"] {
            assert!(
                header.split("; ").any(|part| part == attribute),
                "{attribute}: {header}"
            );
        }
        assert!(!header.contains("HttpOnly"), "{header}");
        assert!(!header.contains("Secure"), "{header}");
    }

    let body = response.json();
    assert_eq!(body["argument"]["fbc"], format!("fb.2.{NOW_MS}.AbC"));
    let sent_fbp = fbp.trim_start_matches("_fbp=").split(';').next().unwrap();
    assert_eq!(body["argument"]["fbp"], sent_fbp);
}

#[laravel::test(app = write_app)]
async fn write_mode_keeps_what_is_there(app: Application) {
    app.travel_to(Timestamp::from_millisecond(NOW_MS).unwrap());
    let host = "www.example.com";

    let response = app
        .get("/landing")
        .header("host", host)
        .header("cookie", format!("_fbp={FBP}"))
        .await;
    assert_no_meta_cookie(&response);
    assert_eq!(response.json()["argument"], json!({ "fbp": FBP, "fbc": null }));

    let cookies = format!("_fbp={FBP}; _fbc=fb.1.123.abc");
    let same = app
        .get("/landing?fbclid=abc")
        .header("host", host)
        .header("cookie", &cookies)
        .await;
    assert_no_meta_cookie(&same);
    assert_eq!(same.json()["argument"]["fbc"], "fb.1.123.abc");

    let new = app
        .get("/landing?fbclid=NEW")
        .header("host", host)
        .header("cookie", &cookies)
        .await;
    assert!(
        set_cookie(&new, "_fbc")
            .unwrap()
            .starts_with(&format!("_fbc=fb.1.{NOW_MS}.NEW;"))
    );
    assert_eq!(set_cookie(&new, "_fbp"), None);
    assert_eq!(new.json()["argument"]["fbc"], format!("fb.1.{NOW_MS}.NEW"));
}

#[laravel::test(app = write_app)]
async fn the_click_id_can_come_from_the_referer(app: Application) {
    app.travel_to(Timestamp::from_millisecond(NOW_MS).unwrap());
    let response = app
        .get("/landing")
        .header("host", "www.example.com")
        .header("referer", "https://www.example.com/ad?fbclid=fromreferer")
        .await;
    assert!(
        set_cookie(&response, "_fbc")
            .unwrap()
            .starts_with(&format!("_fbc=fb.1.{NOW_MS}.fromreferer;"))
    );
}

#[laravel::test]
async fn the_domain_setting_sets_the_domain_and_the_index() {
    let app = app(&[
        ("META_CAPI_COOKIES", "write"),
        ("META_CAPI_COOKIE_DOMAIN", "shop.example.com"),
    ]);
    app.travel_to(Timestamp::from_millisecond(NOW_MS).unwrap());
    let response = app.get("/landing?fbclid=AbC").header("host", "www.example.com").await;
    let fbc = set_cookie(&response, "_fbc").unwrap();
    assert!(fbc.starts_with(&format!("_fbc=fb.2.{NOW_MS}.AbC;")), "{fbc}");
    assert!(fbc.contains("Domain=shop.example.com"), "{fbc}");
    assert!(
        set_cookie(&response, "_fbp")
            .unwrap()
            .contains("Domain=shop.example.com")
    );
}

#[laravel::test]
async fn a_leading_dot_in_the_domain_setting_is_ignored() {
    let app = app(&[
        ("META_CAPI_COOKIES", "write"),
        ("META_CAPI_COOKIE_DOMAIN", ".example.com"),
    ]);
    app.travel_to(Timestamp::from_millisecond(NOW_MS).unwrap());
    let response = app.get("/landing?fbclid=AbC").header("host", "www.example.com").await;
    let fbc = set_cookie(&response, "_fbc").unwrap();
    assert!(fbc.starts_with(&format!("_fbc=fb.1.{NOW_MS}.AbC;")), "{fbc}");
    assert!(fbc.split("; ").any(|part| part == "Domain=example.com"), "{fbc}");
}

#[laravel::test(app = write_app)]
async fn an_https_request_gets_secure_cookies(app: Application) {
    let response = app.get("https://www.example.com/landing?fbclid=AbC").await;
    for name in ["_fbc", "_fbp"] {
        let header = set_cookie(&response, name).unwrap();
        assert!(header.split("; ").any(|part| part == "Secure"), "{header}");
    }
}

fn consent_app() -> Application {
    routes(configure().with_envs([("META_CAPI_COOKIES", "write")]))
        .with_middleware(|middleware, _| {
            middleware
                .replace(CaptureMetaCookies::new().when(|request| request.cookie("consent").as_deref() == Some("yes")));
        })
        .create()
}

#[laravel::test(app = consent_app)]
async fn the_consent_predicate_decides_whether_cookies_are_set(app: Application) {
    let allowed = app.get("/landing?fbclid=AbC").header("cookie", "consent=yes").await;
    assert!(set_cookie(&allowed, "_fbc").is_some());
    assert!(set_cookie(&allowed, "_fbp").is_some());

    let refused = app.get("/landing?fbclid=AbC").header("cookie", "consent=no").await;
    assert_no_meta_cookie(&refused);
    let absent = app.get("/landing?fbclid=AbC").await;
    assert_no_meta_cookie(&absent);
    let fbc = absent.json()["argument"]["fbc"].as_str().unwrap().to_owned();
    assert!(fbc.ends_with(".AbC"), "refused requests still capture: {fbc}");
}

#[laravel::test]
async fn off_registers_no_middleware() {
    let app = app(&[("META_CAPI_COOKIES", "off")]);
    let response = app
        .get("/landing?fbclid=AbC")
        .header("cookie", format!("_fbp={FBP}"))
        .await;
    assert_no_meta_cookie(&response);
    assert_eq!(response.json()["argument"], json!({ "fbp": null, "fbc": null }));
}

#[laravel::test]
async fn removing_the_middleware_leaves_web_routes_empty_unless_cookies_stay_plain() {
    let removed = routes(configure().with_envs([("META_CAPI_COOKIES", "write")]))
        .with_middleware(|middleware, _| {
            middleware.remove::<CaptureMetaCookies>();
        })
        .create();
    let response = removed
        .get("/landing?fbclid=AbC")
        .header("cookie", format!("_fbp={FBP}"))
        .await;
    assert_no_meta_cookie(&response);
    assert_eq!(response.json()["argument"], json!({ "fbp": null, "fbc": null }));

    let plain = routes(configure())
        .with_middleware(|middleware, _| {
            middleware.remove::<CaptureMetaCookies>();
            middleware.replace(EncryptCookies::except(["_fbp", "_fbc"]));
        })
        .create();
    let response = plain
        .get("/landing?fbclid=AbC")
        .header("cookie", format!("_fbp={FBP}; _fbc=fb.1.123.bad.zz"))
        .await;
    let body = response.json();
    assert_eq!(
        body["argument"],
        json!({ "fbp": FBP, "fbc": null }),
        "valid plain cookies, no fbclid"
    );
    assert_eq!(body["from_request"], body["argument"]);
    assert_eq!(body["raw"], FBP);
}

#[laravel::test]
async fn api_routes_are_untouched_unless_the_app_adds_the_middleware() {
    let app = app(&[("META_CAPI_COOKIES", "write")]);
    let response = app
        .get("/api/landing?fbclid=AbC")
        .header("cookie", format!("_fbp={FBP}"))
        .await;
    assert_no_meta_cookie(&response);
    let body = response.json();
    assert_eq!(
        body["argument"],
        json!({ "fbp": FBP, "fbc": null }),
        "the plain cookie, no fbclid"
    );
    assert_eq!(body["from_request"], body["argument"]);

    let app = routes(configure().with_envs([("META_CAPI_COOKIES", "write")]))
        .with_middleware(|middleware, _| {
            middleware.api(|api| {
                api.prepend(CaptureMetaCookies::new());
            });
        })
        .create();
    let response = app
        .get("/api/landing?fbclid=AbC")
        .header("cookie", format!("_fbp={FBP}"))
        .await;
    assert!(set_cookie(&response, "_fbc").is_some());
    assert_eq!(set_cookie(&response, "_fbp"), None);
}

#[laravel::test(app = write_app)]
async fn for_request_fills_what_the_request_knows(app: Application) {
    let response = app
        .get("/event?reset=sentinel-query")
        .header("host", "shop.example.com")
        .header("user-agent", "Browser/1.0")
        .header(
            "referer",
            "https://user:secret@ads.example.net/path?reset=sentinel-query#fragment",
        )
        .header("cookie", format!("_fbp={FBP}; _fbc=fb.1.123.abc"))
        .with_ip([198, 51, 100, 7])
        .await;
    response.assert_ok();
    let event = response.json();
    assert_eq!(event["event_source_url"], "http://shop.example.com/event");
    assert_eq!(event["referrer_url"], "https://ads.example.net/path");
    let user = &event["user_data"];
    assert_eq!(user["client_ip_address"], "198.51.100.7");
    assert_eq!(user["client_user_agent"], "Browser/1.0");
    assert_eq!(user["fbp"], FBP);
    assert_eq!(user["fbc"], "fb.1.123.abc");
    let text = response.text();
    for leaked in ["sentinel-query", "secret", "fragment"] {
        assert!(!text.contains(leaked), "{leaked}: {text}");
    }

    let preset = app
        .get("/event-preset")
        .header("user-agent", "Browser/1.0")
        .header("referer", "https://ads.example.net/")
        .header("cookie", format!("_fbp={FBP}; _fbc=fb.1.123.abc"))
        .await
        .json();
    assert_eq!(preset["event_source_url"], "https://preset.example/page?keep=1");
    assert_eq!(preset["referrer_url"], "https://preset.example/from?keep=1");
    let user = &preset["user_data"];
    assert_eq!(user["client_ip_address"], "203.0.113.9");
    assert_eq!(user["client_user_agent"], "Preset/1");
    assert_eq!(user["fbp"], "fb.1.1.preset");
    assert_eq!(user["fbc"], "fb.1.1.presetclick");
}

#[laravel::test(app = write_app)]
async fn a_referer_that_is_not_an_http_url_is_ignored(app: Application) {
    let response = app
        .get("/event")
        .header("referer", "mailto:sentinel@example.test?fbclid=opaque")
        .await;
    response.assert_ok();
    let event = response.json();
    assert_eq!(event["referrer_url"], json!(null), "{event}");
    assert_eq!(event["user_data"]["fbc"], json!(null), "{event}");
}
