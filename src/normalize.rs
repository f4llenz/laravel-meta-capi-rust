//! Meta's normalisation rules for the hashed customer information fields, and SHA-256.

use sha2::{Digest, Sha256};

mod tables;

/// A hashed customer information field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// `em`: email address.
    Email,
    /// `ph`: phone number, with its country code.
    Phone,
    /// `fn`: first name.
    FirstName,
    /// `ln`: last name.
    LastName,
    /// `ct`: city.
    City,
    /// `st`: state or province.
    State,
    /// `zp`: zip or postal code.
    Zip,
    /// `country`: country.
    Country,
    /// `db`: date of birth.
    DateOfBirth,
    /// `ge`: gender.
    Gender,
    /// `external_id`: the application's own ID for the customer.
    ExternalId,
}

impl Field {
    /// Every field, in Meta's order.
    pub(crate) const ALL: [Self; 11] = [
        Self::Email,
        Self::Phone,
        Self::FirstName,
        Self::LastName,
        Self::City,
        Self::State,
        Self::Zip,
        Self::Country,
        Self::DateOfBirth,
        Self::Gender,
        Self::ExternalId,
    ];

    /// The field's key in `user_data`.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Email => "em",
            Self::Phone => "ph",
            Self::FirstName => "fn",
            Self::LastName => "ln",
            Self::City => "ct",
            Self::State => "st",
            Self::Zip => "zp",
            Self::Country => "country",
            Self::DateOfBirth => "db",
            Self::Gender => "ge",
            Self::ExternalId => "external_id",
        }
    }
}

/// The value Meta receives for `value` in `field`, or `None` when it cannot be normalised.
///
/// This is the lower-case SHA-256 hex of the normalised text. A value that already is a hash (32
/// or 64 hexadecimal characters, after trimming) is sent in lower case. A value that splits at its
/// last dot into such a hash and an appendix is sent unchanged: the appendix is `AQ`, `Ag`, `Aw`,
/// `BA`, `BQ`, `Bg`, or any eight Unicode code points (`<hash>.AQ`, `<hash>.20261203`).
///
/// ```
/// use laravel_meta_capi::{Field, hash};
///
/// assert_eq!(
///     hash(Field::Email, " John_Smith@gmail.com ").as_deref(),
///     Some("62a14e44f765419d10fea99367361a727c12365e2520f32218d505ed9aa0f62f"),
/// );
/// assert_eq!(hash(Field::Email, "not an email"), None);
/// ```
#[must_use]
pub fn hash(field: Field, value: &str) -> Option<String> {
    if let Some(wire) = prehashed(value) {
        return Some(wire);
    }
    let normalized = normalize_at(field, value, current_utc_year())?;
    Some(hex::encode(Sha256::digest(normalized.as_bytes())))
}

/// The normalised text Meta hashes, or `None` when the value cannot be normalised or already is a
/// hash.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn normalize(field: Field, value: &str) -> Option<String> {
    if prehashed(value).is_some() {
        return None;
    }
    normalize_at(field, value, current_utc_year())
}

/// Whether `value` can go to Meta as a hashed field as it is: a value [`hash`] can return. That is
/// 64 or 32 lower-case hexadecimal characters, or 64 or 32 hexadecimal characters of either case
/// followed by a dot and a parameter-builder appendix, with no whitespace at either end.
pub(crate) fn is_wire_hash(value: &str) -> bool {
    if trim(value) != value {
        return false;
    }
    match value.rsplit_once('.') {
        Some((hash, appendix)) => is_hex_hash(hash) && is_hash_appendix(appendix),
        None => is_hex_hash(value) && !value.bytes().any(|b| b.is_ascii_uppercase()),
    }
}

/// Whitespace as JavaScript's `\s` defines it. U+0085 is not whitespace; U+FEFF is.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

fn trim(value: &str) -> &str {
    value.trim_matches(is_js_space)
}

/// The short appendixes of Meta's parameter builder (language index and version).
const SHORT_APPENDIXES: [&str; 6] = ["AQ", "Ag", "Aw", "BA", "BQ", "Bg"];

/// Whether `value`, the part after the last dot of a hash, is a parameter-builder appendix: a short
/// one, or exactly eight code points of any kind.
fn is_hash_appendix(value: &str) -> bool {
    SHORT_APPENDIXES.contains(&value) || value.chars().count() == 8
}

fn is_hex_hash(value: &str) -> bool {
    matches!(value.len(), 32 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The wire form of a value that already is a hash, or `None`.
fn prehashed(value: &str) -> Option<String> {
    let value = trim(value);
    if is_hex_hash(value) {
        return Some(value.to_ascii_lowercase());
    }
    let (hash, appendix) = value.rsplit_once('.')?;
    (is_hex_hash(hash) && is_hash_appendix(appendix)).then(|| value.to_owned())
}

/// The current year in UTC, from the system clock.
fn current_utc_year() -> i64 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX));
    civil_year(seconds.div_euclid(86_400))
}

/// The proleptic Gregorian year of a day counted from 1970-01-01.
fn civil_year(days_since_epoch: i64) -> i64 {
    let days = days_since_epoch + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    year_of_era + era * 400 + i64::from(month_index >= 10)
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn normalize_at(field: Field, value: &str, utc_year: i64) -> Option<String> {
    match field {
        Field::Email => email(value),
        Field::Phone => {
            let digits: String = value.chars().filter(char::is_ascii_digit).collect();
            non_empty(digits.trim_start_matches('0').to_owned())
        }
        Field::FirstName | Field::LastName => {
            let kept: String = value
                .chars()
                .filter(|c| !is_js_space(*c) && !c.is_ascii_punctuation())
                .collect();
            non_empty(kept.to_lowercase())
        }
        Field::City => {
            let kept: String = value.chars().filter(char::is_ascii_alphanumeric).collect();
            let kept = kept.to_ascii_lowercase();
            kept.starts_with(|c: char| c.is_ascii_lowercase()).then_some(kept)
        }
        Field::State => code(value, tables::STATES),
        Field::Country => code(value, tables::COUNTRIES),
        Field::Zip => {
            let lower = value.to_lowercase();
            let head = trim(lower.split('-').next().unwrap_or_default());
            (head.chars().count() >= 2).then(|| head.to_owned())
        }
        Field::DateOfBirth => date_of_birth(value, utc_year),
        Field::Gender => {
            let lower = value.to_lowercase();
            let word = trim(&lower);
            if tables::MALE.contains(&word) {
                Some("m".to_owned())
            } else if tables::FEMALE.contains(&word) {
                Some("f".to_owned())
            } else {
                None
            }
        }
        Field::ExternalId => {
            let kept: String = value.chars().filter(|c| !is_js_space(*c)).collect();
            non_empty(kept.to_lowercase())
        }
    }
}

/// Lower case and trim; the result must match the shared vectors' email expression.
fn email(value: &str) -> Option<String> {
    let lower = value.to_lowercase();
    let email = trim(&lower);
    let (local, domain) = email.split_once('@')?;
    let atom = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_!#$%&'*+/=?^`{|}~-".contains(&b))
    };
    let label = |part: &str| {
        let bytes = part.as_bytes();
        let edge = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        bytes.first().is_some_and(edge) && bytes.last().is_some_and(edge) && bytes.iter().all(|b| edge(b) || *b == b'-')
    };
    (local.split('.').all(atom) && domain.contains('.') && domain.split('.').all(label)).then(|| email.to_owned())
}

/// `st` and `country`: two letters stay; a table key gives its code; anything else is dropped.
fn code(value: &str, table: &[(&str, &str)]) -> Option<String> {
    let letters: String = value.to_lowercase().chars().filter(char::is_ascii_lowercase).collect();
    if letters.len() == 2 {
        return Some(letters);
    }
    table
        .iter()
        .find(|(name, _)| *name == letters)
        .map(|(_, code)| (*code).to_owned())
}

fn date_of_birth(value: &str, utc_year: i64) -> Option<String> {
    let groups: Vec<&str> = value
        .split(|c: char| !c.is_ascii_digit())
        .filter(|group| !group.is_empty())
        .collect();
    if let [g1, g2, g3, ..] = groups.as_slice() {
        let number = |group: &str| group.parse::<i64>().ok();
        let (n1, n2, n3) = (number(g1)?, number(g2)?, number(g3)?);
        // The year, then the month and day, each swapped when the month would be over 12.
        let (year, month, day) = if n1 > 31 {
            if n2 > 12 { (n1, n3, n2) } else { (n1, n2, n3) }
        } else if n2 > 31 {
            if n3 > 12 { (n2, n1, n3) } else { (n2, n3, n1) }
        } else if n1 > 12 {
            (n3, n2, n1)
        } else {
            (n3, n1, n2)
        };
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days_in_month = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        let valid = (1800..=utc_year + 1).contains(&year) && (1..=days_in_month).contains(&day);
        return valid.then(|| format!("{year:04}{month:02}{day:02}"));
    }
    match groups.as_slice() {
        [group] if group.len() == 8 => Some((*group).to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::BTreeSet;

    fn vectors() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/normalization-vectors.json")).unwrap()
    }

    fn field(key: &str) -> Field {
        Field::ALL
            .into_iter()
            .find(|field| field.key() == key)
            .unwrap_or_else(|| panic!("unknown field {key}"))
    }

    #[test]
    fn every_pii_vector_passes() {
        let vectors = vectors();
        assert_eq!(vectors["schema"], "meta-capi-normalization-vectors/2");
        let cases = vectors["pii"].as_array().unwrap();
        assert!(!cases.is_empty());
        let mut kinds = BTreeSet::new();
        let mut fields = BTreeSet::new();
        let mut failures = Vec::new();
        for case in cases {
            let key = case["field"].as_str().unwrap();
            let input = case["input"].as_str().unwrap();
            kinds.insert(case["kind"].as_str().unwrap().to_owned());
            fields.insert(key.to_owned());
            let normalized = normalize(field(key), input);
            let wire = hash(field(key), input);
            if normalized.as_deref() != case["normalized"].as_str() || wire.as_deref() != case["wire"].as_str() {
                failures.push(format!("{}: normalized {normalized:?}, wire {wire:?}", case["id"]));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
        assert_eq!(
            kinds,
            BTreeSet::from(["drop".into(), "normalize".into(), "prehashed".into()])
        );
        assert_eq!(fields, Field::ALL.iter().map(|f| f.key().to_owned()).collect());
    }

    #[test]
    fn every_wire_value_is_a_wire_hash() {
        for case in vectors()["pii"].as_array().unwrap() {
            if let Some(wire) = case["wire"].as_str() {
                assert!(is_wire_hash(wire), "{}", case["id"]);
            }
        }
    }

    #[test]
    fn tables_match_the_vectors() {
        let vectors = vectors();
        let tables = &vectors["tables"];
        let pairs = |table: &Value| -> BTreeSet<(String, String)> {
            table
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, code)| (key.clone(), code.as_str().unwrap().to_owned()))
                .collect()
        };
        let own = |table: &[(&str, &str)]| -> BTreeSet<(String, String)> {
            table.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
        };
        let words = |list: &Value| -> Vec<String> {
            list.as_array()
                .unwrap()
                .iter()
                .map(|word| word.as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(own(tables::STATES), pairs(&tables["st"]));
        assert_eq!(tables::STATES.len(), pairs(&tables["st"]).len());
        assert_eq!(own(tables::COUNTRIES), pairs(&tables["country"]));
        assert_eq!(tables::COUNTRIES.len(), pairs(&tables["country"]).len());
        assert_eq!(tables::MALE, words(&tables["ge"]["m"]));
        assert_eq!(tables::FEMALE, words(&tables["ge"]["f"]));
        for (key, code) in pairs(&tables["st"]) {
            assert_eq!(normalize(Field::State, &key).as_deref(), Some(code.as_str()), "{key}");
        }
        for (key, code) in pairs(&tables["country"]) {
            assert_eq!(normalize(Field::Country, &key).as_deref(), Some(code.as_str()), "{key}");
        }
        for word in tables::MALE {
            assert_eq!(normalize(Field::Gender, word).as_deref(), Some("m"), "{word}");
        }
        for word in tables::FEMALE {
            assert_eq!(normalize(Field::Gender, word).as_deref(), Some("f"), "{word}");
        }
    }

    #[test]
    fn javascript_whitespace() {
        assert!(is_js_space('\u{FEFF}'));
        assert!(!is_js_space('\u{0085}'));
        assert_eq!(trim("\u{FEFF} a \u{3000}"), "a");
        assert_eq!(trim("\u{0085}a"), "\u{0085}a");
    }

    #[test]
    fn names_lose_spaces_before_lower_case() {
        assert_eq!(normalize(Field::FirstName, "ΣΑΣ ΣΑΣ").as_deref(), Some("σασσας"));
    }

    #[test]
    fn date_of_birth_year_bound_is_the_utc_year_plus_one() {
        assert_eq!(date_of_birth("1/5/2031", 2030).as_deref(), Some("20310105"));
        assert_eq!(date_of_birth("1/5/2032", 2030), None);
        assert_eq!(date_of_birth("1/5/1800", 2030).as_deref(), Some("18000105"));
        assert_eq!(date_of_birth("1/5/1799", 2030), None);
        assert_eq!(date_of_birth("01-1990-02", 2030).as_deref(), Some("19900201"));
        assert_eq!(date_of_birth("1990-13-02", 2030).as_deref(), Some("19900213"));
    }

    #[test]
    fn civil_year_from_days() {
        assert_eq!(civil_year(0), 1970);
        assert_eq!(civil_year(-1), 1969);
        assert_eq!(civil_year(20_818), 2026); // 2026-12-31
        assert_eq!(civil_year(20_819), 2027); // 2027-01-01
        assert!((2026..2200).contains(&current_utc_year()));
    }

    #[test]
    fn wire_hash_check() {
        let hex64 = "a".repeat(64);
        assert!(is_wire_hash(&hex64));
        assert!(is_wire_hash(&"0".repeat(32)));
        assert!(!is_wire_hash(&hex64.to_uppercase()));
        assert!(is_wire_hash(&format!("{}.AQ", hex64.to_uppercase())));
        assert!(is_wire_hash(&format!("{hex64}.Abc_12-x")));
        assert!(is_wire_hash(&format!("{hex64}.é1 3456\u{2603}")));
        assert!(!is_wire_hash(&format!("{hex64}.zz")));
        assert!(!is_wire_hash(&format!("{hex64}.1234567")));
        assert!(!is_wire_hash(&format!(" {hex64}")));
        assert!(!is_wire_hash("person@example.test"));
    }

    #[test]
    fn meta_doc_examples() {
        let cases = [
            (
                Field::Email,
                "John_Smith@gmail.com",
                "62a14e44f765419d10fea99367361a727c12365e2520f32218d505ed9aa0f62f",
            ),
            (
                Field::Phone,
                "1 (650) 555-1212",
                "e323ec626319ca94ee8bff2e4c87cf613be6ea19919ed1364124e16807ab3176",
            ),
            (
                Field::FirstName,
                "Mary",
                "6915771be1c5aa0c886870b6951b03d7eafc121fea0e80a5ea83beb7c449f4ec",
            ),
            (
                Field::FirstName,
                "정",
                "8fa8cd9c440be61d0151429310034083132b35975c4bea67fdd74158eb51db14",
            ),
            (
                Field::FirstName,
                "Valéry",
                "08e1996b5dd49e62a4b4c010d44e4345592a863bb9f8e3976219bac29417149c",
            ),
            (
                Field::DateOfBirth,
                "2/16/1997",
                "01acdbf6ec7b4f478a225f1a246e5d6767eeab1a7ffa17f025265b5b94f40f0c",
            ),
            (
                Field::Country,
                "United States",
                "79adb2a2fce5c6ba215fe5f27f532d4e7edbac4b6a5e09e1ef3a08084a904621",
            ),
        ];
        for (field, input, expected) in cases {
            assert_eq!(hash(field, input).as_deref(), Some(expected), "{input}");
        }
    }
}
