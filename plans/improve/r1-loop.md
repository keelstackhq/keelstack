# R1 — agent loop and orchestration

Scope: bosun claim/gate/pr/review-pack/verdict/merge/approve/spawn/wait/msg, gates, local vs CI,
review flow, owner approval, child sessions, followups. Study only; no code changed.
Date 2026-12-08, tree `2928ac4` (v0.27.0). Paths are repo-relative.

How measured: bosun debug build in a cloud container (through the agent proxy, so latency is an
upper bound); GitHub REST for the last 30 merged PRs and the last 40 runs per workflow; code read
by four subagents, key constants re-checked by grep. "est." marks numbers that were not measured.

## 1. Numbers

| What | Value | Source |
| --- | --- | --- |
| `ci` wall time | median 10.9 min, p90 14.0, max 16.3 | last 40 runs |
| `ci` outcomes | 20 ok, 6 failed, 12 cancelled (30%), 0 re-runs | last 40 runs |
| `ci` job-minutes per full run | 30-40; `ci-bosun` 10-16 min (33-39%), `ci-hull` 6-9, `ci-hoard` 4.5-4.8 | runs 48116626016, 48095948244, 48086575625 |
| Billable minutes per ordinary PR | 90-150 (est.); 300+ for #164/#157 | ci + cancelled + main push + side workflows |
| `pull_request_target` `startup_failure` | 10 in 80 runs of `main-open` + `risk` | last 40 runs each |
| `verdict` workflow | 26 of 40 runs skipped (fires on every issue comment), 5 failed | last 40 runs |
| PR lead time (open to merged) | median 108 min, max 6.1 days (#161); clean small PRs 13-53 min | last 30 merged |
| Commits per PR | median 3.5; 13 of 30 have 5+; #164 had 7 `ci` runs, #157 had 8 | D-007 says push once |
| Owner `/bosun approve` needed | 14 of the last 15 PRs | PR comments |
| Owner wait | 25 min to 10.4 h (#150); #161 approved twice, 6 days apart | PR comments |
| Verdict rounds | 3-5 reviewer comments on #157, #145, #161, #164, #130, #90, #93 | PR comments |
| Followups issue #78 | 48 items, 0 ever ticked in 13 days, 7,984 chars | issue body |
| Stale `bosun:state/ready` plan issues | 15, untouched for 11 days | open issues |
| `bosun status` | 22 s, 391 bytes | measured twice |
| `bosun wait --pr N --once` | 9-10 s, 1.5 KB (26 check names) | measured |
| `bosun review-pack 164` / `165` | 44 s / 4 s; 15 KB / 9 KB | measured |
| `bosun approve --list` (nothing held) | 5 s, 834 bytes, of which ~600 are a fixed hint | measured |
| `bosun doctor` | 8 s, 4.4 KB | measured |
| `bosun --help` | 89 lines, 6.3 KB; 61 top-level commands | measured; `bosun/src/cli/mod.rs:137-271` |
| Cold dev build of bosun only | 54 s, 747 MB `target/` | measured |
| Must-read docs for one bosun task | ~260 lines (5 files); ~380 with agent files, REVIEW, DECISIONS | `wc -l` |

Not reproduced here: the full gate set (~10 min) and ~30 GB of target dirs. The mechanism is
confirmed in code (section 2, F7).

## 2. Findings

### Check of today's reported evidence

| # | Report | Result | Evidence |
| --- | --- | --- | --- |
| E1 | `merge` needs a fresh `join --origin local --depth 1`, ~30 min | Partly. The registry record has TTL 1800 s; `--origin local` alone is enough, `--depth 1` is not needed. `merge` never joins, and its `error.fix` says "hand to the orchestrator with `bosun handoff-pr`", not "run `bosun join`" | `bosun/src/core/lease.rs:12`, `bosun/src/core/approve.rs:756-770`, `bosun/src/cli/merge.rs:23-47` |
| E2 | `merge` judges by base config | Confirmed, by design: config, profiles and tool files are overwritten with the default branch copy | `bosun/src/cli/merge_gates.rs:18-85`, `bosun/src/cli/risk_check.rs:478`, `bosun/docs/spec/04-lifecycle.md:51` |
| E3 | `merge` always squashes | Not confirmed for `bosun merge`: `--method squash\|merge\|rebase` exists. True for `bosun pr --ready` auto-merge, which is hardcoded to squash. Releases #150, #154, #160 got merge commits only because the owner enabled auto-merge by hand. `docs/releasing.md` does not say a release PR needs a merge commit | `bosun/src/cli/mod.rs:684-686`, `bosun/src/github/mod.rs:300`, `docs/releasing.md:20-24` |
| E4 | bosun 0.25 cannot read `enforcement` | Confirmed: `deny_unknown_fields` on `Config` and ~20 sub-structs, no min-version key. The error says "remove or rename the key", never "this bosun is too old" | `bosun/src/config.rs:17`, `:29-55`, `:602-613` |
| E5 | local `target/release/bosun` breaks `trust_root_inputs` | Confirmed: the test keeps a token as a workflow input when the file exists on disk, not when git tracks it. Workflows run `./target/release/bosun`, which exists only after a local release build | `bosun/tests/trust_root_inputs.rs:99-101`, `:225`; `.github/workflows/verdict.yml:96`, `risk.yml:146` |
| E6 | `gate deps` fails on site/ npm advisories CI never runs | Confirmed: the ts-pnpm profile runs `pnpm audit --prod --audit-level high`; no workflow runs `audit` | `bosun/profiles/ts-pnpm.toml:32-36`; grep of `.github/workflows` |
| E7 | draft/ready toggles to re-trigger `main-open` | Confirmed mechanism: `main-open` and `ci` skip drafts and nothing listens to the main-red issue closing. #164 had 3 toggles and an auto-merge enable/disable | `.github/workflows/main-open.yml:17-19`, `:39-44`; `ci.yml:36-43` |
| E8 | reviewer subagent cannot write files | Confirmed, and worse: the reviewer has no Write tool, is told to answer in 15 lines of prose, and is never told about `review-pack`, the verdict JSON or `chunks_reviewed` | `.claude/agents/reviewer.md:4`, `:20-22`; `bosun/AGENTS.md` step 6 |
| E9 | 120 s HTTP budget | Confirmed. `wait` and `risk-check` lift it; `merge`, `status`, `review-pack` do not. With `status` at 22 s and `review-pack` at 44 s here, one slow day reaches it | `bosun/src/github/http.rs:14-24`, `:174-189`; `bosun/src/cli/wait.rs:61` |
| E10 | gates ~10 min, disk fills | Mechanism confirmed: one `CARGO_TARGET_DIR` per worktree, no shared cache, no result cache | `berth/src/env.rs:47`, `bosun/src/cli/spawn.rs:524`, `bosun/src/cli/gate.rs` (stamp only) |

### More findings

- F1. A local green is not a CI green, in both directions. Only local: `pnpm audit`, workspace-wide
  clippy/fmt for any change (root stack is `.`, `bosun/src/gates/mod.rs:165-175`), nextest instead
  of `cargo test` (`mod.rs:495`). Only CI: actionlint, SHA-pin grep, `cargo package`, Windows
  `cargo check`, launcher node tests, hull dogfood, shell tests (`ci.yml:83-138`, `:303-322`,
  `:352-361`). D-007 ("run it locally, push once") is unreachable as written; the 30% cancelled
  runs and 7-8 runs on #164/#157 are the cost.
- F2. Gates are six separate commands in a shell loop (`bosun/AGENTS.md:25`), serial, with no
  `--stack` filter and no result cache. A pass only writes a stamp for `pr --ready`
  (`bosun/src/cli/stamps.rs:1`). Stamps live in the git dir, so a new container re-runs everything.
- F3. Gate output: the tool's full stdout and stderr are streamed uncut to stderr
  (`bosun/src/gates/mod.rs:506-535`). An agent pays for every cargo line.
- F4. Three thresholds for one verdict: the pack instructions say approve at 0.85
  (`bosun/src/cli/review_pack.rs:30`, `core/verdict.rs:8`), merge needs 0.9 (`core/risk.rs:1298`,
  `:1515`), some comment headers say 0.8. Real effect: #145 (0.80, 0.82) and #90 (0.80, 0.85)
  needed extra rounds; #161 carried "approve 0.80 (approves at 0.85)".
- F5. Every verdict is posted twice (reviewer comment plus bot summary) and each comment starts a
  `verdict` workflow run; 26 of 40 runs did nothing. `verdict comment` is not idempotent.
  `verdict post` cannot work in `[checks]` mode (`bosun/src/cli/verdict.rs:57-65`), yet step 6 of
  `bosun/AGENTS.md` names it first.
- F6. Owner approval is the normal case, not the exception: 14 of 15 PRs. `risk-check` flags R-ci,
  R-gate, R-gov and R-trust "by design", and every version bump hits them. D-028 says "batched in
  one message", but the owner still writes one `/bosun approve <full sha>` per PR and a moved head
  voids it (#161: two approvals).
- F7. Disk and time: fat LTO release builds (`Cargo.toml:71-76`) are needed by tests and by
  `main-open` (built from base with no cache, `main-open.yml:62-73`); a test runs `cargo build`
  itself (`keel/tests/drift_seed.rs:15-33`); 359 test files in `bosun/tests`.
- F8. `ci-hoard` runs 4.5 min on PRs that do not touch hoard; any root-level path marks all
  folders (`.github/scripts/affected.sh`). `ci-bosun` is the critical path of every run.
- F9. Latency is HTTP: no ETag or conditional requests (`bosun/src/github/http.rs`), `claim` reads
  the comments of every active issue, `wait --child` scans the comments of every open issue on
  each poll (`bosun/src/cli/wait.rs:206-222`).
- F10. Child sessions: spawn is three steps (`spawn`, the `create_session` call, `spawn --record`);
  a crash between them leaves the epic claimed with no child. A dead child shows only after the
  1800 s lease ends and someone runs `reap` or `wait`. `msg` has no delivery check
  (`bosun/src/cli/msg.rs:13-39`). There is no per-child cost or time cap.
- F11. Followups only grow: 48 items, 0 ticked. Nothing assigns, ages or links items to an area;
  `followups list` prints every item; the body cap is 60,000 chars
  (`bosun/src/core/followups.rs:23`), then `add` exits 6.
- F12. Two loops are documented and they disagree: `.claude/loop.md` (4 steps, no bosun command)
  and `bosun/AGENTS.md` (9 steps). The root `AGENTS.md` calls the first "the short form". The
  merge rule is stated four times. 61 commands; the `COMMANDS` const lists 55 (`mod.rs:274-330`).
- F13. Output: `--json` is a no-op, there is no quiet mode. `approve --list` with nothing held
  returns a 600-char hint; `wait --once` returns 26 check names when the answer is "merged".
- F14. The PreToolUse hook starts a bosun process on every Edit, Write and Bash call; with a lease
  cache older than 60 s it calls GitHub (`bosun/src/hooks/cache.rs:12`).

## 3. Ideas, ranked

Impact 1-5. Effort S (under a day), M (1-3 days), L (more). Top 5 are marked **TOP**.

| Id | Problem | Proposal | Imp | Eff | Risk | Folders | Measure |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **L1 TOP** | F1: local green is not CI green; 30% of `ci` runs cancelled | One source for checks: each folder declares its checks once (in `.bosun/bosun.toml` `[[folders]]`), and both `bosun gate` and `ci.yml` run that list. Move `pnpm audit` to a scheduled job (as `cargo deny` advisories already are) and drop it from the push gate | 5 | L | Medium: touches `.github/**`, so the owner approves | bosun, .github, hull, site | cancelled share of `ci` runs under 10%; `ci` runs per PR median 1 |
| **L2 TOP** | F2, F3, E10: six commands, serial, uncut output, no cache | `bosun gate all`: runs the affected gates, stacks in parallel, skips a gate whose stamp matches the tree and tool versions, prints one JSON with per-gate secs and only the failing lines (last 40 lines per failure, full log to a file path) | 5 | M | Low; a stale stamp is the risk, so key it on tree hash, lockfile and toolchain | bosun | gate wall time on an unchanged tree under 5 s; gate output under 2 KB on pass |
| **L3 TOP** | F6: owner approves 14 of 15 PRs, waits up to 10 h | Narrow what counts as high risk and give the owner one action. (a) Version-bump PRs made by `scripts/release-pr.sh` get a mechanical check (diff is only version strings, lockfile, folded fragments) and go to the signer. (b) Rendered template files under `hull/` that are not workflows of this repo stop matching R-ci. (c) `bosun approve --list` gives one comment that approves N PRs at their heads | 5 | M | High: this loosens a security rule; needs a decision PR (D-022/D-028) and owner sign-off | bosun, decisions, scripts | owner approvals per 15 PRs from 14 to under 5; release PR lead time under 20 min |
| **L4 TOP** | E8, F4, F5: review flow does not fit the reviewer agent; three thresholds; double posts | Make the review one step. Reviewer agent prompt gets the verdict contract (pack in, JSON out as its final message; no file needed). `bosun verdict comment` accepts that message, dedupes on head sha, and one threshold (0.9) is stated in pack, status and merge. Drop `verdict post` from the docs for `[checks]` repos | 5 | S | Low | bosun, .claude | reviewer rounds caused by threshold: 0; verdict comments per head: 1; `verdict` runs skipped under 20% |
| **L5 TOP** | E1, E3, E9: merge fails for reasons it could fix or explain | `bosun merge`: renew the caller's own root registry record when it lapsed (root sessions only; spawned sessions stay refused); `error.fix` names `bosun join`; lift the HTTP budget like `wait` does; pick the method from the PR (branch `release/v*` means merge commit, also in `pr --ready` auto-merge) and write the rule into `docs/releasing.md` | 4 | S | Low; the self-renew must not let a child become an orchestrator | bosun, docs | merge succeeds on first call in a new session; no manual auto-merge click on a release PR |
| L6 | E4: version skew gives a misleading error | Config gets `min_bosun = "x.y.z"`; an older binary reads only that key first and says "this repo needs bosun >= x.y.z, you run a.b.c: run `bosun pin`". Unknown keys under a newer `min_bosun` are a warning | 4 | S | Low; keep strict mode for keys at the same version | bosun | the 0.25 case prints the upgrade command; test in `tests/pinned_config.rs` |
| L7 | E7: draft/ready toggles; `startup_failure` 10 of 80 | `main-open` re-judges open PRs when the `bosun:main-red` issue closes (`on: issues: closed` or a step in `main-health`). `bosun pr --ready` re-requests a failed `main-open`/`risk` status instead of needing a toggle. Find the cause of `startup_failure` | 4 | M | Medium: `.github/**`, owner approves | .github, bosun | draft/ready toggles per PR: 0; `startup_failure` count: 0 |
| L8 | E5: test depends on local build state | `trust_root_inputs`: count a path as input only if git tracks it (the test already calls `git ls-files` at `:1516`), or skip `target/` as `walk()` does at `:55` | 3 | S | None | bosun | test passes after `cargo build --release` |
| L9 | F7, E10: disk and build time | One shared `CARGO_TARGET_DIR` per machine for berth workspaces (cargo locks it), or sccache with one target per worktree; a `release-test` profile without fat LTO for tests and `main-open`; `bosun doctor` reports target size and `berth` prunes on `down` | 4 | M | Medium: a shared target makes parallel agents wait on the build lock; measure before choosing | berth, bosun, root Cargo.toml, .github | disk per extra worktree under 2 GB; cold gate time down 30% |
| L10 | F8: CI minutes | Split `ci-bosun` tests in two shards or use nextest in CI as locally; stop root-path changes from marking every folder (list the root files each folder depends on); cache the base bosun build for `main-open` and `ci-gates` | 4 | M | Medium: a wrong affected rule lets a break through; keep full runs on main | .github, bosun | `ci` median under 7 min; job-minutes per run under 25 |
| L11 | F9: slow commands (status 22 s, review-pack 44 s) | Conditional requests (ETag, 304 costs no rate limit) with a small on-disk cache in the git dir; `status` and `claim` read leases from one registry issue instead of every issue's comments; `wait --child` reads only the child's task issue | 4 | M | Low; cache must be keyed on the token's repo | bosun | `status` under 3 s, `review-pack` under 10 s, HTTP calls per `claim` under 6 |
| L12 | F13: token cost of output | Empty or default fields are left out; hints appear only on error; `wait --once` returns failing and pending checks plus counts, the full map only with `--full`; `--help` groups the 61 commands and shows the 12 loop commands first | 3 | S | Low; output is a contract, so bump nothing and only omit | bosun | `approve --list` (empty) under 200 bytes; `wait --once` under 400 bytes; `--help` under 40 lines |
| L13 | F11: followups never drain | Each item carries a date and the folder; `review-pack` includes the open items for the files of the PR (the "next PR in the area" rule made real); `bosun followups list --area <folder>`; items older than 30 days go into the owner digest as "do or drop" | 3 | M | Low | bosun | ticked items per week above 0; #78 under 30 open items |
| L14 | F10: child sessions | `spawn` records intent before the `create_session` call and `spawn --record` completes it; `status` shows a claimed epic with no child after 5 min; `wait --child` reports the child's lease age so a dead child shows in one poll; optional `--max-hours` on spawn | 3 | M | Low | bosun | orphan epics after a parent crash: 0; time to detect a dead child under 10 min |
| L15 | F12: two loops, four copies of rules | One loop text, generated: `.claude/loop.md` and the loop part of `bosun/AGENTS.md` come from one source (or `loop.md` is deleted and points to the section). State the merge rule once and link it. A test fails when `COMMANDS` and the enum differ | 3 | S | None | bosun, .claude, root docs | must-read lines for one task under 180; no contradiction found by a reviewer pass |
| L16 | 15 stale `ready` plan issues, #75 lesson open since 11-24 | `bosun status` shows the count of issues with no event for 7 days; `bosun reap --stale` proposes close or re-plan in the digest | 2 | S | Low; never close without the owner | bosun | stale ready issues: 0 after one digest cycle |
| L17 | F14: hook cost on every tool call | PreToolUse exits before any I/O for read-only Bash commands; lease cache refresh moves to `heartbeat` and `wait` instead of the hook path | 2 | S | Low; the edit-lock must still see a fresh lease on writes | bosun | hook p50 under 20 ms; GitHub calls from hooks per hour near 0 |
| L18 | Steps 4-8 are five commands with waits between them | `bosun ship <issue>`: runs gate all, checks the push, opens the PR, prints the review-pack call, and after a verdict marks ready; each run does the next step that is possible and says what blocks | 3 | M | Medium: hides steps; keep the single commands | bosun | commands per task from ~14 to ~6 |

## 4. Order

1. Quick wins, no rule change: L4, L5, L8, L6, L12, L15 (all S).
2. Speed: L2, then L11, then L9.
3. Needs the owner (workflows or a decision): L1, L7, L10, then L3 with its decision PR.
4. After those: L13, L14, L16, L17, L18.

## 5. Dropped

- "Merge without a verdict for small PRs": saves one round but removes the only independent check.
- "Replace GitHub labels and comments as the state store": large, and the latency is fixable with
  L11.
- "Run all gates only in CI": cancels D-007 and raises CI minutes; L1 and L2 remove the reason.
- "Fewer commands" as a goal in itself: only the loop needs to be short (L18, L12); setup commands
  cost nothing per task.

## 6. Open questions

- Is the ~10 min gate time dominated by build or by tests? Needs one timed `gate all` on a cold
  and a warm target before choosing in L9.
- What causes `startup_failure` on `pull_request_target` workflows (10 of 80)? Not visible through
  the REST API.
- #161: why did the first owner approval not count (head moved, or unsigned comment)? This decides
  how much L3 (c) helps.
