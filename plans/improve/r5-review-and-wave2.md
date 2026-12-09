# R5: review of wave 1 and the wave 2 plan

Scope of the review: `git diff origin/main...HEAD` on `claude/framework-improve` at `9ff1b5ad`
(83 files, +4222 −345). Four independent opus reviewers, one per chunk; two verifiers checked
the wave 2 inputs in code. Nothing in this round changed code.

## 1. Review result

| Chunk | blocker | major | minor | verdict |
| --- | --- | --- | --- | --- |
| 1 bosun approve / risk / merge | 0 | 1 | 7 | changes needed |
| 2 bosun views / status / inbox / wait | 0 | 2 | 8 | changes needed |
| 3 bosun trust / main-health / context / docs | 0 | 2 (+1 downgraded) | 8 | changes needed |
| 4 hull / splice / hoist templates | 0 | 0 | 6 | approve |
| **Total** | **0** | **5** | **29** | |

No blocker: nothing here breaks main, a release, security or data. The five majors are wrong
behaviour an owner or agent will hit. Each was re-read in the code by the orchestrator after
the reviewer reported it.

Majors, in one line each:

- **R1-01** `bosun/src/core/approve.rs:88-92`, `bosun/src/cli/approve.rs:261-263`: B3 misses its
  main case. With no `risk-check` status on the head (the risk workflow never started),
  `readiness()` returns `NotWaiting` and `startup_why` is never called.
- **R2-01** `bosun/src/cli/inbox.rs:103-158`: `pr_rows` lists the open PRs again and re-reads
  `gate_history` and `check_runs` per PR that is not ready, which the board already did
  (about 2N+2 extra GETs; over the C5 limit of 15 with a few open PRs).
- **R2-02** `bosun/src/cli/inbox.rs:107-110`: when the second `list_pulls` fails the function
  returns `Ok(())`; every ready owner row is dropped with no `skipped` entry.
- **R3-01** `bosun/src/cli/main_health.rs:186-197`: `run_ids` takes attempt 1 when the URL has
  no attempt; `main-health.yml:111` passes `workflow_run.html_url`, which never has one. After
  a re-run the issue body describes the wrong attempt.
- **R3-02** `bosun/src/cli/main_health.rs:199-212`: a job's conclusion is derived from its
  steps. A job killed by a timeout reads as `cancelled` (class `unknown`, no job named); a
  failed job with no steps reads as `skipped` and can give `gate-skipped`, hiding a real red.

Downgraded by the orchestrator: **R3-03** (reported major, kept as minor). The loop text and
the pack text tell the reviewer to keep a scratchpad copy of the verdict while
`.claude/agents/reviewer.md` says it never edits files. The reviewer has Bash and two reviewers
of this round did write scratchpad files, so the step works; the two texts only disagree.

Not from wave 1 (checked): one `pnpm --dir hull test` run in this container gave 10 failures.
Eight are `ready.mjs` tests that need Node 24 (the container has 22.23.5); two are guard tests
that tripped on a long `TMPDIR` path used for that run. The same run left 1057 temp dirs.

### Findings, chunk 1 (approve, risk-check, merge)

| ID | sev | path:line | problem | concrete fix |
| --- | --- | --- | --- | --- |
| R1-01 | major | bosun/src/core/approve.rs:88-92, bosun/src/cli/approve.rs:261-263 | B3 misses its main case. `risk.yml` posts the `risk-check` pending status itself (`cli/risk_check.rs:89`), so a gate workflow that ends with `startup_failure` leaves no `risk-check` status at all. `readiness()` then returns `NotWaiting`, the PR is neither waiting nor ready, and `startup_why` never runs. The owner never sees the S12a case. The test (`cli_approve_startup.rs:17-26`) seeds a pending status first, so it never covers the real case. | In `board_of`, when `readiness` returns `NotWaiting` and there is no `risk-check` status (or check run) on the head, call `workflow_runs_of(head)`. If any run there ended with `startup_failure`, push it to `waiting` with a `why` like "no risk-check on this head; workflow `X` had `startup_failure` ...". Add a test with no status and one startup_failure run. |
| R1-02 | minor | bosun/src/cli/approve.rs:139-145 | `startup_why` counts every `startup_failure` run ever seen on the head. It does not keep only the newest run per workflow, so a workflow that later succeeded on the same head (a new event run) still gets named. `names.dedup()` without a sort only removes adjacent duplicates, so the same workflow can appear twice. It also adds the "pull_request_target policy" text to `review-verdict not green` / `ci-ok not green` for workflows that are not gates. | Group by `path` and keep the newest run (the list is newest first). Then filter `conclusion == "startup_failure"`, then `sort` + `dedup`. Optionally restrict to the gate workflows (risk.yml, ci.yml). |
| R1-03 | minor | bosun/docs/spec/08-risk.md:~584-602 | Spec drift: B3 (the `startup_failure` text in `waiting[].why`) is not in the spec. Only the changelog fragment `claude-fi-approve-b3.md` has it. | Add one sentence on the `waiting[].why` startup_failure suffix to the §8 `--list` paragraph. |
| R1-04 | minor | bosun/src/cli/merge.rs:30 | `set_budget(Some(300))` ignores an explicit `BOSUN_HTTP_BUDGET_SECS` (including `0` = no limit) and the CI default of no limit, and the test (`cli_merge.rs` `merge_runs_under_a_300_second_http_budget`) pins that override. `migrate.rs:454-460` respects the explicit value. Spec §1 (`docs/spec/01-summary.md:85`) still says every command has 120 s, set by the variable. | Apply 300 only when the variable is unset and not in CI (the `migrate_budget`-style helper), or take `max(env, 300)` with 0 kept as unlimited. Document the merge budget in 01-summary.md / 07-gates.md. |
| R1-05 | minor | bosun/tests/cli_signer_approve.rs:~858-861 | The "without the variable nothing is written" check is empty: the second run never points at `file`, so `file` cannot change whatever the code does. | Set `HOME`/cwd to a temp dir, run with `GITHUB_STEP_SUMMARY` removed, and assert that no new file appears there. Or assert that `GITHUB_STEP_SUMMARY=""` (which the code treats as unset) leaves a pre-made file unchanged. |
| R1-06 | minor | bosun/tests/cli_signer_approve.rs:~818,846 | `tempfile::tempdir().unwrap().keep()` leaks a temp directory on every run (two per test). | Keep the `TempDir` guard alive in the test instead of calling `keep()`. |
| R1-07 | minor | bosun/src/github/mod.rs:1308-1314 | `waiting_runs` reads `/actions/runs?status=waiting` on every page with no page cap (the `get_all_in` → `pages_capped(usize::MAX)` path). Each waiting run then costs one more `pending_deployments` call in `inbox`. Only the HTTP budget stops it. | Use `pages_capped` with a small cap (for example 3 pages) and report the cut, or cap the number of `pending_deployments` lookups. |
| R1-08 | minor | bosun/src/cli/approve.rs:393-403 | `rules_at` is keyed by `base_sha`. Every PR usually has its own base sha, so the cache rarely hits, and each ready PR costs a full `base_rules` read (config, code roots, rules files) on every `--list`. | Key the cache by the default-branch head (or read the rules once at `default_ref`) where the policy allows it, or document the cost. |

### Findings, chunk 2 (views, status, inbox, wait)

P1 schema split: the three files hold the same 77 entries as `origin/main` in another order; the parser looks entries up by name, so no finding.

| ID | sev | path:line | problem | concrete fix |
| --- | --- | --- | --- | --- |
| R2-01 | major | bosun/src/cli/inbox.rs:103-158 | `pr_rows` repeats the board's GitHub reads. `approve::board` has already listed the open PRs and read `gate_history` + `check_runs` (and `local_default`, also per PR in `board_of`) for every PR. Inbox then lists the PRs again and re-reads `gate_history` + `check_runs` for each PR that is not ready: about 2N+2 extra GETs. With a handful of open PRs this goes past the "under 15 GETs" acceptance bound. | Keep the waiting `why` you already have: expose `Board::waiting` as `pub(crate)` (approve.rs is read-only for track C, so the orchestrator has to allow that), or ask track B to add a `pub(crate) fn waiting()` accessor. Then build the waiting and withdrawn rows from `board.ready`/`board.waiting` and drop the second `list_pulls` and the per-PR re-reads. If approve.rs cannot change, report the budget miss instead of shipping it. |
| R2-02 | major | bosun/src/cli/inbox.rs:107-110 | A failed second `list_pulls` makes `pr_rows` return `Ok(())` silently. Ready rows are produced only while iterating that list, so every owner approval row disappears with no `skipped` entry, even though the board already holds them. This breaks the C5 rule that a failed read keeps the row. | Emit the ready rows from `board.ready` (it carries pr, title, head_sha, risk, created_at) without the second list. If a list read is still needed, push `{pr: null, why}` into `skipped` on error. |
| R2-03 | minor | bosun/src/cli/inbox.rs:150-158 | The waiting row's `why` is the bare `readiness` text. The board's `startup_why` (a gate workflow with `startup_failure`, where the owner must act in Settings) is lost, so that row is attributed to `ci` when it actually waits on the owner. | Comes free with R2-01 (use the board's waiting `why`). Map a `why` that contains `startup_failure` to `who: owner`. |
| R2-04 | minor | bosun/src/cli/status.rs:75-85 | `status.leases` now comes from `by_state`, which puts an issue only in its FIRST state. An issue labelled `ready` + `building` (or `planned` + an active state) is filed under the inactive state, so its live lease no longer shows. The old `active_issues` used the union of active labels. The plan says the lease path is not touched. | Select issues where any label is an active state label: `open.all.iter().filter(\|i\| State::ALL.iter().any(\|s\| s.is_active() && has(i, &s.label())))`. Keep `by_state` only for the counts. Add a test with the two labels and a live lease. |
| R2-05 | minor | bosun/src/cli/status.rs:111-117,137 | `stale_ready` counts every `ready` issue regardless of age. Inbox (inbox.rs:21,289) applies `STALE_READY_DAYS = 1`, so the two views disagree on "stale", and a fresh ready issue shows as stale in `status`. | Apply the same threshold in `status` (move `STALE_READY_DAYS` next to `BOT_LABELS` and filter by it), or rename the field. Update the test at cli_status.rs:207. |
| R2-06 | minor | bosun/src/schema/data/views.txt:1-2 | The wait schema puts the short check form on `before.checks`. In the code (wait.rs:92-98) `--once` REMOVES `before.checks` and puts the short form in `after.checks`; `after` stays `{..}`. The schema does not match the output. | `before: {checks?: str \| {[str]: str \| null}, ..}, after: {checks?: str \| {ok: int, failing: [str], pending: [str]} \| {[str]: str \| null}, ..}`. |
| R2-07 | minor | bosun/src/cli/wait.rs:92 | The short form applies only to `--once`. `--timeout 0`, documented as "same as `--once`" (cli/mod.rs WaitArgs), still prints the full map, so the two now give different output. | Use `timeout == 0` (the computed value) instead of `args.once`, or fix the doc text. |
| R2-08 | minor | bosun/tests/cli_wait.rs:209-216 | C4 asks that "with `--full` the output equals today's". The test only checks `before.checks["check-07"]`, and `a_pr_with_no_checks_yet_says_so` (old :146) was not given `--full` as the task lists. | Assert that `f["data"]["before"] == f["data"]["after"]` and that `after.checks` has 26 keys. Add `--full` to the `:146` case, or add a `--once` variant of it. |
| R2-09 | minor | bosun/src/cli/status.rs:39-50 | `oldest_days` (status and inbox `age_hours`) is computed from `updated_at`. Any comment, including bosun's own lease or heartbeat notes, resets the age, so a long-open bot issue reads as fresh. The doc comment admits it, but the field name and schema promise age. | Add `created_at` to `Issue` in `github/mod.rs` (`#[serde(default)]`), or rename the field to `idle_days` in the schema. |
| R2-10 | minor | bosun/src/github/http.rs:11-17 | C2 asks to "pass the flag into the HTTP client constructor". Instead a process-global `AtomicBool` is set from `main`. It works for the binary, but library callers and tests share the global state. | Thread `verbose` through `App::load`/`LiveGithub::new`, or accept it as is and note the deviation in the PR. |

### Findings, chunk 3 (trust, main-health, context, hooks, docs)

| ID | sev | path:line | problem | concrete fix |
| --- | --- | --- | --- | --- |
| R3-01 | major | bosun/src/cli/main_health.rs:194 | `run_ids` uses attempt 1 when the URL has no `/attempts/N`. main-health.yml passes `github.event.workflow_run.html_url` (`.../runs/ID`, never with an attempt), so after a re-run on main the body classifies attempt 1's jobs. If attempt 1 was green and the re-run failed, the body reads `class: unknown`, `job: (none)`. If attempt 1 failed for another (flaky) reason, it names the wrong job and step. No test covers attempt > 1. | With no attempt in the URL, read the run's `run_attempt` (GET `/actions/runs/{id}`) and pass it to `run_attempt_jobs`, or fall back to `run_jobs(id)`, which reads the latest attempt. Add a cli_main_health test where attempt 2 fails and attempt 1 is green. |
| R3-02 | major | bosun/src/cli/main_health.rs:201-212 | The job conclusion comes from the steps, not from the `RunJob.conclusion` the plan specified (A4, `types.rs:621`). Two misreads follow. (a) A job killed by `timeout-minutes` leaves its running step `cancelled`, so the job is not counted as failed: the class is `unknown` with `job: (none)` (or `test` naming a different job), never the job that timed out. (b) A job that failed with no steps (no runner acquired, a setup error) gets `steps: []`, which `all()` turns into `skipped`; beside a failed `ci-ok` the class becomes `gate-skipped`, which hides a real job failure. | Add `#[serde(default)] conclusion: Option<String>` to `RunJob` as planned and use it. Count `failure`/`timed_out` as failed, and a job without steps as `skipped` only when its own conclusion says so. Add unit cases for a timed-out job (step `cancelled`, job `failure`) and for a failed job with no steps. |
| R3-03 | minor (reported major) | bosun/AGENTS.md:35-36, bosun/src/cli/review_pack.rs:44 | The loop text still tells the reviewer to write the verdict JSON to a scratchpad file, and the pack says "keep a copy in your scratchpad". The `.claude/agents/reviewer.md` reviewer has no Write tool and "never edits files" (Bash read-only). So the reviewer is told to do something it cannot do, and step 6 does not match the A2 contract (final message is only the JSON; the orchestrator relays it). E1 asked for step 6 to match A2. The A2 test only checks for the absence of "to a file", so this passes it. | In step 6 say "the reviewer's final message is only the verdict JSON; the orchestrator saves it and relays it with `bosun verdict comment --from -`". In the pack, drop "keep a copy in your scratchpad" or make it the orchestrator's job. Add an assertion that the instructions do not contain "scratchpad". |
| R3-04 | minor | bosun/src/core/ci_class.rs:65-73 | `gate-skipped` needs every non-aggregator job `skipped`. This repo's ci.yml always runs `detect` (success) before `ci-ok`, so the class can never fire here: a skipped-everything `ci-ok` red reads `unknown`. | Leave `success` jobs that the aggregator does not gate on (e.g. `detect`) out of the check, or require only that no job failed and at least one gated job was skipped. Add a unit case with `detect` = success. |
| R3-05 | minor | bosun/tests/trust_root_inputs.rs:150-161, :76 | The plan says `is_file()` stays, but it now answers from the git list. It also uses `symlink_metadata`, so a symlinked file (which `Path::is_file` followed before) is no longer a workflow input and is silently not checked. That weakens R-weaken (today no symlinks are tracked). The thread-local cache is keyed only by root, so a test that creates a file after its first `is_file` call gets a stale answer. | Keep the follow-symlink semantics (`root.join(p).is_file()` in the git filter), or assert that no listed path is a symlink. Name the `is_file` change in the PR body (R-weaken). Document or avoid the cache staleness. |
| R3-06 | minor | REVIEW.md:4 (root), bosun/REVIEW.md:4 | `review-pack` puts the base `REVIEW.md` into every pack, and both copies still say only "Approve needs confidence >= 0.85". Only the channel piece got the 0.9 note, so the pack carries both texts side by side, against the A2 goal. | Add the same `verdicts_needed = 1` / 0.9 sentence to both `REVIEW.md` files in an owner-approved follow-up (R-gov). |
| R3-07 | minor | docs/owner.md:6 | "(until it lands: `bosun approve --list`)" is stale: `bosun inbox --for owner` is merged on this branch. | Drop the parenthesis. |
| R3-08 | minor | docs/owner.md:13-14 | "Per PR that waits for you" lists `R-gate` (a delegate rule in this repo's `.bosun/risk.toml`) and `R-ci-review` (two verdicts, not the owner). The built-in `R-unseen`, which does need the owner, is missing. | Split into "needs you" (R-gov, R-ci, R-secrets, R-deps, R-prod-write, R-weaken, R-unseen) and "handled without you" (R-gate delegate, R-ci-review two verdicts). |
| R3-09 | minor | bosun/src/hooks/session_start.rs:324 | The default branch is hard-coded as `main`/`master`. On a repo whose default is something else (e.g. `trunk`), the hook lists PRs headed by the default branch and adds an extra GitHub call to every SessionStart there. The spec says "a branch other than main or master", which matches the code, but bosun knows the default branch elsewhere. | Compare with the repo's default branch (from ctx/config) instead of the literals, and update spec/04 to match. |
| R3-10 | minor | bosun/src/config.rs:943-944 vs bosun/docs/spec/03-layout.md:42 | Wording drift. The spec quotes the fix as "run the pinned version (`bosun pin`)"; the code says "run the pinned version, `bosun pin`" inside a parenthesis. E3 also specified exit 3; the test pins exit 1 (today's behaviour) with a note and no reported deviation. | Make the spec and code text identical. State the exit-1 choice in the PR body, or ask the orchestrator. |

### Findings, chunk 4 (hull, splice, hoist templates)

Clean checks: fixture hashes match a fresh render; `save-if` syntax is valid and main still
saves the cache; no `${{ }}` in run blocks; the five release jobs have timeouts; `splice diff
--json` adds only the new key; an empty `sha256` only warns and a mismatch still exits 1.

| ID | sev | path:line | problem | concrete fix |
|---|---|---|---|---|
| R4-01 | minor | splice/src/output.rs:108, splice/docs/reference.md:37,172 | A JSON key was added without the spec and `docs/reference.md` update that `splice/CLAUDE.md` requires. | Add a clarification item for `migrations` in the splice design spec and a line in `docs/reference.md` near :172. |
| R4-02 | minor | splice/tests/cli_diff.rs:297-318 | The contract (`template-format.md:146`) says `[[remove]]` paths show in `changes` as `delete`; the fixture has one and the test never checks it. The `update --json` check ignores the exit code. | Assert `{path:"tool.config.mts", action:"delete"}` in `changes`; assert the exit code of `update`. |
| R4-03 | minor | splice/src/ops/diff.rs:28 | Plain `splice diff` (no `--json`) never shows the migrations `update` will run. | Add a human line "update runs migrations: <versions>" through `report.msg`; keep the JSON key. |
| R4-04 | minor | hull/CLAUDE.md ("Rules that must never break", CI bullet) | Still states the 45 s / 15 s budget for generated repos; the Rust template now says it has no budget. | Limit the budget to `template` (TS); note that `template-rust` has no measured budget yet. |
| R4-05 | minor | hoist/tests/explain_template_rust.rs:133 | `apply` is expected to exit 1, so the test passes when apply fails for any reason; it checks only the POST body `name: main`. | Add the GET responses after apply so it exits 0 (or assert the reason), and assert `custom_branch_policies == true` in each PUT body. |
| R4-06 | minor | hoist/release/action.yml:94; hull/template-rust/pieces/base/files/README.md:22 | Redundant `elif [ -n "$INPUT_SHA256" ]` that the D5 test depends on; README line is about 140 chars. | `elif [ "$INPUT_SHA256" != "$want" ]`, test matches the mismatch `::error::`; rewrap the README line (then refresh fixture hashes if the README is hashed). |

## 2. Wave 2 inputs, checked in code

| Input | What the code says | Decision |
| --- | --- | --- |
| Review majors R1-01, R2-01, R2-02, R3-01, R3-02 | Confirmed (section 1). | Track F, first. |
| B3 gap (no status when the gate workflow never starts) | Same as R1-01. `workflow_runs_of` (`bosun/src/github/mod.rs:1300-1306`) reads every run on the head and takes any workflow name; the protected workflow list is at `bosun/src/core/approve.rs:574-590`. `status.rs` has no startup handling; inbox gets it only through `approve::board`. | F1, then F2 carries it to inbox and status. |
| S07 `gate --set` | Not present. `GateArgs` at `bosun/src/cli/mod.rs:645-665` takes one name; stamps in `cli/gate.rs:166-172`, `core/stamps.rs:5-20`; r3 finding 8 conditions still hold (`plans/improve/r3-critique.md:33-35`). | G1. Sound. |
| S15 followups | Only `add` and `list` (`cli/mod.rs:1014-1027`); no `--area`, no `done`; `review_pack.rs` has no followups. | G2. Sound. |
| heal uses the classifier | `ci_class` is used only in `main_health.rs:152-168`; heal walks merges with `core/metrics ci_head` (`cli/heal.rs:107-135`, `:445-447`). | F5, after F3 (the classifier input must be right first). |
| digest renders inbox rows | `cli/digest.rs:46-80` builds its own board view; `inbox::Row` and `markdown` are pub, `pr_rows` and `release_rows` are private. | F4, after F2. |
| Temp dirs | Rust is nearly clean: every crate has `tempfile` (workspace pin `Cargo.toml:46`, already in `Cargo.lock`), tests use `tempdir()`. Residue: one dir per test binary (`bosun/tests/common/mod.rs:139`, `splice/tests/common/mod.rs:15,216`, `berth/tests/common/mod.rs:13`, some `temp_dir().join(pid)` sites). The mass is hull's node tests: `hull/tests/helpers.mjs:16` `renderCombo` (29 files), `hull/scripts/lib/actions.mjs:87` `renderedFiles` (7 callers), and about 80 direct `mkdtemp` sites. Measured: `ready.test.mjs` alone leaks 42 dirs; one hull run 1057 here. Also `splice/npm`, `splice/action`, `hoard/action` node tests. | Track H. No new dependency needed. |
| Flaky keel test | The global-flag guess is wrong: no test sets `got_sig` (`keel/src/exec.rs:117`). Root cause is in the test: the sender thread's 150 ms sleep starts at `:593`, `started` is taken at `:597`, so `started.elapsed() >= 150ms` at `:602` can fail under load. Reproduced 1 in 300 with CPU burners, panic at `exec.rs:602:9`. | H4. |
| `gate deps` vs CI | `bosun/profiles/ts-pnpm.toml:34-36` runs `pnpm audit --prod --audit-level high` for the stacks `hull`, `hoard/action`, `site` (`.bosun/bosun.toml`). This repo's CI runs no `pnpm audit` at all (`ci.yml:123-125` is `cargo deny` only; `ci.yml:259-276` runs only test-integrity and ci-minutes). `docs/spec/07-gates.md:38` names a `bosun deps-check` that does not exist. | G3. CI cannot change in this wave (`.github/**`), so the local gate changes. |
| `bosun merge` method | `--method squash|merge|rebase` already exists (`cli/mod.rs:704-711`, default squash, sent at `cli/merge.rs:121`). Auto-merge is hard-coded squash (`github/mod.rs:304-312`). `release.yml:157-158` accepts squash; what breaks is the site pin: `scripts/release-pr.sh:87-98` writes the bump commit sha into `adopt.json`, and a squash leaves that sha off main. r3 finding 5 dropped a method chosen from the branch name (any author can name a branch `release/vX`). | G4: choose by a base-side config rule on changed paths, never by branch name. |

## 3. Wave 2 plan

About 3 hours, four tracks in parallel. The rules of r4 "Rules for every track" apply
unchanged (branch `claude/fi2-<track>` from `claude/framework-improve`, merge target
`claude/framework-improve`, touch only the listed files, test first, never weaken a test, one
changelog fragment per track and folder, `core::text::inert` plus a code span for every text
that reaches a comment or an agent, push once). Not allowed in any track: `site/apps/site/**`,
`Cargo.toml` version, `Cargo.lock`, `CHANGELOG.md`, `scripts/release-pr.sh`,
`scripts/bump-version.sh`, npm launcher `package.json`, `.github/**` of this repo,
`decisions/**`, any new crate or npm dependency.

### Order and touch sets

| Track | Model | Tasks | Owns (nobody else edits these) |
| --- | --- | --- | --- |
| F fixes | opus | F1 → F2 → F4; F3 → F5; F6 any time | `bosun/src/cli/{approve,inbox,main_health,status,wait,digest,heal}.rs`, `bosun/src/core/{approve,ci_class,digest,heal}.rs`, `bosun/src/github/**`, `bosun/src/schema/data/{approve,views}.txt`, `bosun/docs/spec/{08-risk,09-main-health}.md`, new `bosun/tests/*` files named in the tasks |
| G gates | sonnet (G4: opus) | G1, G2, G3, G4 parallel after a shared first commit of `cli/mod.rs` args | `bosun/src/cli/{mod,gate,followups,review_pack,merge,pr}.rs`, `bosun/src/core/{followups,stamps}.rs`, `bosun/src/gates/**`, `bosun/profiles/**`, `bosun/src/config.rs`, `bosun/src/schema/data/core.txt`, `bosun/docs/spec/{01-summary,07-gates}.md`, `bosun/docs/defaults.md`, `.bosun/bosun.toml` (flag 1) |
| H test hygiene | sonnet | H1 → H2; H3, H4 parallel | `hull/tests/**`, `hull/scripts/lib/actions.mjs`, `splice/npm/**/test/**`, `splice/action/test/**`, `hoard/action/test/**`, `*/tests/common/mod.rs` (bosun, splice, berth), the bosun test files H3 lists, `keel/src/exec.rs` (test module only) |
| I docs and template minors | sonnet | I1, I2, I3 parallel | `splice/src/ops/diff.rs`, `splice/tests/cli_diff.rs`, `splice/docs/**`, `hoist/release/action.yml`, `hoist/tests/{action_version,explain_template_rust}.rs`, `hull/CLAUDE.md`, `hull/template-rust/pieces/base/files/README.md`, `REVIEW.md`, `bosun/REVIEW.md`, `bosun/AGENTS.md`, `.claude/loop.md`, `bosun/channel/pieces/core/files/sections/review.md`, `docs/owner.md`, `docs/releasing.md` |

Cross-track notes: H3 edits existing bosun test helpers and files, F and G only add new test
files, so they never meet. I2 rewraps the Rust template README; if that file is in
`hull/tests/fixtures/github-workflows.sha256.json` (it should not be), I2 stops and reports,
because the fixture belongs to H. Merge order into `claude/framework-improve`: F, G, H, I (any
order works; this one puts the fixes first).

### Track F: fixes (opus)

Fragment: `bosun/changelog.d/claude-fi2-fixes.md`. Checks: `cargo clippy -p keel-bosun
--all-targets --locked -- -D warnings`, `cargo test -p keel-bosun --locked`.

#### F1 A PR whose gate workflow never started is listed as waiting (R1-01, R1-02, R1-03, B3 gap)

- Goal: `approve --list` shows a PR in `waiting` when its head has no `risk-check` status and a
  gate workflow run on that head ended with `startup_failure`.
- Files: `bosun/src/core/approve.rs`, `bosun/src/cli/approve.rs`,
  `bosun/src/schema/data/approve.txt`, `bosun/docs/spec/08-risk.md`, new
  `bosun/tests/cli_approve_startup_nostatus.rs`.
- Test first: (a) head with no statuses and one `startup_failure` run of the risk workflow →
  the PR is in `waiting` with a `why` that names the workflow in a code span; (b) the same with
  a newer successful run of the same workflow → not listed (R1-02); (c) a `startup_failure` of
  a workflow that is not a gate workflow → not listed; (d) two non-adjacent repeats → named
  once; (e) a head with no statuses and no such run → not listed, and no extra read beyond one
  `workflow_runs_of` per open PR without a risk status.
- Steps: add `Readiness::NeverStarted` (or return `Waiting` from a new
  `startup_readiness(runs)`) used when `status(statuses, "risk-check")` is `None`; decide "gate
  workflow" by the run's workflow path against the protected list at `core/approve.rs:574-590`
  (risk, verdict, signer, main-open, review); keep only the newest run per workflow before
  testing for `startup_failure`; dedupe with a set; describe the text in spec 08.
- Accept: tests a to e pass; `cli_approve_startup.rs` passes unchanged.

#### F2 inbox reads the board once (R2-01, R2-02, R2-03, R2-09)

- Goal: `bosun inbox` makes no GitHub read the board already made, loses no row on a failed
  read, and carries the board's own reason.
- Files: `bosun/src/cli/approve.rs` (expose `Board.waiting` with number, title, `updated_at`,
  head sha, why), `bosun/src/cli/inbox.rs`, `bosun/src/cli/status.rs`,
  `bosun/src/schema/data/views.txt`, new `bosun/tests/cli_inbox_reads.rs`.
- Test first: (a) with 5 open PRs (2 ready, 3 waiting) the mock counts GETs: `inbox` makes the
  same number as `approve --list` plus the issue reads, and at most 15; (b) a failing second
  listing cannot happen any more: assert there is exactly one `list_pulls` call; (c) a waiting
  PR from F1 appears as an owner row with the startup reason, not as `ci`; (d) `status` shows
  the same count of waiting PRs as inbox.
- Steps: build rows from `board.ready` and `board.waiting`; delete the second `list_pulls`, the
  per-PR `gate_history` and `check_runs`; map the board `why` to `who` in one function (startup
  failure and approval → owner, red check → agent); use `created_at` for issue age (R2-09).
- Accept: tests pass; `cli_inbox.rs` passes with changes only where a row's `why` text is
  pinned and the task says so (none expected).

#### F3 main-health describes the right attempt and the real job result (R3-01, R3-02, R3-04)

- Goal: the red-main issue body names the failed job of the latest attempt; a timed-out job
  counts as failed; a failed job without steps never reads as skipped.
- Files: `bosun/src/cli/main_health.rs`, `bosun/src/core/ci_class.rs`,
  `bosun/src/github/{mod,types,http}.rs`, `bosun/docs/spec/09-main-health.md`, new
  `bosun/tests/cli_main_health_attempts.rs`.
- Test first: (a) run URL without attempt, run has `run_attempt: 2`, attempt 1 green and
  attempt 2 red → body names attempt 2's job and step; (b) job `conclusion: "timed_out"` with a
  `cancelled` step → class is the code class, job named (r3 finding 6: a timeout is never
  infra); (c) job `conclusion: "failure"` with no steps next to a failed `ci-ok` → not
  `gate-skipped`; (d) `gate-skipped` still fires when every job except setup jobs that always
  succeed (`detect`) and the aggregator is skipped (R3-04).
- Steps: add `conclusion` to `RunJob` (deserialize, `text_or_empty`); when the URL has no
  attempt, read the run once and use its `run_attempt`; use the job's own conclusion and fall
  back to the step rule only when it is empty; keep the always-green setup job names
  (`detect`) as a constant in `ci_class.rs` (a config key would need `config.rs`, which belongs
  to track G).
- Accept: tests pass; `cli_main_health.rs` and the unit tests in `ci_class.rs` pass unchanged.

#### F4 digest renders the inbox rows (r4 next wave), after F2

- Goal: the daily digest shows "what waits on whom" with the same rows as `bosun inbox`.
- Files: `bosun/src/cli/digest.rs`, `bosun/src/core/digest.rs`, `bosun/src/cli/inbox.rs`
  (`pub(crate) fn rows(gh, app) -> (Vec<Row>, Vec<Value>)`), `bosun/src/schema/data/views.txt`,
  new `bosun/tests/cli_digest_inbox.rs`.
- Test first: digest output contains one line per inbox row for `who = owner`, in inbox order,
  with the same `todo` text; with no rows the section is absent; the digest makes no board read
  of its own (GET count equals inbox plus the summary reads).
- Steps: replace the board code at `cli/digest.rs:46-80` with `inbox::rows`; render through
  `inbox::markdown`.
- Accept: test passes; `cli_digest.rs` and `cli_digest_raise.rs` pass, changed only where they
  pin the old board lines.

#### F5 heal uses the classifier (r4 next wave), after F3

- Goal: `bosun heal` on a red main says which class the red run is and does not open a
  mainfix task for a class that needs no code change.
- Files: `bosun/src/cli/heal.rs`, `bosun/src/core/heal.rs`, new
  `bosun/tests/cli_heal_class.rs`.
- Test first: (a) red run of class code/test → heal behaves as today and `data.class` is set;
  (b) class `gate-skipped` or startup failure → `decide()` returns "ask the owner" (exit 5)
  with the workflow named, no revert candidate walk; (c) class `unknown` → today's behaviour.
- Steps: call `ci_class::classify` with the F3 job input before the merge walk at
  `cli/heal.rs:125-135`; add the class to `core::heal::decide` input. No automatic re-run (r3
  finding 6).
- Accept: tests pass; `cli_heal.rs`, `cli_heal_main.rs`, `core_heal_main.rs` pass unchanged.

#### F6 wait and status minors (R2-04, R2-05, R2-06, R2-07, R2-08, R1-07, R1-08)

- Goal: schema and output agree; the lease view is as before wave 1.
- Files: `bosun/src/cli/{status,wait,approve}.rs`, `bosun/src/schema/data/views.txt`, new
  `bosun/tests/cli_wait_schema.rs`, new `bosun/tests/cli_status_leases.rs`.
- Test first: an issue labelled `ready` + `building` is still in the leases (R2-04);
  `stale_ready` counts only issues at least one day old (R2-05); `wait --timeout 0` prints the
  short form (R2-07); `wait --once --full` equals the pre-wave full map (R2-08); the `wait`
  schema names the short form on `after` (R2-06); `waiting_runs` stops after a page cap and
  reports `truncated` (R1-07); the rules cache is keyed by base ref, one read per base (R1-08).
- Accept: tests pass. `approve.rs` edits here come after F2 in the same track.

### Track G: gates, followups, merge method (sonnet; G4 opus)

Fragment: `bosun/changelog.d/claude-fi2-gates.md`. First commit of the track adds every new
clap argument in `cli/mod.rs` (G1, G2, G4) so the four tasks then run in parallel on their own
files. Checks: clippy and tests of `keel-bosun`; G3 also `cargo test -p keelstack-cli --locked`
(keel calls bosun).

#### G1 `bosun gate --set <name,...>` (S07)

- Goal: one call runs the gates in order and stops at the first failure; a gate whose stamp is
  valid for the current tree is skipped locally.
- Files: `bosun/src/cli/{mod,gate}.rs`, `bosun/src/core/stamps.rs`,
  `bosun/src/schema/data/core.txt`, `bosun/docs/spec/07-gates.md`, new
  `bosun/tests/cli_gate_set.rs`.
- Test first: (a) `--set fmt,lint,test` runs three gates, `data.gates` lists each with
  `pass`, `skipped`, `seconds`; (b) second run on the same tree skips all three by stamp;
  (c) a tree change invalidates the stamps; (d) with `CI=true`, with `--base` or with `--all`
  nothing is skipped (r3 finding 8); (e) the log file is under the git common dir and the tree
  hash is the same before and after; (f) first failure stops, exit code is that gate's;
  (g) `--set ready` expands to `READY_GATES`.
- Steps: as r3 finding 8. Consumer text (channel pieces, `bosun/AGENTS.md`) keeps the for-loop:
  older pins do not know the flag.
- Accept: tests pass; `cli_gate.rs`, `cli_gate_stamp.rs` unchanged.

#### G2 followups: `list --area`, `done`, items in the review pack (S15, R3-03 pack text)

- Goal: an agent sees the open follow-ups for the files it touches and can close one.
- Files: `bosun/src/cli/{mod,followups,review_pack}.rs`, `bosun/src/core/followups.rs`,
  `bosun/src/schema/data/core.txt`, new `bosun/tests/cli_followups_area.rs`, new
  `bosun/tests/cli_review_pack_followups.rs`.
- Test first: `list --area bosun` returns only items whose path starts with `bosun/`;
  `done <id> --pr N` ticks exactly that item in the rolling issue body and is idempotent (second
  call: `changed: false`); an unknown id is exit 2 with the ids in `error.fix`; `review-pack`
  carries `followups` for the areas of the changed files, capped (10) with a `more` count, each
  text through `inert`; item text is listed under `untrusted`.
- Steps: also change the pack instruction at `review_pack.rs:44` so it matches
  `.claude/agents/reviewer.md` (the copy of the verdict is the orchestrator's job; I3 changes
  the loop text the same way).
- Accept: tests pass; `cli_followups.rs`, `core_followups_dedupe_at.rs`,
  `cli_review_pack_chunks.rs` unchanged.

#### G3 `gate deps` agrees with what CI enforces

- Goal: a local `bosun gate deps` fails only on what the repo's CI would fail on, and says what
  it only reports.
- Files: `bosun/src/gates/{mod,profile}.rs`, `bosun/src/config.rs`, `bosun/profiles/ts-pnpm.toml`
  (no change expected), `.bosun/bosun.toml`, `bosun/docs/spec/07-gates.md`,
  `bosun/docs/defaults.md`, new `bosun/tests/cli_gate_deps_report.rs`.
- Design: a stack key `deps = "enforce" | "report"` (default `enforce`, so consumers and the
  channel workflow are unchanged). With `report` the gate runs the same command, passes, writes
  the stamp, and returns `data.advisories` (count, highest severity, the command) plus one
  `warning`. This repo sets `report` for `hull`, `hoard/action`, `site`: CI runs no `pnpm
  audit` for them. The rust stack stays `enforce` (`cargo deny` runs in CI).
- Test first: a stack with `report` and a failing audit command → exit 0, `data.advisories`
  set, stamp written; the same with `enforce` → today's failure; an unknown value → config
  error with the pin hint; spec 07 no longer names `bosun deps-check`.
- Accept: tests pass; `cli_gate_ts.rs`, `cli_gate.rs:476-530` unchanged. See flags 1 and 2.

#### G4 `bosun merge` keeps the commits where the base config says so (opus)

- Goal: a release PR is merged with a merge commit without anyone remembering `--method`, and
  no PR author can switch the method.
- Files: `bosun/src/cli/{mod,merge,pr}.rs`, `bosun/src/config.rs`, `.bosun/bosun.toml`,
  `bosun/src/schema/data/core.txt`, `bosun/docs/spec/01-summary.md`, new
  `bosun/tests/cli_merge_method.rs`.
- Design: `[merge] keep_commits_when_changed = ["<glob>", ...]`, read from the base branch
  (the pinned config, never the PR head). When a PR changes a matching path and `--method` was
  not given, `bosun merge` uses `merge`; `data.method` and `data.method_why` say so. An
  explicit `--method` wins. `bosun pr --ready` does not turn on squash auto-merge for such a
  PR: it returns `data.ready = "orchestrator"` with `next: bosun merge <pr>`. This repo sets
  the glob to the site pin file (`site/apps/site/src/data/hull/adopt.json`): the fact that
  needs the commit is the pin, not the branch name (r3 finding 5).
- Test first: (a) PR changes a matching path, no flag → `merge_pull` is called with `merge`;
  (b) no match → `squash`; (c) `--method squash` on a matching PR → `squash`; (d) the key in
  the PR head's config but not in the base → `squash`; (e) `pr --ready` on a matching PR makes
  no auto-merge call; (f) a 405 "merge commits are not allowed" from GitHub → exit 5 with a fix
  that names the repository setting; (g) R1-04: `BOSUN_HTTP_BUDGET_SECS` set (also `0`) is
  honoured by `merge`, and spec 01 states the real default.
- Accept: tests pass; `cli_merge.rs`, `cli_human_merge.rs`, `cli_pr_auto_merge.rs` unchanged.
  See flags 1 and 3.

### Track H: test hygiene (sonnet)

Fragments: `changelog.d/claude-fi2-hygiene.md` (hull), one line each in `bosun/`, `splice/`
changelog.d where a file of that folder changes; keel has no user-visible change (ask the
orchestrator where keel fragments go if `keel/changelog.d` does not exist). No new dependency:
`tempfile` is already a dev-dependency of every crate; node uses `node:fs/promises` `rm`.

#### H1 One temp helper for hull tests

- Goal: a hull test file removes every temp dir it made.
- Files: `hull/tests/helpers.mjs`, `hull/scripts/lib/actions.mjs`, new
  `hull/tests/tmp-clean.test.mjs`.
- Test first: `tmp-clean.test.mjs` runs a child `node --test` on a small fixture test that
  calls `mkTmp()`, `renderCombo()` and `renderedFiles()` with `TMPDIR` set to a fresh dir, and
  asserts that dir is empty after the child exits (it fails today: `renderCombo` leaves
  `hull-combo-*`).
- Steps: add `mkTmp(prefix)` to `helpers.mjs`: `mkdtempSync` under `os.tmpdir()`, record the
  path, remove all recorded paths in one file-level `after()` (and on `process.on("exit")` with
  `rmSync` as a net); `renderCombo` uses it and so removes the parent of `out`;
  `renderedFiles` takes an optional `dir` and removes what it created itself.
- Accept: the new test passes; every existing hull test passes (`pnpm --dir hull test`, with
  Node 24; under Node 22 the eight `ready.mjs` tests fail before and after).

#### H2 Every direct `mkdtemp` in hull tests goes through the helper, after H1

- Goal: one full `pnpm --dir hull test` leaves no new entry in `TMPDIR`.
- Files: `hull/tests/**/*.test.mjs` (about 80 sites: `ready`, `guard-*`, `deny-overlay`,
  `proxy-ca`, `workflows-parse`, `release-tag`, `preview`, `assess`, `ci-minutes-rules`,
  `ci-minutes-gate`, `pins`, `adopt-doc`, `render`), new `hull/tests/no-raw-mkdtemp.test.mjs`.
- Test first: `no-raw-mkdtemp.test.mjs` greps `hull/tests` and `hull/scripts` and fails on any
  `mkdtemp` outside `helpers.mjs`; it lists the offenders.
- Steps: mechanical replacement; no assertion changes. Shell-outs that make their own dirs get
  a `trap 'rm -rf "$tmp"' EXIT`.
- Accept: the grep test passes; a full run with `TMPDIR=$(mktemp -d)` ends with that dir empty
  (state the count before and after in the report).

#### H3 Rust and other node residue

- Goal: `cargo test --workspace` and the splice / hoard node tests leave nothing behind.
- Files: `bosun/tests/common/mod.rs:139`, `splice/tests/common/mod.rs:15,216`,
  `berth/tests/common/mod.rs:13`, the bosun test files with `std::env::temp_dir().join(` (
  `cli_spawn`, `cli_handoff`, `cli_budget_report` and the others `grep` finds),
  `bosun/tests/cli_signer_approve.rs` (R1-06: `keep()`), `splice/npm/splice/test/*.mjs`,
  `splice/action/test/*.mjs`, `hoard/action/test/*.ts`.
- Test first: per crate a test `leaves_no_temp_dir` that runs one helper-using test body with
  `TMPDIR` pointed at a `tempdir()` and asserts it is empty afterwards (fails today for the
  `*-test-empty-<pid>` dirs).
- Steps: process-wide fixtures use `env!("CARGO_TARGET_TMPDIR")` (inside `target/`, cleaned
  with it); per-test dirs use `tempfile::tempdir()` held for the test's life; node tests use
  `t.after(() => rm(dir, { recursive: true, force: true }))`.
- Accept: `cargo test -p keel-bosun -p keel-splice -p keel-berth --locked` and the node tests
  pass; `/tmp` entry count is the same before and after one run of each.

#### H4 The keel signal test has no clock race

- Goal: `exec::tests::after_a_forwarded_signal_the_trailing_output_is_still_read` passes under
  load because it no longer compares two clocks.
- Files: `keel/src/exec.rs` (test module, lines about 585-620; production code only if step 3
  finds a real ordering bug).
- Test first: reproduce the cause on purpose: put a 5 ms sleep between the `thread::spawn` at
  `:593` and `let started` at `:597`; the test fails every time at `:602`. That is the red.
- Steps: (1) take `started` before the spawn; (2) replace "elapsed ≥ 150 ms" with an ordering
  fact: the sender sets an `AtomicBool`/sends on a channel just before it signals, and the
  test asserts the read returned after that flag was set; (3) keep the upper bounds at `:610`
  and `:618` as they are (loosening them would weaken the test); if they fail in the stress
  run, report it instead of changing them.
- Accept: the test passes 300 times in a row with 12 busy loops on 4 CPUs (the verifier's
  setup, log attached to the report); `cargo test -p keelstack-cli --lib --locked` passes; no
  `#[ignore]`, no serial attribute.

### Track I: docs and template minors (sonnet)

Fragments: `splice/changelog.d/claude-fi2-minors.md`, `hoist/changelog.d/claude-fi2-minors.md`.
Checks: `cargo test -p keel-splice -p keel-hoist --locked`, clippy for both,
`pnpm --dir hull test && pnpm --dir hull lint && pnpm --dir hull format:check`,
`cargo test -p keelstack-cli --locked` (keel calls splice and hoist).

#### I1 splice diff: human line, contract test, reference (R4-01, R4-02, R4-03)

- Files: `splice/src/ops/diff.rs`, `splice/tests/cli_diff.rs`, `splice/docs/reference.md`,
  the splice design spec.
- Test first: plain `splice diff` prints "update runs migrations: 2.0.0" on stderr/human
  output and nothing new on stdout under `--json`; the `[[remove]]` path is in `changes` as
  `delete`; `update --json` exit code asserted.
- Accept: tests pass; existing `cli_diff.rs` assertions unchanged.

#### I2 hoist tests and action (R4-05, R4-06), hull notes (R4-04)

- Files: `hoist/tests/explain_template_rust.rs`, `hoist/release/action.yml`,
  `hoist/tests/action_version.rs`, `hull/CLAUDE.md`,
  `hull/template-rust/pieces/base/files/README.md`.
- Test first: the apply test supplies the read-back responses, expects exit 0 and asserts
  `custom_branch_policies == true` per environment; the D5 test matches the mismatch
  `::error::` line and an empty `sha256` still only warns.
- Accept: tests pass; the mismatch branch still exits 1.

#### I3 One review threshold and one loop text everywhere (R3-03, R3-06, R3-07, R3-08, R3-10)

- Files: `REVIEW.md`, `bosun/REVIEW.md`, `bosun/AGENTS.md`, `.claude/loop.md`,
  `bosun/channel/pieces/core/files/sections/review.md`, `docs/owner.md`, `docs/releasing.md`.
- Test first: extend by a new test file `bosun/tests/docs_threshold.rs`: every file above that
  names a confidence names 0.9 with `verdicts_needed = 1`; step 6 of the loop text and
  `.claude/loop.md` say the same thing about who keeps the verdict copy (the orchestrator);
  `docs/owner.md` lists exactly the owner rules of `.bosun/risk.toml` (read the file in the
  test). `docs/releasing.md` step 2 gets one sentence: the orchestrator merges with `bosun
  merge <pr>`, which keeps the commits for the site pin (true after G4; if G4 is not merged,
  leave the sentence out).
- Accept: the test passes. `bosun/tests/docs_threshold.rs` is a new file, so it does not meet
  track F or G.

Not planned (minor, cost over value now): R3-05 (`is_file` on symlinks in the trust-root test
helper), R3-09 (default branch other than main/master in the SessionStart hook: read it from
`origin/HEAD` in a later wave), R2-10 (`-v` as a process-wide flag), R1-05 (B4 check that
cannot fail: fold into the next change of that test). They go to `bosun:followups`.

## Flags for the owner

1. `.bosun/bosun.toml` is an owner-approved path (`bosun/src/core/approve.rs:563-566`). G3 and
   G4 each add one key to it. The code lands without it (defaults keep today's behaviour); the
   two config lines are a separate small commit the owner approves, batched.
2. G3 makes the three pnpm stacks report-only locally because CI does not audit them. The
   other direction (CI runs the audit, on a schedule, r3 finding 2) needs `.github/**` and
   stays in the owner batch with S14b. Until then advisories on `hull`, `hoard/action`, `site`
   are visible in `data.advisories` and block nothing.
3. G4 needs "Allow merge commits" on in the repository settings (hoist-managed if the repo
   config says so). If it is off, `bosun merge` exits 5 and names the setting. Any author can
   make a PR that touches the pin file and so gets a merge commit; that PR is still reviewed as
   one diff and the path can be put under a risk rule. The alternative (release-pr.sh pins a
   sha that survives a squash) needs `scripts/release-pr.sh`, which this wave may not touch.
4. H4 keeps the upper time bounds of the keel test. If they turn out to be the second source
   of flakiness, the honest fix is a deterministic design for those too, not a wider bound.
5. Skills `superpowers` and `caveman` were asked for this round; they are not installed in this
   session, so the round ran without them.

## Next wave (not in this plan)

Owner batch: scheduled dependency audit in CI (S14b), S28, S17, S20; R3-09 default branch from
`origin/HEAD`; `gate --set` in the consumer loop text once old pins are gone.
