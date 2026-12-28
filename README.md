# Laravel Meta Conversions API for Rust

[![Latest version](https://img.shields.io/crates/v/laravel-meta-capi-rust?style=flat-square)](https://crates.io/crates/laravel-meta-capi-rust)
[![Tests](https://img.shields.io/github/actions/workflow/status/f4llenz/laravel-meta-capi-rust/ci.yml?branch=main&label=tests&style=flat-square)](https://github.com/f4llenz/laravel-meta-capi-rust/actions/workflows/ci.yml)
[![Documentation](https://docs.rs/laravel-meta-capi-rust/badge.svg)](https://docs.rs/laravel-meta-capi-rust)

Send server events to Meta's Conversions API from a [Laravel Rust](https://laravel.com/rust)
application. The package gives you typed events, hashes customer data as you set it, captures the
`_fbp` and `_fbc` cookies, and delivers events through the queue with retries. A fake service
makes your tests simple.

This is a v0 release, and so is Laravel Rust: the API can change before v1.0. For Laravel Go, see
[laravel-meta-capi-go](https://github.com/f4llenz/laravel-meta-capi-go). Both packages pass the
same normalisation test vectors.

A purchase, queued from a handler:

```rust
use laravel::prelude::*;
use laravel_meta_capi::{CustomData, Event, Error, MetaCapi, UserData};

pub async fn purchased(capi: &MetaCapi, request: &Request, event_id: &str) -> Result<(), Error> {
    let event = Event::new("Purchase")
        .event_id(event_id) // the ID the Pixel sent for the same purchase
        .user_data(UserData::new().email("ann@example.org"))
        .custom_data(CustomData::new().value(49.90, "USD"))
        .for_request(request);
    capi.send([event]).await
}
```

[Installation](#installation) · [Settings](#settings) · [Sending an event](#sending-an-event) ·
[Deduplication with the Pixel](#deduplication-with-the-pixel) · [User data](#user-data) ·
[Cookies and consent](#cookies-and-consent) · [Queue and retries](#queue-and-retries) ·
[Delivery events](#delivery-events) · [Testing](#testing) · [The test command](#the-test-command) ·
[Differences from Meta's doc page](#differences-from-metas-doc-page) ·
[Differences from the PHP packages](#differences-from-the-php-packages) · [Stored data](#what-the-queue-stores)

## Installation

Requires Rust 1.99 or newer. Built and tested with `laravel-rust` 0.7.0.

```sh
cargo add laravel-meta-capi-rust
```

Each version of this package works with one minor version of the framework:

| `laravel-rust` | This package |
| --- | --- |
| 0.7 | 0.4: `cargo add laravel-meta-capi-rust@0.4` |
| 0.4 | 0.3: `cargo add laravel-meta-capi-rust@0.3` |
| 0.2 | 0.2: `cargo add laravel-meta-capi-rust@0.2` |
| 0.1.6 | 0.1: `cargo add laravel-meta-capi-rust@0.1` |

No version works with `laravel-rust` 0.3, 0.5 or 0.6.

The library name is `laravel_meta_capi`. Register the service provider in `src/app.rs`:

```rust,no_run
use laravel::prelude::*;
use laravel_meta_capi::MetaCapiServiceProvider;

Application::configure().with_providers(|providers| {
    providers.add(MetaCapiServiceProvider);
});
```

Then set the pixel ID and the access token in `.env`:

```sh
META_CAPI_PIXEL_ID=123456789012345
META_CAPI_ACCESS_TOKEN=your-access-token
```

Without both values the package is off. `send` still checks every event, but it sends nothing,
and `send_now` returns `Error::Disabled`. Local and test environments need no extra settings.

## Settings

| Variable | Default | What it does |
| --- | --- | --- |
| `META_CAPI_PIXEL_ID` | not set | The pixel (dataset) ID. Digits only. |
| `META_CAPI_ACCESS_TOKEN` | not set | The Conversions API access token. It is sent in the request body, not in the URL. |
| `META_CAPI_ENABLED` | not set | Not set: the package is on when the pixel ID and the token are both set. `true` with one of them missing stops the application at boot. `false` turns it off. |
| `META_CAPI_API_VERSION` | `v27.0` | The Graph API version, in the form `v27.0`. |
| `META_CAPI_TEST_EVENT_CODE` | not set | A test event code from Events Manager. It is added to every request. Meta says that events sent with `test_event_code` "are not dropped. They flow into Events Manager and are used for targeting and ads measurement purposes." The application logs a warning when it boots in production with this set. |
| `META_CAPI_BASE_URL` | `https://graph.facebook.com` | The Graph API origin. Only `https`, or `http` on `localhost` or a loopback address. No path, query, fragment or user name. |
| `META_CAPI_QUEUE_CONNECTION` | not set | The queue connection for delivery jobs. Not set: the application's default. |
| `META_CAPI_QUEUE` | not set | The queue for delivery jobs. Not set: the connection's default. |
| `META_CAPI_BATCH_SIZE` | `1000` | The most events in one queued request, 1 to 1000. |
| `META_CAPI_COOKIES` | `read` | What the cookie middleware does: `off`, `read` or `write`. See [Cookies and consent](#cookies-and-consent). |
| `META_CAPI_COOKIE_DOMAIN` | not set | The `Domain` of the cookies the middleware writes. It also sets the subdomain index in every `fbp` and `fbc` value the middleware makes, in `read` mode too. A leading dot is ignored. Not set: the registrable domain of the request host. |

A value that fails these checks stops the application at boot. The message names the variable
and never repeats the value.

## Sending an event

Take `MetaCapi` as `Inject<MetaCapi>` in a handler, a job or a command. Build an `Event` and
call `send`:

```rust
use laravel::prelude::*;
use laravel_meta_capi::{CustomData, Event, MetaCapi, UserData};

/// An order your application has stored.
pub struct Order {
    pub id: u64,
    pub email: String,
    /// With the country code, such as `+16505550100`.
    pub phone: String,
    pub total: f64,
}

pub async fn track_purchase(capi: &MetaCapi, request: &Request, order: &Order) {
    let event = Event::new("Purchase")
        .event_id(format!("order-{}", order.id))
        .user_data(UserData::new().email(&order.email).phone(&order.phone).country("us"))
        .custom_data(CustomData::new().value(order.total, "USD").order_id(order.id.to_string()))
        .for_request(request);

    // The order is stored. A tracking problem must not fail the customer's request.
    if let Err(error) = capi.send([event]).await {
        tracing::warn!(%error, "the purchase event was not sent");
    }
}
```

Call it after you store the order, for example `track_purchase(&capi, &request, &order).await`.

The example logs the error and continues. `send` can fail because of what the visitor's request
holds, not only because of a mistake in your code. A request without a `User-Agent` gives
`MissingUserAgent`, and customer data that is all dropped gives `WeakUserData`. On the `sync`
queue connection `send` also returns Meta's own errors. With `?`, each of these would answer the
customer with a 500 after the order is stored. The error's text holds no customer data.

`Event::for_request` fills what the request knows and the event does not have yet: the URL
without its query string, the `Referer` without its query, fragment and user name, the client IP
address, the user agent, and `fbp` and `fbc`. Values you set yourself are kept.

`send` checks every event before it queues anything. It returns `Error::Invalid` with the index
of the first bad event. The checks are:

- The event name and the event ID are not blank.
- `event_time` is at most 7 days old (62 days for `ActionSource::PhysicalStore`).
- A website event has a source URL and a user agent.
- The user data is not weak. For example, a city and a country alone are not enough for Meta to
  match a person.
- A `Purchase` event has a value and a currency.
- Numbers are finite, the currency has three letters, `LDU` has its country (and its state when
  there is no client IP address), and no custom property has the name of a typed field.

`send` returns as soon as the events are queued. `send_now` posts up to 1,000 events in one
request and returns Meta's `Response`. `Error::is_transient` tells you whether another attempt
can help.

## Deduplication with the Pixel

When the browser Pixel and the server send the same event, give both the same event name and the
same event ID. Meta then counts the event once. In the browser:

```js
fbq('track', 'Purchase', { value: 49.90, currency: 'USD' }, { eventID: 'order-1042' });
```

`Event::new` sets a new UUID v7 as the event ID. If you keep it, pass `event.event_id` to the
page. An ID from your own record, such as `order-1042`, is easier, because the page can build it
too.

The limits:

- Meta deduplicates only within 48 hours. A repeat after that is counted again.
- Meta's deduplication page says that server-only events may not be deduplicated at all.

### At-least-once delivery

Delivery is at least once. A retry, a worker that stops during a request, and `queue:retry` all
send the stored events again, with the same event ID and the same time. So can the `database`
queue: when the connection drops while a job is stored, the framework stores it again. Meta can count such a
repeat twice: after 48 hours, or for server-only events.

If you send an event again yourself, use the same event name, event ID, `event_time` and pixel.
Derive the event ID from your record (`order-{id}`). Do not depend on the ID that `Event::new`
makes, because a new `Event` gets a new one.

## User data

`UserData` normalises and hashes the customer fields when you set them, with SHA-256: email,
phone, names, city, state, zip, country, date of birth, gender and external ID. For these fields
it holds only the hash, also after it is read back from the queue. The exception is a value that
already looks like a hash (see below). A value that cannot be normalised is left out, and the
event is still sent.

```rust
use laravel_meta_capi::{Field, UserData, hash};

let user = UserData::new()
    .email(" Person@Example.COM ")
    .phone("+1 (650) 555-0100")
    .country("United States");

assert_eq!(user.hashes(Field::Email), [hash(Field::Email, "person@example.com").unwrap()]);
assert_eq!(user.hashes(Field::Phone), [hash(Field::Phone, "16505550100").unwrap()]);
assert_eq!(user.hashes(Field::Country), [hash(Field::Country, "us").unwrap()]);
```

Each setter call adds one value. A value that gives the same hash as an earlier one is kept once.

A value that already looks like a hash is not hashed again:

- 64 or 32 hexadecimal characters, after spaces are trimmed. It is sent in lower case.
- Such a value followed by a dot and an appendix, after spaces are trimmed. The value is split at
  its last dot. The appendix is one of the parameter builder's codes `AQ`, `Ag`, `Aw`, `BA`, `BQ`
  and `Bg`, or any eight characters (Unicode code points). It is sent unchanged.

So a 32-character hexadecimal ID is sent and queued as it is, also with a dot and eight more
characters after it. Examples are a UUID without hyphens as `external_id`, and the same UUID
followed by `.20261203`. Hash such an ID yourself with SHA-256 before you pass it.
`hash(Field::ExternalId, ..)` does not hash it either. To apply your own normalisation, hash the
value first and pass the hash.

The client IP address, the user agent, `fbp` and `fbc` are not hashed, as Meta asks.

**Phone numbers.** Pass the number with its country code, in E.164 form or as digits. The package
keeps the digits and removes leading zeros. It cannot add a country code: `(650) 555-1212` is sent
as `6505551212`, and Meta will not match it. If your application stores national numbers, convert
them to E.164 first, for example with a phone library such as `laravel-phone-rust`.

**States and countries.** Use two-letter codes. A full name is sent only when it is in Meta's
table. Other names are left out (for example `Bayern` or `UAE`).

### Differences from Meta's doc page

The normalisation follows Meta's parameter builder library, through a shared set of test vectors.
In some places Meta's documentation page gives another result. The package follows the vectors.
The cases are in `tests/fixtures/normalization-vectors.json` in the repository.

| Field | Meta's doc page | This package | Cases |
| --- | --- | --- | --- |
| `zp` | "No spaces": `M1 1AE` gives `m11ae` | Inner spaces are kept: `m1 1ae` | `zp-07` to `zp-10` |
| `ct` | Special characters can be sent as UTF-8: `São Paulo` gives `sãopaulo` | Letters outside ASCII are removed: `sopaulo`; `北京` is left out | `ct-08` to `ct-10` |
| `st` | A lower-case name outside the US (`ontario`); the linked CSV keeps `california` | Names in the table become codes: `on`, `ca` | `st-03`, `st-04`, `st-08` |
| `st`, `country` | A name that the tables lack is sent by its rule (`bayern`, `dc`, `ae`, `nl`, `at`) | Left out; send the two-letter code | `st-11`, `st-12`, `country-10`, `country-12`, `country-13` |
| `country` | The linked CSV keeps `unitedstates` | `us` | `country-03` |
| `ph` | The example adds the country code: `(650)555-1212` gives `16505551212` | No country code is added: `6505551212` | `ph-08` |
| `db` | Year 1900 to the current year, month 01 to 12, day 01 to 31, written `YYYYMMDD` | Year 1800 to the current UTC year + 1; a single group of eight digits is sent as it is, without a calendar check (`15011990`) | `db-11` |

## Cookies and consent

The Pixel stores a browser ID in the `_fbp` cookie and a click ID in the `_fbc` cookie. Meta
matches events better when the server sends them too.

The service provider adds a middleware to the `web` group. It reads `_fbp`, `_fbc` and the
`fbclid` query parameter. Take `MetaCookies` as a handler argument to get the values:

```rust
use laravel_meta_capi::MetaCookies;

pub async fn landing(cookies: MetaCookies) -> String {
    format!("browser ID: {:?}", cookies.fbp)
}
```

`Event::for_request` reads the same values. To send an event later from a job, store
`MetaCookies` with your record (it implements `Serialize`), together with the IP address and the
user agent. Then set them with `UserData::cookies`, `client_ip` and `client_user_agent`.

`META_CAPI_COOKIES` sets what the middleware does:

- `read` (the default) reads the cookies and `fbclid`. It never sets a cookie. With the Pixel on
  the page this is enough, because the Pixel writes both cookies.
- `write` also sets `_fbc` from a new `fbclid`, and creates `_fbp` when it is missing. The cookies
  last 90 days, on the registrable domain of the host (for example `example.co.uk` for
  `shop.example.co.uk`).
- `off` adds no middleware.

`_fbp` is a tracking cookie. In `write` mode, set cookies only for visitors who gave consent.
Replace the middleware in `with_middleware` with one that has a consent check:

```rust,no_run
use laravel::prelude::*;
use laravel_meta_capi::{CaptureMetaCookies, MetaCapiServiceProvider};

Application::configure()
    .with_providers(|providers| {
        providers.add(MetaCapiServiceProvider);
    })
    .with_middleware(|middleware, _| {
        // The check runs before `EncryptCookies`, so it sees only plain cookies.
        middleware.replace(
            CaptureMetaCookies::new().when(|request| request.cookie("consent").as_deref() == Some("yes")),
        );
    });
```

The check decides only whether cookies are set. The middleware still reads `fbclid`, `_fbp` and
`_fbc`, and `for_request` still sends them. To leave out these identifiers for a visitor without
consent, do not call `for_request` or `UserData::cookies` for that visitor. The event and any
customer data you add are still sent. To send no event for that visitor, do not call `send` or
`send_now`.

The check needs a plaintext consent signal. Use a cookie that the consent banner's script sets in
the browser, or a cookie your application sets and lists in `EncryptCookies::except`. A cookie
that an ordinary `web` handler sets is encrypted, and this check never matches it.

### Without the middleware

The `web` group's `EncryptCookies` drops every cookie it cannot decrypt, and the Pixel's cookies
are plain. So a `web` handler's `request.cookie("_fbp")` is `None`. The middleware runs before
`EncryptCookies`, which is why it sees them.

If you remove the middleware (`middleware.remove::<CaptureMetaCookies>()`), `MetaCookies` is empty
on `web` routes. To read the plain cookies there, exclude them from encryption:

```rust,no_run
use laravel::cookie::EncryptCookies;
use laravel::prelude::*;
use laravel_meta_capi::CaptureMetaCookies;

Application::configure().with_middleware(|middleware, _| {
    middleware.remove::<CaptureMetaCookies>();
    middleware.replace(EncryptCookies::except(["_fbp", "_fbc"]));
});
```

The middleware is not on `api` routes. To add it there, use
`middleware.api(|api| { api.prepend(CaptureMetaCookies::new()); })`.

## Queue and retries

`send` splits the events into requests of at most `META_CAPI_BATCH_SIZE` events and queues one job
for each. A job that fails with a transient error is tried again after 10 seconds, 1 minute and 5
minutes: four tries in all. When Meta's answer has a `Retry-After` header, in seconds or as a date,
that asks for a longer wait, the job waits that long, but at most one hour. A missing, invalid or
shorter value changes nothing. Errors that are not transient fail the job at once.
`Error::is_transient` decides:

- A 2xx answer with `events_received: 0` is transient.
- A 2xx answer that counts more than 0 but fewer events than were sent, or that has no readable
  count, is permanent. Meta may have stored part of the batch already, so it is not sent again.
- A Graph error that Meta marks with `is_transient` is transient.
- Otherwise the Graph error code decides, whatever the status:

  | Code | Meaning | Outcome |
  | --- | --- | --- |
  | 1, 2 | Meta is down or has an unknown fault | transient |
  | 4, 17, 32, 341, 613, 80000 to 80014 | a rate limit | transient |
  | 368 | temporarily blocked for a policy violation | transient: Meta's documentation says "Wait and retry the operation" |
  | 3, 10, 200 to 299 | a missing permission or capability | permanent |
  | 100, 803 | a bad parameter or an unknown object | permanent |
  | 190 | a bad or expired access token | permanent |

- For any other code, the status decides: HTTP 408, 429 and 5xx are transient.
- A timeout or a connection failure is transient. A request that could not be sent is permanent.

Without `Retry-After`, the waits between the four tries add up to about six minutes; with it, to three
hours at most. A rate limit or a block can last longer. The job then fails. If your application stores
failed jobs, run `queue:retry` with the job's ID when Meta accepts requests again, and before the events
are too old for Meta.

Deferred delivery and retries need an asynchronous queue connection, such as `database` or
`redis`, and a running worker (`queue:work`). On the `sync` connection, the default in tests, each
job runs once inside `send`. It is never retried, and its failure is returned as `Error::Queue`.

If a dispatch fails, `send` stops and returns `Error::Queue { queued, .. }`. The events before
`queued` were handed to the queue. The next request, of up to `META_CAPI_BATCH_SIZE` events, is the
one whose dispatch failed. When the connection to the queue broke, it can be queued all the same, so
sending its events again can deliver them twice. The events after it were not attempted. On `sync`, a
request that ran and failed counts in `queued`.

Inside a database transaction, the framework holds each dispatch until the transaction commits.
So `send` returns `Ok` before anything is queued, also on the `sync` connection. A dispatch that
cannot be prepared, for example one to an unknown queue connection, still returns `Error::Queue`
at once. If a push then
fails, the commit returns the framework's `AfterCommitError` with the push error as its cause, and
without a count. The jobs before the failed one can be queued already, and the jobs after it are
not. Do not send all the events again blindly: Meta can count the queued ones twice.

On SQS a message holds at most 1 MiB, and 1,000 events can be larger. Lower
`META_CAPI_BATCH_SIZE`, or set `SQS_OVERFLOW_ENABLED=true` to use the framework's overflow store.

A job can wait while the settings change. If the package is off when the job runs (`META_CAPI_ENABLED`
is `false`, or it is not set and the pixel ID or the token is missing), the job sends nothing, reports
its events with `EventsFailed` and is deleted from the queue. If the configured pixel ID is not the one
the events were queued for, the job fails without sending them.

Otherwise the job first removes events that are now too old for Meta and reports them. Each
attempt does this again, so a job that is retried reports the same old events once per attempt.

## Delivery events

After each attempt the job dispatches `EventsSent` or `EventsFailed`. An attempt that removed
events as too old also dispatches `EventsFailed` for those events, so a mixed batch gets both.
Use them to record the delivery status of an order:

- `EventsSent`: Meta accepted the events. It has `event_ids`, `events_received` and `fbtrace_id`.
- `EventsFailed`: the attempt failed. It has `event_ids`, `error` (text without customer data)
  and `will_retry`. After a short receipt (Meta received some events, not all), Meta does not say
  which ones, so `event_ids` holds the whole batch, also the events Meta accepted.

```rust,no_run
use laravel::event::Event as Listened;
use laravel::prelude::*;
use laravel_meta_capi::{EventsFailed, EventsSent};

Application::configure().with_events(|events, _| {
    events.listen(async |sent: Listened<EventsSent>| {
        tracing::info!(ids = ?sent.event_ids, "Meta received the events");
    });
    events.listen(async |failed: Listened<EventsFailed>| {
        if !failed.will_retry {
            tracing::warn!(ids = ?failed.event_ids, error = %failed.error, "the events were not delivered");
        }
    });
});
```

A listener cannot change how the job ends. If it returns an error, panics or takes longer than
five seconds, the job logs a warning and continues. So a slow status write cannot make the job
send the events a second time.

## Testing

Swap in the fake. It runs the same checks as the live service, records the events and sends
nothing. Your tests need no queue fake and no HTTP fake.

```rust,no_run
use laravel::testing::prelude::*;
use laravel_meta_capi::{Event, Field, MetaCapi, UserData, hash};

#[laravel::test]
async fn the_signup_is_tracked(app: Application) {
    let meta = app.swap(MetaCapi::fake());

    let capi = app.resolve::<MetaCapi>().await;
    let event = Event::new("CompleteRegistration")
        .event_source_url("https://shop.example.com/register")
        .user_data(UserData::new().email("person@example.com").client_user_agent("Mozilla/5.0"));
    capi.send([event]).await.unwrap();

    meta.assert_sent_count(1);
    meta.assert_sent(|event| {
        event.user_data.hashes(Field::Email) == [hash(Field::Email, "person@example.com").unwrap()]
    });
}
```

In a real test, the code under test is usually a route: call it with `app.post(..)` and then
assert on `meta`. The fake has `sent`, `assert_sent`, `assert_not_sent`, `assert_sent_count` and
`assert_nothing_sent`. Compare hashed fields with `hash`, because `UserData` holds only hashes.

## The test command

`meta-capi:test` sends one test event to Meta and prints the answer. It is a quick check of a new
token. The event is a real event on the configured pixel. Meta says that events sent with
`test_event_code` "are not dropped. They flow into Events Manager and are used for targeting and
ads measurement purposes."

```sh
laravel meta-capi:test --code TEST12345
```

The code comes from Events Manager. Without `--code` the command uses
`META_CAPI_TEST_EVENT_CODE`. It refuses to run without a code that is not blank, and when the
package is off. The event is a `TestEvent` with the action source `system_generated` and a fixed
external ID; it holds no customer data. The command prints the pixel ID, the API version,
`events_received` and `fbtrace_id` (when it has the form of one), or the error. It never prints the token. The `--code` value
applies only to this one request.

## Differences from the PHP packages

Compared with Meta's PHP business SDK, Meta's parameter builder library and
`esign/laravel-conversions-api`:

| PHP | This package |
| --- | --- |
| `UserData` holds raw values, and hashes them when the request is built. A queued PHP job carries raw customer data. | Customer fields are hashed when they are set, and the queue holds only the hash. A value that already looks like a hash is kept as given (see [User data](#user-data)). |
| Hashes and cookies that the library creates carry an appendix (`<hash>.AQ…`). | Values the package creates have no appendix. A value that arrives with one is passed on unchanged. |
| An unknown state or country name is cut to its first two letters (`Bayern` gives `ba`), and a name inside the text matches (`Oregon State` gives `or`). | Left out. Only two letters or an exact table name are sent. |
| PHP's `FILTER_VALIDATE_EMAIL` decides what an email is. | An ASCII pattern: `tést@example.com` and a domain that is not punycode are left out. |
| The older normaliser throws on a bad email, country or currency. | The value is left out, and the event is still sent. |
| `esign/laravel-conversions-api` posts in the web request. No queue, no retries, no error classes. | A queued job with retries and transient or permanent errors; `send_now` for inline use. |
| `esign/laravel-conversions-api` reads `_fbp`, `_fbc`, the IP address and the user agent from the request by default. | `Event::for_request` fills them when you call it; the cookies come from the middleware. |
| `esign/laravel-conversions-api` has Blade components for the Pixel script. | Not included. Pass `event.event_id` to your own Pixel call. |
| No test double. | `MetaCapi::fake()` with assertions. |
| The parameter builder sets cookies whenever it runs. | `read` by default; `write` with an optional consent check. |
| The cookie domain comes from a resolver that the caller supplies, or else the host without its first label. | The public suffix list, always; `META_CAPI_COOKIE_DOMAIN` overrides it. |
| Any `fbclid` that is not empty is used. | Only `A-Z a-z 0-9 _ -`, up to 1,000 characters. |
| `event_source_url` is the full request URL. | The URL without its query string; the referrer too. |
| The client IP address is chosen among several headers. | `request.ip()`, which follows the application's trusted proxies. |
| The pixel ID and the token are passed with each call. | One pixel, from the settings. |

## What the queue stores

A queued job holds its events. The `jobs` table, and the `failed_jobs` table after a job fails,
keep these values unhashed for each event:

- the pixel ID, the event name, the event ID and the event time;
- the source URL and the referrer (without query strings when `for_request` filled them);
- the client IP address and the user agent;
- `fbp` and `fbc`;
- everything in the custom data, including search strings and custom properties;
- a customer field given a value that already looks like a hash, such as a UUID without hyphens
  as `external_id`, alone or with a dot and eight more characters (see [User data](#user-data)).

Other customer fields hold only their hash. URLs and custom properties that you set yourself must
be safe to store.

Errors, logs and `EventsFailed` never hold the access token or Meta's free text. They show the
status, the numeric codes, and Meta's trace ID when it has the form of one (letters, digits, `_`
and `-`, up to 64 characters). Meta's text stays in `ApiError::message`, `ApiError::kind`, the
`fbtrace_id` fields and `Response::messages` for your own use.

## Contributing

See [CONTRIBUTING](https://github.com/f4llenz/laravel-meta-capi-rust/blob/main/CONTRIBUTING.md).
To report a vulnerability, see
[SECURITY](https://github.com/f4llenz/laravel-meta-capi-rust/blob/main/SECURITY.md).

## Changelog

See [CHANGELOG](https://github.com/f4llenz/laravel-meta-capi-rust/blob/main/CHANGELOG.md).

## Credits

- Meta's [parameter builder library](https://github.com/facebook/capi-param-builder) defines the
  normalisation rules, and holds the state, country and gender tables.
- The [`psl`](https://crates.io/crates/psl) crate holds the public suffix list.

## License

The package's own code is under the MIT licence. See
[LICENSE.md](https://github.com/f4llenz/laravel-meta-capi-rust/blob/main/LICENSE.md).

`src/normalize/tables.rs` holds tables copied from Meta's parameter builder library, under Meta's
licence. See
[THIRD-PARTY-NOTICES](https://github.com/f4llenz/laravel-meta-capi-rust/blob/main/THIRD-PARTY-NOTICES).
