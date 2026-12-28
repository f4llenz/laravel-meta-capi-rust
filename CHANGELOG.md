# Changelog

All notable changes will be documented here.

## Unreleased

- Tests: a failed user data check names the case by its index and no longer prints the user data.

## 0.4.1 - 2026-12-27

- A queued job follows Meta's `Retry-After` header, in seconds or as a date, when it asks for a longer
  wait than the backoff. Each wait is limited to one hour. Before, the job ignored the
  header, so the four tries ended after about six minutes even when Meta asked for a longer wait. The
  errors that are retried, the four tries and the backoff without the header are unchanged.
- The worker counts an attempt that waits for `Retry-After` as released, not as failed and retried. The
  package logs a warning for it, and `EventsFailed` with `will_retry` is dispatched as before.
- Documentation: the README says plainly what a queued job does when the package was turned off, or
  the pixel ID changed, while it waited.

## 0.4.0 - 2026-12-27

- Requires `laravel-rust` 0.7.0 (was 0.4.0). No API change in this crate. Applications on
  `laravel-rust` 0.4 keep using 0.3.0.
- Fixed: Meta's rate-limit codes 32, 613 and 80000 to 80014 are transient whatever the HTTP status.
  On a status such as 400 or 403 they were permanent unless Meta also set `is_transient`, so the
  queued job failed at once instead of trying again.
- The access token is sent in the JSON request body, not in the URL query, where a proxy or an access
  log could record it. Update tests that match the request URL with `?access_token=`.
- Documentation: after `Error::Queue`, the request whose dispatch failed can be queued all the same.
- A plain `cargo test` passes on a fresh clone. The check against the shared vectors file runs only
  when `META_CAPI_SHARED_VECTORS` is set.

## 0.3.0 - 2026-12-18

- Requires `laravel-rust` 0.4.0 (was 0.2.0). No API change in this crate. Applications on
  `laravel-rust` 0.2 keep using 0.2.0.
- Cargo.lock moves the `laravel-rust` crates to 0.4.0, which brings `ulid` 3.0.0.
- Cargo.lock moves `serde_json` to 1.0.157 and `serde` to 1.0.230 for RUSTSEC-2026-0649,
  RUSTSEC-2026-0650, RUSTSEC-2026-0659 and the yanked `serde` 1.0.229.
- Documentation only: the README says which version to use on `laravel-rust` 0.1.6.

## 0.2.0 - 2026-12-04

- Same code as 0.1.2. The version number changes because 0.1.1 and 0.1.2 required
  `laravel-rust` 0.2 inside the 0.1 series, so `cargo update` could move an application on
  `laravel-rust` 0.1.6 to a version that does not compile with it. 0.1.1 and 0.1.2 are yanked.
- Use 0.1.0 with `laravel-rust` 0.1.6, and 0.2 with `laravel-rust` 0.2. From now on, a new
  `laravel-rust` minor version gives a new minor version of this crate.

## 0.1.2 - 2026-12-04

- Documentation only: the README starts with a short example and links the Go package.

## 0.1.1 - 2026-12-04

- Requires `laravel-rust` 0.2.0 (was 0.1.6). An application on `laravel-rust` 0.2 can now use
  this crate. No API change in this crate.
- Tests: the shared vectors gain 13 `fbclid` cookie cases (percent-encoding, a single decoding
  pass, the `Referer` forms that are read). The crate already passes them; no behaviour change.

## 0.1.0 - 2026-12-03

- First release, for `laravel-rust` 0.1.6. Adds `Event`, `UserData` and `CustomData` with Meta's
  normalisation and SHA-256 hashing, `MetaCapi` with `send` (queued, batched, retried) and `send_now`,
  the `_fbp` and `_fbc` capture middleware with `MetaCookies`, the `EventsSent` and `EventsFailed` delivery
  events, `MetaCapi::fake()` for tests, and the `meta-capi:test` command.
