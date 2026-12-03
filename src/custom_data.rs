//! The `custom_data` of an event.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Business data of an event: value, currency, contents and custom properties.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct CustomData {
    /// The monetary value of the event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The ISO 4217 currency code of `value`, three lower-case letters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// The product IDs of the event.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub content_ids: Vec<String>,
    /// `product` or `product_group`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// The name of the page or product.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_name: Option<String>,
    /// The category of the page or product.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_category: Option<String>,
    /// The products of the event, with quantity and price.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contents: Vec<Content>,
    /// The number of items, for `InitiateCheckout`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_items: Option<u32>,
    /// The order ID of the transaction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    /// The search query, for `Search`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_string: Option<String>,
    /// The status of a registration, for `CompleteRegistration`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The predicted lifetime value of the customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub predicted_ltv: Option<f64>,
    /// `in_store`, `curbside` or `home_delivery`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_category: Option<String>,
    /// Custom properties, written beside the typed fields. A key must not be a typed field's name.
    #[serde(flatten)]
    pub properties: Map<String, Value>,
}

impl CustomData {
    /// Empty custom data.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the value and its currency, which is lower-cased.
    #[must_use]
    pub fn value(mut self, value: f64, currency: impl AsRef<str>) -> Self {
        self.value = Some(value);
        self.currency = Some(currency.as_ref().to_lowercase());
        self
    }

    /// Sets the product IDs.
    #[must_use]
    pub fn content_ids<I, S>(mut self, ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.content_ids = ids.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the content type: `product` or `product_group`.
    #[must_use]
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// Sets the name of the page or product.
    #[must_use]
    pub fn content_name(mut self, name: impl Into<String>) -> Self {
        self.content_name = Some(name.into());
        self
    }

    /// Adds a product to `contents`.
    #[must_use]
    pub fn content(mut self, content: Content) -> Self {
        self.contents.push(content);
        self
    }

    /// Sets the number of items.
    #[must_use]
    pub fn num_items(mut self, count: u32) -> Self {
        self.num_items = Some(count);
        self
    }

    /// Sets the order ID.
    #[must_use]
    pub fn order_id(mut self, id: impl Into<String>) -> Self {
        self.order_id = Some(id.into());
        self
    }

    /// Sets the search query.
    #[must_use]
    pub fn search_string(mut self, query: impl Into<String>) -> Self {
        self.search_string = Some(query.into());
        self
    }

    /// Adds a custom property.
    #[must_use]
    pub fn property(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.properties.insert(key.into(), value.into());
        self
    }

    /// Whether nothing is set, in which case the event leaves `custom_data` out.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// One product of an event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Content {
    /// The product ID.
    #[serde(default)]
    pub id: String,
    /// The number of this product.
    #[serde(default)]
    pub quantity: u32,
    /// The price of one item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_price: Option<f64>,
    /// `in_store`, `curbside` or `home_delivery`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_category: Option<String>,
}
