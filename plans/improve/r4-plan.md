# R4: implementation plan for the go items

Date 2026-12-08, base `claude/framework-improve` (tree of main `2928ac4` plus plan files).
Input: the go list of `r3-critique.md` section 3 (17 items). Size: about 5 hours wall clock,
5 sessions in parallel after one short prep step. Inside a track, tasks marked "parallel" have
disjoint files and can go to in-session implementer subagents at the same time (D-028).

## Rules for every track

- Branch from `claude/framework-improve`, one branch per track: `claude/fi-<track>`. Merge target
  is `claude/framework-improve`, never main. No tag, no release, no force-push (D-006, D-022).
- Touch only the files in the track's `touch:` list. If a compile error or a test forces a
  change outside it, stop and report to the orchestrator; do not edit the other file.
- Test first: write the failing test, see it fail for the stated reason, then the code.
- Never weaken a test: no deleted assertion, no `#[ignore]`, no loosened pattern. A test that
  pins old text changes only where the task says so.
- Not allowed in any track: `site/apps/site/**` (open PR #148), `Cargo.toml` version,
  `Cargo.lock`, `CHANGELOG.md`, `scripts/release-pr.sh`, `scripts/bump-version.sh`, any npm
  launcher `package.json`, `.github/**` of this repo, `decisions/**`. No new crate dependency
  (it would change `Cargo.lock`).
- Changelog: one fragment per track and folder, exactly one line `- <entry>`, in the folder's
  own `changelog.d/` (bosun, hoist, splice have one; hull uses the root `changelog.d/`). Names
  are given per track.
- Before the push, from the repo root: `cargo fmt --all --check`, then the checks of the track.
  Push once (D-007).
- Text that reaches a comment, a summary or an agent (file names, titles, branch names, rule
  paths) goes through `core::text::inert` and into a code span.

## Order

P first (30 to 45 min, one session). Then A to E in parallel; each merges into
`claude/framework-improve` on its own, in any order. Suggested merge order by risk:
D, C, E, A, B. A and B carry trust-root files, so the owner approves the final PR to main
once (flag list in section "Flags").

| Track | Model | Tasks | Touch summary |
| --- | --- | --- | --- |
| P prep | sonnet | 1 | `bosun/src/schema/data.rs` split into three text files |
| A trust | opus | 4 | merge budget and fix text, verdict text + reviewer agent, trust-root test walk, red-run classifier |
| B approve | opus | 4 | `approve --list`, risk-check summary, signer refusal summary |
| C views | sonnet | 5 | `status` single read + bot counts, `inbox`, `wait --once` short, `COMMANDS` test, `-v` |
| D templates | sonnet | 5 | Rust template CI and release timeouts, template docs, `splice diff` migrations, hoist action warning |
| E context | sonnet | 4 | loop and owner docs, config error names the pin, SessionStart PR line |

---

## Track P: prep (sonnet, 1 task, serial, first)

`touch:` `bosun/src/schema/data.rs`, `bosun/src/schema/data/*.txt`

### P1 Split the schema text so tracks do not share a file
- Goal: `DATA` is built from three files; its content is byte-identical to today.
- Files: `bosun/src/schema/data.rs`; new `bosun/src/schema/data/core.txt`,
  `bosun/src/schema/data/approve.txt` (entries `approve`, `risk-check`),
  `bosun/src/schema/data/views.txt` (entries `status`, `wait`, `digest`).
- Test first: add a unit test in `data.rs` that `DATA` contains `"\napprove = "`,
  `"\nrisk-check = "`, `"\nstatus = "`, `"\nwait = "` exactly once each. Before the code change,
  save `cargo run -p keel-bosun --locked -- schema > /tmp/schema.before`.
- Steps: move the entries; `pub const DATA: &str = concat!(include_str!("data/core.txt"),
  include_str!("data/approve.txt"), include_str!("data/views.txt"));`. Keep the entry order
  free: the parser is keyed by name (check `schema/mod.rs`; if order matters, keep the order by
  using more files, not by editing entries).
- Accept: `cargo run -p keel-bosun --locked -- schema | diff - /tmp/schema.before` is empty
  (if the output is ordered by position, compare sorted entries) and
  `cargo test -p keel-bosun --locked --test cli_schema --test cli_schema_all --test cli_schema_ts`.
- No changelog fragment (no behaviour change).

---

## Track A: trust (opus, 4 tasks, all parallel)

`touch:` `bosun/src/cli/merge.rs`, `bosun/src/cli/review_pack.rs`,
`bosun/src/cli/main_health.rs`, `bosun/src/core/ci_class.rs` (new), `bosun/src/core/mod.rs`,
`bosun/src/github/types.rs`, `bosun/channel/pieces/core/files/sections/review.md`,
`bosun/tests/channel_render/**`, `.claude/agents/reviewer.md`,
`bosun/docs/spec/07-gates.md`, `bosun/docs/spec/09-main-health.md`, `bosun/docs/defaults.md`,
`bosun/tests/trust_root_inputs.rs`, `bosun/tests/cli_merge*.rs`,
`bosun/tests/cli_review_pack*.rs`, `bosun/tests/cli_main_health*.rs`,
`bosun/changelog.d/claude-fi-trust.md`

Checks: `cargo clippy -p keel-bosun --all-targets --locked -- -D warnings`,
`cargo test -p keel-bosun --locked`, `cargo test -p keelstack-cli --locked`.

### A1 `merge` gets a finite HTTP budget and a correct fix (S02)
- Goal: `bosun merge` does not die at 120 s, and a root session with a lapsed registry record
  is told to run `bosun join`; a spawned session still gets the `handoff-pr` text.
- Files: `bosun/src/cli/merge.rs`, `bosun/tests/cli_merge.rs`.
- Test first: (1) a root caller with an expired record: `error.fix` contains `bosun join`;
  (2) a spawned caller (depth > 0 or a parent set): `error.fix` contains `handoff-pr` and not
  `bosun join`; (3) the budget in force during merge is 300 s (assert through the fake's
  recorded budget, or a small accessor next to `set_budget`, `bosun/src/github/http.rs:166`,
  read only).
- Steps: call `gh.set_budget(Some(300))` at the start of `run` (`merge.rs:60-100`); branch the
  refusal text at `merge.rs:23-47` on the caller's own record. No change to who may merge, no
  self-renew, no merge-method change.
- Accept: `cargo test -p keel-bosun --locked --test cli_merge`.

### A2 One stated threshold in the review text; reviewer agent contract (S01)
- Goal: a reviewer is never told that 0.85 is enough where merge needs 0.9, and the reviewer
  subagent returns a verdict JSON as its final message.
- Files: `bosun/src/cli/review_pack.rs` (`:30` instructions), `C/sections/review.md` (`:5`),
  `.claude/agents/reviewer.md`, `bosun/docs/spec/07-gates.md` (`:156`, `:209-211`),
  `bosun/docs/defaults.md` (`:67`), `bosun/tests/cli_review_pack*.rs`,
  `bosun/tests/channel_render/**` (snapshots that hold the section).
- Test first: in a `cli_review_pack` test, `data.instructions` contains "0.9" and "merge", does
  not contain "to a file", and names `bosun verdict comment <pr> --from -`.
- Steps: text says: approve is `>= 0.85` (D-022); a repo with `verdicts_needed = 1` merges only
  at `>= 0.9` (D-028), so give 0.9 or request changes. `APPROVE_MIN` (`core/verdict.rs:8`) and
  `VERDICT_MIN_CONFIDENCE` (`core/risk.rs:1603`) do not change. Reviewer agent: input is the
  pack JSON; final message is only the verdict JSON from `verdict_skeleton` with
  `chunks_reviewed` filled; it never posts and never uses another session id (the orchestrator
  relays; `relayer_excluded`, `core/risk.rs:1735-1755`, stays as is). Regenerate the channel
  snapshots with the documented command of `bosun/tests/channel_render.rs`.
- Accept: `rg -n '0\.85' bosun/src/cli/review_pack.rs .claude/agents` finds nothing;
  `cargo test -p keel-bosun --locked --test channel_render --test cli_review_pack_chunks`.

### A3 `trust_root_inputs` lists files through git (S03)
- Goal: a local `target/release/bosun` or any ignored file no longer changes the test result;
  untracked files that are not ignored are still seen.
- Files: `bosun/tests/trust_root_inputs.rs` only.
- Test first: a unit test in the file: in a temp git repo with an ignored `target/release/bosun`
  and an untracked `.claude/new-hook.sh`, the lister returns the hook and not the binary; in a
  temp dir with no `.git`, it returns the same as the disk walk.
- Steps: change only `walk()` (`:50`) to `git ls-files -co --exclude-standard -z`, with the
  disk walk as fallback when git fails. `is_file()` (`:99`) and `close()` stay. In the PR body,
  state the reason (R-weaken reads this file).
- Accept: `cargo build --release -p keel-bosun --locked && cargo test -p keel-bosun --locked
  --test trust_root_inputs`.

### A4 Red-run classifier for main-health (S11)
- Goal: a main-red issue says what failed. Classes: `test` (a named user step failed, also when
  the run is cancelled), `gate-skipped` (only an aggregator job such as `ci-ok` failed and all
  other jobs are skipped), `cancelled-superseded` (cancelled and a newer run of the same
  workflow and branch exists), `infra-startup` (conclusion `startup_failure`, no jobs),
  `unknown`. A timeout is never infra.
- Files: new `bosun/src/core/ci_class.rs`, `bosun/src/core/mod.rs`,
  `bosun/src/cli/main_health.rs` (`:38`, `:44-55`), `bosun/src/github/types.rs` (`RunJob` at
  `:621`: add `conclusion: Option<String>` with `#[serde(default)]`),
  `bosun/docs/spec/09-main-health.md`, `bosun/tests/cli_main_health*.rs`.
- Test first: pure unit tests in `ci_class.rs` with the five cases the prototype got wrong
  (r3 section 2, P1) plus one per class; one `cli_main_health` test that the issue body has
  lines `class:`, `job:`, `step:`.
- Steps: `classify(run_conclusion, jobs, newer_run_exists) -> Class` is pure. `main_health`
  calls the existing `run_attempt_jobs` (`github/mod.rs:212`, read only) and writes class, job
  and step names (inert) into the body. `is_red` is unchanged. No rerun, no log tail, no
  workflow change. If `RunJob { .. }` literals elsewhere stop compiling (2 sites), report
  instead of editing outside the touch list; the fallback is a separate struct in `ci_class.rs`.
- Accept: `cargo test -p keel-bosun --locked ci_class` and
  `cargo test -p keel-bosun --locked --test cli_main_health`.

---

## Track B: approve (opus, 4 tasks; B1 parallel, B2 then B3 then B4 serial)

`touch:` `bosun/src/cli/approve.rs`, `bosun/src/core/approve.rs`,
`bosun/src/cli/risk_check.rs`, `bosun/src/schema/data/approve.txt`,
`bosun/docs/spec/08-risk.md`, `bosun/tests/cli_approve*.rs`, `bosun/tests/cli_risk*.rs`,
`bosun/tests/cli_signer_approve.rs`, `bosun/tests/cli_signed_approve.rs`,
`bosun/changelog.d/claude-fi-approve.md`

Checks: as track A. `bosun/src/core/risk.rs` and `core/risk_default.toml` are read only.

### B1 The risk-check summary explains each rule (S10 a)
- Goal: the check-run summary on the PR shows, per matched rule: id, `why`, up to 5 evidence
  paths. Today it shows ids only (`cli/risk_check.rs:936`).
- Files: `bosun/src/cli/risk_check.rs`, `bosun/tests/cli_risk.rs`.
- Test first: a PR that changes `.github/workflows/x.yml`: the summary contains `R-ci`, the
  rule's `why` text and `` `.github/workflows/x.yml` ``; a file named
  `` a`b @owner [x](y).yml `` appears neutralised (no raw backtick break, no `@owner` mention).
- Steps: build the summary from `matches[].why` and `matches[].evidence`
  (`core/risk.rs:165-170`); cap 5 paths per rule and add "+N more".
- Accept: `cargo test -p keel-bosun --locked --test cli_risk --test cli_risk_pending`.

### B2 `approve --list` items explain themselves (S10 b, d)
- Goal: each `ready` item has `age_hours`, `url`, `rules: [{id, why, paths}]`; the `message`
  shows the full 40-hex sha where the owner must type it; with nothing ready and nothing held
  the `hint` is left out.
- Files: `bosun/src/cli/approve.rs` (`ready_json` `:501`), `bosun/src/core/approve.rs`
  (`batch_message` `:158-172`, display only), `bosun/src/schema/data/approve.txt`,
  `bosun/docs/spec/08-risk.md`, `bosun/tests/cli_approve.rs`, `cli_approve_message.rs`.
- Test first: (1) a ready PR: `rules[0].why` is not empty, `url` ends in `/pull/N`,
  `age_hours` is a number; (2) the message contains the 40-hex head; (3) empty board: no `hint`
  key and the output is under 200 bytes; (4) the existing tests at `cli_approve.rs:142` and
  `:731` (D-025 and cloud guidance when something is ready) stay unchanged and green.
- Steps: add the fields as optional keys in the schema (`rules?`, `age_hours?`, `url?`);
  `risk_from_status` stays. The per-rule `why` comes from the loaded risk rules by id; a rule id
  that is not found gives `why: "unknown rule"`, never an error. `parse_target`
  (`core/approve.rs:103`) and every approval check stay untouched.
- Accept: `cargo test -p keel-bosun --locked --test cli_approve --test cli_approve_message
  --test cli_schema_all`.

### B3 A waiting PR names a gate workflow that failed to start (S12a)
- Goal: `waiting[].why` says "risk-check pending: workflow `risk` had `startup_failure` on this
  head; the owner checks Settings > Actions" instead of only "pending".
- Files: `bosun/src/cli/approve.rs`, `bosun/tests/cli_approve.rs`.
- Test first: a fake run with conclusion `startup_failure` for the head: `why` contains
  `startup_failure` and the workflow name. A failed runs read leaves the old `why` (no error).
- Steps: for PRs in `waiting` only, call the existing `workflow_runs_of(head)`
  (`github/mod.rs:215`, read only); filter on the client side. No schema change.
- Accept: `cargo test -p keel-bosun --locked --test cli_approve`.

### B4 A signer refusal is visible in the run (S10 c, reduced)
- Goal: when `bosun approve --sign` (the signer job) refuses, the reason, head sha and fix are
  appended to the file in `$GITHUB_STEP_SUMMARY` when that variable is set. No PR comment, no
  change to `.github/workflows/signer.yml`.
- Files: `bosun/src/cli/approve.rs` (sign path near `:978`), `bosun/tests/cli_signer_approve.rs`.
- Test first: with `GITHUB_STEP_SUMMARY` pointing at a temp file and a refusing case, the file
  holds the head sha, the reason and the fix; without the variable nothing is written and the
  exit code is as before.
- Steps: append only (never truncate); a write error is ignored; the refusal decision and the
  exit code do not change.
- Accept: `cargo test -p keel-bosun --locked --test cli_signer_approve`.

---

## Track C: views (sonnet, 5 tasks; C1 first, then C2 to C4 parallel, C5 last)

`touch:` `bosun/src/cli/mod.rs`, `bosun/src/main.rs`, `bosun/src/cli/status.rs`,
`bosun/src/cli/wait.rs`, `bosun/src/cli/inbox.rs` (new), `bosun/src/app.rs`,
`bosun/src/github/mod.rs`, `bosun/src/github/http.rs`, `bosun/src/schema/data/views.txt`,
`bosun/docs/spec/01-summary.md`, `bosun/docs/spec/05-spawn.md`, `bosun/tests/cli_basics.rs`,
`bosun/tests/cli_status*.rs`, `bosun/tests/cli_wait*.rs`, `bosun/tests/cli_inbox.rs` (new),
`bosun/changelog.d/claude-fi-views.md`

Checks: as track A. `bosun/src/cli/approve.rs` and `digest.rs` are read only (`approve::board`
is called, not changed). `bosun/src/github/types.rs` belongs to track A: new types go into
`github/mod.rs` or `inbox.rs`.

### C1 `COMMANDS` equals the clap enum (S05)
- Goal: the envelope names every command. Today 7 of 61 are missing from `COMMANDS`
  (`cli/mod.rs:274-330`), and `main.rs:86` then reports a wrong name.
- Files: `bosun/src/cli/mod.rs`, `bosun/tests/cli_basics.rs`.
- Test first: a test that the set of `Cli::command().get_subcommands()` names (hidden ones
  included) equals `COMMANDS`. It fails and lists the missing names.
- Steps: add the missing names. Do not hide or regroup commands (`cli_basics.rs:58` pins the
  help list).
- Accept: `cargo test -p keel-bosun --locked --test cli_basics`.

### C2 `-v` works (S05)
- Goal: `bosun -v status` logs API calls as `BOSUN_VERBOSE=1` does.
- Files: `bosun/src/main.rs` or `bosun/src/cli/mod.rs` (`:107-108`), `bosun/src/github/http.rs`
  (`:151`).
- Test first: `bosun -v status` against the fake prints at least one `GET ` line on stderr;
  without `-v` and without the variable, none.
- Steps: pass the flag into the HTTP client constructor; no `std::env::set_var`.
- Accept: `cargo test -p keel-bosun --locked --test cli_basics`.

### C3 `status` reads open issues once and counts bot issues (S08, S16)
- Goal: `status` makes one paged open-issues read instead of 17 list calls, and shows
  `bot_issues: [{label, count, oldest_days}]` for `bosun:process-fix`, `bosun:fix-task`,
  `bosun:lesson` and `stale_ready: {count, oldest_days}` for `bosun:state/ready`.
- Files: `bosun/src/cli/status.rs` (`:63-68`), `bosun/src/app.rs` (new helper next to, not
  inside, `active_issues_with` `:544-562`), `bosun/src/schema/data/views.txt`,
  `bosun/docs/spec/01-summary.md`, `bosun/tests/cli_status*.rs`.
- Test first: (1) the fake counts list calls: `status` makes at most 2 issue-list calls
  (bulk + halt); (2) an issue with two state labels is counted once, in the first state of
  `State::ALL`; (3) pull requests in the bulk read are dropped; (4) a failed halt read still
  fails closed as today; (5) `bot_issues` and `stale_ready` have the right counts and ages.
- Steps: helper `open_issues_grouped()` pages with the existing `get_all`; `status` uses it for
  the state counts, main-red and process-red. `halt_reason` (`status.rs:38`) stays its own
  read. `active_issues`, `active_issues_blocking`, `claim`, the hook cache: not touched.
- Accept: `cargo test -p keel-bosun --locked --test cli_status`; by hand
  `BOSUN_VERBOSE=1 bosun status 2>&1 | grep -c 'GET '` is under 10.

### C4 `wait --once` prints the short form (S05)
- Goal: `wait --pr N --once` prints failing and pending check names plus counts; the full check
  map only with the global `--full` (`cli/mod.rs:94-100`).
- Files: `bosun/src/cli/wait.rs`, `bosun/src/schema/data/views.txt`,
  `bosun/docs/spec/05-spawn.md` (or the section that documents `wait`), `bosun/tests/cli_wait.rs`.
- Test first: 26 green checks: the output has `checks: {ok: 26, failing: [], pending: []}` and
  is under 400 bytes; with `--full` the output equals today's. The existing assertions at
  `cli_wait.rs:38`, `:55`, `:146` on `before/after.checks` run with `--full` added; no assertion
  is removed.
- Steps: trim only the printed value; the snapshot comparison (`wait.rs:84`) keeps the full
  data.
- Accept: `cargo test -p keel-bosun --locked --test cli_wait --test cli_wait_keepalive
  --test cli_wait_marker`.

### C5 `bosun inbox`: what waits on whom (S09)
- Goal: one read-only command. Rows `{who, what, ref, age_hours, why, do}`; `who` is owner,
  signer, ci, reviewer or agent. Sources: `approve::board` (ready = owner, waiting = ci or
  reviewer by its `why`), the main-red issue, open asks, a release run that waits for the
  environment tap (`GET /repos/{o}/{r}/actions/runs/{id}/pending_deployments`), `bot_issues`
  and `stale_ready` from C3. `--for owner|agent` filters; `--md` prints a table.
- Files: new `bosun/src/cli/inbox.rs`, `bosun/src/cli/mod.rs` (command, `COMMANDS`),
  `bosun/src/github/mod.rs` (`pending_deployments` with a default trait body that returns
  "unknown", so existing fakes compile), `bosun/src/schema/data/views.txt`,
  `bosun/docs/spec/01-summary.md`, new `bosun/tests/cli_inbox.rs`.
- Test first: (1) one ready PR gives an owner row whose `do` holds `/bosun approve` with the
  full 40-hex sha; (2) a waiting PR gives a ci or reviewer row and no approve command;
  (3) a waiting release run gives an owner row with the run URL; when the read fails the row's
  `why` is "unknown", the row is not dropped; (4) a PR title with markdown and `@name` is
  neutralised; (5) `--md` prints one line per row; (6) no write call reaches the fake.
- Steps: reuse `approve::board(gh, ctx, true)`; do not change `approve.rs` or `digest.rs`.
  Add the row "resume" for a lease held by this session (`do`: `bosun resume`).
- Accept: `cargo test -p keel-bosun --locked --test cli_inbox --test cli_basics
  --test cli_schema_all`; by hand `time bosun inbox` under 5 s, under 15 GETs with `-v`.

---

## Track D: templates (sonnet, 5 tasks; D1 then D2 serial, D3 to D5 parallel)

`touch:` `hull/scripts/lib/ci-tasks.mjs`, `hull/scripts/ci-timing.mjs`,
`hull/template-rust/pieces/base/files/.github/workflows/ci.yml.jinja` (generated),
`hull/template-rust/pieces/base/files/.github/workflows/release.yml`,
`hull/template-rust/pieces/base/files/README.md`,
`hull/template-rust/pieces/base/files/docs/agents/project.md`, `hull/tests/**`,
`splice/src/ops/diff.rs`, `splice/src/output.rs`, `splice/docs/template-format.md`,
`splice/tests/cli_diff.rs`, `hoist/release/action.yml`, `hoist/tests/action_version.rs`,
`hoist/tests/explain_template_rust.rs` (new), `changelog.d/claude-fi-templates.md`,
`splice/changelog.d/claude-fi-templates.md`, `hoist/changelog.d/claude-fi-templates.md`

Checks: `pnpm --dir hull install && pnpm --dir hull test && pnpm --dir hull lint &&
pnpm --dir hull format:check`; `cargo clippy -p keel-splice -p keel-hoist --all-targets --locked
-- -D warnings`; `cargo test -p keel-splice -p keel-hoist -p keelstack-cli --locked`.
Never edit `ci.yml.jinja` by hand: change `ci-tasks.mjs`, then `pnpm --dir hull run gen:ci`.
The file names under `hull/template-rust/**/.github/workflows/` match R-ci: flag in the PR.

### D1 Rust template CI: cache save on main only, honest budget text (S13)
- Goal: PR and merge-queue runs only restore the rust cache, so a cache post-step cannot cancel
  a green PR job; the "45 s typical PR" text is replaced for Rust.
- Files: `hull/scripts/lib/ci-tasks.mjs` (`rust-cache` step `:150`, duration step `:191`,
  `RUST_CI_PLAN` `:470`), generated `ci.yml.jinja`, `hull/tests/rust-template.test.mjs`
  (next to `:143`), `hull/tests/fixtures/rust-ci.yml.before`,
  `hull/tests/fixtures/github-workflows.sha256.json` (the `rust` and `rust-circleci` hashes),
  `hull/scripts/ci-timing.mjs` (default `--budget` for Rust only if it has one), `R/README.md:22`.
- Test first: in `rust-template.test.mjs`: the rendered `ci.yml` has
  `save-if: ${{ github.ref == 'refs/heads/main' }}` under the rust-cache step and does not
  contain "45 s". The TS test `hull/tests/ci-workflow.test.mjs:308` (/45 s/) stays unchanged
  and green: give Rust its own duration body, do not edit the shared one.
- Steps: budget text for Rust: "cold build up to the job timeout; measure with
  `node scripts/ci-timing.mjs`" until a number is measured in a consumer. No job split
  (D-007). CircleCI output must not change (`rust-circleci.test.mjs:105` already saves on the
  default branch only).
- Accept: `pnpm --dir hull test`.

### D2 Rust template release jobs have timeouts (S13)
- Goal: `detect`, `advisories`, `build`, `publish`, `prepare` in the Rust template release
  workflow have `timeout-minutes` (15, 15, 30, 20, 15, as the TS template at
  `T/.github/workflows/release.yml:21,76,126,171`).
- Files: `R/.github/workflows/release.yml` (`:35,98,115,163,215`), the sha256 fixture, one new
  assertion in `hull/tests/rust-template.test.mjs`.
- Test first: every job of the rendered `release.yml` has `timeout-minutes`.
- Accept: `pnpm --dir hull test`.

### D3 Template docs: `hoist apply` creates the environments (S18a)
- Goal: the hand step "create `splice-bot` and `release-pr` before moving tokens" becomes "run
  `hoist apply`; it creates both with a `main` branch policy".
- Files: `R/docs/agents/project.md` (`:18-28`), `R/README.md` (`:41`), new
  `hoist/tests/explain_template_rust.rs`.
- Test first: the hoist test reads the two workflow files of the template from the repo
  (`splice.yml`, `release.yml`), runs the workflow scan (`hoist/src/repo/workflows.rs:351` path)
  and asserts both environments with branches `["main"]`. If the scan needs a rendered tree,
  use a minimal fixture copy inside the test's temp dir.
- Steps: text only in the template. `hull/tests/release-hooks.test.mjs:33` and
  `base.test.mjs:27` must stay green without edits.
- Accept: `cargo test -p keel-hoist --locked --test explain_template_rust && pnpm --dir hull test`.

### D4 `splice diff` lists the migrations it would run (S24)
- Goal: `splice --json diff` has `migrations: [version]` (and the `[[remove]]` paths), so an
  agent sees the whole update without running it.
- Files: `splice/src/ops/diff.rs` (`:15-46`), `splice/src/output.rs`,
  `splice/docs/template-format.md` (section 8), `splice/tests/cli_diff.rs`.
- Test first: a fixture with one migration between the locked and the new version: the JSON
  lists it; `git status --porcelain` is empty after the call; the exit code is as today.
- Steps: reuse the list `prepare` builds (`splice/src/ops/update.rs:527-549`). An added key
  only; no exit-code change (that is a contract question for the owner).
- Accept: `cargo test -p keel-splice --locked --test cli_diff && cargo test -p keelstack-cli --locked`.

### D5 Release action warns when `sha256` is missing (S25)
- Goal: `hoist/release` prints `::warning::` when `sha256` is empty; it stays optional.
- Files: `hoist/release/action.yml` (`:38-44`, `:93-95`), `hoist/tests/action_version.rs`.
- Test first: the test asserts that the download step holds a branch for the empty value that
  echoes `::warning::` and that the non-empty branch still verifies.
- Accept: `cargo test -p keel-hoist --locked --test action_version`.

---

## Track E: context (sonnet, 4 tasks, all parallel)

`touch:` `.claude/loop.md`, `bosun/AGENTS.md`, `AGENTS.md`, `docs/owner.md` (new),
`bosun/src/config.rs`, `bosun/tests/pinned_config.rs`, `bosun/docs/spec/03-layout.md`,
`bosun/src/hooks/session_start.rs`, `bosun/tests/hook_session_start.rs`,
`bosun/docs/spec/04-lifecycle.md`, `bosun/changelog.d/claude-fi-context.md`

Checks: as track A. `.claude/loop.md` is a trust-root file: flag in the PR.

### E1 One loop text and the resume steps (S06, S33)
- Goal: `.claude/loop.md` no longer states a second loop; it points to "The loop for one task"
  in `bosun/AGENTS.md` and holds the resume steps after a lost container. Step 6 of
  `bosun/AGENTS.md` matches the reviewer contract of A2.
- Files: `.claude/loop.md`, `bosun/AGENTS.md`.
- Test first: run `cargo test -p keel-bosun --locked --test ci_minutes_in_ci` before and after;
  it pins the gate for-loop line and must stay green without edits. `bosun/src/cli/spawn.rs:572`
  needs the heading "The loop for one task": do not rename it.
- Steps: `loop.md` (at most 12 lines): link; "after a restart: `bosun resume` (renews the join and your leases, lists
  your PRs), check out the pushed branch, run the gate loop again (stamps live in the git dir
  and are lost with the container), then go on at the step you were in". Step 6: pack with `bosun review-pack`, a
  reviewer subagent returns the verdict JSON, relay with `bosun verdict comment <pr> --from -`;
  name `verdict post` only for repos without `[checks]`; merge needs 0.9 here (D-028). Do not
  edit `bosun/channel/**` (track A owns it).
- Accept: the test above; `wc -l .claude/loop.md` is at most 12.

### E2 Owner page and complete root notes (S06)
- Goal: one page answers "what must the owner do"; root `AGENTS.md` names every top-level path.
- Files: new `docs/owner.md` (at most 60 lines), `AGENTS.md`.
- Steps: `docs/owner.md`: daily (`bosun inbox --for owner`, or `bosun approve --list` until
  track C is merged), per PR (the approve command, one line per risk rule from
  `bosun/src/core/risk_default.toml`), per release (the tap; link `docs/releasing.md`), red
  main, monthly (rotation: link `docs/secrets.md`). Pointers and commands only, no copied
  paragraphs. `AGENTS.md` "Where notes live" gains one line each for `SYSTEM.md`,
  `system.toml`, `REVIEW.md`, `governance/`, `.bosun/`, `plans/`, `docs/owner.md`.
  Do not edit `docs/releasing.md` or `docs/secrets.md`.
- Test first: none possible beyond a link check: every path named in the two files exists
  (`for p in ...; do test -e "$p"; done` in the PR description).
- Accept: `wc -l docs/owner.md` is at most 60; `bash decisions/scripts/check-index.sh` still
  passes (nothing in `decisions/` changed).

### E3 An unknown config key names the pin (S04)
- Goal: when `.bosun/bosun.toml` has a key this binary does not know and `.bosun/version` is
  newer than the running version, `error.fix` says "this repo pins bosun X, you run Y: run the
  pinned version (`bosun pin`)". Otherwise the error is as today.
- Files: `bosun/src/config.rs` (`parse_toml` `:602-613`, `Config::load` `:921`),
  `bosun/tests/pinned_config.rs`, `bosun/docs/spec/03-layout.md`.
- Test first: pin `9.9.9` plus an unknown key: exit 3 and `error.fix` contains `9.9.9`; pin
  equal to the running version, or `unreleased`: the fix text of today, byte for byte.
- Steps: the error stays an error (no warning mode, `deny_unknown_fields` stays on all 21
  structs); only the fix text gets the extra sentence.
- Accept: `cargo test -p keel-bosun --locked --test pinned_config`.

### E4 SessionStart shows the PR of this branch (S32)
- Goal: the hook context gains one line `PR #N: draft|open|merged (<title>)` for the current
  branch, from one list call by head; silent when there is none or the read fails.
- Files: `bosun/src/hooks/session_start.rs` (`context`, `:316-348`),
  `bosun/tests/hook_session_start.rs`, `bosun/docs/spec/04-lifecycle.md`.
- Test first: the fake holds an open PR for the branch: the output has the line; a failing fake
  read: the output equals today's and the hook exits 0; the title is neutralised.
- Steps: use an existing pulls-by-head read of the `Github` trait (`github/mod.rs`, read
  only). If none exists, report: `github/mod.rs` belongs to track C.
- Accept: `cargo test -p keel-bosun --locked --test hook_session_start`.

---

## Flags

- `.github/**` of this repo: no task touches it.
- Template workflow files (match R-ci by name): D1, D2. Owner-held.
- Trust-root or autonomous-denied files: A1 (`cli/merge.rs`), A2 (`cli/review_pack.rs`,
  `.claude/agents/reviewer.md`), A3 (`tests/trust_root_inputs.rs`, R-weaken: the PR body gives
  the reason), A4 (`cli/main_health.rs`), B1 to B4 (`cli/risk_check.rs`, `cli/approve.rs`,
  `core/approve.rs`), E1 (`.claude/loop.md`).
- Decisions: none changed. Two owner questions stay open as text: narrow R-ci for mechanical
  version bumps (S22); a scheduled advisory scan in this repo (S14b).
- PR #166 (release 0.27.1) changes version files in every folder. Merge main into
  `claude/framework-improve` after it lands and before the tracks start, so no track sees a
  version conflict.

## Next wave (not in this plan)

S07 `gate --set` (sound design in r3 finding 8; needs `cli/mod.rs` and a schema file after
track C), S15 followups (`list --area`, `done`, items in the pack), heal use of the classifier,
`digest` rendering the inbox rows, then the owner batch: S14b, S28, S17, S20.
