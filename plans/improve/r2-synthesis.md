# R2: synthesis of the 54 round-1 ideas

Date 2026-12-08, tree `2928ac4` (= origin/main; no commit on main after it). Study only.
Input: `r1-loop.md` (L1-L18), `r1-overview.md` (O-01..O-20), `r1-consumer.md` (C-01..C-18).
Method: three sonnet subagents re-opened every cited path:line; one haiku explorer read the open
issues, PRs and followups #78; one sonnet subagent measured section 2. Paths are repo-relative;
`R/` = `hull/template-rust/pieces/base/files/`, `T/` = `hull/template/pieces/base/files/`,
`C/` = `bosun/channel/pieces/core/files/`.

Not available in this session: the `superpowers` and `caveman` skills (not in the skill list of
the cloud session; same gap as R1 F6.6).

## 1. Corrections to round 1

Claims that were wrong, and what is true:

| R1 claim | Truth | Evidence |
| --- | --- | --- |
| L17/F14: the PreToolUse hook calls GitHub on Bash | Wrong. Only Edit/Write reach the lease cache, at most once per 60 s. Bash is judged locally | `bosun/src/hooks/pre_tool_use.rs:95-101`, `:842-866`; `bosun/src/hooks/cache.rs:14-20` |
| F4: a 0.8 threshold in comment headers | Not in code. Two thresholds exist: 0.85 (`APPROVE_MIN`, pack text, channel text, spec) and 0.9 (merge) | `bosun/src/core/verdict.rs:8`, `bosun/src/cli/review_pack.rs:30`, `C/sections/review.md:5`, `bosun/src/core/risk.rs:1603` |
| L4: the reviewer needs a file | `verdict comment --from -` reads stdin already; the pack text tells the agent to write a file | `bosun/src/cli/verdict.rs:76-110`, `bosun/src/cli/review_pack.rs:30` |
| L2: add `gate all` | `gate --all` exists and means "all packages"; a new name is needed. Stamps key on the tree only | `bosun/src/cli/mod.rs:633`, `bosun/src/cli/gate.rs:172-184` |
| L12: add `--full` | `--full` is a global flag already; reuse it | `bosun/src/cli/mod.rs:94-100` |
| F12: `COMMANDS` lists 55 | 54 of 61. `main.rs:86` uses it to name the command in the envelope, so 7 commands report a wrong name: a live bug | `bosun/src/cli/mod.rs:274-330`, `bosun/src/main.rs:86` |
| O-14: make `-v` work | `-v` is declared and never read; only env `BOSUN_VERBOSE=1` logs | `bosun/src/cli/mod.rs:107-108`, `bosun/src/github/http.rs:151` |
| F2.1: `risk_from_status` at `core/approve.rs:54-63` | That function is `risk_ids`; `risk_from_status` is a JSON key | `bosun/src/cli/approve.rs:503` |
| O-19/F6.9: dead references in `site/CLAUDE.md`, `bosun/CLAUDE.md`; doctor is silent on plugins | Both paths resolve; `doctor` already reports unloaded plugins | `site/docs/agents/project.md`, `docs/superpowers/plans/` (13 files), `bosun/src/cli/doctor.rs:709-831` |
| O-11: check-index limits lines, not bytes | True, and the alignment rule pads every row to the longest (1.1 KB) row; short rows shrink the whole file | `decisions/scripts/check-index.sh:7`, `:11` |
| O-13: SessionStart is cheap | It already makes at least 4 API calls (join, lease refresh, halt, main-red) | `bosun/src/hooks/session_start.rs:316-348` |
| L14: spawn records nothing before `create_session` | A lease record is written at spawn; `--record` completes it | `bosun/src/cli/spawn.rs:164-165`, `:205-217` |
| F1 (consumer): `splice update --track` | `--track` is on `splice channel add` only; `update` has `--ref` | `splice/src/cli.rs:172-174`, `:293-298` |
| F3 (consumer): no scheduled advisory scan | The Rust template has a weekly one; TS and the monorepo do not | `R/.github/workflows/advisories.yml:7` |
| C-08: add a version floor to splice | `min_splice` exists and is enforced; only `min_bosun` is new | `splice/src/manifest.rs:78`, `splice/src/ops/update.rs:377` |
| C-10: release jobs without timeout in both templates | Only the Rust template; TS has 15/30/15/20 | `R/.github/workflows/release.yml:35,98,115,163,215`; `T/.github/workflows/release.yml:21,76,126,171` |
| C-05: hoist does not create `splice-bot`/`release-pr` | Environments are config-driven; they are missing from `R/hoist.toml`. A publish preflight exists | `hoist/src/change.rs:358-372`, `hoist/src/ops/release/publish/preflight.rs:1` |
| C-04: two pin files | Three: `R/pins.toml`, `C/.bosun/pins.toml`, `.bosun/pins.toml`; nextest 0.9.148 vs 0.9.152, rust 1.99.1 vs 1.97 | those files |
| C-17: ~40 duplicated files | 13 in `SHARED` | `hull/scripts/sync-shared.mjs:11-25` |
| C-02: edit `ci.yml.jinja` | It is generated; the source is `hull/scripts/lib/ci-tasks.mjs:470` (`RUST_CI_PLAN`) via `gen-ci.mjs` | `hull/scripts/gen-ci.mjs:92-129` |

Overlap with open work: #78 holds the post-release pin (C-04), the release-reviewer and
`RELEASE_TAG_KEY` preflight (C-05) and the followups dedupe (L13/O-07); #38 is the owner
checklist (O-12); #163, #146, #81, #75 are the unclosed bot issues of O-05; PR #63 is O-18;
PR #166 (release 0.27.1, 65 files) touches every folder's version files; PR #148 touches
`site/apps/site/**` only. No idea is already done on main.

## 2. Missing dimensions, measured

Debug build of bosun in the cloud container; network through the agent proxy (latency is an
upper bound). Tokens = bytes / 4. "nm" = not measured, with the reason.

Agent context:

| What | Bytes | Tokens |
| --- | --- | --- |
| Auto-loaded each session: root `CLAUDE.md` + `AGENTS.md` | 4,737 | 1.2k |
| Must-read, one bosun task: root + `bosun/CLAUDE.md` + `bosun/AGENTS.md` + `.claude/loop.md` | 17,371 | 4.3k |
| The same plus `decisions/DECISIONS.md` (28,654 bytes) | 46,025 | 11.5k |
| Must-read, one hull task: root + `hull/CLAUDE.md` (+ `splice/CLAUDE.md`) | 12,651 (18,112) | 3.2k (4.5k) |
| `.claude/agents/*.md` (4 files) | 4,510 | 1.1k |
| `SYSTEM.md` / `REVIEW.md` | 11,771 / 1,676 | 2.9k / 0.4k |
| `bosun/docs/spec/*` (19 files; `08-risk` 132 KB, `04-lifecycle` 127 KB) | 566,043 | 141k |
| `bosun schema` output | 70,918 | 17.7k |
| `bosun followups list` | 8,555 | 2.1k |

The decision index is the largest single must-read (62% of the bosun task context); the spec
is too large to read whole, so agents grep it. SessionStart output: nm (the hook joins the
registry, a write).

Commands (two runs each) and hooks (10 runs):

| Command | Seconds | Output bytes |
| --- | --- | --- |
| `bosun status` | 22.4 / 22.4 | 392 |
| `bosun digest` | 19.1 / 18.2 | 826 |
| `bosun wait --pr 166 --once` | 9.5 / 9.7 | 1,230 |
| `bosun doctor` | 8.2 / 8.6 | 4,406 |
| `bosun approve --list` | 5.1 / 5.2 | 835 |
| `bosun followups list` | 0.58 / 0.51 | 8,555 |
| `bosun --help` | 0.01 | 6,289 |
| PreToolUse hook, Bash `ls` | p50 16 ms (15-24) | 265 |
| PreToolUse hook, Edit | p50 48 ms (one run 1,911 ms: the 60 s lease refresh) | 0 |
| SessionStart `pnpm install` for hull | 0.32 | 40 |

HTTP calls per command: nm with bosun itself, because `-v` prints nothing (confirms the dead
flag). The hook cost is small: L17 stays dropped.

Local build, gates, disk:

| What | Value |
| --- | --- |
| `cargo build -p keel-bosun` cold | 59 s; `target/` 747 MB |
| `cargo fmt --all --check` | 14.4 s, 0 bytes |
| `cargo clippy -p keel-bosun --all-targets` cold / warm | 87.5 s, 3.9 KB / 0.5 s, 72 bytes |
| `cargo test -p keel-bosun --no-run` (359 test files) | 222.5 s, 34 KB of output |
| `target/` after build + clippy + test build of bosun only | 19 GB |
| Disk | 252 GB total, 41 GB free |
| Full gate loop (6 gates) | nm: over the time cap; lower bound 5.4 min for bosun before a test runs |

One crate's debug test build costs 19 GB, so a second worktree with its own target dir does
not fit twice into the 41 GB free. This raises S21 (disk) for the next round and supports the
stamp skip of S07: a warm no-change gate is under 1 s where a cold one is minutes.

CI:

| What | Value |
| --- | --- |
| `ci`, last 40 runs | 20 success, 12 cancelled, 6 failure, 2 action_required; wall median 10.9 min, p90 14.0 |
| Job-minutes per successful `ci` run (5 latest) | 40, 35, 30, 34, 37 |
| Top jobs | `ci-bosun` 10-16 min, `ci-hull` 5-9, `ci-hoard` 4.5-6 |
| Last 100 runs, all workflows | 55 produced nothing: `verdict` 16 skipped, `risk` 16 skipped + 5 startup_failure + 1 cancelled, `review` 4 skipped + 4 startup_failure, `main-open` 5 startup_failure + 2 skipped, `ci` 2 cancelled |

Skipped runs cost about no minutes but hide real results in the run list; the 14 start-up
failures leave a required status pending (S12a).

Failure recovery (code reading):

| State | Where | After a lost container |
| --- | --- | --- |
| Lease | GitHub registry record, TTL 1800 s (`bosun/src/core/lease.rs:12`) | survives 30 min; `reap` at SessionStart frees it (`bosun/src/hooks/session_start.rs:205`) |
| Gate stamps | `<git common dir>/bosun/gates/<tree>/<gate>` (`bosun/src/cli/stamps.rs:1`) | lost: all gates run again |
| Worktree, unpushed commits, `target/` | container disk | lost |
| Pushed branch, PR, issue state | GitHub | kept |

`bosun resume` exists (`bosun/src/cli/resume.rs:1`, `:22`): it renews the join and the leases
and lists the PRs to continue. A resume is about 5 commands plus a full gate run. D-007 ("push
once, when done") means the work between claim and push has no backup; neither loop text names
`bosun resume`.

## 3. Merged list (54 -> 32) with scores

Score = impact (1-5) x confidence (0-1) x 10 / hours. Hours: one agent session, test first
(from the verifiers). "Own" = needs the owner (`.github/**`, scripts, a decision).

| Id | Merged from | What | Imp | Conf | h | Score | Own |
| --- | --- | --- | --- | --- | --- | --- | --- |
| S03 | L8 | `trust_root_inputs` judges by `git ls-files`, not by disk | 3 | 1.0 | 1.5 | 20 | no |
| S14a | L1(a), E6 | `pnpm audit` leaves the push gate (`ts-pnpm` profile); the advisory stays in a scan | 4 | 0.9 | 2 | 18 | no |
| S02 | L5 | `merge`: lift HTTP budget, `error.fix` names `bosun join`, merge commit for `release/v*` (also `pr --ready`), rule in `docs/releasing.md`. No self-renew | 4 | 0.9 | 3 | 12 | no |
| S01 | L4 | One verdict contract: pack and channel text say 0.9; reviewer agent gets pack-in/JSON-out; `verdict comment` dedupes per head | 5 | 0.9 | 5 | 9.0 | no |
| S32 | O-13 | SessionStart adds the branch's PR state and the owner-held count inside the existing deadline | 3 | 0.8 | 3 | 8.0 | no |
| S18a | C-05 (part) | `R/hoist.toml` declares `splice-bot` and `release-pr`; `project.md` loses 2 hand steps | 3 | 0.8 | 3 | 8.0 | no |
| S10 | O-04, L3(c) | Approval items explain themselves: `why` + evidence paths in the risk summary and `approve --list`, age, url, full sha, sticky refusal comment | 4 | 0.9 | 5 | 7.2 | part (`signer.yml`) |
| S12a | O-02(d), C-06 | `doctor --remote` and `approve --list` name a recent `startup_failure` of a gate workflow; docs | 4 | 0.7 | 4 | 7.0 | no |
| S13 | C-02, O-09, C-10 | Rust template CI: cache save only on main and never fatal, measured budget text, release job timeouts | 5 | 0.8 | 6 | 6.7 | no (template) |
| S08 | O-06, L11 (part) | `status`/`digest`: one open-issues read grouped locally, comments only for leased issues | 4 | 0.8 | 5 | 6.4 | no |
| S25 | C-18 | Release action requires `sha256` (or attestation) | 2 | 0.8 | 2.5 | 6.4 | no |
| S05 | L12, O-14, L15 (test), F13 | Output diet (hints only on error, `wait --once` short unless `--full`), `COMMANDS` = enum test + fix, `-v` wired, help headings | 4 | 0.9 | 6 | 6.0 | no |
| S06 | L15, O-12, F6.3 | Context diet: one loop text, `docs/owner.md`, root notes name every top-level path, merge rule once | 3 | 0.8 | 4 | 6.0 | no |
| S09 | O-01, O-17, L16 | `bosun inbox`: who/what/age/why/do rows; release tap and stale counts as rows; `digest` renders the same rows | 5 | 0.8 | 7 | 5.7 | no |
| S11 | O-03, O-10, F4 | Red-run classifier (test, infra-timeout, infra-startup, cancelled) in `main-health` and `heal`; one rerun for infra; issue body with job/step/log tail | 5 | 0.8 | 7 | 5.7 | part (rerun needs `actions: write`) |
| S15 | L13, O-07 | Followups: date + folder per item, `done`, `list --area`, open items for the PR's files in `review-pack` | 3 | 0.9 | 6 | 4.5 | no |
| S24 | C-16 | `splice update --dry-run --json` | 2 | 0.9 | 4 | 4.5 | no |
| S04 | L6, C-08 | `min_bosun` read in a first pass; unknown-key error says "a newer bosun may be needed" | 3 | 0.7 | 5 | 4.2 | no |
| S07 | L2 | `bosun gate --set`: required gates in one call, stamp skip, per-gate secs, failing lines only, full log to a file | 5 | 0.8 | 10 | 4.0 | no |
| S14b | C-03 | Advisories leave PR CI in the templates; TS gets the weekly scan; monorepo gets one | 4 | 0.7 | 7 | 4.0 | part |
| S28 | L7 | `main-open` re-judges when main-red closes; no draft toggles | 4 | 0.6 | 6 | 4.0 | yes |
| S29 | O-16 | `metrics --ci`: minutes, cancelled share, pushes per PR | 3 | 0.8 | 6 | 4.0 | no |
| S16 | O-05 | Auto-close fix-task/process-fix/lesson on a merged-PR link; stale report | 4 | 0.7 | 8 | 3.5 | no |
| S06b | O-11 | Decision index: short rows, status and folders columns, ended list, byte limit | 3 | 0.7 | 6 | 3.5 | yes (D-002) |
| S31 | O-08 | Fleet scope for read-only commands (after S09) | 4 | 0.6 | 7 | 3.4 | no |
| S30 | O-20 | Lint on `error.fix` quality | 2 | 0.8 | 5 | 3.2 | no |
| S17 | C-04 | Pin PR by workflow; one pin file | 4 | 0.7 | 9 | 3.1 | yes |
| S20 | L10 | CI minutes: affected rule for root paths, shards | 4 | 0.6 | 10 | 2.4 | yes |
| S26 | L14 | Child sessions: dead-child detection, `--max-hours` | 3 | 0.5 | 7 | 2.1 | no |
| S21 | L9 | Disk and build: shared target or light test profile | 4 | 0.5 | 10 | 2.0 | part |
| S19 | L1(b) | One source for local and CI checks | 5 | 0.5 | 14 | 1.8 | yes |
| S23 | C-01 | Template hotfix channel | 5 | 0.4 | 14 | 1.4 | yes (D-023) |
| S22 | L3(a,b) | Narrow the high-risk rules | 5 | 0.4 | 17 | 1.2 | yes (D-022) |

Dropped (10): L17 (wrong premise), O-19 (wrong or done), O-18 (needs a GitHub write on PR #63;
owner), O-15 (depends on S06b, low gain), L18 (hides steps; S07 gets most of it), C-07 and C-14
(need a new App: owner), C-09 (plan-gated, no incident), C-11 (blocked until a tag ships
`hoard/action/dist`), C-12 (new repo, L), C-13, C-15, C-17 (low gain or contract change).

## 4. Themes

1. Truth in text. Half of the top items fix a statement that disagrees with the code: two
   thresholds (S01), `COMMANDS` (S05), the "45 s" budget (S13), two loops (S06), `error.fix`
   that names the wrong command (S02), rule ids without the reason (S10). Cheap, and each one
   removes a retry round.
2. Local is not CI. S14a, S03 and S07 remove the three local-only failures seen today; S19 is
   the full cure and stays for a later round, since it needs `.github/**` and a design.
3. The owner is on every path. 14 of 15 PRs wait for the owner. S10 and S09 cut the cost of each
   touch now; S22 cuts the count and needs a decision. Plan: ship S10/S09, write the D-022
   amendment as a proposal only.
4. Infra failures cost agent rounds. `startup_failure`, cache post-steps, cancelled jobs: S11,
   S12a, S13.
5. One read, many views. `status`, `digest`, `approve --list` and `inbox` read the same data
   three ways. S08 first, then S09 on top; S31 later.
6. Every byte is paid twice (agent context and owner attention): S05, S06, S07 output.

Missing from round 1 and added here: the measured numbers in section 2 (context tokens, hook
latency, gate output bytes, recovery steps). They raise S05, S06 and S07 and add two small
items:

- S33 (new): resume after a lost container. `bosun resume` exists but no loop text names it;
  add the sequence to `.claude/loop.md`. Folded into S06 (docs) and S09 (row "resume").
- S34 (new): gate output cap. Folded into S07.

## 5. Top 20 for round 3

S03, S14a, S02, S01, S32, S18a, S10, S12a, S13, S08, S25, S05, S06, S09, S11, S15, S24, S04,
S07, S16.

Held for a later round, with the reason: S14b, S28, S17, S20 (workflow files of this repo, owner
batch), S06b (decision PR), S19, S22, S23 (design + decision), S21 (measure first), S26, S29,
S30, S31.

File-overlap facts for the plan (from the verifiers): `bosun/src/cli/mod.rs` is touched by S05,
S07, S09, S15; `status.rs` by S08, S09, S16; `github/mod.rs` by S02, S11; `core/verdict.rs` and
`review_pack.rs` by S01, S15; `ci-tasks.mjs` and `hull/tests/fixtures/github-workflows.sha256.json`
by every hull workflow change (S13, S18a, S25). These must be serial inside one track.
