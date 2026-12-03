//! Settings from the environment, the boot checks and the service the provider registers.

mod common;

use common::{Capture, PIXEL_ID, TOKEN, configure};
use laravel::testing::prelude::*;
use laravel_meta_capi::{CookieMode, MetaCapi, MetaCapiConfig};

fn config_of(app: &Application) -> MetaCapiConfig {
    app.config().section::<MetaCapiConfig>().clone()
}

async fn boot_error(envs: &[(&str, &str)]) -> String {
    let app = configure().with_envs(envs.iter().copied()).create();
    app.boot().await.expect_err("boot should fail").to_string()
}

#[laravel::test]
async fn settings_come_from_the_environment() {
    let defaults = config_of(&configure().create());
    assert_eq!(defaults.pixel_id.as_deref(), Some(PIXEL_ID));
    assert_eq!(defaults.access_token.as_deref(), Some(TOKEN));
    assert_eq!(defaults.api_version, "v27.0");
    assert_eq!(defaults.test_event_code, None);
    assert_eq!(defaults.enabled, None);
    assert_eq!(defaults.base_url, "https://graph.facebook.com");
    assert_eq!(defaults.queue_connection, None);
    assert_eq!(defaults.queue, None);
    assert_eq!(defaults.batch_size, 1000);
    assert_eq!(defaults.cookies, CookieMode::Read);
    assert_eq!(defaults.cookie_domain, None);

    let set = config_of(
        &configure()
            .with_envs([
                ("META_CAPI_API_VERSION", "v28.0"),
                ("META_CAPI_TEST_EVENT_CODE", "TEST1"),
                ("META_CAPI_ENABLED", "false"),
                ("META_CAPI_BASE_URL", "http://127.0.0.1:4010"),
                ("META_CAPI_QUEUE_CONNECTION", "database"),
                ("META_CAPI_QUEUE", "tracking"),
                ("META_CAPI_BATCH_SIZE", "250"),
                ("META_CAPI_COOKIES", "write"),
                ("META_CAPI_COOKIE_DOMAIN", "example.com"),
            ])
            .create(),
    );
    assert_eq!(set.api_version, "v28.0");
    assert_eq!(set.test_event_code.as_deref(), Some("TEST1"));
    assert_eq!(set.enabled, Some(false));
    assert_eq!(set.base_url, "http://127.0.0.1:4010");
    assert_eq!(set.queue_connection.as_deref(), Some("database"));
    assert_eq!(set.queue.as_deref(), Some("tracking"));
    assert_eq!(set.batch_size, 250);
    assert_eq!(set.cookies, CookieMode::Write);
    assert_eq!(set.cookie_domain.as_deref(), Some("example.com"));
    assert_eq!("off".parse::<CookieMode>(), Ok(CookieMode::Off));
    assert_eq!("read".parse::<CookieMode>(), Ok(CookieMode::Read));
}

#[test]
#[should_panic(expected = "META_CAPI_COOKIES")]
fn a_cookie_mode_that_does_not_parse_stops_the_application() {
    let _ = configure().with_envs([("META_CAPI_COOKIES", "sometimes")]).create();
}

#[laravel::test]
async fn enabled_follows_the_setting_or_else_both_credentials() {
    let enabled = |envs: &[(&str, &str)]| config_of(&configure().with_envs(envs.iter().copied()).create()).is_enabled();
    assert!(enabled(&[]));
    assert!(!enabled(&[("META_CAPI_ACCESS_TOKEN", "")]));
    assert!(!enabled(&[("META_CAPI_PIXEL_ID", "")]));
    assert!(!enabled(&[("META_CAPI_PIXEL_ID", ""), ("META_CAPI_ACCESS_TOKEN", "")]));
    assert!(!enabled(&[("META_CAPI_ENABLED", "false")]));
    assert!(enabled(&[("META_CAPI_ENABLED", "true")]));
}

#[laravel::test]
async fn boot_refuses_settings_that_cannot_work() {
    for (envs, variable) in [
        (
            &[("META_CAPI_ENABLED", "true"), ("META_CAPI_ACCESS_TOKEN", "")][..],
            "META_CAPI_ENABLED",
        ),
        (
            &[("META_CAPI_ENABLED", "true"), ("META_CAPI_PIXEL_ID", "")][..],
            "META_CAPI_ENABLED",
        ),
        (&[("META_CAPI_PIXEL_ID", "12a3")][..], "META_CAPI_PIXEL_ID"),
        (&[("META_CAPI_API_VERSION", "27.0")][..], "META_CAPI_API_VERSION"),
        (&[("META_CAPI_API_VERSION", "v27")][..], "META_CAPI_API_VERSION"),
        (&[("META_CAPI_API_VERSION", "v27.0.1")][..], "META_CAPI_API_VERSION"),
        (&[("META_CAPI_BATCH_SIZE", "0")][..], "META_CAPI_BATCH_SIZE"),
        (&[("META_CAPI_BATCH_SIZE", "1001")][..], "META_CAPI_BATCH_SIZE"),
    ] {
        let error = boot_error(envs).await;
        assert!(error.contains(variable), "{envs:?}: {error}");
        assert!(!error.contains(TOKEN), "{error}");
    }
}

#[laravel::test]
async fn boot_refuses_a_base_url_that_is_not_an_allowed_origin() {
    for base in [
        "https://graph.facebook.com/proxy",
        "https://graph.facebook.com//",
        "https://graph.facebook.com?region=us",
        "https://graph.facebook.com/?",
        "https://graph.facebook.com#label",
        "https://sentinel-user:sentinel-pw@graph.facebook.com",
        "https://sentinel-user@graph.facebook.com",
        "http://graph.facebook.com",
        "http://localhost.evil.com",
        "http://127.0.0.1.evil.com",
        "ftp://graph.facebook.com",
        "graph.facebook.com",
    ] {
        let error = boot_error(&[("META_CAPI_BASE_URL", base)]).await;
        assert!(error.contains("META_CAPI_BASE_URL"), "{base}: {error}");
        assert!(!error.contains("sentinel"), "{base}: {error}");
    }
}

#[laravel::test]
async fn boot_accepts_an_origin_and_the_service_resolves() {
    for base in [
        "https://graph.facebook.com",
        "https://graph.facebook.com/",
        "HTTPS://Graph.Facebook.com:443",
        "http://127.0.0.1:4010",
        "http://localhost:4010/",
        "http://[::1]:4010",
    ] {
        let app = configure().with_envs([("META_CAPI_BASE_URL", base)]).create();
        app.boot().await.unwrap_or_else(|error| panic!("{base}: {error}"));
        let _ = app.resolve::<MetaCapi>().await;
    }
    // Disabled without credentials still boots.
    let app = configure()
        .with_envs([("META_CAPI_PIXEL_ID", ""), ("META_CAPI_ACCESS_TOKEN", "")])
        .create();
    app.boot().await.unwrap();
}

#[laravel::test]
async fn the_settings_debug_output_redacts_the_token() {
    let config = config_of(&configure().create());
    let debug = format!("{config:?}");
    assert!(debug.contains("[redacted]") && debug.contains(PIXEL_ID), "{debug}");
    assert!(!debug.contains(TOKEN), "{debug}");
}

#[laravel::test]
async fn a_test_event_code_in_production_logs_a_warning() {
    let (capture, _guard) = Capture::start();
    let app = configure()
        .with_envs([("APP_ENV", "production"), ("META_CAPI_TEST_EVENT_CODE", "TEST1")])
        .create();
    app.boot().await.unwrap();
    capture.assert_holds_but_not(
        "META_CAPI_TEST_EVENT_CODE is set in production. Meta: events sent with test_event_code are not dropped; they are used for targeting and ads measurement",
        &[TOKEN],
    );
    assert!(capture.text().starts_with("WARN"), "{}", capture.text());

    let (capture, _guard) = Capture::start();
    let app = configure().with_envs([("META_CAPI_TEST_EVENT_CODE", "TEST1")]).create();
    app.boot().await.unwrap();
    assert!(!capture.text().contains("in production"), "{}", capture.text());
    let app = configure().with_envs([("APP_ENV", "production")]).create();
    app.boot().await.unwrap();
    assert!(!capture.text().contains("in production"), "{}", capture.text());
}
