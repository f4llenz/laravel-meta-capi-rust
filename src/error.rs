//! What can go wrong when events are sent, and which failures are worth another attempt.

use std::fmt;

use crate::event::InvalidEvent;

/// Why events were not sent, or not all of them were received.
///
/// The `Display` text of every variant holds no user data, no access token and no free text from
/// Meta, so it is safe to log. It shows Meta's trace ID only when it has the form of one.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// An event fails a check Meta would reject it for.
    #[error("event {index} is invalid: {reason}")]
    Invalid {
        /// The position of the first invalid event.
        index: usize,
        /// The check it fails.
        reason: InvalidEvent,
    },
    /// More events than one request can carry.
    #[error("{len} events is more than one request can carry (1000)")]
    BatchTooLarge {
        /// The number of events given.
        len: usize,
    },
    /// The package is disabled, or has no pixel ID and access token.
    #[error("the Conversions API is disabled or has no pixel ID and access token")]
    Disabled,
    /// The events were queued for another pixel than the one now configured.
    #[error("the events were queued for another pixel than the one configured")]
    PixelChanged,
    /// Meta answered with a Graph API error.
    #[error("Meta rejected the request: {0}")]
    Api(ApiError),
    /// Meta answered with a status outside 2xx and no Graph API error.
    #[error("Meta answered with HTTP {status}")]
    Http {
        /// The HTTP status.
        status: u16,
    },
    /// No usable response arrived.
    #[error("the request to Meta failed: {0}")]
    Transport(TransportError),
    /// Meta received fewer events than were sent.
    #[error("Meta received {received} of {sent} events{}", trace_note(fbtrace_id.as_deref()))]
    NotReceived {
        /// The number of events sent.
        sent: usize,
        /// Meta's `events_received`.
        received: u64,
        /// Meta's trace ID.
        fbtrace_id: Option<String>,
    },
    /// Meta answered with a 2xx status, but its count of received events could not be read.
    #[error("Meta answered HTTP {status} without a readable events_received")]
    Unconfirmed {
        /// The HTTP status.
        status: u16,
    },
    /// Some events were handed to the queue, then a dispatch failed. The chunk that starts at
    /// `events[queued]` is the failed one. When the connection to the queue broke, it can be queued
    /// all the same. Later chunks were not attempted. On `sync` a chunk that ran and failed counts
    /// in `queued`.
    ///
    /// The text shows the job's own error when the job ran inline and failed (`sync`). It never
    /// shows the queue driver's text, which can repeat the job payload; read `error` for that.
    #[error("{}", queue_text(*queued, error))]
    Queue {
        /// The number of events whose job was handed to the queue.
        queued: usize,
        /// The dispatch error.
        error: laravel::Error,
    },
}

impl Error {
    /// Whether another attempt may succeed: a connect failure or timeout, a Graph error Meta marks
    /// as transient or whose code means "retry after waiting", HTTP 408, 429 or 5xx, or a 2xx
    /// with `events_received: 0`. Every other error is permanent.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Transport(kind) => matches!(kind, TransportError::Connect | TransportError::Timeout),
            Self::NotReceived { received, .. } => *received == 0,
            Self::Api(error) => {
                error.is_transient
                    || match error.code {
                        // Meta's error table says "Wait and retry the operation" for these.
                        1 | 2 | 4 | 17 | 341 | 368 => true,
                        // The other rate limits. Meta documents some codes of the 80000 family.
                        32 | 613 | 80_000..=80_014 => true,
                        3 | 10 | 100 | 190 | 200..=299 | 803 => false,
                        _ => is_transient_status(error.status),
                    }
            }
            Self::Http { status } => is_transient_status(*status),
            _ => false,
        }
    }
}

fn is_transient_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}

/// ` (fbtrace_id <id>)` when `id` matches `^[A-Za-z0-9_-]{1,64}$`, else nothing: Meta's trace ID
/// is free text, so other values stay in the fields only.
/// The text of [`Error::Queue`]: the job's own error when there is one, else fixed text.
fn queue_text(queued: usize, error: &laravel::Error) -> String {
    match error.downcast_ref::<Error>() {
        Some(job_error) => format!("{queued} events were handed to the queue, then a job failed: {job_error}"),
        None => format!("{queued} events were handed to the queue, then a dispatch failed"),
    }
}

pub(crate) fn trace_note(id: Option<&str>) -> String {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    id.filter(|id| (1..=64).contains(&id.len()) && id.bytes().all(allowed))
        .map(|id| format!(" (fbtrace_id {id})"))
        .unwrap_or_default()
}

/// Why no usable response arrived. It never holds the client error's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransportError {
    /// The connection could not be made, or broke before a status arrived.
    #[error("could not connect")]
    Connect,
    /// No status arrived in time.
    #[error("timed out")]
    Timeout,
    /// The request was refused before it was sent.
    #[error("the request could not be sent")]
    Other,
}

/// The `error` object of a Graph API error response.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApiError {
    /// The HTTP status.
    pub status: u16,
    /// Meta's error code.
    pub code: i64,
    /// Meta's `error_subcode`.
    pub subcode: Option<i64>,
    /// Meta's error `type`.
    pub kind: Option<String>,
    /// Meta's trace ID.
    pub fbtrace_id: Option<String>,
    /// Meta's `is_transient`.
    pub is_transient: bool,
    /// Meta's message. It can repeat request fields, so `Display` and `Debug` leave it out.
    pub message: String,
}

/// The status and the numeric codes, and the trace ID when it has the form of one. `type` and
/// `message` are free text, so they stay in the fields.
impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HTTP {}, code {}", self.status, self.code)?;
        if let Some(subcode) = self.subcode {
            write!(f, ", subcode {subcode}")?;
        }
        f.write_str(&trace_note(self.fbtrace_id.as_deref()))
    }
}

impl fmt::Debug for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiError")
            .field("status", &self.status)
            .field("code", &self.code)
            .field("subcode", &self.subcode)
            .field("kind", &self.kind)
            .field("fbtrace_id", &self.fbtrace_id)
            .field("is_transient", &self.is_transient)
            .field("message", &"[redacted]")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_text_leaves_out_the_driver_text() {
        let error = Error::Queue {
            queued: 3,
            error: laravel::Error::msg("insert failed for row with SentinelUserAgent/1.0"),
        };
        assert_eq!(
            error.to_string(),
            "3 events were handed to the queue, then a dispatch failed"
        );
    }

    #[test]
    fn queue_text_shows_the_job_error() {
        let error = Error::Queue {
            queued: 0,
            error: laravel::Error::from(Error::Unconfirmed { status: 200 }),
        };
        assert_eq!(
            error.to_string(),
            "0 events were handed to the queue, then a job failed: Meta answered HTTP 200 without a readable events_received"
        );
    }
}
