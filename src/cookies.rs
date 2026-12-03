//! Meta's browser ID (`_fbp`) and click ID (`_fbc`) cookies.

use serde::{Deserialize, Serialize};

/// The Meta browser ID and click ID of a request. Store it with an order to use it in a later job.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaCookies {
    /// The `_fbp` value: the browser ID.
    pub fbp: Option<String>,
    /// The `_fbc` value: the click ID with the time it was first seen.
    pub fbc: Option<String>,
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
    use super::is_valid_cookie;

    #[test]
    fn cookie_format() {
        for valid in [
            "fb.1.1596403881668.1116446470",
            "fb.0.1.abc",
            "fb.1.123.abc.AQ",
            "fb.1.123.abc.Bg",
            "fb.1.123.abc.AQYBAQAA",
            "fb.1.123.abc.AQEBAQAA",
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
            "fb.1.123.abc.",
            "fb.1.123.abc.aaaaaaaa",
            "fb.1.123.abc.AQcBAQAA",
            "fb.1.123.abc.AQABAQAA",
            "fb.1.123.abc.AgYBAQAA",
            "fb.1.123.abc.AQYBAQA",
            "fb.1.123.abc.AQYBAQ+A",
            " fb.1.123.abc",
        ] {
            assert!(!is_valid_cookie(invalid), "{invalid}");
        }
    }
}
