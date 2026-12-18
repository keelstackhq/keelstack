# D-034: Spec-driven parity convention

- Date: 2026-12-18
- Scope: all
- Status: accepted
- Supersedes: —

## Context

The owner builds the same product as web, mobile (Expo) and desktop apps and wants feature parity guaranteed, with the state of every app readable from a spec. Spec-driven development exists as practice but there is no standard protocol that ties a feature spec to per-platform test evidence; inventing a new format would add a tool to maintain, while Markdown, Gherkin, JUnit XML, OpenAPI 3.1 and AsyncAPI 3 already exist and every test runner and agent knows them.

## Decision

Repos with more than one platform use a thin convention over those standards, shipped as the hull piece `specs` (format `spec: 1`, written in the rendered `docs/specs.md`), not a new protocol.

- One spec per feature: `specs/features/<id>.md`, YAML frontmatter `spec`, `id`, `title`, `status` (per platform `planned|done|n/a`, `n/a` needs `reasons.<platform>`), acceptance criteria as Given/When/Then under headings `<id>.AC<n>`. Platforms are configured once in `specs/parity.toml`.
- Tests of every platform carry the AC id in their name (`[billing.AC1]`); evidence is each platform's JUnit XML report, paths in `parity.toml`.
- `node scripts/spec-parity.mjs check|matrix|drift` (dependency-free, owned by the piece): `check` fails when a feature is `done` on a platform without a passing tagged test per AC, on a missing platform status, bad frontmatter, duplicate ids or a test tag naming an unknown AC; `matrix` prints features x platforms; `drift` runs the configured `generate` command and fails when the committed OpenAPI/AsyncAPI contract or generated types differ. A contract generated from code (Rust types as source) is accepted; a hand-written one is never required.
- Agents open or update the feature spec first, then write tests tagged with AC ids, then code; a status flips to `done` only with passing tagged tests. Generated CI runs `check --allow-missing-reports` and `drift` after the platform tests (D-007); release gates run `check` strict.
- Reuse across repos is by the piece and this convention; no custom protocol, parser or server.

## Consequences

hull gains the `specs` piece (combo `mobile`), its AGENTS.md line and a CI step; any repo adds it with `splice add specs`. Spec format changes bump `spec:` and the piece together. Off the table: a keelstack-specific spec protocol or a platform with features tracked only in issues.
