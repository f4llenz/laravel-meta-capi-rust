#![doc = include_str!("../README.md")]

mod client;
mod command;
mod config;
mod cookies;
mod custom_data;
mod error;
mod event;
mod job;
mod normalize;
mod provider;
mod user_data;

pub use client::{MetaCapi, Response};
pub use config::{CookieMode, MetaCapiConfig};
pub use cookies::{CaptureMetaCookies, MetaCookies};
pub use custom_data::{Content, CustomData};
pub use error::{ApiError, Error, TransportError};
pub use event::{ActionSource, Event, InvalidEvent};
pub use job::{EventsFailed, EventsSent};
pub use normalize::{Field, hash};
pub use provider::MetaCapiServiceProvider;
pub use user_data::UserData;
