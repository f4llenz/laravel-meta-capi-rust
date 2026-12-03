//! Events, user data and custom data: wire JSON, round trips, validation and checked deserialisation.

mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{SystemTime, UNIX_EPOCH};

use common::Capture;
use laravel_meta_capi::{ActionSource, Content, CustomData, Event, Field, InvalidEvent, MetaCookies, UserData, hash};
use serde_json::{Value, json};

const DAY: i64 = 86_400;
const NOT_A_HASH: &str = "a hashed field holds a value that is not a hash";
const NOT_AN_IP: &str = "client_ip_address is not an IP address";
const NOT_A_COOKIE: &str = "fbp or fbc is not a valid cookie value";
const SENTINEL_EMAIL: &str = "Sentinel@Example.com";
const HASH: &str = "62a14e44f765419d10fea99367361a727c12365e2520f32218d505ed9aa0f62f";
const FBP: &str = "fb.1.1596403881668.1116446470";
const FBC: &str = "fb.1.1554763741205.AbCdEfGhIjKlMnOpQrStUvWxYz1234567890";

/// A change made to a valid event before it is checked.
type Edit<T> = Box<dyn Fn(&mut T)>;

fn now() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap()
}

fn h(field: Field, value: &str) -> String {
    hash(field, value).unwrap()
}

/// A website event that passes every check.
fn valid() -> Event {
    Event::new("Lead")
        .event_time(now())
        .event_source_url("https://shop.example.com/checkout")
        .user_data(
            UserData::new()
                .email("person@example.com")
                .client_user_agent("Mozilla/5.0"),
        )
}

/// `valid()` as JSON, changed by `edit`, loaded back and validated.
fn validate_json(edit: impl FnOnce(&mut Value)) -> Result<(), InvalidEvent> {
    let mut value = serde_json::to_value(valid()).unwrap();
    edit(&mut value);
    let event: Event = serde_json::from_value(value).unwrap();
    event.validate(now())
}

fn user_data_error(value: Value) -> String {
    serde_json::from_value::<UserData>(value).unwrap_err().to_string()
}

#[test]
fn wire_json_of_a_full_event() {
    let time = now();
    let mut custom = CustomData::new()
        .value(49.9, "USD")
        .content_ids(["sku-1", "sku-2"])
        .content_type("product")
        .content_name("Shoes")
        .content(Content {
            id: "sku-1".into(),
            quantity: 2,
            item_price: Some(19.95),
            delivery_category: None,
        })
        .num_items(2)
        .order_id("order-7")
        .search_string("red shoes")
        .property("coupon", "WINTER")
        .property("gift", true);
    custom.content_category = Some("footwear".into());
    custom.status = Some("paid".into());
    custom.predicted_ltv = Some(120.5);
    custom.delivery_category = Some("home_delivery".into());
    let event = Event::new("Purchase")
        .event_id("order-7")
        .event_time(time)
        .event_source_url("https://shop.example.com/checkout")
        .referrer_url("https://shop.example.com/cart")
        .opt_out(false)
        .limited_data_use(1, 1000)
        .user_data(
            UserData::new()
                .email(" John_Smith@gmail.com ")
                .email("second@example.com")
                .phone("+1 (650) 555-1212")
                .first_name("John")
                .last_name("Smith")
                .city("Menlo Park")
                .state("CA")
                .zip("94025")
                .country("US")
                .date_of_birth("1997-02-16")
                .gender("Male")
                .external_id("user-42")
                .client_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)))
                .client_user_agent("Mozilla/5.0")
                .fbp(FBP)
                .fbc(FBC),
        )
        .custom_data(custom);

    let expected = json!({
        "event_name": "Purchase",
        "event_id": "order-7",
        "event_time": time,
        "action_source": "website",
        "event_source_url": "https://shop.example.com/checkout",
        "referrer_url": "https://shop.example.com/cart",
        "user_data": {
            "em": [HASH, h(Field::Email, "second@example.com")],
            "ph": [h(Field::Phone, "16505551212")],
            "fn": [h(Field::FirstName, "john")],
            "ln": [h(Field::LastName, "smith")],
            "ct": [h(Field::City, "menlopark")],
            "st": [h(Field::State, "ca")],
            "zp": [h(Field::Zip, "94025")],
            "country": [h(Field::Country, "us")],
            "db": [h(Field::DateOfBirth, "19970216")],
            "ge": [h(Field::Gender, "m")],
            "external_id": [h(Field::ExternalId, "user-42")],
            "client_ip_address": "203.0.113.7",
            "client_user_agent": "Mozilla/5.0",
            "fbp": FBP,
            "fbc": FBC,
        },
        "custom_data": {
            "value": 49.9,
            "currency": "usd",
            "content_ids": ["sku-1", "sku-2"],
            "content_type": "product",
            "content_name": "Shoes",
            "content_category": "footwear",
            "contents": [{"id": "sku-1", "quantity": 2, "item_price": 19.95}],
            "num_items": 2,
            "order_id": "order-7",
            "search_string": "red shoes",
            "status": "paid",
            "predicted_ltv": 120.5,
            "delivery_category": "home_delivery",
            "coupon": "WINTER",
            "gift": true,
        },
        "opt_out": false,
        "data_processing_options": ["LDU"],
        "data_processing_options_country": 1,
        "data_processing_options_state": 1000,
    });
    assert_eq!(serde_json::to_value(&event).unwrap(), expected);
    assert_eq!(event.validate(time), Ok(()));
}

#[test]
fn empty_parts_are_left_out() {
    let event = Event::new("Lead").event_id("lead-1");
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({"event_name": "Lead", "event_id": "lead-1", "action_source": "website", "user_data": {}})
    );
}

#[test]
fn serialise_then_deserialise_is_equal() {
    let mut event = valid()
        .action_source(ActionSource::PhysicalStore)
        .referrer_url("https://example.com/")
        .limited_data_use(0, 0)
        .opt_out(true)
        .custom_data(
            CustomData::new()
                .value(10.0, "eur")
                .content(Content {
                    id: "a".into(),
                    quantity: 1,
                    item_price: None,
                    delivery_category: Some("in_store".into()),
                })
                .property("nested", json!({"a": [1, 2]})),
        );
    event.user_data = event
        .user_data
        .phone("+44 20 7946 0958")
        .client_ip(IpAddr::V6(Ipv6Addr::LOCALHOST))
        .fbp(FBP)
        .fbc("fb.1.123.abc.AQYBAQAA")
        .external_id(format!("{HASH}.AQYBAQAA"));
    let json = serde_json::to_string(&event).unwrap();
    assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), event);
}

#[test]
fn action_sources_are_snake_case() {
    let sources = [
        (ActionSource::Email, "email"),
        (ActionSource::Website, "website"),
        (ActionSource::PhoneCall, "phone_call"),
        (ActionSource::Chat, "chat"),
        (ActionSource::PhysicalStore, "physical_store"),
        (ActionSource::SystemGenerated, "system_generated"),
        (ActionSource::Other, "other"),
    ];
    for (source, name) in sources {
        assert_eq!(serde_json::to_value(source).unwrap(), json!(name));
    }
    // Not modelled: Meta's business messaging events need fields this crate does not have.
    assert!(serde_json::from_value::<ActionSource>(json!("business_messaging")).is_err());
}

#[test]
fn new_works_outside_an_application() {
    let first = Event::new("Lead");
    let second = Event::new("Lead");
    assert_eq!(first.event_id.len(), 36);
    assert_eq!(first.event_id.as_bytes()[14], b'7', "a UUID v7: {}", first.event_id);
    assert_ne!(first.event_id, second.event_id);
    assert_eq!(first.event_time, None);
    assert_eq!(first.action_source, ActionSource::Website);
    assert_eq!(first.event_id("order-1").event_id, "order-1");
}

#[test]
fn a_valid_event_passes() {
    assert_eq!(valid().validate(now()), Ok(()));
    let mut unsent = valid();
    unsent.event_time = None;
    assert_eq!(unsent.validate(now()), Ok(()));
}

#[test]
fn each_variant_by_assignment() {
    let now = now();
    let cases: Vec<(InvalidEvent, Edit<Event>)> = vec![
        (InvalidEvent::EmptyName, Box::new(|e| e.event_name = String::new())),
        (InvalidEvent::EmptyEventId, Box::new(|e| e.event_id = String::new())),
        (
            InvalidEvent::TooOld,
            Box::new(move |e| e.event_time = Some(now - 7 * DAY - 1)),
        ),
        (InvalidEvent::MissingSourceUrl, Box::new(|e| e.event_source_url = None)),
        (
            InvalidEvent::MissingUserAgent,
            Box::new(|e| e.user_data = UserData::new().email("person@example.com")),
        ),
        (
            InvalidEvent::WeakUserData,
            Box::new(|e| e.user_data = UserData::new().client_user_agent("Mozilla/5.0")),
        ),
        (
            InvalidEvent::PurchaseWithoutValueAndCurrency,
            Box::new(|e| e.event_name = "Purchase".into()),
        ),
        (
            InvalidEvent::NotFinite,
            Box::new(|e| e.custom_data.value = Some(f64::NAN)),
        ),
        (
            InvalidEvent::InvalidCurrency,
            Box::new(|e| e.custom_data.currency = Some("us".into())),
        ),
        (
            InvalidEvent::IncompleteLimitedDataUse,
            Box::new(|e| e.data_processing_options = Some(vec!["LDU".into()])),
        ),
        (
            InvalidEvent::ReservedProperty,
            Box::new(|e| {
                e.custom_data.properties.insert("value".into(), json!(1));
            }),
        ),
    ];
    for (expected, edit) in cases {
        let mut event = valid();
        edit(&mut event);
        assert_eq!(event.validate(now), Err(expected.clone()), "{expected:?}");
    }
}

#[test]
fn each_variant_json_can_represent_by_deserialised_input() {
    let old = now() - 7 * DAY - 1;
    let cases: Vec<(InvalidEvent, Edit<Value>)> = vec![
        (InvalidEvent::EmptyName, Box::new(|v| v["event_name"] = json!(" "))),
        (InvalidEvent::EmptyEventId, Box::new(|v| v["event_id"] = json!(""))),
        (InvalidEvent::TooOld, Box::new(move |v| v["event_time"] = json!(old))),
        (
            InvalidEvent::MissingSourceUrl,
            Box::new(|v| v["event_source_url"] = json!(null)),
        ),
        (
            InvalidEvent::MissingUserAgent,
            Box::new(|v| v["user_data"]["client_user_agent"] = json!("  ")),
        ),
        (
            InvalidEvent::WeakUserData,
            Box::new(|v| v["user_data"] = json!({"client_user_agent": "Mozilla/5.0"})),
        ),
        (
            InvalidEvent::PurchaseWithoutValueAndCurrency,
            Box::new(|v| v["event_name"] = json!("Purchase")),
        ),
        (
            InvalidEvent::InvalidCurrency,
            Box::new(|v| v["custom_data"] = json!({"value": 1, "currency": "dollars"})),
        ),
        (
            InvalidEvent::IncompleteLimitedDataUse,
            Box::new(|v| v["data_processing_options"] = json!(["LDU"])),
        ),
    ];
    for (expected, edit) in cases {
        assert_eq!(validate_json(edit), Err(expected.clone()), "{expected:?}");
    }
}

/// JSON has no NaN or infinity, and a typed key in `custom_data` always loads into its typed field
/// (a repeated key is a duplicate-field error), so neither `NotFinite` nor `ReservedProperty` can
/// come from deserialised input.
#[test]
fn not_finite_and_reserved_property_cannot_come_from_json() {
    let custom: CustomData = serde_json::from_value(json!({"value": 5, "coupon": "A"})).unwrap();
    assert_eq!(custom.value, Some(5.0));
    assert_eq!(custom.properties.keys().collect::<Vec<_>>(), ["coupon"]);
    assert!(serde_json::from_str::<CustomData>(r#"{"value":1,"value":2}"#).is_err());

    let mut event = valid();
    event.custom_data.predicted_ltv = Some(f64::INFINITY);
    assert_eq!(event.validate(now()), Err(InvalidEvent::NotFinite));
    event.custom_data.predicted_ltv = None;
    event.custom_data.contents = vec![Content {
        id: "a".into(),
        quantity: 1,
        item_price: Some(f64::NEG_INFINITY),
        delivery_category: None,
    }];
    assert_eq!(event.validate(now()), Err(InvalidEvent::NotFinite));
}

#[test]
fn event_age_limits() {
    let now = now();
    let at = |source: ActionSource, age: i64| valid().action_source(source).event_time(now - age).validate(now);
    assert_eq!(at(ActionSource::Website, 7 * DAY), Ok(()));
    assert_eq!(at(ActionSource::Website, 7 * DAY + 1), Err(InvalidEvent::TooOld));
    assert_eq!(at(ActionSource::PhysicalStore, 62 * DAY), Ok(()));
    assert_eq!(at(ActionSource::PhysicalStore, 62 * DAY + 1), Err(InvalidEvent::TooOld));
    assert_eq!(at(ActionSource::Email, 8 * DAY), Err(InvalidEvent::TooOld));
}

#[test]
fn website_requirements_apply_only_to_website_events() {
    let mut event = valid().action_source(ActionSource::SystemGenerated);
    event.event_source_url = None;
    event.user_data = UserData::new().external_id("user-1");
    assert_eq!(event.validate(now()), Ok(()));
}

#[test]
fn weak_user_data() {
    let ua = "Mozilla/5.0";
    let weak = [
        UserData::new(),
        UserData::new()
            .city("Menlo Park")
            .country("us")
            .state("ca")
            .zip("94025")
            .gender("f")
            .client_user_agent(ua),
        UserData::new().zip("94025").client_user_agent(ua),
        UserData::new().date_of_birth("1997-02-16").client_user_agent(ua),
        UserData::new().first_name("Ana").gender("f"),
        UserData::new().last_name("Silva").gender("f"),
        UserData::new().first_name("Ana"),
        UserData::new().email("not an email").phone("").client_user_agent(ua),
    ];
    for user_data in weak {
        let event = valid().action_source(ActionSource::Other).user_data(user_data);
        assert_eq!(
            event.validate(now()),
            Err(InvalidEvent::WeakUserData),
            "{:?}",
            event.user_data
        );
    }
    let strong = [
        UserData::new().email("a@example.com"),
        UserData::new().phone("+1 650 555 1212"),
        UserData::new().external_id("user-1"),
        UserData::new()
            .client_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)))
            .client_user_agent(ua),
        UserData::new().fbp(FBP),
        UserData::new().fbc(FBC),
        UserData::new().first_name("Ana").last_name("Silva"),
        UserData::new().first_name("Ana").zip("94025"),
        UserData::new()
            .date_of_birth("1997-02-16")
            .zip("94025")
            .client_user_agent(ua),
    ];
    for user_data in strong {
        let event = valid().action_source(ActionSource::Other).user_data(user_data);
        assert_eq!(event.validate(now()), Ok(()), "{:?}", event.user_data);
    }
}

#[test]
fn blank_strings() {
    for blank in ["", " ", "\t\n"] {
        let mut event = valid();
        event.event_name = blank.into();
        assert_eq!(event.validate(now()), Err(InvalidEvent::EmptyName));
        let mut event = valid();
        event.event_id = blank.into();
        assert_eq!(event.validate(now()), Err(InvalidEvent::EmptyEventId));
        let event = valid().event_source_url(blank);
        assert_eq!(event.validate(now()), Err(InvalidEvent::MissingSourceUrl));
        let event = valid().user_data(UserData::new().email("a@example.com").client_user_agent(blank));
        assert_eq!(event.validate(now()), Err(InvalidEvent::MissingUserAgent));
    }
}

#[test]
fn purchase_needs_value_and_currency() {
    let mut event = valid();
    event.event_name = "Purchase".into();
    event.custom_data.value = Some(10.0);
    assert_eq!(
        event.validate(now()),
        Err(InvalidEvent::PurchaseWithoutValueAndCurrency)
    );
    event.custom_data.value = None;
    event.custom_data.currency = Some("usd".into());
    assert_eq!(
        event.validate(now()),
        Err(InvalidEvent::PurchaseWithoutValueAndCurrency)
    );
    event.custom_data.value = Some(0.0);
    assert_eq!(event.validate(now()), Ok(()));
}

#[test]
fn currency() {
    assert_eq!(CustomData::new().value(1.0, "USD").currency.as_deref(), Some("usd"));
    for bad in ["", "us", "usdd", "u$d", "üsd", "12a"] {
        let mut event = valid();
        event.custom_data.currency = Some(bad.into());
        assert_eq!(event.validate(now()), Err(InvalidEvent::InvalidCurrency), "{bad}");
    }
    let mut event = valid();
    event.custom_data.currency = Some("EUR".into());
    assert_eq!(event.validate(now()), Ok(()));
}

#[test]
fn limited_data_use() {
    let event = valid().limited_data_use(1, 1000);
    assert_eq!(event.data_processing_options, Some(vec!["LDU".to_owned()]));
    assert_eq!(event.data_processing_options_country, Some(1));
    assert_eq!(event.data_processing_options_state, Some(1000));
    assert_eq!(event.validate(now()), Ok(()));

    let mut country_only = valid().limited_data_use(1, 0);
    country_only.data_processing_options_state = None;
    assert_eq!(
        country_only.validate(now()),
        Err(InvalidEvent::IncompleteLimitedDataUse)
    );
    country_only.user_data = country_only
        .user_data
        .client_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)));
    assert_eq!(country_only.validate(now()), Ok(()));

    let mut no_country = valid().limited_data_use(0, 0);
    no_country.data_processing_options_country = None;
    no_country.user_data = no_country
        .user_data
        .client_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)));
    assert_eq!(no_country.validate(now()), Err(InvalidEvent::IncompleteLimitedDataUse));

    let mut other_option = valid();
    other_option.data_processing_options = Some(vec![]);
    assert_eq!(other_option.validate(now()), Ok(()));
}

#[test]
fn reserved_property_names() {
    for key in [
        "value",
        "currency",
        "content_ids",
        "contents",
        "num_items",
        "status",
        "delivery_category",
    ] {
        let event = valid().custom_data(CustomData::new().property(key, 1));
        assert_eq!(event.validate(now()), Err(InvalidEvent::ReservedProperty), "{key}");
    }
    let event = valid().custom_data(CustomData::new().property("Value", 1).property("coupon", "A"));
    assert_eq!(event.validate(now()), Ok(()));
}

#[test]
fn checks_run_in_order() {
    let mut event = valid();
    event.event_name = String::new();
    event.event_id = String::new();
    event.custom_data.value = Some(f64::NAN);
    assert_eq!(event.validate(now()), Err(InvalidEvent::EmptyName));
    event.event_name = "Lead".into();
    assert_eq!(event.validate(now()), Err(InvalidEvent::EmptyEventId));
}

#[test]
fn raw_values_in_hashed_fields_do_not_load() {
    let upper = HASH.to_uppercase();
    let rejected = [
        json!({"em": [SENTINEL_EMAIL]}),
        json!({"em": [HASH, SENTINEL_EMAIL]}),
        json!({"em": [upper]}),
        json!({"em": [format!("{HASH}.zz")]}),
        json!({"em": [format!("{HASH}.AQYBAQAAA")]}),
        json!({"em": [format!(" {HASH}")]}),
        json!({"em": [format!("{HASH}\n")]}),
        json!({"em": [&HASH[..63]]}),
        json!({"ph": ["16505550100"]}),
        json!({"fn": ["john"]}),
        json!({"external_id": [""]}),
        json!({"em": SENTINEL_EMAIL}),
        json!({"em": {"value": SENTINEL_EMAIL}}),
        json!({"em": [[SENTINEL_EMAIL]]}),
        json!({"em": [1]}),
        json!({"em": null}),
    ];
    for value in rejected {
        assert_eq!(user_data_error(value.clone()), NOT_A_HASH, "{value}");
        let text = serde_json::to_string(&value).unwrap();
        let error = serde_json::from_str::<UserData>(&text).unwrap_err().to_string();
        assert!(error.starts_with(NOT_A_HASH), "{error}");
        assert!(!error.to_lowercase().contains("sentinel"), "{error}");
        assert!(!error.contains("1650") && !error.contains("john"), "{error}");
    }
}

#[test]
fn raw_values_do_not_load_through_an_event() {
    let mut value = serde_json::to_value(valid()).unwrap();
    value["user_data"]["em"] = json!(SENTINEL_EMAIL);
    let error = serde_json::from_value::<Event>(value.clone()).unwrap_err().to_string();
    assert_eq!(error, NOT_A_HASH);
    let error = serde_json::from_str::<Event>(&value.to_string())
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with(NOT_A_HASH) && !error.to_lowercase().contains("sentinel"),
        "{error}"
    );
}

#[test]
fn wire_hashes_round_trip() {
    let upper_with_appendix = format!("{}.AQYBAQAA", HASH.to_uppercase());
    let md5 = "0123456789abcdef0123456789abcdef";
    let value = json!({
        "em": [HASH, format!("{HASH}.AQ"), upper_with_appendix],
        "external_id": [md5, format!("{md5}.Bg")],
    });
    let user_data: UserData = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&user_data).unwrap(), value);
    assert_eq!(
        user_data.hashes(Field::Email)[2],
        format!("{}.AQYBAQAA", HASH.to_uppercase())
    );
    assert_eq!(
        user_data.hashes(Field::ExternalId),
        [md5.to_owned(), format!("{md5}.Bg")]
    );
}

#[test]
fn checked_unhashed_fields() {
    let valid_em = json!([HASH]);
    let rejected = [
        ("client_ip_address", json!(SENTINEL_EMAIL), NOT_AN_IP),
        ("client_ip_address", json!("203.0.113.7 trailing"), NOT_AN_IP),
        ("client_ip_address", json!("0.0.0.0"), NOT_AN_IP),
        ("client_ip_address", json!("::"), NOT_AN_IP),
        ("client_ip_address", json!(["203.0.113.7"]), NOT_AN_IP),
        ("client_ip_address", json!(17), NOT_AN_IP),
        ("fbp", json!(SENTINEL_EMAIL), NOT_A_COOKIE),
        ("fbp", json!("fb.1.123.abc.456.789"), NOT_A_COOKIE),
        ("fbp", json!(1_596_403_881_668_i64), NOT_A_COOKIE),
        ("fbc", json!("invalid"), NOT_A_COOKIE),
        ("fbc", json!("fb.1.123.abc.zz"), NOT_A_COOKIE),
        ("fbc", json!({"value": SENTINEL_EMAIL}), NOT_A_COOKIE),
    ];
    for (key, bad, message) in rejected {
        let alone = json!({ key: bad.clone() });
        assert_eq!(user_data_error(alone), message, "{key} {bad}");
        let beside_em = json!({ "em": valid_em.clone(), key: bad.clone() });
        assert_eq!(user_data_error(beside_em.clone()), message, "{key} {bad} beside em");
        let error = serde_json::from_str::<UserData>(&beside_em.to_string())
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(message) && !error.to_lowercase().contains("sentinel"),
            "{error}"
        );
    }

    let loaded: UserData = serde_json::from_value(json!({
        "client_ip_address": "2001:db8::1",
        "fbp": FBP,
        "fbc": "fb.1.123.abc.AQYBAQAA",
        "client_user_agent": "Mozilla/5.0",
    }))
    .unwrap();
    assert_eq!(loaded.ip_address(), Some("2001:db8::1"));
    assert_eq!(loaded.browser_id(), Some(FBP));
    assert_eq!(loaded.click_id(), Some("fb.1.123.abc.AQYBAQAA"));
    assert_eq!(loaded.user_agent(), Some("Mozilla/5.0"));

    let nulls: UserData =
        serde_json::from_value(json!({"client_ip_address": null, "fbp": null, "fbc": null, "client_user_agent": null}))
            .unwrap();
    assert_eq!(nulls, UserData::new());
    assert_eq!(serde_json::from_value::<UserData>(json!({})).unwrap(), UserData::new());
}

#[test]
fn an_invalid_cookie_alone_does_not_make_user_data_strong() {
    let mut value = serde_json::to_value(valid().action_source(ActionSource::Other)).unwrap();
    value["user_data"] = json!({"fbc": "invalid"});
    assert_eq!(
        serde_json::from_value::<Event>(value).unwrap_err().to_string(),
        NOT_A_COOKIE
    );
}

#[test]
fn setters_hash_and_skip() {
    let user_data = UserData::new()
        .email("A@Example.com")
        .email(" a@example.com ")
        .email(HASH.to_uppercase())
        .email("not an email")
        .phone("")
        .first_name("  ");
    assert_eq!(
        user_data.hashes(Field::Email),
        [h(Field::Email, "a@example.com"), HASH.to_owned()]
    );
    assert!(user_data.hashes(Field::Phone).is_empty());
    assert!(user_data.hashes(Field::FirstName).is_empty());
    assert_eq!(
        serde_json::to_value(&user_data).unwrap(),
        json!({"em": [h(Field::Email, "a@example.com"), HASH]})
    );
    let text = format!("{user_data:?}");
    assert!(
        !text.contains("Example.com") && !text.contains("a@example.com"),
        "{text}"
    );
}

#[test]
fn unhashed_setters() {
    let ignored = UserData::new()
        .client_ip(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
        .client_ip(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
    assert_eq!(ignored.ip_address(), None);
    let v6 = UserData::new().client_ip("2001:0db8:0000:0000:0000:0000:0000:0001".parse().unwrap());
    assert_eq!(v6.ip_address(), Some("2001:db8::1"));
    let ua = UserData::new().client_user_agent("Mozilla/5.0");
    assert_eq!(ua.user_agent(), Some("Mozilla/5.0"));
}

#[test]
fn fbp_and_fbc_setters() {
    let valid_values = UserData::new().fbp(FBP).fbc("fb.1.123.abc.AQYBAQAA");
    assert_eq!(valid_values.browser_id(), Some(FBP));
    assert_eq!(valid_values.click_id(), Some("fb.1.123.abc.AQYBAQAA"));

    let kept = valid_values.clone().fbp("fb.1.123").fbc("fb.1.123.abc.aaaaaaaa");
    assert_eq!(
        kept, valid_values,
        "an invalid value is ignored and does not clear a valid one"
    );

    let invalid = UserData::new().fbp("fb.x.1.2").fbc("xx.1.123.abc");
    assert_eq!(invalid.browser_id(), None);
    assert_eq!(invalid.click_id(), None);
}

#[test]
fn cookies_setter() {
    let cookies = MetaCookies {
        fbp: Some(FBP.into()),
        fbc: Some(FBC.into()),
    };
    let user_data = UserData::new().cookies(&cookies);
    assert_eq!(user_data.browser_id(), Some(FBP));
    assert_eq!(user_data.click_id(), Some(FBC));

    let invalid = MetaCookies {
        fbp: Some("fb.1.123.".into()),
        fbc: Some("fb.1.123.abc.zz".into()),
    };
    let user_data = UserData::new().cookies(&invalid);
    assert_eq!(user_data.browser_id(), None);
    assert_eq!(user_data.click_id(), None);

    let partial = MetaCookies {
        fbp: None,
        fbc: Some(FBC.into()),
    };
    let user_data = UserData::new().fbp(FBP).cookies(&partial);
    assert_eq!(user_data.browser_id(), Some(FBP));
    assert_eq!(user_data.click_id(), Some(FBC));

    assert_eq!(UserData::new().cookies(&MetaCookies::default()), UserData::new());
    let json = serde_json::to_string(&cookies).unwrap();
    assert_eq!(serde_json::from_str::<MetaCookies>(&json).unwrap(), cookies);
}

#[test]
fn custom_data_is_empty() {
    assert!(CustomData::new().is_empty());
    assert!(!CustomData::new().property("a", 1).is_empty());
    assert!(!CustomData::new().num_items(0).is_empty());
    let mut custom = CustomData::new();
    custom.value = Some(f64::NAN);
    assert!(!custom.is_empty());
}

#[test]
fn a_value_that_cannot_be_normalised_is_logged_by_its_field_and_never_its_value() {
    let (capture, _guard) = Capture::start();
    let dropped_email = "Sentinel@Example";
    let dropped_phone = "Sentinel phone";
    assert_eq!(hash(Field::Email, dropped_email), None);
    assert_eq!(hash(Field::Phone, dropped_phone), None);
    let user = UserData::new().email(dropped_email).phone(dropped_phone);
    assert_eq!(user, UserData::new());
    capture.assert_holds_but_not("field=\"em\"", &["sentinel"]);
    capture.assert_holds_but_not("field=\"ph\"", &["sentinel"]);
    assert!(
        capture.text().lines().all(|line| line.starts_with("DEBUG")),
        "{}",
        capture.text()
    );
}
