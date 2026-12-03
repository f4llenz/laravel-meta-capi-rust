//! Meta's browser ID (`_fbp`) and click ID (`_fbc`) cookies, and the middleware that captures them.

use std::convert::Infallible;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use laravel::axum::extract::FromRequestParts;
use laravel::axum::http::request::Parts;
use laravel::axum::http::{HeaderMap, header};
use laravel::cookie::{Cookie, SameSite};
use laravel::http::client::reqwest::Url;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

use crate::config::{CookieMode, MetaCapiConfig};

/// The Meta browser ID and click ID of a request. Store it with an order to use it in a later job.
///
/// Take it as a handler argument, or call [`MetaCookies::from_request`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaCookies {
    /// The `_fbp` value: the browser ID.
    pub fbp: Option<String>,
    /// The `_fbc` value: the click ID with the time it was first seen.
    pub fbc: Option<String>,
}

impl MetaCookies {
    /// What the middleware captured; without the middleware, the valid plain cookies the request
    /// still shows (none on a `web` route, whose `EncryptCookies` drops them).
    #[must_use]
    pub fn from_request(request: &Request) -> Self {
        Self::of(request.extension::<Self>(), request.headers())
    }

    fn of(captured: Option<&Self>, headers: &HeaderMap) -> Self {
        if let Some(captured) = captured {
            return captured.clone();
        }
        let plain = |name: &str| {
            headers
                .get_all(header::COOKIE)
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(';'))
                .filter_map(|pair| pair.trim().split_once('='))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_owned())
                .filter(|value| is_valid_cookie(value))
        };
        Self {
            fbp: plain("_fbp"),
            fbc: plain("_fbc"),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for MetaCookies {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::of(parts.extensions.get(), &parts.headers))
    }
}

type Allow = Arc<dyn Fn(&Request) -> bool + Send + Sync>;

/// Reads `_fbp`, `_fbc` and `fbclid`; in write mode also sets the cookies.
///
/// The service provider prepends it to the `web` group unless `META_CAPI_COOKIES` is `off`.
#[derive(Clone, Default)]
pub struct CaptureMetaCookies {
    when: Option<Allow>,
}

impl CaptureMetaCookies {
    /// The middleware without a consent predicate.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set cookies only for requests the predicate allows, such as visitors who gave consent.
    ///
    /// The predicate decides only whether cookies are set. The middleware still reads `fbclid`,
    /// `_fbp` and `_fbc`, and `Event::for_request` still sends them. To leave out these identifiers
    /// for a visitor without consent, do not call `for_request` or `UserData::cookies` for that
    /// visitor. The event and any customer data you add are still sent. To send no event for that
    /// visitor, do not call `send` or `send_now`.
    ///
    /// The predicate runs before `EncryptCookies`, so `request.cookie(..)` sees only plain cookies.
    #[must_use]
    pub fn when(mut self, allow: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.when = Some(Arc::new(allow));
        self
    }
}

impl fmt::Debug for CaptureMetaCookies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaptureMetaCookies")
            .field("when", &self.when.is_some())
            .finish()
    }
}

/// How long a cookie the middleware sets lasts.
const MAX_AGE_DAYS: i64 = 90;

impl Middleware for CaptureMetaCookies {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let config = laravel::config();
        let config = config.section::<MetaCapiConfig>();
        let write = config.cookies == CookieMode::Write && self.when.as_ref().is_none_or(|allow| allow(&request));
        let (host, fbc, fbp) = (request.host(), request.cookie("_fbc"), request.cookie("_fbp"));
        let Output { cookies, set, domain } = resolve(Input {
            host: &host,
            query: request.uri().query().unwrap_or_default(),
            referer: request.header(header::REFERER),
            fbc_cookie: fbc.as_deref(),
            fbp_cookie: fbp.as_deref(),
            now_ms: laravel::now().timestamp().as_millisecond(),
            random: laravel::str::uuid().as_u128() as u32,
            domain_override: config.cookie_domain.as_deref(),
            write,
        });
        let secure = request.is_secure();
        request.extensions_mut().insert(cookies);

        let mut response = next.run(request).await;
        for (name, value) in set {
            response = response.with_cookie(
                Cookie::new(name, value)
                    .max_age(MAX_AGE_DAYS.days())
                    .path("/")
                    .http_only(false)
                    .same_site(SameSite::Lax)
                    .secure(secure)
                    .domain(domain.clone()),
            );
        }
        Ok(response)
    }
}

/// One request as the cookie rules see it.
struct Input<'a> {
    host: &'a str,
    query: &'a str,
    referer: Option<&'a str>,
    fbc_cookie: Option<&'a str>,
    fbp_cookie: Option<&'a str>,
    now_ms: i64,
    random: u32,
    domain_override: Option<&'a str>,
    write: bool,
}

/// What the cookie rules give for one request.
struct Output {
    cookies: MetaCookies,
    /// The cookies to set, in order: `_fbc`, `_fbp`.
    set: Vec<(&'static str, String)>,
    domain: String,
}

/// The shared vectors' cookie rules: the values to send and the cookies to set.
fn resolve(input: Input<'_>) -> Output {
    let (domain, index) = match input.domain_override.map(|domain| domain.trim_start_matches('.')) {
        Some(domain) => (domain.to_owned(), domain.matches('.').count()),
        None => domain_of(input.host),
    };
    let now = input.now_ms;
    let valid = |cookie: Option<&str>| cookie.filter(|cookie| is_valid_cookie(cookie)).map(str::to_owned);
    let mut set = Vec::new();

    let mut fbc = valid(input.fbc_cookie);
    if let Some(click) = click_id(input.query, input.referer)
        && fbc.as_deref().and_then(|cookie| cookie.split('.').nth(3)) != Some(click.as_str())
    {
        let value = format!("fb.{index}.{now}.{click}");
        if input.write {
            set.push(("_fbc", value.clone()));
        }
        fbc = Some(value);
    }

    let mut fbp = valid(input.fbp_cookie);
    if fbp.is_none() && input.write {
        let value = format!("fb.{index}.{now}.{}", input.random & 0x7FFF_FFFF);
        set.push(("_fbp", value.clone()));
        fbp = Some(value);
    }

    Output {
        cookies: MetaCookies { fbp, fbc },
        set,
        domain,
    }
}

/// The click ID: the query's first `fbclid` unless it is empty, else the `Referer`'s first; used
/// only when it matches `^[A-Za-z0-9_-]{1,1000}$`.
fn click_id(query: &str, referer: Option<&str>) -> Option<String> {
    let first = |url: &Url| {
        url.query_pairs()
            .find(|(name, _)| name == "fbclid")
            .map(|(_, value)| value.into_owned())
    };
    let mut request = Url::parse("http://localhost/").ok()?;
    request.set_query(Some(query));
    let click = first(&request)
        .filter(|value| !value.is_empty())
        .or_else(|| first(&web_url(referer?)?))?;
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    ((1..=1000).contains(&click.len()) && click.bytes().all(allowed)).then_some(click)
}

/// `value` as an absolute `http` or `https` URL with a host, or `None` (such as for `mailto:`).
pub(crate) fn web_url(value: &str) -> Option<Url> {
    Url::parse(value)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
}

/// The cookie `Domain` and the subdomain index of a host, with or without a port.
fn domain_of(host: &str) -> (String, usize) {
    let host = host.to_ascii_lowercase();
    if let Some(address) = host.strip_prefix('[').and_then(|rest| rest.split(']').next()) {
        return (format!("[{address}]"), 0);
    }
    let host = host.split(':').next().unwrap_or_default().trim_end_matches('.');
    if host.parse::<IpAddr>().is_ok() || !host.contains('.') {
        return (host.to_owned(), 0);
    }
    let domain = psl::domain_str(host).unwrap_or(host);
    (domain.to_owned(), domain.matches('.').count())
}

/// The short appendixes of Meta's parameter builder (language index and version).
const SHORT_APPENDIXES: [&str; 6] = ["AQ", "Ag", "Aw", "BA", "BQ", "Bg"];

/// Whether `value` is a valid `_fbp` or `_fbc` value: `fb.<digits>.<digits>.<payload>` with a
/// non-empty payload without a dot, optionally followed by a dot and a cookie appendix.
pub(crate) fn is_valid_cookie(value: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = value.split('.');
    let head = parts.next() == Some("fb")
        && parts.next().is_some_and(digits)
        && parts.next().is_some_and(digits)
        && parts.next().is_some_and(|payload| !payload.is_empty());
    head && match (parts.next(), parts.next()) {
        (None, _) => true,
        (Some(appendix), None) => is_cookie_appendix(appendix),
        _ => false,
    }
}

/// The appendix of a cookie: one of the six short ones, or eight base64url characters that decode
/// to six bytes of which the first is 1 and the second is 1 to 6.
fn is_cookie_appendix(value: &str) -> bool {
    if SHORT_APPENDIXES.contains(&value) {
        return true;
    }
    let sextet = |byte: u8| match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    };
    let Some(sextets) = value.bytes().map(sextet).collect::<Option<Vec<u8>>>() else {
        return false;
    };
    sextets.len() == 8
        && (sextets[0] << 2 | sextets[1] >> 4) == 1
        && (1..=6).contains(&((sextets[1] & 0x0F) << 4 | sextets[2] >> 2))
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/normalization-vectors.json");

    fn cases() -> Vec<Value> {
        let vectors: Value = serde_json::from_str(FIXTURE).unwrap();
        let cases = vectors["cookies"].as_array().unwrap().clone();
        assert!(!cases.is_empty());
        cases
    }

    fn input(case: &Value, random: u32, write: bool) -> Input<'_> {
        Input {
            host: case["host"].as_str().unwrap(),
            query: case["query"].as_str().unwrap(),
            referer: case["referer"].as_str(),
            fbc_cookie: case["cookies"]["_fbc"].as_str(),
            fbp_cookie: case["cookies"]["_fbp"].as_str(),
            now_ms: case["now_ms"].as_i64().unwrap(),
            random,
            domain_override: None,
            write,
        }
    }

    /// Whether `value` matches `pattern`, which must have the form `^<literal>[0-9]{1,10}$`.
    fn matches(pattern: &str, value: &str) -> bool {
        let literal = pattern
            .strip_prefix('^')
            .and_then(|rest| rest.strip_suffix("[0-9]{1,10}$"))
            .unwrap_or_else(|| panic!("pattern of another form: {pattern}"))
            .replace("\\.", ".");
        assert!(
            !literal.contains(['\\', '[', ']', '(', ')', '*', '+', '?', '{', '}', '|', '^', '$']),
            "pattern of another form: {pattern}"
        );
        value
            .strip_prefix(literal.as_str())
            .is_some_and(|digits| (1..=10).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
    }

    /// A value given in `expect` as `<key>` or as `<key>_pattern`.
    fn assert_value(expect: &Value, key: &str, actual: Option<&str>, id: &str) {
        match expect.get(format!("{key}_pattern")).and_then(Value::as_str) {
            Some(pattern) => assert!(
                actual.is_some_and(|value| matches(pattern, value)),
                "{id} {key}: {actual:?}"
            ),
            None => assert_eq!(actual, expect[key].as_str(), "{id} {key}"),
        }
    }

    #[test]
    fn every_cookie_vector_passes_with_write_on() {
        for case in cases() {
            let id = case["id"].as_str().unwrap();
            let expect = &case["expect"];
            let (domain, index) = domain_of(case["host"].as_str().unwrap());
            assert_eq!(index as u64, expect["subdomain_index"].as_u64().unwrap(), "{id} index");
            let expected_domain = expect["cookie_domain"].as_str();
            assert!(
                expected_domain.is_some(),
                "{id}: a cookie domain of null is not a rule of this crate"
            );
            assert_eq!(Some(domain.as_str()), expected_domain, "{id} domain");

            for random in [0, 1, 2_147_483_647, u32::MAX] {
                let output = resolve(input(&case, random, true));
                assert_eq!(output.domain, domain, "{id}");
                assert_value(expect, "fbc", output.cookies.fbc.as_deref(), id);
                assert_value(expect, "fbp", output.cookies.fbp.as_deref(), id);
                let set = expect["set"].as_array().unwrap();
                assert_eq!(output.set.len(), set.len(), "{id} set");
                for ((name, value), cookie) in output.set.iter().zip(set) {
                    assert_eq!(Some(*name), cookie["name"].as_str(), "{id} set name");
                    assert_value(cookie, "value", Some(value), id);
                    assert_eq!(Some(domain.as_str()), cookie["domain"].as_str(), "{id} set domain");
                    assert_eq!(Some(MAX_AGE_DAYS * 86_400), cookie["max_age"].as_i64(), "{id} max age");
                }
            }
        }
    }

    #[test]
    fn write_off_gives_the_same_fbc_keeps_fbp_and_sets_nothing() {
        for case in cases() {
            let id = case["id"].as_str().unwrap();
            let output = resolve(input(&case, 1, false));
            assert_value(&case["expect"], "fbc", output.cookies.fbc.as_deref(), id);
            let kept = case["cookies"]["_fbp"].as_str().filter(|fbp| is_valid_cookie(fbp));
            assert_eq!(output.cookies.fbp.as_deref(), kept, "{id}");
            assert!(output.set.is_empty(), "{id}");
        }
    }

    #[test]
    fn the_random_part_is_31_bits() {
        let case = &cases()[0];
        let fbp = |random| resolve(input(case, random, true)).cookies.fbp.unwrap();
        assert!(fbp(0).ends_with(".0"));
        assert!(fbp(2_147_483_647).ends_with(".2147483647"));
        assert!(fbp(u32::MAX).ends_with(".2147483647"));
    }

    #[test]
    fn the_domain_setting_replaces_the_domain_and_the_index() {
        let output = resolve(Input {
            host: "shop.example.co.uk",
            query: "fbclid=abc",
            referer: None,
            fbc_cookie: None,
            fbp_cookie: None,
            now_ms: 5,
            random: 7,
            domain_override: Some("shop.example.co.uk"),
            write: true,
        });
        assert_eq!(output.domain, "shop.example.co.uk");
        assert_eq!(output.cookies.fbc.as_deref(), Some("fb.3.5.abc"));
        assert_eq!(output.cookies.fbp.as_deref(), Some("fb.3.5.7"));
    }

    #[test]
    fn the_click_id_beyond_the_vectors() {
        let referer = Some("https://www.example.com/landing?fbclid=fromreferer");
        assert_eq!(click_id("fbclid", referer).as_deref(), Some("fromreferer"));
        assert_eq!(
            click_id("fbclid=&fbclid=second", referer).as_deref(),
            Some("fromreferer")
        );
        assert_eq!(click_id("fbclid", None), None);
        assert_eq!(click_id("fbclid=&fbclid=second", None), None);
        for refused in ["fbclid=a.b", "fbclid=a%20b", "fbclid=a+b"] {
            assert_eq!(click_id(refused, referer), None, "{refused}");
        }
        assert_eq!(click_id("fbclid=%41bc-_", None).as_deref(), Some("Abc-_"));
        assert_eq!(
            click_id("", Some("https://www.example.com/landing#fbclid=fragment")),
            None
        );
        assert_eq!(
            click_id("", Some("https://www.example.com/?fbclid=query#fbclid=fragment")).as_deref(),
            Some("query")
        );
        assert_eq!(
            click_id("", Some("https://www.example.com/?fbclid=&fbclid=second")),
            None
        );
        assert_eq!(click_id("", Some("/landing?fbclid=relative")), None);
        assert_eq!(click_id("", Some("not a url")), None);
    }

    #[test]
    fn cookie_format() {
        for valid in [
            "fb.1.1596403881668.1116446470",
            "fb.0.1.abc",
            "fb.1.123.abc.AQ",
            "fb.1.123.abc.Ag",
            "fb.1.123.abc.Aw",
            "fb.1.123.abc.BA",
            "fb.1.123.abc.BQ",
            "fb.1.123.abc.Bg",
            "fb.1.123.abc.AQYBAQAA",
            "fb.1.123.abc.AQEBAQAA",
            "fb.1.123.abc.AQEB_-z9",
            "fb.1.1554763741205.AbCdEfGhIjKlMnOpQrStUvWxYz1234567890",
        ] {
            assert!(is_valid_cookie(valid), "{valid}");
        }
        for invalid in [
            "",
            "fb",
            "fb.1.123",
            "fb.1.123.",
            "fb.x.1.2",
            "fb.1.notatime.abc",
            "fb..123.abc",
            "xx.1.123.abc",
            "FB.1.123.abc",
            "fb.1.123.abc.456.789",
            "fb.1.123.abc.zz",
            "fb.1.123.abc.AB",
            "fb.1.123.abc.",
            "fb.1.123.abc.aaaaaaaa",
            "fb.1.123.abc.AQcBAQAA",
            "fb.1.123.abc.AQABAQAA",
            "fb.1.123.abc.AgYBAQAA",
            "fb.1.123.abc.AQYBAQA",
            "fb.1.123.abc.AQYBAQAAA",
            "fb.1.123.abc.AQYBAQ+A",
            " fb.1.123.abc",
        ] {
            assert!(!is_valid_cookie(invalid), "{invalid}");
        }
    }
}
