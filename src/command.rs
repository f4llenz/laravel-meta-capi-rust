//! The `meta-capi:test` console command.

use laravel::config::Section;
use laravel::console::{Console, command};
use laravel::container::Inject;

use crate::client::MetaCapi;
use crate::config::MetaCapiConfig;
use crate::error::trace_note;
use crate::event::{ActionSource, Event};
use crate::user_data::UserData;

/// Send one test event to Meta and print the answer.
#[command("meta-capi:test")]
pub async fn test_event(
    /// The test event code from Events Manager. Defaults to META_CAPI_TEST_EVENT_CODE.
    #[arg(long)]
    code: Option<String>,
    console: &mut Console,
    capi: Inject<MetaCapi>,
    config: Section<MetaCapiConfig>,
) -> laravel::Result<u8> {
    // A blank `--code` does not fall back to the configured code.
    let Some(code) = code
        .or_else(|| config.test_event_code.clone())
        .filter(|code| !code.trim().is_empty())
    else {
        console.error("Give a test event code with --code or META_CAPI_TEST_EVENT_CODE.");
        return Ok(1);
    };
    if !config.is_enabled() {
        console.error("The Conversions API is disabled: set META_CAPI_PIXEL_ID and META_CAPI_ACCESS_TOKEN.");
        return Ok(1);
    }

    let event = Event::new("TestEvent")
        .action_source(ActionSource::SystemGenerated)
        .user_data(UserData::new().external_id("laravel-meta-capi-test"));
    match capi.send_test(event, &code).await {
        Ok(response) => {
            console.success(format!(
                "Meta received {} event(s) for pixel {} on {}{}.",
                response.events_received,
                config.pixel_id.as_deref().unwrap_or_default(),
                config.api_version,
                trace_note(response.fbtrace_id.as_deref()),
            ));
            Ok(0)
        }
        Err(error) => {
            console.error(format!("The test event was not sent: {error}"));
            Ok(1)
        }
    }
}
