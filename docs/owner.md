# Owner page: what you must do

Pointers and commands only. Rules: `.bosun/risk.toml`; process: `AGENTS.md`.

## Daily
- `bosun inbox --for owner` shows what waits on you.
- `bosun status` shows sessions, leases, halt and main-red.

## Per PR that needs you
Approve with `bosun approve <pr>@<head sha>` (copy it from `bosun approve --list`) after reading the PR; the risk rule says why it waits:
- `R-gov`: governance, agent notes, `.claude/**`, plans, `REVIEW.md`: they decide who approves what.
- `R-ci`: workflows, scripts, toolchain and deny files: they decide what is verified.
- `R-secrets`: a secret in the repo is a leak.
- `R-deps`: a new dependency is code nobody reviewed.
- `R-prod-write`: a write to production cannot be undone by a revert.
- `R-weaken`: a change that loosens a gate weakens every later check.
- `R-unseen`: built in; bosun could not see the whole diff, so it cannot rule on it.

## Per PR handled without you
Nothing to do; they show in `bosun inbox` only when something is stuck:
- `R-gate`: the bosun gate code; a delegate approves (this repo's `.bosun/risk.toml`).
- `R-ci-review`: shipped CI for other repos: two independent reviews instead of you.

## Unattended policy (D-033)
- Sensitive-file PRs (R-ci, R-gov, trust root, R-weaken, R-deps) merge with no approval from you; the check, PR body and label `bosun:sensitive` name the files. Filter: `label:bosun:sensitive`.
- Still yours: a secret in a diff, a diff GitHub lists incompletely, `R-prod-write`, an unparsable base config, a halted bosun (comment `/bosun approve <sha>`), release tap, settings, environments, secrets.
- Brake: `bosun halt`. Go back: PR with `policy = "quorum"` and `owner_delegation = "all"` (no approval needed).
- Once: `gh label create bosun:sensitive` if the notice says the label was not set.

## Per release
Tap `release` once per release (the environment reviewer). Steps: `docs/releasing.md`.

## Red main
A red main only warns (D-028). Look at `bosun status`; `bosun main-health` names the run.

## Monthly
Rotate secrets: `docs/secrets.md`. Credential list: `SYSTEM.md`.
