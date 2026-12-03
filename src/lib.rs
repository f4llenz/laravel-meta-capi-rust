//! Meta Conversions API for Laravel Rust: server events, PII normalisation and hashing, `fbp` and
//! `fbc` capture, and queued delivery.

mod normalize;

pub use normalize::{Field, hash};
