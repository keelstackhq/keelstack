# Spec-driven parity (format `spec: 1`)

A thin convention over standards, not a new protocol: Markdown + YAML frontmatter for specs, Gherkin
wording for acceptance criteria, JUnit XML as test evidence, OpenAPI 3.1 / AsyncAPI 3 for APIs.
`scripts/spec-parity.mjs` (dependency-free Node, owned by the `specs` piece) enforces it.

## Layout

```
specs/parity.toml         platforms, JUnit report paths, optional API contract (seed)
specs/features/<id>.md    one spec per feature (seed)
specs/reports/            JUnit XML written by test runs (gitignored)
scripts/spec-parity.mjs   check | matrix | drift
```

## Feature spec

```markdown
---
spec: 1                  # format version, required
id: billing              # ^[a-z][a-z0-9-]*$, equals the file name
title: Billing
status:                  # exactly the platforms of parity.toml
  web: done              # planned | done | n/a
  mobile: planned
  desktop: n/a
reasons:                 # required for each n/a, only for n/a
  desktop: no billing UI on desktop
---

### billing.AC1 Total is shown

Given a cart with two items
When the cart opens
Then the total is shown
```

Acceptance criteria are headings (`##`-`####`) starting with `<id>.AC<n>`; ids are unique across all
specs and a feature needs at least one. Unknown frontmatter keys are errors.

## Tests and evidence

Tag a test with the AC id in its name (or classname): `[billing.AC1]`. Several tags per test are fine.
Every platform suite writes JUnit XML to the path in `parity.toml` (vitest `--reporter=junit
--outputFile=...`, jest `jest-junit`, `cargo nextest` junit in `.config/nextest.toml`). To keep
Turborepo from skipping tests after a spec change, add `specs/**` to the test task's `inputs` and
`specs/reports/**` to its `outputs`.

## Commands (exit 0 ok, 1 failed, 2 usage, 3 config error; `--json` for machines)

- `check`: fails on bad frontmatter or unknown keys, a platform without a status, n/a without a
  reason, duplicate feature or AC ids, a test tag naming an unknown AC, and a feature `done` on a
  platform unless every AC has a passing tagged test (and no failing one) in that platform's report.
  A skipped test is not a pass. Run the tests first. `--allow-missing-reports` (generated CI): a
  platform whose report file is absent is only structurally checked, with a warning; present reports
  are always enforced. Without it a missing report fails, which is the setting for release gates.
- `matrix`: features x platforms as a Markdown table (`--json` for data), `done k/n` when a report
  exists; paste it into a PR or docs.
- `drift`: runs `[contract] generate` and fails when any of `[contract] files` (contract and
  generated types) differs afterwards or is missing. The contract may be generated from code (Rust
  types as source) or hand-written with generated types: with no `generate`, the files must only
  exist. Run it on a clean checkout (CI), so "differs" means "differs from what is committed".

CI runs `check --allow-missing-reports` and `drift` after the platform tests.
