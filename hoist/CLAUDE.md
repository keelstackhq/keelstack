# hoist

Provision and verify a repo's GitHub and Cloudflare setup from what the repo already says
(`hoist explain|plan|check|auth check|import` read; `apply` and `secrets set|rotate` write after
a preflight; `init` writes `.github/workflows/release.yml`; `release plan|prepare|publish` version, tag and publish; `changeset add|init|status` write or read `.changeset/` files, no HTTP; `system init|check|explain` read local files only (`init` writes `system.toml` only if absent, `explain --write` writes `SYSTEM.md`, `stamp` edits one credential); `system check --live` only GETs (and read-only `fly … list`); `release bootstrap` does the first publish locally). One static Rust binary. Lives in the `hoist/` folder of the keelstack monorepo; run commands from the repo root.

- Agents using the CLI: read `skills/hoist/SKILL.md` first (which command, exit codes, `--json`, human steps). Quickstart: `docs/QUICKSTART.md`.
- Spec: `docs/superpowers/specs/2026-10-16-hoist-design.md` — source of truth (§15 secrets repos: `…-hoist-secrets-repos.md`). Read only the
  section you touch (§3 CLI, §4 inference, §5 hoist.toml, §6 resources, §8 auth); update it in
  the same commit when behaviour changes.
- Plans: `docs/superpowers/plans/` (one per milestone; M1 read-only, M2 provisioning). Tick tasks as they land.
- Progress: `docs/PROGRESS.md` — Status and Blocked (human-only items), ≤ 40 lines; the task log is `docs/archive/PROGRESS-done.md`.

## Layout

```
src/main.rs      parse (clap errors -> exit 3), run, print table or JSON, exit code
src/cli.rs       Cli, Command, Area (github|cloudflare|npm|crates|release); global -C, --json, --no-color, -v
src/lib.rs       run(Cli) -> Result<Report, HoistError>
src/error.rs     HoistError (always exit 3, message says how to fix)
src/report.rs    Action, Item, Verify, HumanStep, Report; render_json, render_table
src/http.rs      GET and write client: retries, no redirects on writes, `seg()` path encoding
src/cf.rs        Cloudflare's CLI `cf`: API token calls with the owner's sign-in (spec §19.11)
src/github.rs, src/cloudflare.rs   live reads (LiveGithub, LiveCloudflare)
src/change.rs    typed write plan (`plan_changes`), live deploy token (R29/R33)
src/github_write.rs, src/cloudflare_write.rs   writers; Cloudflare token mint/revoke
src/seal.rs      sealed GitHub secrets; src/timeutil.rs  RFC 3339, HOIST_NOW
src/org/         `hoist org` (spec §16): mod (org.toml, drive), github, cloudflare, npm, crates, search_console, bridge (Worker deploy, `bridge_worker.js`), fly; each `read(cfg, http)` (GET only) + `apply`
src/fleet/       `hoist fleet` (spec §18): model (cells.toml), rollout (engine, `Host` trait fakes subprocess/HTTP/sleep), run (report, `SystemHost`)
schema/cells.schema.json   JSON Schema of cells.toml
src/sync/        `hoist sync` (spec §19): config (sync.toml), infra (`[[resource]]`, generated values, R2 access keys), rotate, import, overview (all `projects/*/sync.toml` as INVENTORY.md), envfile (parser and editor, never runs a file), store (ee, dotenv, sops, env, command), remote (github, worker, pages, fly), access (the clients of a run, its Cloudflare token), state (keyed hashes)
schema/sync.schema.json   JSON Schema of sync.toml
src/system/      `hoist system` (spec §17): mod (system.toml model + validation), init, check, explain, stamp, live (LiveProbe + live/<provider>.rs probes)
schema/system.schema.json   JSON Schema of system.toml
src/ops/         one module per command: explain, plan, check, apply, import, init, secrets, auth_check; src/ops/changeset/ changeset add|init|status
src/changeset/   changeset model: file, config, plan, range, changelog, words
src/release/     release model: commits, planner, git log, editors, launcher, registry, OIDC, tools
release/        composite GitHub action (detect|prepare|publish); skills/hoist/SKILL.md agent skill
src/ops/release/ release plan, prepare, publish; src/diff_release.rs: npm/crates/release plan items
tests/           cli_*.rs integration tests; common/mod.rs builds the scrubbed `hoist` command
.github/workflows/ci.yml   jobs pins (every `uses:` a full SHA), lint (fmt, clippy), test (nextest, node tests), check-os, ci-ok (required check: fails unless all succeeded)
```

## Commands

```bash
export PATH=/root/.cargo/bin:$PATH
cargo fmt --all --check && cargo clippy -p keel-hoist --all-targets --locked -- -D warnings
cargo test -p keel-hoist --locked   # unit + integration
cargo test -p keel-hoist --locked --test cli_basics   # one file
cargo nextest run -p keel-hoist     # if installed
```

Run the fast checks (fmt, clippy, test) before every commit. Release: lockstep, one version for all tools; see the root `AGENTS.md`.

## Rules that must never break

- **Exit codes:** 0 in sync · 1 drift, failed write or failed verification · 2 human step pending
  · 3 usage, config, auth or API error (message says how to fix it). clap usage errors exit 3 too.
- **`--json` stdout is exactly one object** `{version:1, command, ok, exit_code, items, human_steps}`.
  Logs go to stderr.
- **Actions** are `create`, `update`, `ok`, `drift`, `pending`, `unknown`.
- **Reads stay GET-only:** `explain`, `plan`, `check`, `auth check`, `import`, `release plan`,
  `release publish --dry-run` (also with `--only`), `release check`, `release bootstrap --dry-run`, `org plan`, `org check`, `sync plan`, `sync check`, `sync import` (`--write` edits sync.toml only), `sync overview` (`--write` writes INVENTORY.md only) send only GET requests (`system init|check|explain` send none; `system check --live` only GETs) (tests
  assert it); only `apply`, `org apply`, `sync apply`, `sync rotate`, `init` (one repo file, never commits), the `secrets` commands, `changeset add` and `changeset init` (local `.changeset/` files only, never commit), `system init`, `system stamp` and `system explain --write` (`system.toml`, `SYSTEM.md` only, never commit), `release prepare`, `release publish` and
  `release bootstrap` write.
- **Never leak secrets:** token values never reach stdout, stderr, JSON or logs. Tokens come
  from env or `gh auth token`, never argv.
- **rustls only**, no OpenSSL; `#![forbid(unsafe_code)]`.
- **API bases** come from `HOIST_GITHUB_API`, `HOIST_CLOUDFLARE_API` and `HOIST_FLY_API`; tests point them at a
  fake server or `http://127.0.0.1:9`.
- **`hoist.toml` unknown keys are an error** (exit 3, names the key and file).
- Ruleset name `hoist: default branch`; minted-token prefix `hoist:` (M2).
- **Tests never reach a real API.** Use `tests/common::hoist()`: it removes GITHUB_TOKEN,
  GH_TOKEN, CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID. The dev environment has real tokens.

## How to work here

- Test first: failing test, watch it fail, implement, watch it pass; one task per commit,
  message as in the plan (`feat:`, `fix:`, `test:`, `ci:`, `docs:`).
- Pin crates exactly (see the plan's Tech Stack). Ask before adding any other crate.
- Read big files by section (offset/limit or grep), not whole.
- Public behaviour (flags, JSON, exit codes) changes only with the spec and README.
- Show real command output before claiming something works.
- Human-only items (tokens, repo settings, releases, npm scopes) go to Blocked in
  `docs/PROGRESS.md` with the exact action.

## Gotchas

- `TMPDIR` is `/` in some containers; the root `.cargo/config.toml` sets `/tmp` for `cargo test`.
- clap exits 2 on usage errors by default; `main` maps every non-help/version error to 3.
- The root `rust-toolchain.toml` pins the toolchain; CI installs the same version.
