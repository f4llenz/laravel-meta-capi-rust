//! The test application and a log capture, shared by the integration tests.
#![allow(dead_code, reason = "each test file uses part of this module")]

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_meta_capi::MetaCapiServiceProvider;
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

/// Records the log events of this test binary from the moment `start` is called: level, message
/// and fields, one line each.
///
/// One subscriber is installed for the whole binary. A per-test `set_default` subscriber missed log
/// lines from other threads now and then. Tests run in parallel, so a capture also holds the lines
/// of tests that run at the same time: absence checks get stricter, and each positive check names
/// a line of its own test.
#[derive(Clone, Default)]
pub struct Capture {
    lines: Arc<Mutex<Vec<String>>>,
    from: usize,
}

impl Capture {
    /// Starts recording. The second value is kept for the call sites' `_guard` binding.
    pub fn start() -> (Self, ()) {
        static GLOBAL: OnceLock<Arc<Mutex<Vec<String>>>> = OnceLock::new();
        let lines = GLOBAL.get_or_init(|| {
            let lines = Arc::new(Mutex::new(Vec::new()));
            let layer = Recorder(Arc::clone(&lines));
            tracing::subscriber::set_global_default(tracing_subscriber::registry().with(layer))
                .expect("no other global subscriber in the test binary");
            lines
        });
        let from = lines.lock().unwrap().len();
        (
            Self {
                lines: Arc::clone(lines),
                from,
            },
            (),
        )
    }

    pub fn text(&self) -> String {
        self.lines.lock().unwrap()[self.from..].join("\n")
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

/// The global layer behind `Capture`.
struct Recorder(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Recorder {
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
