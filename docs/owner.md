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
- Brake (no CLI command): open an issue labelled `bosun:halt` (as an owner), or `gh variable set BOSUN_HALT --body 1`; close the issue or delete the variable to resume. Go back: PR with `policy = "quorum"` and `owner_delegation = "all"` (no approval needed).
- Once: `gh label create bosun:sensitive` if the notice says the label was not set.

## Advice
- Agents outside keelstack repos: paste `Follow https://keelstack.dev/advice.md`.
- Add a source: `/advice <url>`. The weekly issue `advice: sources to re-read` lists what changed.
- Waivers (`.bosun/advice.toml`) show up under risk-check (`R-gov`).

## Per release
Tap `release` once per release (the environment reviewer). Steps: `docs/releasing.md`.

## Fly Managed Postgres (owner step, once per system)
hoist never creates it; `hoist system check --live` reports what is missing (exit 2, `[[postgres]]` in `system.toml`).
1. Create the cluster: `fly mpg create` (org, region, plan); note the cluster name.
2. Create the databases, staging and production: `fly mpg databases create <cluster-id>` twice (names as in `databases`).
3. Create the roles: owner (migrations), app (runtime, least privilege) and system (background jobs). Names are yours and go in `roles` (CompanyOS: `co_app`, `co_system`): `fly mpg users create <cluster-id>`.
4. Per environment keep two URLs in sops: the pooled one (`DATABASE_URL`) and the direct one for LISTEN/NOTIFY (`DATABASE_DIRECT_URL`); names are `secrets` in `[[postgres]]`.
5. Set them on the Fly app from sops: `sops exec-env secrets/<env>.yaml 'fly secrets set DATABASE_URL="$DATABASE_URL" DATABASE_DIRECT_URL="$DATABASE_DIRECT_URL" -a <app>'`. Never paste a value in a PR, issue or log.
6. Check: `hoist system check --live` (needs `FLY_API_TOKEN`, read-only).

## Cloudflare in front of Fly (proxied DNS, optional)
Set `proxied = true`, `targets = "fly"` and the `origin_lock_*` keys in `[cloudflare.dns]`. Once: `fly certs add <host>`; Cloudflare SSL mode Full (strict); token also needs Zone > Transform Rules > Edit. Put the lock value in sops (`ORIGIN_LOCK`), run `hoist apply` under `sops exec-env`, and give the app the same header name and value as `ORIGIN_LOCK_HEADER` and `ORIGIN_LOCK_VALUE` (hoist sets the header on proxied requests; the app returns 403 without it, `/healthz` stays open).

## Red main
A red main only warns (D-028). Look at `bosun status`; `bosun main-health` names the run.

## Monthly
Rotate secrets: `docs/secrets.md`. Credential list: `SYSTEM.md`.
