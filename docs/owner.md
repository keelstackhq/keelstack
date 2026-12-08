# Owner page: what you must do

Pointers and commands only. Rules: `bosun/src/core/risk_default.toml`; process: `AGENTS.md`.

## Daily
- `bosun inbox --for owner` (until it lands: `bosun approve --list`) shows what waits on you.
- `bosun status` shows sessions, leases, halt and main-red.

## Per PR that waits for you
Approve with `bosun approve <pr>@<head sha>` (copy it from `bosun approve --list`) after reading the PR; the risk rule says why it waits:
- `R-gov`: governance, agent notes, `.claude/**`, plans, `REVIEW.md`: they decide who approves what.
- `R-ci`: workflows, scripts, toolchain and deny files: they decide what is verified.
- `R-gate`: the bosun gate code: it decides what passes.
- `R-ci-review`: shipped CI for other repos: two independent reviews instead of you.
- `R-secrets`: a secret in the repo is a leak.
- `R-deps`: a new dependency is code nobody reviewed.
- `R-prod-write`: a write to production cannot be undone by a revert.
- `R-weaken`: a change that loosens a gate weakens every later check.

## Per release
Tap `release` once per release (the environment reviewer). Steps: `docs/releasing.md`.

## Red main
A red main only warns (D-028). Look at `bosun status`; `bosun main-health` names the run.

## Monthly
Rotate secrets: `docs/secrets.md`. Credential list: `SYSTEM.md`.
