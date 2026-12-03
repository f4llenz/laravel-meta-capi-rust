//! The `user_data` of an event: hashed customer information and the unhashed browser fields.

use std::net::IpAddr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::cookies::{MetaCookies, is_valid_cookie};
use crate::normalize::{Field, hash, is_wire_hash};

const NOT_A_HASH: &str = "a hashed field holds a value that is not a hash";
const NOT_AN_IP: &str = "client_ip_address is not an IP address";
const NOT_A_COOKIE: &str = "fbp or fbc is not a valid cookie value";

/// The wire hashes of one field. Deserialises only from an array of wire hashes, and every error
/// is one fixed message that never repeats the input.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
struct Hashes(Vec<String>);

impl Hashes {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'de> Deserialize<'de> for Hashes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let values = Vec::<String>::deserialize(deserializer).map_err(|_| D::Error::custom(NOT_A_HASH))?;
        if values.iter().all(|value| is_wire_hash(value)) {
            Ok(Self(values))
        } else {
            Err(D::Error::custom(NOT_A_HASH))
        }
    }
}

fn checked_ip<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer).map_err(|_| D::Error::custom(NOT_AN_IP))?;
    match value {
        Some(ip) if !ip.parse::<IpAddr>().is_ok_and(|ip| !ip.is_unspecified()) => Err(D::Error::custom(NOT_AN_IP)),
        value => Ok(value),
    }
}

fn checked_cookie<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer).map_err(|_| D::Error::custom(NOT_A_COOKIE))?;
    match value {
        Some(cookie) if !is_valid_cookie(&cookie) => Err(D::Error::custom(NOT_A_COOKIE)),
        value => Ok(value),
    }
}

/// Customer information for one event. Hashed fields are hashed as they are set.
///
/// A value that cannot be normalised is left out, and the event still sends. Deserialisation
/// accepts only values the setters would have stored, so a raw email never loads into `em`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserData {
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    em: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    ph: Hashes,
    #[serde(rename = "fn", default, skip_serializing_if = "Hashes::is_empty")]
    first_name: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    ln: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    ge: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    db: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    ct: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    st: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    zp: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    country: Hashes,
    #[serde(default, skip_serializing_if = "Hashes::is_empty")]
    external_id: Hashes,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "checked_ip")]
    client_ip_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_user_agent: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "checked_cookie"
    )]
    fbc: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "checked_cookie"
    )]
    fbp: Option<String>,
}

impl UserData {
    /// Empty user data.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an email address, hashed.
    #[must_use]
    pub fn email(self, value: impl AsRef<str>) -> Self {
        self.add(Field::Email, value.as_ref())
    }

    /// Adds a phone number, hashed. Pass it with its country code (E.164 or digits): the country
    /// code is not added.
    #[must_use]
    pub fn phone(self, value: impl AsRef<str>) -> Self {
        self.add(Field::Phone, value.as_ref())
    }

    /// Adds a first name, hashed.
    #[must_use]
    pub fn first_name(self, value: impl AsRef<str>) -> Self {
        self.add(Field::FirstName, value.as_ref())
    }

    /// Adds a last name, hashed.
    #[must_use]
    pub fn last_name(self, value: impl AsRef<str>) -> Self {
        self.add(Field::LastName, value.as_ref())
    }

    /// Adds a city, hashed.
    #[must_use]
    pub fn city(self, value: impl AsRef<str>) -> Self {
        self.add(Field::City, value.as_ref())
    }

    /// Adds a state or province, hashed: a two-letter code, or a name the state table knows.
    #[must_use]
    pub fn state(self, value: impl AsRef<str>) -> Self {
        self.add(Field::State, value.as_ref())
    }

    /// Adds a zip or postal code, hashed.
    #[must_use]
    pub fn zip(self, value: impl AsRef<str>) -> Self {
        self.add(Field::Zip, value.as_ref())
    }

    /// Adds a country, hashed: a two-letter code, or a name the country table knows.
    #[must_use]
    pub fn country(self, value: impl AsRef<str>) -> Self {
        self.add(Field::Country, value.as_ref())
    }

    /// Adds a date of birth, hashed.
    #[must_use]
    pub fn date_of_birth(self, value: impl AsRef<str>) -> Self {
        self.add(Field::DateOfBirth, value.as_ref())
    }

    /// Adds a gender, hashed.
    #[must_use]
    pub fn gender(self, value: impl AsRef<str>) -> Self {
        self.add(Field::Gender, value.as_ref())
    }

    /// Adds the application's own ID for the customer, hashed.
    ///
    /// A value that looks like a hash is sent and queued without hashing: 32 or 64 hexadecimal
    /// characters, alone or with a dot and an appendix. The README's "User data" section gives both
    /// rules. A UUID without hyphens is such a value: hash it yourself with SHA-256 first.
    #[must_use]
    pub fn external_id(self, value: impl AsRef<str>) -> Self {
        self.add(Field::ExternalId, value.as_ref())
    }

    /// Sets the client IP address. The unspecified address (`0.0.0.0`, `::`) is ignored.
    #[must_use]
    pub fn client_ip(mut self, ip: IpAddr) -> Self {
        if !ip.is_unspecified() {
            self.client_ip_address = Some(ip.to_string());
        }
        self
    }

    /// Sets the browser's user agent.
    #[must_use]
    pub fn client_user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.client_user_agent = Some(user_agent.into());
        self
    }

    /// Sets the browser ID. Ignored unless it is a valid `_fbp` value.
    #[must_use]
    pub fn fbp(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        if is_valid_cookie(&value) {
            self.fbp = Some(value);
        }
        self
    }

    /// Sets the click ID. Ignored unless it is a valid `_fbc` value.
    #[must_use]
    pub fn fbc(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        if is_valid_cookie(&value) {
            self.fbc = Some(value);
        }
        self
    }

    /// Sets the browser ID and click ID that `cookies` holds.
    #[must_use]
    pub fn cookies(mut self, cookies: &MetaCookies) -> Self {
        if let Some(fbp) = &cookies.fbp {
            self = self.fbp(fbp.as_str());
        }
        if let Some(fbc) = &cookies.fbc {
            self = self.fbc(fbc.as_str());
        }
        self
    }

    /// The wire hashes of `field`, in the order they were added.
    #[must_use]
    pub fn hashes(&self, field: Field) -> &[String] {
        &self.field(field).0
    }

    /// The client IP address.
    #[must_use]
    pub fn ip_address(&self) -> Option<&str> {
        self.client_ip_address.as_deref()
    }

    /// The browser's user agent.
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.client_user_agent.as_deref()
    }

    /// The browser ID (`fbp`).
    #[must_use]
    pub fn browser_id(&self) -> Option<&str> {
        self.fbp.as_deref()
    }

    /// The click ID (`fbc`).
    #[must_use]
    pub fn click_id(&self) -> Option<&str> {
        self.fbc.as_deref()
    }

    /// Hashes `value` into `field`. A value that cannot be normalised is left out, and an equal
    /// hash is not added twice.
    pub(crate) fn add(mut self, field: Field, value: &str) -> Self {
        match hash(field, value) {
            Some(wire) => {
                let hashes = &mut self.field_mut(field).0;
                if !hashes.contains(&wire) {
                    hashes.push(wire);
                }
            }
            None => tracing::debug!(
                field = field.key(),
                "meta-capi: a value cannot be normalised and is left out"
            ),
        }
        self
    }

    fn field(&self, field: Field) -> &Hashes {
        match field {
            Field::Email => &self.em,
            Field::Phone => &self.ph,
            Field::FirstName => &self.first_name,
            Field::LastName => &self.ln,
            Field::City => &self.ct,
            Field::State => &self.st,
            Field::Zip => &self.zp,
            Field::Country => &self.country,
            Field::DateOfBirth => &self.db,
            Field::Gender => &self.ge,
            Field::ExternalId => &self.external_id,
        }
    }

    fn field_mut(&mut self, field: Field) -> &mut Hashes {
        match field {
            Field::Email => &mut self.em,
            Field::Phone => &mut self.ph,
            Field::FirstName => &mut self.first_name,
            Field::LastName => &mut self.ln,
            Field::City => &mut self.ct,
            Field::State => &mut self.st,
            Field::Zip => &mut self.zp,
            Field::Country => &mut self.country,
            Field::DateOfBirth => &mut self.db,
            Field::Gender => &mut self.ge,
            Field::ExternalId => &mut self.external_id,
        }
    }

    /// The `user_data` keys that hold a value, as Meta's matching requirements count them. A blank
    /// user agent does not count.
    pub(crate) fn present(&self) -> Vec<&'static str> {
        let hashed = Field::ALL
            .into_iter()
            .filter(|field| !self.field(*field).is_empty())
            .map(Field::key);
        let unhashed = [
            ("client_ip_address", self.client_ip_address.is_some()),
            (
                "client_user_agent",
                self.client_user_agent
                    .as_deref()
                    .is_some_and(|ua| !ua.trim().is_empty()),
            ),
            ("fbc", self.fbc.is_some()),
            ("fbp", self.fbp.is_some()),
        ]
        .into_iter()
        .filter_map(|(key, present)| present.then_some(key));
        hashed.chain(unhashed).collect()
    }
}
