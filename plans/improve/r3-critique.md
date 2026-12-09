# R3: adversarial pass on the top 20

Date 2026-12-08, tree `2928ac4`. Study only. Input: `r2-synthesis.md` section 5.
Method: three opus reviewer subagents (bosun trust core; bosun gates and output; consumer side)
opened the code and the decisions for each item; three throwaway prototypes (section 2), not
committed. Ids are the S-ids of round 2.

## 1. Findings that change the plan

1. Most "small" bosun items touch the trust root. `core/verdict.rs`, `cli/verdict.rs`,
   `cli/review_pack.rs`, `cli/merge.rs`, `cli/risk_check.rs`, `core/approve.rs`,
   `.claude/**`, `bosun/profiles/*.toml` and `bosun/tests/trust_root_inputs.rs` are trust or
   autonomous-denied files (`bosun/src/core/approve.rs:618-651`, `bosun/src/core/weaken.rs:51`).
   Round 2 marked them "Own: no". Wrong: the PR that carries them needs the owner (D-022), and
   the implementer should be opus.
2. S14a (drop `pnpm audit` from the `ts-pnpm` profile) is NO-GO. The built-in profile also runs
   in every consumer's CI (`bosun gate deps` in `C/.github/workflows/bosun.yml.jinja`, pinned by
   `bosun/tests/ci_minutes_in_ci.rs:30`), and tests assert the gate
   (`bosun/tests/cli_gate_ts.rs:147-206`). Removing it weakens a security gate. The cure is the
   other direction: a scheduled audit in this repo (owner batch, with S14b).
3. S24 is already there: `splice diff --json` is the dry run (`splice/src/ops/diff.rs:15-46`).
   Only the migration list is missing from its report.
4. S18a is a no-op in code: hoist infers both environments from `environment:` in the workflows
   (`hoist/src/repo/workflows.rs:351`). Only the hand-step text is stale.
5. S02: a merge method chosen from the branch name is an attack (any author can name a branch
   `release/vX` and put every branch commit on main). `release.yml:157-158` accepts squash
   merges. Dropped.
6. S11: a job timeout must never count as infra (PR code decides how a job dies). And the
   prototype found no infra failure on main at all (section 2, P1). The automatic rerun is
   dropped; the classifier and the better issue body stay.
7. S16: PR bodies are author-controlled, so auto-close by a body link could close main-red or
   halt issues. Only a count with the oldest age per bot label goes ahead.
8. S07: a stamp skip is sound only outside CI, without `--base` and without `--all`; the log
   file must live in the git common dir or it changes the tree hash. Consumer text must keep the
   for-loop (older pins do not know a new flag).
9. `bosun/src/schema/data.rs` is one file that every output change touches, and
   `bosun/src/cli/mod.rs` is touched by every new command or flag. For parallel tracks the
   schema file must be split first (plan: track P).

## 2. Prototypes (throwaway)

| # | Risk tested | What was done | Result |
| --- | --- | --- | --- |
| P1 | S11: is the classifier right, and would a rerun help? | Script over the 150 newest runs (29 red), jobs API per red run, 6 checked by hand | Works with changes. 5 of 29 wrong with the round-1 rule: a `ci-ok` failure while all jobs are skipped is not a test failure; a cancelled run that holds a failed user step is a test failure; "cancelled" needs a newer run on the same branch to mean concurrency. `infra-timeout` never fired. On main: 7 red runs, all real failures (`cargo deny` 2, verdict 3, risk 1, hull-desktop 1); a rerun would have helped 0. All 14 `startup_failure` and 6 cancelled runs are on PR branches. Cost: 1 call per red run; `startup_failure` returns `jobs: []` |
| P2 | S08: is one open-issues read equal to the per-state reads? | `gh api` timing, 3 repeats, set comparison per state label | Works. `status` makes 17 serial list calls (10 states, 5 active states again, main-red, process-red): about 7.5 s. One paged call: 0.84 s. Same issue numbers in all 10 states after dropping PRs. Conditions: keep paging, keep the first-state-wins rule, keep `halt_reason` as its own fail-closed read. Comments cannot be saved: the lease is in the comments |
| P3 | S06: can the loop texts become one? | `diff` and `wc` on the three texts | Not as proposed. `bosun/AGENTS.md` (90 lines, 7.1 KB) and the consumer section `C/sections/agents.md` (63 lines) differ in 115 lines; the monorepo text has bundle and wave rules the consumer text lacks; tests pin a heading and the gate line in both. Reduced: `.claude/loop.md` points to the section, no merge of the two |

Scripts and data: session scratchpad only (`proto/classify.sh`, `proto/p2.sh`), not in the repo.

## 3. Verdict per item

GO = as proposed. RED = go with the reduced scope in the next column. Later = not in this plan.

| Rank | Id | Verdict | Scope that goes ahead | Success check | Trust file |
| --- | --- | --- | --- | --- | --- |
| 1 | S08 | RED | Status-only grouped read (new helper; `active_issues` untouched; `halt_reason` stays its own read) | `BOSUN_VERBOSE=1 bosun status 2>&1 \| grep -c 'GET '` under 10; under 3 s | no |
| 2 | S10 | RED | `approve --list` and the risk-check summary carry `why`, evidence paths (inert, code span), age, url, full sha; `hint` dropped when nothing is ready or held; a refusal goes to the step summary from bosun itself. No sticky comment, no `signer.yml` change | `bosun approve --list \| jq '[.data.ready[].rules[]?\|select(.why==null)]\|length'` is 0 | yes |
| 3 | S09 | GO | `bosun inbox`, read-only; names and paths through `inert`; release tap row from `pending_deployments`, "unknown" when unreadable; `digest` not changed in this round | `bosun inbox` under 5 s and under 15 GETs | no |
| 4 | S01 | RED | Text only: pack and channel text say "0.9 counts for merge"; reviewer agent gets the contract (pack in, JSON to `verdict comment --from -`, `chunks_reviewed`). `APPROVE_MIN` and dedupe unchanged | `rg -n '0\.85' bosun/src/cli/review_pack.rs bosun/channel .claude/agents` finds nothing | yes |
| 5 | S13 | RED | Rust template: cache save only on main; own duration text with a measured budget; `timeout-minutes` on the five release jobs. No job split (D-007) | generated `ci.yml.jinja` has `save-if`; hull tests green | no |
| 6 | S02 | RED | `merge`: finite budget (300 s) and an `error.fix` that names `bosun join` only for a lapsed root record. No method change | `cargo test -p keel-bosun --locked --test cli_merge` | yes |
| 7 | S03 | RED | Only `walk()` lists files with `git ls-files -co --exclude-standard`, disk walk as fallback | test green after `cargo build --release -p keel-bosun` | yes (R-weaken: say why in the PR) |
| 8 | S11 | RED | Classifier (`test`, `gate-skipped`, `cancelled-superseded`, `infra-startup`, `unknown`) and a main-red issue body with class, job, step. No rerun, no log tail | new unit tests with the 5 wrong cases of P1 as fixtures | yes |
| 9 | S05 | RED | `COMMANDS` equals the clap enum (test + 7 names); `-v` passed to the HTTP client; `wait --once` prints failing and pending checks plus counts unless `--full` | `cargo test -p keel-bosun --locked --test cli_basics --test cli_wait` | no |
| 10 | S16 | RED | `status` counts per bot label with the oldest age. No auto-close | `bosun status \| jq .data.bot_issues` lists label, count, oldest_days | no |
| 11 | S06 | RED | `.claude/loop.md` points to the loop section and gains the resume steps; `docs/owner.md`; root notes name every top-level path; step 6 of `bosun/AGENTS.md` matches S01 | `wc -l .claude/loop.md docs/owner.md`; `cargo test -p keel-bosun --locked --test ci_minutes_in_ci` | yes (`.claude/**`) |
| 12 | S04 | RED | No new key. An unknown-key error compares `.bosun/version` with the running version and names the pin when it is newer | test: pin 9.9.9 + unknown key gives exit 3 and "9.9.9" in `error.fix` | no |
| 13 | S32 | RED | SessionStart prints one line for the branch's PR (one list call). No owner-held count | hook output has `PR #N:`; time grows by under 0.5 s | no |
| 14 | S12a | RED | `approve --list` names a `startup_failure` of a gate workflow in the existing `why` of a waiting PR | cli_approve test with a fake run | yes |
| 15 | S18a | RED | Text only in `R/docs/agents/project.md` and `R/README.md`; one hoist test that `explain` lists both environments | new hoist test green | no |
| 16 | S24 | RED | `splice diff --json` lists the migrations it would run | `cargo test -p keel-splice --locked --test cli_diff` | no |
| 17 | S25 | RED | Warning when `sha256` is empty; stays optional | `cargo test -p keel-hoist --locked --test action_version` | no |
| - | S07 | Later | Sound design known (finding 8). 10 h and it needs `cli/mod.rs` plus the schema: next wave, after track P | - | no |
| - | S15 | Later | No format change; `list --area`, `done`, items in the pack. Shares files with S01 and S09: next wave | - | no |
| - | S14a | NO-GO | See finding 2. Replaced by an owner-batch item: scheduled `pnpm audit` and `cargo deny advisories` in this repo, then a repo-only profile override | - | - |

Later, unchanged from round 2: S14b, S28, S17, S20 (workflow files of this repo), S06b
(decision PR), S19, S22, S23 (design and decision), S21, S26, S29, S30, S31.

## 4. Decision check

| Decision | Effect on the go list |
| --- | --- |
| D-022 as amended by D-028 | No go item changes who may merge, what a blocker is, or a threshold. S01 only aligns text with 0.9 for `verdicts_needed = 1` repos and must keep 0.85 visible for D-022 repos |
| D-025 (owner approval text) | S10 keeps the D-025 and cloud-session guidance wherever something is ready or held |
| D-007 (CI minutes) | No go item adds a workflow run. S13 removes PR cache saves. The S11 rerun and the S10 sticky comment (it would fire `issue_comment` workflows) are out |
| D-020 (exit codes) | S04 keeps exit 3; S24 leaves the `diff` exit code alone (contract question, not decided here) |
| D-023 | No version or release file is touched |
| D-014, D-006 | No token, tag or release change |

No go item needs a change in `decisions/`. Two questions go to the owner as text only: narrow
R-ci for mechanical version bumps (S22), and a scheduled advisory scan in this repo (S14b).

## 5. `.github/**` and trust-root flags

- `.github/**` of this repo: no go item touches it.
- Template workflow files (`hull/template-rust/**/.github/workflows/*`): S13. They are rendered
  files, not this repo's workflows, but they match R-ci patterns today, so the PR is owner-held.
- Trust-root files: S01, S02, S03, S06, S10, S11, S12a. One owner approval for the whole
  `claude/framework-improve` PR covers them.
