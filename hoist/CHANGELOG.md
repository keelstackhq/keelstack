# Changelog

## Unreleased

## 0.34.0 (2026-12-29)

## 0.33.0 (2026-12-29)

## 0.32.0 (2026-12-28)

## 0.31.0 (2026-12-25)

## 0.30.0 (2026-12-23)

## 0.29.0 (2026-12-18)

## 0.28.0 (2026-12-14)

## 0.27.2 (2026-12-09)

- The `hoist/release` action warns when the `sha256` input is empty; the Rust template docs say `hoist apply` creates the `splice-bot` and `release-pr` environments.
- hoist: the release action fails on a non-matching sha256 input (an empty one still only warns); the template-rust apply test supplies the read-back and asserts custom branch policies.

## 0.27.1 (2026-12-08)

- `hoist secrets grant` reads the owner plan case-insensitively, so a plan spelled `Free` is still refused for a private repo.

## 0.27.0 (2026-12-01)

## 0.26.1 (2026-11-30)

- `hoist check` pins required checks by App id (`integration_id`) and marks reads the cloud proxy refuses `unknown` (shipped in 0.26.0; its notes were missing).
- `crypto_box` 0.9.1 (sealing environment secrets) keeps `curve25519-dalek` 4.1.3: RUSTSEC-2026-0620 is ignored in `deny.toml`, since it needs nightly on an AVX-512 CPU and keelstack builds with stable.

## 0.26.0 (2026-11-29)

- `hoist system init|check|explain` and `system.toml` (D-031, spec §17): a cleartext description of a repo's external systems, credentials and keyless trusts; `check` fails on undeclared or unused secrets, expiry, missing metadata, `max_ttl` and long-lived credentials where keyless exists; `explain --write` renders `SYSTEM.md`.
- `hoist system explain --catalog PATH` (env `HOIST_CATALOG`, else `catalog.toml` next to `system.toml`) lists each provider's alternatives from the org catalog (spec §17.6) with name, docs, keyless options and migration; without a catalog the output is unchanged.

- `hoist system check --live` reads only the token env names each provider owns (github `GH_TOKEN`/`GH_PAT`, cloudflare `CLOUDFLARE_API_TOKEN`, fly `FLY_API_TOKEN`/`FLY_ACCESS_TOKEN`, npm `NPM_TOKEN`, crates `CARGO_REGISTRY_TOKEN`, google `GOOGLE_OAUTH_ACCESS_TOKEN`); a storage key with another name is `unknown` with the env name to export. Every `fly` child starts from an empty env plus PATH, HOME, TMPDIR, proxy and CA vars and the intended `FLY_API_TOKEN`.
- `hoist secrets rotate` (auto): `pending_ref` is kept until the pending tokens are revoked (an id whose revoke fails stays recorded), pending ids are deduped and never the current `provider_ref`; `hoist system stamp ID --created DAY [--expires DAY|never] [--by WHO] [--via TEXT] [--ref REF] [--file PATH]` records a rotation (stamp first, revoke the old token last).
- `hoist system explain --write` (SYSTEM.md) and `system init` (system.toml) write through a temp file and rename (mode kept, a symlink written through, `init` never overwrites).
- `system check` exits 1 on an expired credential and 2 (rotate, a human step) on one expiring within 30 days (D-031).

## 0.25.0 (2026-11-27)

- `hoist --json init` with no publishable package: the exit-3 error object carries the stable `error.kind` `nothing-to-publish` (keel migrate reads it).

## 0.24.0 (2026-11-26)

- `hoist org` gains `[fly]` (D-029, spec §16.7): Fly.io org, apps (create), primary region (checked), app secrets by name (never values) and certificates (create), through the Machines HTTP API with `FLY_API_TOKEN` (a proxy-injected dummy works; `HOIST_FLY_API` overrides the base). `--area fly`.
- `hoist org apply` deploys the Search Console bridge Worker (`[search_console.worker]`, spec §16.8): uploads the embedded Worker through the Cloudflare API, enables workers.dev and sets `BRIDGE_TOKEN` and `SA_KEY` from `HOIST_BRIDGE_TOKEN`, `HOIST_BRIDGE_SA_KEY(_FILE)` or a hidden prompt. The Worker source moved to `src/org/bridge_worker.js`.
- `examples/org.toml`: a ready-to-fill org file covering all six services.

## 0.23.0 (2026-11-25)

- `hoist release publish --only crates,npm [--npm-dir DIR]... [--npm-tag T] [--provenance]`: registry-only publish of every package at its manifest version, no tags (release.yml's crates and npm jobs now run it instead of bash); a package that depends on one not on its registry yet waits (`pending`, exit 2). `hoist release check`: read-only per-package state (published, newest vs workspace, trusted publisher `unknown`). `release bootstrap`: the crates.io step links `/settings/new-trusted-publisher`, the final hint prints `gh workflow run <workflow>`. Spec §9.3.1, §9.6, §9.6.1. `[github] tags_key_environment` puts the tag deploy key's secret in another environment than `[release] environment`.
- `hoist org` Cloudflare records (#68 follow-ups): a repeated identical record is one (`ok`, claims nothing), keyed on type, name (any case), normalised content and `proxied`; records that differ only in `proxied` are a config error (exit 3); records are read once per name; a multi-chunk TXT value matches its joined value; a list without `result_info.total_pages` is read past page 1 until a 404, empty, short or repeated page (other failures stay unknown or an error); a declined prompt exits at least 1 (`HOIST_ASSUME_TTY` drives it in tests).
- Tests pin crates.io's bare token on GETs and `Bearer` on writes.

## 0.22.1 (2026-11-24)

- Lockstep release with keel-bosun's packaging fix (#70); no hoist changes.

## 0.22.0 (2026-11-23)

### Features

- `required_checks` takes a table form that pins each required check to the GitHub App that
  must post it; plan, diff and apply carry the pin into the ruleset
- the plan says why a release build step is skipped
- `hoist org plan|check|apply` provisions an org from `org.toml` (GitHub, Cloudflare, npm, crates.io, Search Console)

### Fixes

- publish the keel crate as keelstack-cli; the binary stays keel
- `secrets check`, DNS, environment and carry-back fixes from review

## 0.5.1 (2026-11-15)

### Fixes

- keep non-UTF-8 own release.yml; document the release-workflow step (#81) (04f75aa)
- init leaves a repo's own release.yml as a human step; clearer token and env steps (#79) (b2a8615)

## 0.5.0 (2026-11-15)

### Features

- init writes ci-ok when a repo has no gate; clearer errors, leaner docs (#75) (25936be)
- hoist init writes the release workflow; trace redaction, GHES, compact JSON (#74) (1f266f7)

### Fixes

- init ci-ok edge cases; apply --dry-run points to plan (#76) (59e1b01)
- JSON errors, SHA-pinned actions, release action, autonomous release defaults (#72) (b08501b)

## 0.4.1 (2026-11-04)

### Fixes

- report unenforced checks on GitHub Free private repos (#60) (5d7d6a2)

## 0.4.0 (2026-11-03)

### Features

- secret_scope = "environment" seals secrets into the environments that use them (#58) (e57e527)
- hoist apply|plan|check --adopt never loosens live settings (#57) (48e0d15)
- hoist apply with a GitHub App installation token (#55) (3c2265a)

### Fixes

- read every secrets reference; unresolvable ones are drift (#59) (e1ee792)

## 0.3.0 (2026-10-28)

### Features

- keelstackhq/hoist/secrets GitHub action (#54) (335d68d)
- hoist secrets repo init (#51) (dc0398f)
- hoist secrets edit (#50) (603e9bc)
- hoist secrets rotate-key (#49) (b479444)
- hoist secrets revoke (#48) (9178671)
- hoist secrets grant (#47) (fb931d4)
- access.toml CI recipient edits for grant (#46) (7550743)
- secrets consumer guards for grant (#45) (90cf950)
- environment secrets and age key generation for grant (#44) (ad07d02)
- hoist secrets sync [--rotate] (#42) (44a18e8)
- secrets exec runtime (#39) (cfe247d)
- decrypt one secrets file with sops, keeping only the asked keys (#34) (40f5063)
- one fetch for secrets check and exec (#32) (0f6fb40)
- the token secrets exec reads with (#30) (c2ec1aa)
- stream a child's output through the redactor (#29) (c4f3897)
- redact base64 forms of values (#28) (6bfbcc9)
- redact values as written, URL-encoded or JSON-escaped (#27) (f4ae665)
- guards for secrets exec (#25) (9d7fe1e)
- secrets check --remote (consumer mode) (#22) (afb7dd1)
- secrets check (secrets repo) (#21) (43cc100)
- sops file metadata (#20) (4e176f1)
- generate .sops.yaml (#19) (d37704c)
- access.toml model (#18) (d5f3dda)
- calendar dates (#16) (59186f4)
- secrets.toml model (#13) (0e3781a)

### Fixes

- secrets sync replaces .sops.yaml atomically and flags removed recipients (#43) (6219ff2)
- harden secrets exec (keys out of environ, shm files, signals) (#40) (62f9042)
- build decrypt on unix only, so the Windows release builds (#37) (0b96ce6)
- kill what a successful sops leaves behind; fetch only through a Reader (#36) (ff231fe)
- kill a stuck or runaway sops with its process group (#35) (900dbaa)
- secrets token fails closed on nameless grants, dedupes repos case-insensitively (#33) (7de500d)
- network-path redirects, refusal message, logged hops (#31) (7445ff0)
- tighter guards for secrets exec (#26) (9b4544c)
- secrets-repo reads refuse a redirect to another host (#23) (eee8025)

## 0.2.0 (2026-10-22)

### Features

- release bootstrap registers trusted publishers (39aca47)
- release bootstrap publishes npm placeholders and tagged crates (e77e6f3)
- release bootstrap preflight and dry run (f735610)

### Fixes

- wait up to 5 minutes for npm after publish; table lists failed checks (837eb1c)
- bootstrap reads every npm trust config and cleans stale worktrees (e53442d)
- bootstrap hint follows the report and waits for trust (cd7a086)
- bootstrap publishes interactively so 2FA works (93a5d43)
- bootstrap confirms only real writes (36a4c75)
