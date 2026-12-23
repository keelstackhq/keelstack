# Changelog

All notable cross-cutting changes to keelstack (the monorepo root). The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

## 0.30.0 - 2026-12-23

- hull: `coordination` piece (D-035): multi-agent coordination over GitHub issues — `COORDINATION.md`, `.github/labels.json` + `scripts/coordination.mjs labels|check`, issue forms; concept and upkeep in `docs/multi-agent.md`.
- hull: `coordination` piece (D-035): agents claim issues and files through git before they start (`scripts/claims.mjs list|check|take|release`, `COORDINATION.md` section 9, standing areas in `docs/coordination/areas.json`).
- hull: `coordination` piece: a late push no longer revives a claim that another agent took over (`Claim-Ends`), and `claims.mjs` reads standing areas and shared branches from origin instead of a possibly old work branch.

## 0.29.0 - 2026-12-18

- hoist: opt-in proxied (orange-cloud) DNS for a Fly origin (`proxied = true` with `targets = "fly"`: proxied A/AAAA, the `_acme-challenge` CNAME from `fly certs show`, and an origin-lock Transform Rule from `origin_lock_header` / `origin_lock_env`, value from env never printed); `[cloudflare.r2]` CORS (`cors_origins`, `cors_methods`, `cors_headers`, `cors_max_age`, bucket without retention allowed); `[[postgres]]` in system.toml with a read-only `system check --live` of Fly Managed Postgres cluster, databases, roles and secret names.
- hull: `rust-service`, `postgres` and `fly` pieces for the pnpm template (axum service next to `preact-app`, sqlx migrations with a database per test and a CI Postgres service container, Fly production/staging config deployed without a token in GitHub), plus the `service` combo.
- hull: `expo-app` piece (Expo SDK 58 / React Native 0.88 with Expo Router, jest-expo tests, a CI check for a single react-native version and framework-free shared packages, local-only native builds with sops-provided signing) and the `mobile` combo.
- hull: every template pin moved to its newest stable version (Rust 1.100.1, cargo-nextest 0.9.154, cargo-deny 0.22.3, vite-plus 1.10.0 with its own `vite-plus-core` build, Storybook 11, Hono 5, GitHub Actions, CircleCI downloads re-checksummed, Postgres 19); Node 24 and `@types/node` 24 stay (LTS runtime); new `hull/scripts/check-pins.mjs` and the weekly `hull-pins` workflow fail when a pin falls behind, with dated holds in `hull/scripts/pins-allow.json`.
- hull: `specs` piece for spec-driven feature parity across web, mobile and desktop (one spec per feature with Gherkin acceptance criteria, tests tagged with AC ids, JUnit-based `scripts/spec-parity.mjs check|matrix|drift`, OpenAPI/AsyncAPI drift check that accepts generated contracts, CI step), plus decision D-034.
- hoist: `hoist fleet plan|rollout --digest sha256:...` rolls one image digest over the cells of `cells.toml` wave by wave with a health gate per cell; the first failure stops, rolls that cell back to its previous image (`--rollback-wave` also its wave) and leaves later waves untouched. Drivers `fly` and `command` (any platform); schema `hoist/schema/cells.schema.json`, example `hoist/examples/cells.toml`.
- keel: pins.toml refreshed to 0.28.0 (npm integrity re-read from the registry), hull/template-rust tool pins (splice, bosun, hoist) at 0.28.0, and a `keel up` test proving an existing README.md, AGENTS.md and docs/ survive the render untouched.

## 0.28.0 - 2026-12-14

- Follow-up sweep: hoist `release check` exits 3 when no registry could be read, re-key deletes the old key after a failed old-secret delete and flags a leftover `RELEASE_TAG_KEY`, a missing `[release] reviewers` login is an update, `org apply` redeploys the Search Console Worker when its script changed; release.yml preflight fails before any registry when `release` has no required reviewer or `release-tags` lacks its key, backport dist-tags are checked; main-health fails on a yanked hull template crate pin; site: control plane and secrets sections.

## 0.27.2 - 2026-12-09

- Rust template: rust-cache saves on main only, an honest CI budget text, timeouts on every release job, and `hoist apply` in the environment docs.
- hull: every hull test file now removes the temp dirs it makes (`mkTmp` helper; `renderCombo` and the action-pin renderer clean up).
- Bump the yanked `serde` 1.0.229 pin to 1.0.230 (workspace and rust-cli templates).

## 0.27.1 - 2026-12-08

- hull-rust: the `ci` job timeout is 15 minutes (was 10); a cold build after a Cargo.lock change plus the rust-cache save timed out.

## 0.27.0 - 2026-12-01
