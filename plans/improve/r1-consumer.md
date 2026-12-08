# Improve R1: consumer repos

Round 1, dimension "consumer repos built from the templates": hull templates, splice
render/update, keel up, hoist release/secrets/provisioning, hoard, berth. Base: `2928ac4`
(lockstep 0.27.0 + 4 unreleased commits), 2026-12-08. Study only, no code change.

Paths: `R/` = `hull/template-rust/pieces/base/files/`, `T/` = `hull/template/pieces/base/files/`,
`C/` = `bosun/channel/pieces/core/files/`.

Limits: GitHub access covers keelstackhq/keelstack only, so anu's own runs were not read; anu
facts come from keelstack PR bodies (#153, #164, #165) and `plans/one-shot.md`. Nothing was
timed locally (no warm `target/`). CI numbers: last 300 Actions runs, 11-29..12-08.

## 1. Findings

### F1 A fix needs 8 steps and up to 7+ days to reach a consumer

- Template version = monorepo tag `vX.Y.Z` (`splice/docs/template-format.md:17`); with no
  `--ref`, splice takes the latest stable tag (`splice/src/fetch.rs:142-171`).
- `2928ac4` (timeout 10 -> 15) is merged but unreleased; last release v0.27.0 is 12-01. The
  consumer that hit the bug (anu) still has the 10-minute timeout unless patched by hand.
- Path: `release-pr.sh` -> bump PR + CI (median 12.4 min, p90 14.2) -> merge -> owner tap ->
  5-target build + publish -> pin PR (R-gov, owner approval) -> consumer weekly cron
  (`R/.github/workflows/splice.yml:7`, Monday 06:17 UTC) -> consumer merge. 8 steps, 2 owner
  actions, worst case 7 days of cron wait on top.
- Release wall clock (dispatch -> published): 41.1 min, 63.7 min, 658.7 min. The 11 h run is the
  wait for the tap. A one-line YAML fix rebuilds 31-32 assets.
- `splice update --ref <sha>` and `--track <branch>` exist (`splice/src/cli.rs:172-174,293-298`)
  but record version `0.0.0+g<sha7>` and skip migrations (`splice/src/ops/update.rs:73-75`);
  the bot action never uses them.
- `hull/template/migrations/` holds only `0.2.0.toml`, `0.2.1.toml` (pre-lockstep numbering).
  No migration has been written since the monorepo; the mechanism is untested at 0.22+.

### F2 Template-rust CI: one serial job, no cold-build defence

- One job runs fmt, clippy, deny, nextest, doc tests in sequence (`R/.github/workflows/ci.yml.jinja:73-95`),
  timeout 15 (`:24`). clippy `--all-targets` and nextest each compile the workspace.
- Cache: `Swatinem/rust-cache` keyed on `rust-toolchain.toml` only (`:63-66`); no `save-if`, so
  every PR run may save; no hoard/sccache. The anu failure: cold build after a `Cargo.lock`
  change + cache save > 10 min, post-step cancelled, `ci-ok` red with every check green
  (`changelog.d/claude-rust-ci-timeout.md:1`, PR #165). The fix raised the limit; the cause stays.
- The summary still says "budget: 45 s typical PR" (`:102`). No measured budget exists.
- Release jobs `detect`, `advisories`, `build`, `publish`, `prepare` have no `timeout-minutes`
  (`R/.github/workflows/release.yml:35,98,115,163,215`): GitHub default 360 min.
- hoard README claims 1.3-2.5x for Rust (`hoard/README.md:229-230`); the Rust template does not
  use hoard. The TS template pins the archived repo: `keelstackhq/hoard@4a6d185 # v0.6.1`
  (`T/.github/workflows/ci.yml.jinja:90`), not `keelstackhq/keelstack/hoard`.

### F3 Advisories and yanks: three policies, one of them red-by-surprise

- Rust template: advisories block every PR and merge-queue run, dropped on push to main
  (`R/scripts/deny.mjs:15-18`); `yanked = "deny"` (`R/deny.toml:7`). A new RUSTSEC or a yank turns
  every open PR red with no code change; the cure is a hand-written ignore with `expires`.
- TS template (rust pieces): advisories only in `release.yml` (`hull/template/pieces/rust-cli/files/deny.toml:3-5`),
  no weekly scan, no `pnpm audit` anywhere. A vulnerable dependency is found at release time.
- Monorepo: `cargo deny check` in `ci-repo` on every event incl. main (`.github/workflows/ci.yml:123-125`);
  #164 fixed serde_json (RUSTSEC-2026-0649) and a yanked pin-project-lite by hand.
- Not verified: why anu *main* went red, since `deny.mjs` drops advisories on push. Candidates:
  merge queue, an older template, or the bosun `main-health` path. Needs anu's run log.
- The release `advisories` job blocks `publish` (`R/.github/workflows/release.yml:98-113`): a
  new advisory in an unrelated crate stops a security release of your own.

### F4 Pins drift and skew, silently

- `R/pins.toml:9-10`: `splice = "0.6.0"`, `bosun = "0.21.0"` (pre-monorepo numbers); no workflow
  installs bosun from this pin. `hoist = "0.26.0"` (`:16`), not moved by the bump script.
- Splice action pinned at `# v0.25.0` in both templates (`R/.github/workflows/splice.yml:37`,
  `T/.github/workflows/splice.yml:42`), two minors behind.
- Channel workflows install the bosun in the base commit's `.bosun/version`
  (`C/.github/workflows/bosun.yml.jinja:167-203`), so the consumer gate binary only moves by a
  pin PR. Skew check is pin-vs-installed only (`bosun/src/cli/doctor.rs:1016-1039`); nothing says
  "this template/config needs bosun >= X". An old pin rejects unknown config keys.
- The post-release pin is manual (followups #78) and needs owner approval each release.
- keelstack's own `.bosun/version` is `unreleased`: the framework repo runs a different bosun
  than every consumer, so consumer-only bugs are not seen here first.
- TS template hardcodes tool versions in YAML (`T/.github/workflows/ci.yml.jinja:47,121`) while
  Rust uses `pins.toml`; two `actions/checkout` majors ship in one repo.

### F5 `pull_request_target` gates fail to start, with no provisioning or doctor check

- `risk.yml` and `main-open.yml` in the channel use `pull_request_target`
  (`C/.github/workflows/risk.yml.jinja:21`, `main-open.yml.jinja:13`); `review.yml` here too
  (`.github/workflows/review.yml:18`).
- Measured here: 14 `startup_failure` runs in 10 days (risk 5, main-open 5, review 4). Cause not
  proven from run data; it matches the new GitHub policy that blocks the trigger on public repos.
- hoist sets no Actions policy at all; `bosun doctor`/`keel doctor` do not probe it;
  `.github/SETUP.md` and `bosun/docs/adopt-existing-repo.md:132-135` do not mention it. A consumer
  finds out when a required status never reports and PRs hang.

### F6 Release setup and first run still depend on hand steps

- `R/docs/agents/project.md:18-28`: 4 hand steps before a first release, incl. "create
  `splice-bot` and `release-pr` environments BEFORE moving tokens into them" because a first run
  auto-creates an unprotected environment (`:20-22`). hoist already creates environments
  (`hoist/src/github_write.rs:95-140`) but not these two.
- `hoist apply --area github` did not set release reviewers; 0.23.0 published untapped (#78).
  `release.yml` does not check the reviewer or `RELEASE_TAG_KEY` before publishing (#78).
- `keel up`: 13 steps (`keel/src/steps/mod.rs:34-48`), 5 human gates without deploy, up to 8 with
  Fly, +1 per registry package. One is a fine-grained PAT, 90 days (`keel/src/steps/token.rs:21-30`),
  no renewal flow, against D-014 "no PAT".
- No timing exists for `keel up` or a first green CI. anu migration 0.13 -> 0.25: ~20 manual
  steps, 3 PRs (`plans/one-shot.md:8-31`); 15 one-shot plan issues (#95..#142) are open, unstarted.
- Splice bot PRs get no CI without an App or `SPLICE_BOT_TOKEN` (`R/.github/workflows/splice.yml:3-5`),
  so the update PR cannot pass `ci-ok` on a default setup.

### F7 Security defaults hoist does not set

- No match in `hoist/src` for secret scanning, push protection, Dependabot alerts, private
  vulnerability reporting, allowed-actions policy, fork-PR approval policy.
- `strict_required_status_checks_policy: false` (`hoist/src/github_write.rs:694`).
- `hoist/release/action.yml:39-41`: `sha256` input optional; without it the download check
  "guards against corruption, not a tampered release".
- `ci.yml` checkout lacks `persist-credentials: false` (`R/.github/workflows/ci.yml.jinja:32-35`).
- #155 open: `hoist system check --live` exits 1 here; 5 secrets without dates, probes "unknown".
- Good, keep: every action SHA-pinned (0 unpinned), read-only default permissions, OIDC trusted
  publishing, `workflow_run` split for previews.

### F8 Noise that hides real failures

- keelstack `ci`: 6 of 26 completed runs failed (23%); two inspected were `ci-ok` red while
  every job was skipped. `hull-desktop` nightly failed twice in a row at setup (0.4 min).
- ~40 files are checked in twice across the two templates, kept equal by `sync-shared.mjs`.

## 2. Ideas, ranked

Impact 1-5, effort S (< 1 day) / M (1-3 days) / L (> 3 days). Top 5 marked **TOP**.

| # | Id | Idea | Impact | Effort |
| --- | --- | --- | --- | --- |
| 1 | C-01 **TOP** | Template hotfix channel without a lockstep release | 5 | M |
| 2 | C-02 **TOP** | Rust CI: main-only cache save, split jobs, real budget | 5 | M |
| 3 | C-03 **TOP** | One advisory policy: never block unrelated PRs, auto-fix PR | 5 | M |
| 4 | C-04 **TOP** | Post-release pin PR by workflow; one pin file per consumer | 4 | M |
| 5 | C-05 **TOP** | hoist owns every environment, Actions policy, release preflight | 4 | M |
| 6 | C-06 | `doctor` probes `pull_request_target` and gate start-up | 4 | S |
| 7 | C-07 | Splice bot PR gets CI by default; event-driven, not weekly | 4 | M |
| 8 | C-08 | Version floor: template/config declares minimum bosun/hoist | 3 | S |
| 9 | C-09 | hoist security baseline area | 3 | M |
| 10 | C-10 | Timeouts on every release job; release advisories advisory-only | 3 | S |
| 11 | C-11 | hoard in the Rust template, measured; fix TS hoard source | 3 | M |
| 12 | C-12 | Consumer canary: render + cold CI of both templates before release | 4 | L |
| 13 | C-13 | Template changelog in the update PR | 3 | S |
| 14 | C-14 | Remove the PAT from `keel up` | 3 | M |
| 15 | C-15 | Time `keel up` and first CI; publish the numbers | 2 | S |
| 16 | C-16 | `splice update --dry-run` + conflict report for agents | 2 | S |
| 17 | C-17 | TS template reads `pins.toml`; one shared workflow skeleton | 2 | M |
| 18 | C-18 | Release action requires `sha256` | 2 | S |

### C-01 Template hotfix channel (TOP)

- Problem: F1. A YAML fix costs a 31-asset release, 2 owner actions, up to 7 days.
- Proposal: template-only tags on the lockstep line (`vX.Y.Z-t.N`, or a moving `hull-stable`
  ref checked by CI) cut by a light workflow when a merge touches only `hull/template*` or
  `bosun/channel`: no binaries, no npm. splice treats `-t.N` as stable for templates; migrations
  key on it. Needs a decision (amends D-023: one version stays, a template patch level is added).
- Risk: two kinds of tag confuse tooling that parses `v*`; the tag ruleset must cover it. Medium.
- Folders: splice, hull, scripts, .github, decisions.
- Measure: merge -> consumer PR open, for a template-only fix: today >= 1 release (>= 41 min +
  tap, 7 days seen); target < 30 min, 0 owner taps.

### C-02 Rust CI cold-build defence (TOP)

- Problem: F2. Timeout was raised, cause untouched; `ci-ok` goes red on a cache post-step.
- Proposal: (a) `save-if: github.ref == 'refs/heads/main'` so PRs only restore; (b) key on
  toolchain only (as now) and let `Cargo.lock` changes restore the nearest cache; (c) split
  `fmt+deny` (no build, < 1 min) from `clippy` and `test` as parallel jobs folded into `ci-ok`;
  (d) cache save failure never fails the job; (e) replace the "45 s" text with a measured budget
  and print cold/warm in the step summary.
- Risk: parallel jobs cost more billed minutes (D-007); measure before choosing (c). Low.
- Folders: hull (both templates, `gen-ci.mjs`, fixtures).
- Measure: cold run after a `Cargo.lock` change on a render of template-rust: wall clock and
  billed minutes before/after; target cold < 8 min, warm PR < 3 min, 0 timeouts in 30 days.

### C-03 One advisory policy (TOP)

- Problem: F3. Three policies; Rust PRs go red by surprise, TS repos learn at release, the
  monorepo is fixed by hand.
- Proposal: PR CI checks `bans licenses sources` only, everywhere. Advisories + yanks move to
  the scheduled scan (daily is within reach: < 1 min, but D-007 says weekly; ask), which opens
  one issue and, when `cargo update -p <crate>` resolves it, a PR. Add the scan to the TS
  template and `pnpm audit --prod` to it. Renovate `vulnerabilityAlerts` stays as the second path.
- Risk: a vulnerable dependency can be merged for up to one scan interval. Low for D-022
  (advisory in a dependency is not a blocker class by itself).
- Folders: hull, .github (monorepo `ci-repo`).
- Measure: red PR/main runs caused by advisories with no code change: today >= 2 events in 10
  days (anu, #164); target 0. Time advisory published -> fix PR open < 24 h.

### C-04 Automated pin PR, one pin file (TOP)

- Problem: F4. Pins in 4+ places, stale numbers, manual pin after each release.
- Proposal: the release workflow's last job opens the pin PR in keelstack (`bosun pin --to`,
  splice action SHA, hoard SHA, `pins.toml`, keel refs). In consumers, one `pins.toml` (both
  templates) is the only source; workflows read it; `bump-version.sh` moves all keel-* pins;
  delete the unused/stale `splice`/`bosun` entries or make them real.
- Risk: a workflow that writes `.github/**` needs the owner's approval path (D-022). Low.
- Folders: scripts, .github, hull, bosun.
- Measure: release -> all pins equal to the release: today manual, >= 1 day seen (v0.25.0 pin
  with 0.27.0 out); target < 15 min, 1 approval. `grep` count of versions != lockstep in
  templates: target 0.

### C-05 hoist owns environments and release preflight (TOP)

- Problem: F6. Unprotected auto-created environments, untapped 0.23.0, 4 hand steps.
- Proposal: `hoist apply` creates `splice-bot`, `release-pr`, `release`, `preview`, `prod` with
  branch policy and reviewers before any secret is set, and sets `HOIST_RELEASE`. `release.yml`
  starts with `hoist release preflight`: reviewer present, `RELEASE_TAG_KEY` present, trusted
  publisher reachable; exit 2 with the one missing human step. Shrink `project.md` to what is
  truly human (registry trust).
- Risk: Free private repos cannot enforce reviewers; hoist must say so, not write silently. Low.
- Folders: hoist, hull, keel.
- Measure: hand steps in `R/docs/agents/project.md`: 4 -> 1. Publishes without a tap: 0.

### C-06 Doctor probes the gate triggers

- Problem: F5. 14 start-up failures here; consumers see a status that never reports.
- Proposal: `bosun doctor --remote` reads the repo/org Actions permissions API and the last runs
  of `risk`/`main-open`; a `startup_failure` or a blocked `pull_request_target` is one line with
  the settings link. `hoist apply --area github` sets the policy where the API allows. Document
  in `adopt-existing-repo.md`.
- Risk: the policy API for this block may be org-only; then doctor only reports. Low.
- Folders: bosun, hoist, keel.
- Measure: `startup_failure` runs per 100: today 14/300; target 0. Fresh public repo: gates
  report on PR #1.

### C-07 Splice bot PR that can merge

- Problem: F1, F6. Weekly cron; default-token PR has no CI.
- Proposal: `keel up` provisions the splice App (or reuses the signer App) so the bot PR runs
  CI; the action re-triggers CI itself when it only has `github.token` (close/reopen is banned,
  so use `workflow_dispatch` of `ci` on the branch). keelstack's release (and C-01 tag) sends a
  `repository_dispatch` to registered consumers; the cron stays as fallback.
- Risk: a registry of consumers is new state (use `hoist org`). Medium.
- Folders: splice, hull, hoist, keel.
- Measure: release -> consumer update PR green: today up to 7 days; target < 1 h.

### C-08 Version floor

- Problem: F4. Old bosun rejects new keys; skew is found by failure.
- Proposal: `.bosun/bosun.toml` and `splice.toml` carry `min_bosun`/`min_hoist`; the binary
  exits with "needs >= X, pinned Y: run `bosun pin --to X`". `min_splice = "0.3.0"` is raised to
  a lockstep number.
- Risk: low. Folders: bosun, splice, hull.
- Measure: skew failures end in one actionable line (test); 0 "unknown key" errors in consumers.

### C-09 hoist security baseline

- Problem: F7.
- Proposal: new area `security`: secret scanning + push protection, Dependabot alerts, private
  vulnerability reporting, allowed actions = SHA-pinned + listed owners, fork-PR approval for
  first-time contributors. `hoist check` reports drift; plan-gated items degrade with a warning.
- Risk: some settings are paid-plan only. Low. Folders: hoist, keel.
- Measure: `hoist check --area security` green on a fresh repo; items set by hand: 6 -> 0.

### C-10 Release job timeouts and advisory handling

- Problem: F2, F3.
- Proposal: `timeout-minutes` on all release jobs (build 30, others 10-15) in both templates;
  the release `advisories` job warns in the summary and blocks only on advisories in the crates
  being published, or with an owner override input.
- Risk: a known-vulnerable release can ship; owner sees it at the tap. Low. Folders: hull.
- Measure: jobs without timeout: 5 -> 0. Releases blocked by an unrelated advisory: 0.

### C-11 hoard for Rust, measured

- Problem: F2. Documented speedup unused; TS pin points at the archived repo.
- Proposal: benchmark template-rust render cold/warm with rust-cache vs hoard (the action
  exists); adopt only if >= 1.3x on cold. Move TS to `keelstackhq/keelstack/hoard@<sha>`.
- Risk: second cache layer = more failure modes; hoard never fails the build by design. Low.
- Folders: hoard, hull.
- Measure: benchmark table in `hoard/docs/benchmarks/`; TS source = monorepo.

### C-12 Consumer canary

- Problem: F4, F8. keelstack runs `unreleased` bosun; template breakage is found by anu.
- Proposal: a private canary repo per template, updated by the bump PR's ref before release;
  its cold CI and a dry-run release must be green for `release` to start. Weekly it also runs
  on main to catch advisory/toolchain rot.
- Risk: more minutes and one more repo to own. Medium. Folders: .github, hull, hoist, scripts.
- Measure: template bugs first seen in a real consumer: 2 in 10 days (#153, #165) -> 0.

### C-13 Template changelog in the update PR

- Problem: F1. The update PR shows a version number only.
- Proposal: the splice action adds the `hull` changelog entries between locked and new version
  to the PR body, with "needs human step" lines first.
- Risk: none. Folders: splice, hull. Measure: PR body lists entries (test); review time down.

### C-14 No PAT in `keel up`

- Problem: F6. 90-day PAT, no renewal, against D-014.
- Proposal: use the provisioner/splice App installation token (the spec already plans it); until
  then `hoist system check` tracks the PAT expiry.
- Risk: App permissions review by the owner. Medium. Folders: keel, hoist.
- Measure: human gates in `keel up`: 5 -> 4; tokens that expire silently: 0.

### C-15 Time the first run

- Problem: no number exists for `keel up` or first green CI.
- Proposal: `keel up` records per-step seconds and human-wait seconds in `.keel/` and prints a
  table; the hull e2e test stores it as an artifact.
- Risk: none. Folders: keel, hull.
- Measure: baseline exists; later rounds can target it (proposal: agent time < 10 min).

### C-16 `splice update --dry-run`

- Problem: only `adopt` has it; agents must run the update to see conflicts.
- Proposal: `--dry-run --json`: files replaced/merged/conflicting, migrations to run, exit 1 on
  conflicts. `keel migrate --dry-run` uses it.
- Risk: none. Folders: splice, keel. Measure: one call, no tree change, lists every conflict.

### C-17 Shared pins and workflow skeleton

- Problem: F4, F8. Hardcoded versions in TS YAML; ~40 duplicated files.
- Proposal: TS template gets `pins.toml` + `pins.mjs`; shared files move to one piece both
  templates include, replacing `sync-shared.mjs`.
- Risk: splice contract may need "include piece from sibling template". Medium.
- Folders: hull, splice. Measure: duplicated files 40 -> 0; hardcoded tool versions 3 -> 0.

### C-18 Release action integrity

- Problem: F7. `sha256` optional.
- Proposal: template passes the expected SHA256 from `pins.toml` (moved by C-04); action fails
  without it, or verifies the GitHub artifact attestation.
- Risk: none. Folders: hoist, hull. Measure: release run fails on a swapped asset (test).

## 3. Dropped

- "Use sccache": hoard's own benchmark says it did not help (`hoard/README.md:229-230`).
- "Per-tool versions": against D-023; C-01 gets the gain without it.
- "Raise the timeout again": hides the cause.
- berth: no consumer CI or first-run cost found beyond one tool install; no idea survives.

## 4. Open questions for the owner

1. C-01 changes D-023 (a template patch level). Acceptable?
2. C-03: daily advisory scan vs D-007 "crons at most weekly"?
3. What made anu *main* red on the advisories (F3)? The template code says it should not.
