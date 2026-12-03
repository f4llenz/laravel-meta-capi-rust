//! The shared normalisation vectors through the public API, and the vendored copy check.

use laravel_meta_capi::{Field, hash};
use serde_json::Value;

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
