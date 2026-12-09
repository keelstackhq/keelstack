# Changelog

All notable cross-cutting changes to keelstack (the monorepo root). The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

## 0.27.2 - 2026-12-09

- Rust template: rust-cache saves on main only, an honest CI budget text, timeouts on every release job, and `hoist apply` in the environment docs.
- hull: every hull test file now removes the temp dirs it makes (`mkTmp` helper; `renderCombo` and the action-pin renderer clean up).
- Bump the yanked `serde` 1.0.229 pin to 1.0.230 (workspace and rust-cli templates).

## 0.27.1 - 2026-12-08

- hull-rust: the `ci` job timeout is 15 minutes (was 10); a cold build after a Cargo.lock change plus the rust-cache save timed out.

## 0.27.0 - 2026-12-01
