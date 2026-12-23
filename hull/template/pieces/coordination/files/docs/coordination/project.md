# Coordination: project facts

`COORDINATION.md` (owned, generic) is the protocol; this file (seed, yours) holds the facts it points to. Keep every
heading: `node scripts/coordination.mjs check` fails when one is missing.

## Integration branch

Name it in `docs/coordination/areas.json` too (`integration`), so that nobody claims on it.

`integration` (all WP branches start here, all WP PRs target it; one PR to the default branch at the end).

## Plan and specs

- What to build: `specs/` (feature specs and their criteria ids), or the issues themselves.
- How: `docs/` plan; per-WP notes `docs/coordination/wp-<issue>.md`.

## Gates

Run before `status:review` and by the reviewer on the PR head:

```sh
pnpm ready
```

## Shared files

Append-only, never reorder: `package.json` (root), `pnpm-lock.yaml`, `Cargo.toml`, `Cargo.lock`.

## Migration ranges

| WP / area  | Range |
| ---------- | ----- |
| (none yet) |       |

## Quality bar

Security and performance first: no secrets in code or logs, parse untrusted input at the boundary, authz on every
route. UI matches the designs on the production build.

## Review pairs

| Author                          | Reviewer   |
| ------------------------------- | ---------- |
| codex                           | claude-ext |
| claude-ext                      | codex      |
| orchestrator, odd issue number  | codex      |
| orchestrator, even issue number | claude-ext |

## Maturity gate

- Every spec `done` on every platform (`node scripts/spec-parity.mjs check` when the `specs` piece is used).
- A design review of every screen against the designs on staging, done independently by two agents.
- An independent security review and performance budgets measured on staging.
- End-to-end tests green.
