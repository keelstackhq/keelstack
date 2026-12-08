# Improve R1: overview and observability (owner and agents)

Round 1 study, 2026-12-08, at main `2928ac4`. Read-only: five parallel deep reads of code, docs,
issues, PRs and CI runs; key lines spot-checked by hand. No code was changed.
Method limits: `keelstackhq/anu` is not readable from this session (GitHub scope), so the consumer
evidence comes from commit `2928ac4` and from the code paths. The `superpowers` and `caveman`
plugins were not available in the cloud session (see F6.6).

## 1. Findings

### F1. No view answers "what waits on whom"

| Command | API calls | Wall time | Shows | Does not show |
| --- | --- | --- | --- | --- |
| `bosun status` | 52, serial | 24.5 s | sessions, leases, issue counts per state, `main_red` number, budget | PRs, CI, verdicts, release, titles, ages, blocker, next step |
| `bosun digest` | 42, serial | 20.3 s | owner-waiting PRs, asks, merged in 24 h | red main, release tap, PRs waiting on CI/verdict, ages |
| `bosun approve --list` | 12 (0 ready PRs) | 6 s | ready PRs with sha + rule ids, `waiting[{pr,why}]` | age, rule reason, files per rule, URL |
| `bosun doctor` | 17 | 8.5 s | setup steps missing | runtime state |

Measured on a repo with 3 open PRs and 26 open issues; `--help` takes 8 ms, so the time is all network.

- F1.1 `status` runs one `list_issues` per state for 10 states (`bosun/src/cli/status.rs:63-68`),
  then `active_issues` repeats 5 of them and reads comments per issue (`bosun/src/app.rs:544-562`).
  Cost grows with open issues and PRs.
- F1.2 Every command is one repo: `ctx.repo` is `BOSUN_REPO` or the origin remote
  (`bosun/src/ctx.rs:212-226`). There is no `--repo` flag and no multi-repo loop.
- F1.3 No command prints an age ("waiting since"). Only lease `expires` exists.
- F1.4 No blocker role (owner, signer, CI, reviewer). `next` in `status` holds only
  `archive_session` calls (`status.rs:117-150`).
- F1.5 The release tap is invisible. No code reads `pending_deployments`; `release.yml:732` uses
  `environment: release`; the only guidance is prose in `docs/releasing.md` step 3.
- F1.6 Output is a JSON envelope only; `--json` is a no-op (`bosun/src/cli/mod.rs:104`).
  The owner has no table or one-line-per-item view.
- F1.7 Slack is the only push channel and is not configured in this repo (`bosun doctor` output).
  `notify` has no kind for "release waits" or "PR waits more than N hours".
- F1.8 `status` reads the `BOSUN_HALT` variable, gets 403 with the session token, and hides it.
- F1.9 `-v` logged no API calls; only `BOSUN_VERBOSE=1` did. `--help` does not say so.

### F2. Approvals need an explanation each time

- F2.1 `approve --list` prints rule ids only (`risk_from_status`, `bosun/src/core/approve.rs:54-63`).
  The `why` text per rule exists in `bosun/src/core/risk_default.toml` and is not printed.
- F2.2 The risk-check check run on the PR prints `Matched rules:\n- R-ci` only
  (`bosun/src/cli/risk_check.rs:936`). `why` and `evidence` (file and line) exist in
  `core/risk.rs:165-170` and in the step-log JSON, not on the PR page.
- F2.3 `files` in `--list` is the whole diff (cap 300), with no file-to-rule mapping.
- F2.4 The `message` field shows 7-char shas, but the owner command needs 40 hex; both are in the
  output in different fields (`core/approve.rs:121-172`).
- F2.5 A signer refusal exists only in the Actions step log. `sign` posts a comment only on success
  (`bosun/src/cli/approve.rs:978`); `signer.yml` writes no step summary. The PR keeps its old status,
  so "waiting" and "refused" look the same.

### F3. Preflight misses the GitHub Actions policy

- F3.1 The only Actions setting read anywhere is `actions/permissions/workflow`
  (`hoist/src/github.rs:848`, `hoist/src/ops/auth_check.rs:111`). Nothing reads
  `actions/permissions`, `selected-actions`, the fork-PR approval policy or
  `can_approve_pull_request_reviews`. Not in `bosun doctor`, not in `keel` preflight
  (`keel/src/steps/preflight.rs:377-560`), not in `hoist check`.
- F3.2 `pull_request_target` gates: `.github/workflows/main-open.yml:17`, `review.yml:18`,
  `risk.yml:34`, and the channel templates under `bosun/channel/pieces/core/files/.github/workflows/`.
- F3.3 Measured: 14 `startup_failure` runs in 22 minutes on 2026-12-08 (risk 5, main-open 5,
  review 4), all `pull_request_target` on one PR branch. Nothing reported them.
- F3.4 `main-health.yml:13` watches `workflows: [ci]` only. A `startup_failure` of a gate workflow
  means the required status never posts; the PR shows "risk-check pending" with no reason.
- F3.5 `doctor` checks the `release` environment's branch rule (`doctor.rs:265-318`) but not that it
  has a required reviewer.

### F4. Red main is not classified

- F4.1 `is_red = failure | timed_out | startup_failure` on the run conclusion only
  (`bosun/src/cli/main_health.rs:38`). `cancelled` on main is neither red nor green and is silent.
- F4.2 The issue body is one URL (`main_health.rs:44-55`): no job, no step, no class, no log tail.
- F4.3 `ci-ok` fails on any job that is not success or skipped (`.github/workflows/ci.yml:796`).
  A job cancelled by `timeout-minutes` in a post step therefore gives a red `ci-ok`, a red main and
  blocked PRs. This is the anu case; the fix in `2928ac4` only raised the timeout from 10 to 15.
- F4.4 Step data is available (`Github::run_attempt_jobs`, `bosun/src/github/mod.rs:212`) and is
  used only by `verdict_run.rs:264`.
- F4.5 No rerun of infra failures anywhere. `heal.rs` spends one of two agent rounds instead.
- F4.6 The Rust template caches with `Swatinem/rust-cache`
  (`hull/template-rust/pieces/base/files/.github/workflows/ci.yml.jinja:62`): no save bound, no
  `continue-on-error`. hoard's own save is bounded at 300 s and never fails the job
  (`hoard/action/src/vp.ts:11`, `lifecycle.ts:311-386`) but logs no save duration or size.
- F4.7 `ci-ok` writes no step summary; the only summary line in `ci.yml` is ci-hull's timing (`:494`).
- F4.8 Headroom: `ci` median 13.1 min, p90 14.2, max 16.3 (n=16). The Rust template cap is 15.
- F4.9 Main-red issues: 5 in 16 days; open for 11 min, 7.5 h, 14.6 h, 3.5 h and 22.7 h.

### F5. Issues pile up; followups cannot be triaged

- F5.1 PR #164 (`ae3e6d6`) closed 59 issues by hand, with four tables in `plans/sweep/`.
- F5.2 Bot issues with no auto-close: `bosun:process-fix` (`gate_missed.rs:64`), `bosun:fix-task`
  (`verdict.rs:478`), `bosun:lesson` (`lesson.rs:126`). Auto-close exists only for main-red and prereqs.
- F5.3 Followups issue #78: 48 open items, 0 ticked. An entry is
  `- [ ] #PR file:line [severity] claim` (`bosun/src/core/followups.rs:59-70`): no date, no sha, no
  folder. Ticked items are deleted on the next `add` (`:100`). Subcommands: `add` and `list` only.
- F5.4 15 plan issues sat in `bosun:state/ready` for 11 days, unclaimed, with no alert.
- F5.5 Open PRs #63 (draft, bot, 15 days) and #148 (9 days) carry no label or field that says who
  they wait on.
- F5.6 `docs/lessons.toml` is empty (32 bytes); lesson issue #75 is 14 days old and untriaged.
  Retirement after 30 days is a prompt line (`doctor.rs:97`), not code.
- F5.7 Leases show `expires`, not start time, PR link or last activity (`status.rs:46-61`).

### F6. Navigation

- F6.1 `decisions/DECISIONS.md` is 31 lines but 28,654 bytes; rows reach 1.1 KB. `check-index.sh`
  limits lines (60), not bytes. No status, folder or topic column; most rows have scope `all`.
- F6.2 Superseded rows are deleted (23 rows, 33 files, 9 superseded). Root `CLAUDE.md` and
  `AGENTS.md` cite D-006, which is not in the index.
- F6.3 Root `AGENTS.md` does not mention `SYSTEM.md`, `system.toml`, `REVIEW.md`, `governance/`,
  `.bosun/` or `plans/`.
- F6.4 61 top-level `bosun` subcommands, zero `help_heading` in `bosun/src/cli/mod.rs`.
- F6.5 Owner duties are spread over 6+ places (`docs/secrets.md`, `docs/releasing.md`,
  `bosun/AGENTS.md`, bosun README, D-009/D-014/D-025/D-027, issue #38). No daily page.
- F6.6 `.claude/settings.json:64-66` enables `superpowers@keelstack` and `caveman@keelstack` from a
  GitHub-pinned marketplace (`bosun/.claude-plugin/marketplace.json`). A cloud session without that
  network access starts without them, and nothing says so.
- F6.7 The SessionStart hook prints leases, kill switch and main-red (`bosun/src/hooks/session_start.rs:316-348`),
  but not the branch's PR state, owner-held count or other agents' claims.
- F6.8 The site publishes `agents/versions.json` (versions only). `bosun schema` exists
  (`bosun/src/cli/schema.rs`) and is not published. There is no generated repo map.
- F6.9 Stale notes: `site/CLAUDE.md` is template boilerplate with a dead `docs/agents/project.md`
  import; `bosun/CLAUDE.md` points to an empty `docs/superpowers/plans/`.

### F7. CI cost and budget are not visible in one place

- F7.1 `bosun gate ci-minutes` is a static lint (`bosun/src/cli/ci_minutes.rs`). Nothing reports
  minutes used, per-workflow cost or waste.
- F7.2 Measured over 7.5 days (200 runs): 9 of 26 `ci` runs cancelled (35%), 14 `startup_failure`.
- F7.3 Budget reports live on branch `bosun/budget-reports` behind draft PR #63; `reports/` is not on
  main. `tokens` is always `None` (`budget_report.rs:119`).
- F7.4 D-007 "push once per PR" is not measured: 26 of the last 30 merged PRs have more than one
  commit (310 commits in total; #66 has 84).
- F7.5 Error fixes: `BosunError::new` asserts a non-empty `fix` only in debug builds
  (`bosun/src/output.rs:83`). In a sample of 24 sites, about 7 were generic ("check the number").

## 2. Ideas, ranked

Impact 1-5 (5 = removes a daily owner or agent cost). Effort S (under 1 day), M (1-3 days),
L (more than 3 days). The top 5 are marked **TOP**.

### O-01 **TOP**: `bosun inbox`, one view of what waits on whom
- Problem: F1. Four commands, 6-25 s each, and none lists everything.
- Proposal: one read-only command. Rows: `who` (owner, signer, CI, reviewer, agent), `what` (PR,
  release run, red main, ask, stale bot issue), `age`, `why` (one line), `do` (exact command or URL).
  It reuses `approve::board`, adds `pending_deployments` for the release run, the main-red issue with
  its class (O-03) and asks. `--for owner|agent`, `--md` table, JSON as the default. `digest` and the
  Slack digest then render the same rows.
- Impact 5. Effort M. Risk: one more command; lower it by making `digest` a thin wrapper.
- Folders: bosun.
- Measure: the owner answers "what do I need to do now" with 1 command, under 5 s and under 15 API
  calls on this repo (today: 3 commands, 50 s, 106 calls, and the release tap is still missing).

### O-02 **TOP**: Actions-policy preflight and a `startup_failure` explainer
- Problem: F3. The owner found the `pull_request_target` policy settings alone; 14 silent failures.
- Proposal: (a) a `doctor` step, also run by `keel` preflight, that reads `actions/permissions`,
  `selected-actions`, `actions/permissions/workflow` (including `can_approve_pull_request_reviews`)
  and the fork-PR approval policy. It compares them with the actions that the workflow files use and
  with the `pull_request_target` gates. Each miss gives the Settings click-path as its fix.
  (b) A `doctor` step that the `release` environment has a required reviewer.
  (c) `main-health.yml` also watches risk, review, main-open, verdict, signer and release for
  `startup_failure`, and opens one deduplicated `bosun:process-fix` issue with the likely causes.
  (d) The `waiting[].why` text for "risk-check pending" names a recent `startup_failure` when one exists.
- Impact 5. Effort M. Risk: the policy endpoints need admin scope; degrade to "not checked (needs admin)".
- Folders: bosun, keel, hoist (shared reader), `.github/workflows` (owner approval, R-ci).
- Measure: a fresh repo with a restrictive policy fails `bosun doctor` with a click-path before the
  first PR; startup failures with no report within 10 minutes go to zero.

### O-03 **TOP**: classify red runs (infra or real) and rerun infra once
- Problem: F4. A post-step timeout looked like a real failure and blocked a consumer main.
- Proposal: `bosun main-health` reads `run_attempt_jobs` and sets a class: `test` (a named step
  failed), `infra-timeout` (all named steps passed and the job was cancelled or timed out in a post
  step), `infra-startup`, `infra-runner`, `cancelled`. For the infra classes it reruns the failed
  jobs once (`rerun-failed-jobs`) before it opens main-red. The issue body gets the job, step, class,
  the last 30 log lines and the next step. `heal` uses the same classifier for PR heads, so an infra
  failure does not cost an agent round.
- Impact 5. Effort M. Risk: a rerun can hide a flaky test; lower it by rerunning only infra classes
  and counting reruns in `bosun metrics`.
- Folders: bosun, `.github/workflows/main-health.yml`, bosun channel templates.
- Measure: main-red issues opened for infra causes go to zero; time from red to "cause known" drops
  from a manual click-through to zero; rerun count per week is visible.

### O-04 **TOP**: approval items that explain themselves
- Problem: F2. Each approval needed a chat explanation of the sha and the rule.
- Proposal: (a) the risk-check summary prints, per rule: id, `why`, and up to 5 evidence paths.
  (b) `approve --list` adds per item: `age`, `url`, `rules[{id, why, paths}]`, and one copy-paste
  line with the full sha. (c) A signer refusal posts one sticky PR comment (edited in place) and a
  step summary: head sha, reason, fix. (d) `message` shows the full sha where the owner must type it.
- Impact 4. Effort S. Risk: low; rule text on the PR is public to PR readers (it already is in logs).
- Folders: bosun, `.github/workflows/signer.yml` (R-ci).
- Measure: approvals that need a chat explanation go to zero; `owner_touches` per PR in `bosun metrics`.

### O-05 **TOP**: issue hygiene in code, so no manual sweeps
- Problem: F5.1, F5.2, F5.4. 59 issues closed by hand in one PR.
- Proposal: (a) auto-close: `fix-task` when its PR merges or closes; `process-fix` when a merged PR
  references the incident marker; the lesson issue when the lesson is recorded or rejected. (b) `reap`
  gains a stale report: bot issues older than N days, `state/ready` issues older than N days, draft
  bot PRs with no activity. The rows go into `inbox` (O-01); nothing is closed without a rule.
  (c) `status` gains counts per bot label with the oldest age.
- Impact 4. Effort M. Risk: a wrong auto-close; lower it by closing only on a merged-PR link and
  always with a comment that names the PR.
- Folders: bosun.
- Measure: open bot issues older than 7 days stay under 5 with no sweep PR; issues closed by a human
  per week.

### O-06: make `status` and `digest` fast
- Problem: F1.1. 52 serial calls and 24.5 s for 26 issues.
- Proposal: one `list_issues(state=open)` call, grouped locally by label; fetch comments only for
  leased issues; run the per-PR reads on 4-8 threads; cache per head sha within one process.
- Impact 4. Effort M. Risk: label parsing must match the per-state queries; cover with the existing tests.
- Folders: bosun.
- Measure: `status` under 3 s and under 10 calls; `digest` under 5 s, on this repo.

### O-07: followups with date, sha, folder and a `done` command
- Problem: F5.3. 48 items, none can be aged or grouped.
- Proposal: entry format gains `YYYY-MM-DD`, short sha and a folder derived from the path; `list`
  groups by folder and sorts by severity and age; `followups done <id> --pr N` ticks an item and
  moves it to a "done" comment, so history is kept; `add` warns on items older than 30 days.
- Impact 3. Effort S. Risk: migration of the 48 existing lines (parse old format as "undated").
- Folders: bosun.
- Measure: every item has an age; items older than 30 days are a visible count.

### O-08: cross-repo scope
- Problem: F1.2. keelstack and anu need separate runs in separate checkouts.
- Proposal: `[fleet] repos = [...]` in `.bosun/bosun.toml` and `--repo o/r` / `--fleet` on the
  read-only commands (`inbox`, `approve --list`, `digest`). Each row gains `repo`. Writes stay
  single-repo.
- Impact 4. Effort M. Risk: token scope differs per repo; print "not readable" per repo and continue.
- Folders: bosun. Depends on O-01.
- Measure: one command lists the owner's waiting items for 2 or more repos.

### O-09: bound the cache save in the templates
- Problem: F4.6, F4.8. The job timeout is the only bound; headroom is about 1 minute at p90.
- Proposal: in `hull/template-rust`, split rust-cache into restore plus a separate save step with
  `timeout-minutes: 3` and `continue-on-error: true`, or skip the save on PR runs. `ci-ok` treats
  "cancelled with all named steps green" as a warning line, not a failure, by reading the jobs API.
  hoard logs save duration and bytes in its job summary.
- Impact 4. Effort S. Risk: `ci-ok` reading the jobs API needs `actions: read`; a soft cache save
  can leave caches cold (visible through the hoard summary).
- Folders: hull, hoard, `.github/workflows/ci.yml`.
- Measure: zero red `ci-ok` runs where every named step passed.

### O-10: `ci-ok` step summary
- Problem: F4.7. A red check needs several clicks to find the step.
- Proposal: `ci-ok` writes a table to `$GITHUB_STEP_SUMMARY`: job, result, duration, first failed
  step, class (from O-03), link. `bosun ci-log` returns the same structure for agents.
- Impact 3. Effort S. Risk: low.
- Folders: `.github/workflows/ci.yml`, hull templates, bosun.
- Measure: clicks from a red check to the failing step: 1.

### O-11: decision index that an agent can filter
- Problem: F6.1, F6.2. 28.6 KB read per task; dead ids.
- Proposal: index rows of at most 160 chars; add `Status` (active, amended-by D-x) and `Folders`
  columns; keep superseded ids in a short "ended" list (id, replaced by); `check-index.sh` limits
  bytes per row and fails on a cited id (in any `AGENTS.md` or `CLAUDE.md`) that is in neither list.
- Impact 3. Effort M. Risk: rewriting 23 rows needs care; the rationale files do not change.
- Folders: decisions (D-002 PR), root notes.
- Measure: index under 6 KB; "decisions for folder X" is one grep; zero dead ids.

### O-12: owner page
- Problem: F6.5. Duties in 6+ places.
- Proposal: `docs/owner.md`, at most 60 lines: daily (run `bosun inbox`), per PR (how to approve,
  the rule table with one line each), per release (the tap), on red main, monthly (rotation, budget).
  Other docs link to it and stop repeating it. Issue #38 closes into it.
- Impact 3. Effort S. Risk: one more doc to keep true; keep it to pointers and commands.
- Folders: docs, root notes.
- Measure: one file answers "what must the owner do"; duplicate paragraphs removed.

### O-13: SessionStart shows the state of this branch
- Problem: F6.7. An agent starts without its PR state.
- Proposal: add 2-3 lines: the open PR for the current branch with `ci-ok`, verdict and risk state;
  the count of owner-held PRs; red main with its class. Limit: 2 API calls, 2 s timeout, silent on failure.
- Impact 3. Effort S. Risk: slower session start; the timeout bounds it.
- Folders: bosun (hooks).
- Measure: first-turn `bosun status` calls by agents drop; the hook stays under 2 s.

### O-14: group `bosun --help`; make `-v` work
- Problem: F6.4, F1.9. 61 flat commands.
- Proposal: `help_heading` groups (Owner, Task loop, Review and gates, Setup, Reports, Internal);
  hide hook and internal commands; a 5-line "start here" in `long_about`; `-v` turns on the API log.
- Impact 2. Effort S. Risk: none.
- Folders: bosun.
- Measure: `--help` shows 6 groups and at most 30 visible commands.

### O-15: generated repo map for agents
- Problem: F6.3, F6.8. No machine-readable "where is what".
- Proposal: extend the site facts generator to publish `agents/map.json`: folders, crates, check
  commands, bosun command list (from clap), active decisions with folders (after O-11). Root
  `AGENTS.md` gains one line each for `SYSTEM.md`, `REVIEW.md`, `governance/`, `plans/`.
- Impact 2. Effort M. Risk: a second source of truth unless it is generated and drift-tested like the facts.
- Folders: site, root notes.
- Measure: the drift test covers the map; root notes name every top-level path.

### O-16: CI usage report
- Problem: F7.1, F7.2. 35% of `ci` runs cancelled and nobody sees it.
- Proposal: `bosun metrics --ci`: per workflow runs, minutes, cancelled share, `startup_failure`
  count, p50/p90 duration against the job cap, pushes per PR (counts `synchronize` events, measures
  D-007). A weekly line goes into the digest.
- Impact 3. Effort M. Risk: the runs API is paged; cap at 7 days.
- Folders: bosun.
- Measure: the weekly digest carries the cancelled share and pushes per PR.

### O-17: budget report where people look
- Problem: F7.3. A side branch and a 15-day-old draft PR.
- Proposal: post the monthly totals as one edited comment on a pinned `bosun:report` issue (or into
  the digest); close draft PR #63; drop the long-lived branch. Fill or remove `tokens`.
- Impact 2. Effort S. Risk: loses the file history; the JSON can be a workflow artifact.
- Folders: bosun, `.github/workflows/budget-report.yml` (R-ci).
- Measure: zero long-lived bot PRs; the budget is one click from the inbox.

### O-18: release-waiting notice
- Problem: F1.5. The release tap depends on a GitHub email.
- Proposal: `release.yml` (in a job before `publish`) or `notify` posts "release vX.Y.Z waits for
  your tap: <run URL>" to the release PR and to Slack when configured. `inbox` shows the same row.
- Impact 3. Effort S. Risk: low. Depends partly on O-01.
- Folders: bosun, `.github/workflows/release.yml` (owner approval).
- Measure: time from "run waits" to tap; the row appears in `inbox`.

### O-19: plugin and notes drift check
- Problem: F6.6, F6.9.
- Proposal: `doctor` reports when an enabled plugin is not loaded in the session, with the fix
  (allow the host, or vendor the plugin); the session rules say what to do without them. Fix or
  delete the stale notes; add a link check for paths cited in `AGENTS.md` and `CLAUDE.md` to `ci-repo`.
- Impact 2. Effort S. Risk: low.
- Folders: bosun, site, root notes, `.github/workflows/ci.yml`.
- Measure: zero dead paths in notes; a session without plugins says so in its first message.

### O-20: enforce useful error fixes
- Problem: F7.5.
- Proposal: a test that walks the error sites and fails on a `fix` with no backtick command, path or
  URL, with an allowlist that can only shrink; make the empty-fix check a release-build check.
- Impact 2. Effort M. Risk: churn across about 520 sites; start with the 30% generic ones.
- Folders: bosun.
- Measure: share of fixes that carry a command or path goes from about 70% to over 95%.

## 3. Order and dependencies

1. O-04 and O-09 first (small, and they remove today's two repeated pains).
2. O-03, then O-10 (same classifier).
3. O-02 (needs one batched owner approval for workflow files).
4. O-06, then O-01, then O-08 and O-18 (the inbox needs fast reads; the fleet view needs the inbox).
5. O-05 and O-07 (issue hygiene), then O-11, O-12 and the rest.

Dropped as too vague or low value: a web dashboard on the site (the inbox command covers it and the
site is public), a GraphQL rewrite of the client (O-06 gets most of the gain with REST), and
per-agent activity timelines (no evidence of need yet).
