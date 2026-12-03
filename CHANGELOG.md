# Changelog

All notable changes will be documented here.

## Unreleased

## 0.1.0 - 2026-12-03

- First release, for `laravel-rust` 0.1.6. Adds `Event`, `UserData` and `CustomData` with Meta's
  normalisation and SHA-256 hashing, `MetaCapi` with `send` (queued, batched, retried) and `send_now`,
  the `_fbp` and `_fbc` capture middleware with `MetaCookies`, the `EventsSent` and `EventsFailed` delivery
  events, `MetaCapi::fake()` for tests, and the `meta-capi:test` command.
