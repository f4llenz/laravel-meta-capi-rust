//! The package's settings and the checks they must pass before the application boots.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use laravel::config::Section;
use laravel::http::client::reqwest::Url;

/// The package's settings, read from the environment.
#[derive(Clone, Section)]
pub struct MetaCapiConfig {
    /// The pixel (dataset) ID events are sent to.
    #[env("META_CAPI_PIXEL_ID")]
    pub pixel_id: Option<String>,
    /// The Conversions API access token.
    #[env("META_CAPI_ACCESS_TOKEN")]
    pub access_token: Option<String>,
    /// The Graph API version, such as `v27.0`.
    #[env("META_CAPI_API_VERSION", default = "v27.0")]
    pub api_version: String,
    /// The test event code from Events Manager, added to every request when set.
    #[env("META_CAPI_TEST_EVENT_CODE")]
    pub test_event_code: Option<String>,
    /// Whether events are sent. Unset: when the pixel ID and the access token are both set.
    #[env("META_CAPI_ENABLED")]
    pub enabled: Option<bool>,
    /// The Graph API origin. `https`, or `http` on a loopback host.
    #[env("META_CAPI_BASE_URL", default = "https://graph.facebook.com")]
    pub base_url: String,
    /// The queue connection of the delivery jobs. Unset: the application's default.
    #[env("META_CAPI_QUEUE_CONNECTION")]
    pub queue_connection: Option<String>,
    /// The queue of the delivery jobs. Unset: the connection's default.
    #[env("META_CAPI_QUEUE")]
    pub queue: Option<String>,
    /// The most events one queued request carries, 1 to 1000.
    #[env("META_CAPI_BATCH_SIZE", default = 1000)]
    pub batch_size: usize,
    /// What the cookie middleware does.
    #[env("META_CAPI_COOKIES", default = CookieMode::Read)]
    pub cookies: CookieMode,
    /// The `Domain` of the cookies the middleware writes. Unset: the request host's registrable
    /// domain.
    #[env("META_CAPI_COOKIE_DOMAIN")]
    pub cookie_domain: Option<String>,
}

impl MetaCapiConfig {
    /// Whether events are sent: `enabled`, or else "pixel ID and access token are both set".
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled
            .unwrap_or(self.pixel_id.is_some() && self.access_token.is_some())
    }

    /// The canonical origin of `base_url`, or a message that names the variable that fails.
    pub(crate) fn check(&self) -> Result<Url, String> {
        if self.enabled == Some(true) && (self.pixel_id.is_none() || self.access_token.is_none()) {
            return Err(
                "META_CAPI_ENABLED is true, but META_CAPI_PIXEL_ID or META_CAPI_ACCESS_TOKEN is not set".to_owned(),
            );
        }
        if self.pixel_id.as_deref().is_some_and(|id| !is_digits(id)) {
            return Err("META_CAPI_PIXEL_ID must be digits only".to_owned());
        }
        let version = self.api_version.strip_prefix('v').and_then(|rest| rest.split_once('.'));
        if !version.is_some_and(|(major, minor)| is_digits(major) && is_digits(minor)) {
            return Err("META_CAPI_API_VERSION must look like v27.0".to_owned());
        }
        if !(1..=1000).contains(&self.batch_size) {
            return Err("META_CAPI_BATCH_SIZE must be 1 to 1000".to_owned());
        }
        origin(&self.base_url).map_err(|reason| format!("META_CAPI_BASE_URL {reason}"))
    }
}

impl fmt::Debug for MetaCapiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MetaCapiConfig")
            .field("pixel_id", &self.pixel_id)
            .field("access_token", &self.access_token.as_ref().map(|_| "[redacted]"))
            .field("api_version", &self.api_version)
            .field("test_event_code", &self.test_event_code)
            .field("enabled", &self.enabled)
            .field("base_url", &self.base_url)
            .field("queue_connection", &self.queue_connection)
            .field("queue", &self.queue)
            .field("batch_size", &self.batch_size)
            .field("cookies", &self.cookies)
            .field("cookie_domain", &self.cookie_domain)
            .finish()
    }
}

fn is_digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// The canonical form of `base`, which must be `https://host[:port]`, or `http://` on a loopback
/// host. The reason it is refused never repeats the value.
fn origin(base: &str) -> Result<Url, &'static str> {
    let url = Url::parse(base).map_err(|_| "is not a URL")?;
    let host = url.host_str().unwrap_or_default();
    let loopback = host == "localhost"
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if host.is_empty() || !(url.scheme() == "https" || (url.scheme() == "http" && loopback)) {
        return Err("must be https, or http on a loopback host");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("must not hold a user name or password");
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err("must be an origin, without a path, query or fragment");
    }
    Ok(url)
}

/// What the cookie middleware does. Parsed from `off`, `read` or `write`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CookieMode {
    /// No middleware: nothing is read or written.
    Off,
    /// Read `_fbp`, `_fbc` and `fbclid`; never set a cookie.
    #[default]
    Read,
    /// Read, and set `_fbc` from a new `fbclid` and `_fbp` when it is missing.
    Write,
}

impl FromStr for CookieMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "off" => Ok(Self::Off),
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            _ => Err("expected off, read or write".to_owned()),
        }
    }
}
