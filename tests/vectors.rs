//! The shared normalisation vectors through `hash` and the `UserData` setters, and the vendored copy check.

use laravel_meta_capi::{Field, UserData, hash};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/normalization-vectors.json");

fn field(key: &str) -> Field {
    match key {
        "em" => Field::Email,
        "ph" => Field::Phone,
        "fn" => Field::FirstName,
        "ln" => Field::LastName,
        "ct" => Field::City,
        "st" => Field::State,
        "zp" => Field::Zip,
        "country" => Field::Country,
        "db" => Field::DateOfBirth,
        "ge" => Field::Gender,
        "external_id" => Field::ExternalId,
        other => panic!("unknown field {other}"),
    }
}

#[test]
fn hash_gives_every_wire_value() {
    let vectors: Value = serde_json::from_str(FIXTURE).unwrap();
    let cases = vectors["pii"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let wire = hash(field(case["field"].as_str().unwrap()), case["input"].as_str().unwrap());
        assert_eq!(wire.as_deref(), case["wire"].as_str(), "{}", case["id"]);
    }
}

#[test]
fn every_setter_stores_the_wire_value() {
    let vectors: Value = serde_json::from_str(FIXTURE).unwrap();
    let cases = vectors["pii"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let key = case["field"].as_str().unwrap();
        let input = case["input"].as_str().unwrap();
        let user_data = match field(key) {
            Field::Email => UserData::new().email(input),
            Field::Phone => UserData::new().phone(input),
            Field::FirstName => UserData::new().first_name(input),
            Field::LastName => UserData::new().last_name(input),
            Field::City => UserData::new().city(input),
            Field::State => UserData::new().state(input),
            Field::Zip => UserData::new().zip(input),
            Field::Country => UserData::new().country(input),
            Field::DateOfBirth => UserData::new().date_of_birth(input),
            Field::Gender => UserData::new().gender(input),
            Field::ExternalId => UserData::new().external_id(input),
        };
        let expected = match case["wire"].as_str() {
            Some(wire) => json!({ key: [wire] }),
            None => json!({}),
        };
        assert_eq!(serde_json::to_value(&user_data).unwrap(), expected, "{}", case["id"]);
    }
}

#[test]
fn vendored_copy_matches_the_shared_file() {
    let Some(path) = std::env::var_os("META_CAPI_SHARED_VECTORS") else {
        assert!(
            std::env::var_os("CI").is_some(),
            "set META_CAPI_SHARED_VECTORS to the shared vectors file (only CI may skip this check)"
        );
        return;
    };
    let shared = std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    assert!(
        shared == FIXTURE.as_bytes(),
        "tests/fixtures/normalization-vectors.json differs from {}: copy the shared file again",
        path.display()
    );
}
