//! The test application and a log capture, shared by the integration tests.
#![allow(dead_code, reason = "each test file uses part of this module")]

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_meta_capi::MetaCapiServiceProvider;
use tracing::subscriber::DefaultGuard;
use tracing_subscriber::layer::SubscriberExt;

pub const PIXEL_ID: &str = "123";
pub const TOKEN: &str = "sentinel-token";

/// A test application with the provider, a pixel ID and an access token.
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(MetaCapiServiceProvider);
        })
        .with_envs([("META_CAPI_PIXEL_ID", PIXEL_ID), ("META_CAPI_ACCESS_TOKEN", TOKEN)])
}

pub fn create() -> Application {
    configure().create()
}

/// Records every log event of the current thread as one line: level, message and fields.
#[derive(Clone, Default)]
pub struct Capture(Arc<Mutex<Vec<String>>>);

impl Capture {
    /// Starts recording until the guard is dropped.
    pub fn start() -> (Self, DefaultGuard) {
        let capture = Self::default();
        let guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(capture.clone()));
        (capture, guard)
    }

    pub fn text(&self) -> String {
        self.0.lock().unwrap().join("\n")
    }

    /// Asserts that the capture holds `expected` and none of `sentinels`, ignoring case.
    pub fn assert_holds_but_not(&self, expected: &str, sentinels: &[&str]) {
        let text = self.text();
        assert!(
            text.contains(expected),
            "the capture does not hold {expected:?}:\n{text}"
        );
        let lower = text.to_lowercase();
        for sentinel in sentinels {
            assert!(
                !lower.contains(&sentinel.to_lowercase()),
                "the capture holds {sentinel:?}:\n{text}"
            );
        }
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Capture {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Line(String);
        impl tracing::field::Visit for Line {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                let _ = write!(self.0, " {}={value:?}", field.name());
            }
        }
        let mut line = Line(event.metadata().level().to_string());
        event.record(&mut line);
        self.0.lock().unwrap().push(line.0);
    }
}
