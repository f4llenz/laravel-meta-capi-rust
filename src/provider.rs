//! The service provider: settings, the service, the cookie middleware and the checks at boot.

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::client::MetaCapi;
use crate::config::{CookieMode, MetaCapiConfig};
use crate::cookies::CaptureMetaCookies;

/// Add to `with_providers` in `src/app.rs`.
#[derive(Debug, Clone, Copy)]
pub struct MetaCapiServiceProvider;

impl ServiceProvider for MetaCapiServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        app.singleton(async |app| MetaCapi::new(app.config().section::<MetaCapiConfig>().clone()));
        if app.config().section::<MetaCapiConfig>().cookies != CookieMode::Off {
            app.middleware().web(|web| {
                web.prepend(CaptureMetaCookies::new());
            });
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config().section::<MetaCapiConfig>();
        config.check().map_err(|message| laravel::abort_with(500, message))?;
        if config.test_event_code.is_some() && app.config().app.env.is_production() {
            tracing::warn!(
                "meta-capi: META_CAPI_TEST_EVENT_CODE is set in production. Meta: events sent with test_event_code are not dropped; they are used for targeting and ads measurement"
            );
        }
        Ok(())
    }
}
