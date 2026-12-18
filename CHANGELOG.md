# Changelog

All notable changes will be documented here.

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
