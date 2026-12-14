# Plan: unattended policy (no approval needed, sensitive files named)

project: keelstack
pr: one

One PR (D-028) on `claude/project-thread-kgsm66`: code, spec, docs, decision D-033, the config
switch and the fragments. One sonnet implementer per task, test first. Inputs:
`r1-study.md`, `r2-evaluation.md` (project files, `no-approval-mode/`); r2 section 8 is the base,
"Corrections to r2" below wins where they differ.

Owner goal: "a new mode where no approval is needed, but the gh action mentions that sensitive
files are touched."

## UA: Unattended policy in bosun

area: bosun
shape: single

`[approvals] policy = "unattended"` (read at the PR's base, no new mode rung): risk-check passes a
sensitive PR and names the rules and files; five hard stops stay.

### Tasks

- T1: Policy value `unattended`; nothing signs under it
  touch: bosun/src/core/approve.rs, bosun/src/cli/approve.rs, bosun/src/cli/doctor.rs, bosun/tests/cli_unattended_policy.rs, bosun/tests/pinned_config.rs
  risk: high
  size: 150
- T2: Turn-on guard, secret stop and `unattended_stops`
  touch: bosun/src/cli/risk_check.rs, bosun/src/core/risk.rs, bosun/tests/cli_unattended_guard.rs
  depends: T1
  risk: high
  size: 180
- T3: risk-check notice path, halt, hard stops
  touch: bosun/src/cli/risk_check.rs, bosun/tests/cli_unattended.rs
  depends: T2
  risk: high
  size: 220
- T4: Notice output: check summary, step summary, PR body block, label
  touch: bosun/src/cli/risk_check.rs, bosun/src/core/risk.rs, bosun/src/cli/approve.rs, bosun/tests/cli_unattended_notice.rs
  depends: T3
  risk: high
  size: 220
- T5: Reviewer prompt: no escalation under unattended
  touch: bosun/src/cli/review_pack.rs, REVIEW.md, bosun/tests/cli_unattended_review_pack.rs
  depends: T1
  risk: high
  size: 40

### Done when

- UC-UA-1: `[approvals] policy = "unattended"` parses, `Policy::Unattended.name()` is `unattended`, and `bosun approve --as signer` and a bootstrap-form signature are refused with "nothing to sign under the unattended policy".
- UC-UA-2: a PR whose head sets `policy = "unattended"` in `.bosun/bosun.toml` while its base does not waits for the owner's own approval under base policy quorum with `owner_delegation = "all"`; a signature does not pass it.
- UC-UA-3: under unattended at base, a PR that changes `.github/workflows/ci.yml`, `.bosun/risk.toml` or `bosun/src/core/risk.rs` gets `risk-check` `success`, exit 0, with no signature, no verdict read and no linked task.
- UC-UA-4: under unattended at base, a strong secret in an added line, an incomplete file listing, R-prod-write, a base config that does not parse, and a halt (or an unreadable halt state) each give `failure` and exit 5; the owner's own `/bosun approve <sha>` comment passes it.
- UC-UA-5: the notice is in the check summary (every evidence path, no 5-path cut), in the file `$GITHUB_STEP_SUMMARY` names, in the PR body between the `bosun:risk` markers under `## Sensitive files (no approval needed)`, and as the label `bosun:sensitive`; a refused label call leaves exit 0 and the notice says the label was not set.
- UC-UA-6: `bosun review-pack` with unattended in the checkout's config tells the reviewer not to set `escalate_risk`.

## UB: Decision, docs and the switch

area: repo
shape: single

D-033, spec and owner docs, the config switch of this repo, fragments, final checks.

### Tasks

- T1: Spec and docs
  touch: bosun/docs/spec/08-risk.md, bosun/docs/spec/18-modes.md, docs/owner.md, AGENTS.md
  risk: high
  size: 90
- T2: Decision D-033
  touch: decisions/DECISIONS.md, decisions/decisions/033-unattended-policy.md, decisions/channel/pieces/snapshot/files/docs/agents/org-decisions.md.jinja
  risk: high
  size: 50
- T3: Config switch and fragments
  touch: .bosun/bosun.toml, bosun/changelog.d/claude-project-thread-kgsm66.md, bosun/docs/progress.d/claude-project-thread-kgsm66.md
  depends: UA/T4, UA/T5
  kind: bookkeeping
  risk: high
  size: 25
- T4: Final verification
  touch: bosun/docs/superpowers/plans/2026-12-14-unattended-policy.md
  depends: T1, T2, T3
  kind: bookkeeping
  size: 10

### Done when

- UC-UB-1: `bash decisions/scripts/check-index.sh` passes with a D-033 row that links `decisions/033-unattended-policy.md`.
- UC-UB-2: `.bosun/bosun.toml` parses with `policy = "unattended"` (`cargo test -p keel-bosun --locked --test governance`) and the whole bosun and keel suites are green.

## Order and parallel work

- Sequential (same file `risk_check.rs`): UA/T1 -> UA/T2 -> UA/T3 -> UA/T4.
- Parallel with that chain: UA/T5 (after UA/T1), UB/T1, UB/T2 (no code dependency; start at once).
- Last: UB/T3 (the session's `bosun` on PATH must be rebuilt from this branch first, or the hooks
  cannot parse the new policy value), then UB/T4.

## Corrections to r2

1. One PR, not two (owner). The turn-on guard is new code, so it does not judge this PR: the base
   code does. Under today's `owner_delegation = "all"` the CI signer could sign this PR (it
   changes no CI input). Do not use the signer or a key here. **This PR waits for the owner's own
   `/bosun approve <head sha>` comment: the one last approval.** Say so in the PR body.
2. Secret stop: r2 put strong secrets in `unattended_stops` only. A secret in a plain file
   matches no rule, so the PR would be `normal risk`. Fix: `quorum_trust_root` returns
   `strong_secret_files` under unattended too; the existing code then adds R-trust and turns
   signatures off.
3. Turn-on guard: applies under every base policy (placed before the `!= Quorum` return), only
   when `.bosun/bosun.toml` is one of the PR's files (a stale `base.sha` must not trip it), and a
   head config that does not parse counts as turning it on (fail closed).
4. Escalation clear: on the notice path `approved_by` is empty, so `clear_escalation` would never
   read an owner approval for a sensitive PR. The `_ if high` arm becomes `_ if high && !notice`.
5. Label: `risk.yml` has `pull-requests: write`, `issues: read`. Whether that token may create a
   missing label is not verified. risk-check tries `ensure_label` then `add_labels`, both
   fail-soft; on a refusal the notice says `label bosun:sensitive not set` with the one-time
   command. No workflow permission change.
6. Reviewer prompt: read from the checkout's config (a hint, not a gate), no base read.
7. `signer = true` stays in `.bosun/bosun.toml` (`tests/workflows_checks_mode.rs` pins it, and it
   is inert: the signer refuses). `owner_delegation` goes (config.rs refuses it without quorum).
8. An open PR gets the new policy on its next push: the config is read at `base.sha`, which
   GitHub moves only then (`risk.yml:39-45`).
9. Site: no fact derives from a changed file (site reads only the root `Cargo.toml`); `sources`
   in `site/apps/site/src/data/docs.ts` are existence checks. No site edit; CI runs `ci-site`.

## Task details

Commands run from the repo root. Before every commit:

```sh
export PATH=/root/.cargo/bin:$PATH
cargo fmt --all --check && cargo clippy -p keel-bosun --all-targets --locked -- -D warnings
cargo test -p keel-bosun --locked --test <file>      # the task's test file
```

Test helpers: copy `pr`, `config`, `check`, `description`, `post_sig`, `post_verdict` from
`bosun/tests/cli_quorum.rs:42-135` (`fake.content(".bosun/bosun.toml", BASE, ..)` sets the base
policy; `fake.variable("BOSUN_HALT", "1")` halts; `fake.fail_path(suffix, status)` fails a call;
`fake.labels_of(1)`).

### UA/T1 details

1. Test first, `bosun/tests/cli_unattended_policy.rs`:
   - base and default-branch config `policy = "unattended"`, `signer = true`, checks mode:
     `bosun approve 1@HEAD --sign-key .. --bootstrap --as signer` exits 1, message contains
     `nothing to sign under the unattended policy`; nothing is commented.
   - the same without `--as signer` (`--bootstrap`): refused, same text.
   - `[mode] name = "autonomous"` with `policy = "unattended"` parses; `owner_delegation = "all"`
     with it is still a parse error.
   Unit tests in `approve.rs`: `Policy::Unattended.name()`, serde `"unattended"`,
   `orchestrator_counts` returns `Err("unattended policy (D-033): no signature is needed or counted")`.
2. `core/approve.rs:440-466`: variant `Unattended` (doc: D-033, needs the release after 0.27.2),
   `name()`. `orchestrator_counts`: first arm, before the quorum arm. Add it to the
   `unreachable!` arm (`:589`).
3. `cli/approve.rs`: `policy_dims` `Unattended => [0, 0, 0]`; `signer_allowed` (`:1167`) and the
   `ok` match (`:1337`) refuse with the text above, fix: "no approval is needed; a hard stop
   needs the owner's own `/bosun approve <sha>` comment or review".
4. `doctor.rs:1473`: no signer item under unattended (the `matches!` already excludes it; add a
   comment and a test only if `tests/cli_doctor.rs` needs one).
5. `tests/pinned_config.rs`: `KNOWN_POLICIES` gets no row now (pin is `unreleased`); add the row
   in the pin PR of the release that reads it. Touch the file only if a test fails.

### UA/T2 details

1. Test first, `bosun/tests/cli_unattended_guard.rs`:
   - base quorum + `owner_delegation = "all"`, PR file `.bosun/bosun.toml`, head content
     `policy = "unattended"`: with one signature and the needed verdicts, exit 5, description
     starts `high risk, owner approval needed`, `R-trust` evidence holds `.bosun/bosun.toml`; an
     owner comment `/bosun approve HEAD` gives exit 0.
   - same PR, head config does not parse: exit 5.
   - head has unattended but `.bosun/bosun.toml` is not a PR file: guard silent.
   - base unattended, head `policy = "quorum"`: guard silent (turning off is free).
   - base policy `owner`, head unattended: exit 5.
   - `bosun approve 1@HEAD --sign-key .. --bootstrap` on the turn-on PR: refused, message names
     the cause.
   Unit tests in `risk.rs` for `unattended_stops`.
2. `risk_check.rs` `quorum_trust_root` (`:2073`): after the base config parses,
   - guard: if base policy is not `Unattended`, a PR file (or previous name) is `CONFIG_FILE`,
     and `gh.file_at(CONFIG_FILE, head)` parses to `Unattended` or does not parse: push
     `CONFIG_FILE`, cause `the head turns on the unattended policy (D-033): only the owner's own approval counts`.
     Do this before the `!= Policy::Quorum` return; return the guard result there.
   - `strong_secret_files` is added under `Quorum` and `Unattended`.
   Update the doc comment. Both callers (`risk_check.rs:662`, `cli/approve.rs:948`, `:1392`) need
   no change.
3. `risk_check.rs`: `pub(crate) fn unattended_at(gh, base) -> Result<bool>` beside
   `quorum_policy_at`; a missing or unparsable config gives `false`.
4. `core/risk.rs` (no I/O): `pub fn unattended_stops(matches: &[Match], trust_root: &[String]) -> Vec<String>`:
   one line per stop: `secret value or trust-root stop: <paths>` when `trust_root` is not empty;
   `GitHub listed N of M changed files` when an R-unseen evidence starts with `GitHub listed`;
   `R-prod-write` when matched. `no patch for <path>` evidence is not a stop.

### UA/T3 details

1. Test first, `bosun/tests/cli_unattended.rs` (base config unattended, no signature, no verdict,
   PR body without `Closes`):
   - (a) `.github/workflows/ci.yml`, (b) `.bosun/risk.toml`, (c) `bosun/src/core/risk.rs`,
     `governance/owners.toml`: exit 0, state `success`, description starts
     `sensitive files touched, no approval needed (unattended, D-033): ` and lists the rule ids;
     `data.notice == true`, `data.stops == []`, `data.policy == "unattended"`.
   - (d) plain file: `normal risk`, no `notice` key.
   - binary file (no patch): exit 0, notice.
   - stops, each exit 5 and `failure`: PEM line in `docs/notes.txt`; `changed_files` larger than
     the listing; capability label `prod-write`; base config that does not parse.
     Description starts `high risk, owner approval needed (unattended stop: `. An owner comment
     `/bosun approve HEAD` then gives exit 0. A key signature does not pass the secret stop.
   - halt (`BOSUN_HALT`) and unreadable halt (`fail_path("/issues", 500)`): exit 5, description
     starts `high risk, unattended (D-033): bosun is halted` / `cannot tell whether bosun is halted`;
     an owner comment passes it.
   - the policy is read at base: base quorum, head unattended on another file's PR: today's path.
   - an escalated verdict on a notice PR is cleared by the owner's `/bosun approve HEAD` comment.
2. `judge` in `risk_check.rs`, after `high` (`:691`):
   `let unattended = high && unattended_at(gh, base)?;`
   `let stops = if unattended { risk::unattended_stops(&matches, &quorum_root) } else { vec![] };`
   then, only when `unattended && stops.is_empty()`, read `halt_reason(gh)`:
   `notice = Ok(None)`; `Ok(Some)`/`Err` set `halt_note` (reuse the variable) and keep the owner path.
3. With `notice`: skip `orchestrator_window`, `autonomous_inputs` and `approval_on`
   (`found = Found::default()`), `passed_on_head = !high || notice || found.passed()`, no carry.
   First description arm for `notice`; arms for the unattended halt and for `!stops.is_empty()`
   before the generic owner arms. `clear_escalation`: `_ if high && !notice => Ok(None)`.
4. JSON: `policy`, `notice`, `stops` when unattended at base and high.
5. Leave the body note and the summary as they are (T4).

### UA/T4 details

1. Test first, `bosun/tests/cli_unattended_notice.rs`:
   - summary of the posted check holds every evidence path of a rule with 7 paths (no `+2 more`),
     the line `This PR changes what its own CI runs` for a `.github/workflows/**` PR, and
     `content not scanned: <path>` for a file without a patch.
   - PR body: between the markers, heading `## Sensitive files (no approval needed)`, each rule
     and path, no `Owner:` line; `risk::note_paths` still returns the paths; the block is removed
     when the PR is no longer high.
   - `GITHUB_STEP_SUMMARY` set to a temp file: the file holds the heading, PR number and paths
     (pattern: `tests/cli_signer_approve.rs`).
   - label: `fake.labels_of(1)` holds `bosun:sensitive` after a notice; with
     `fail_path("/labels", 403)` exit stays 0, the summary holds
     `label bosun:sensitive not set` and `data.label == "not-set"`; a PR that is normal risk again
     loses the label; `--dry-run` writes no label.
   - a hard-stop PR keeps today's `## Risk: high` note and gets no label.
2. `core/risk.rs`: `pub fn sensitive_note(matches, extra: &[String]) -> String` beside `risk_note`
   (same markers, `plain()` on paths). `pub const SENSITIVE_LABEL: &str = "bosun:sensitive"`.
3. `risk_check.rs`: choose the note by `notice`; summary without the 5-path cut when `notice`;
   the CI line from `crate::gates::ci_ok::ci_input_changed` (use the function the signer uses);
   label: when `notice`, not dry and the PR lacks it: `gh.ensure_label(SENSITIVE_LABEL, "fbca04",
   "sensitive files changed without approval (D-033)")` (error ignored), then `gh.add_labels`;
   an error becomes the summary line
   `label bosun:sensitive not set (<reason>): the owner runs gh label create bosun:sensitive once`.
   When the PR has the label and is not `notice`: `gh.remove_label`, error ignored. Do the label
   call before the summary is built.
4. `cli/approve.rs:844`: split `step_summary` into its formatter and
   `pub(crate) fn append_step_summary(text: &str)`; risk-check calls it with the summary when `notice`.

### UA/T5 details

1. Test first, `bosun/tests/cli_unattended_review_pack.rs` (pattern: `tests/cli_review_flow_pack.rs`):
   with `policy = "unattended"` in the checkout's `.bosun/bosun.toml`, `data.instructions`
   contains `do not set escalate_risk`; with quorum it does not.
2. `review_pack.rs:29`, `:100`, `:384`: append one sentence under unattended:
   "This repo runs the unattended policy (D-033): do not set `escalate_risk`; a harmful change is a blocker finding."
3. `REVIEW.md:29`: add "Under the unattended policy (D-033) never set it: write a blocker finding."

### UB/T1 details

- `bosun/docs/spec/08-risk.md`: new subsection "Unattended policy (D-033)": the switch and where
  it is read, the notice (four places, texts above), the five stops, halt, the turn-on guard, what
  is out of the path (signatures, signer, leased task, carry, delegation), what stays (`ci-ok`,
  one clean verdict, `main-open`, hooks, release tap), "an open PR gets it on its next push".
  Add `unattended` wherever the section lists the policy values.
- `bosun/docs/spec/18-modes.md:19-24`: no mode implies `unattended`; it is set only in
  `[approvals] policy`.
- `docs/owner.md`: what the owner still does (hard stops, release tap, settings, secrets), how to
  filter (`label:bosun:sensitive`), how to go back (`policy = "quorum"`, no approval needed) and
  the brake (`bosun halt`).
- `AGENTS.md` "Decisions that shape the work": one bullet for D-033 after D-028.
- Check: `cargo test -p keel-bosun --locked --test docs_threshold`.

### UB/T2 details

- `decisions/decisions/033-unattended-policy.md` from `000-template.md`: Date 2026-12-14, Scope
  all, Status accepted, Supersedes —. Text: r2 section 6, plus corrections 1, 3 and 8 above and
  the "Risks kept" list of r2 section 9. Amends D-014, D-021, D-022, D-027, D-028; no row removed.
- `decisions/DECISIONS.md`: row D-033 after D-032 (r2 section 6 text; add "an open PR gets it on
  its next push"). Then `npx prettier --write decisions/DECISIONS.md`.
- `bash decisions/scripts/check-index.sh` (the first run regenerates the snapshot and exits 1;
  run it again; commit the snapshot).

### UB/T3 details

- First rebuild the session's bosun from this branch (`cargo build -p keel-bosun --release --locked`
  and put it where `bosun` on PATH resolves), or the hooks fail on the new value.
- `.bosun/bosun.toml`: `policy = "unattended"` with a comment (D-033, read at base, hard stops,
  go back with `policy = "quorum"` + `owner_delegation = "all"`); remove `owner_delegation`;
  keep `signer = true` (comment: inert under unattended); `[mode]` gets
  `budget_feature = "warn"` (a budget stop is an owner wait, r2 section 5).
- Fragments, one line each: `bosun/changelog.d/claude-project-thread-kgsm66.md`,
  `bosun/docs/progress.d/claude-project-thread-kgsm66.md` (`- 2026-12-14 · UA, UB · unattended policy (D-033) · PR #<n>`).
- Check: `cargo test -p keel-bosun --locked --test governance --test workflows_checks_mode --test pinned_config`.

### UB/T4 details

```sh
export PATH=/root/.cargo/bin:$PATH
cargo fmt --all --check
cargo clippy -p keel-bosun --all-targets --locked -- -D warnings
cargo test -p keel-bosun --locked
cargo test -p keelstack-cli --locked          # keel calls bosun
cargo deny check
bash decisions/scripts/check-index.sh
```

- Site: not needed locally (correction 9); `ci-site` runs in CI because `.bosun/bosun.toml` and
  `bosun/` changed.
- Show the output. Tick the tasks in this file. Push once (D-007).
- PR body: `Closes` every task issue; state that the switch works only after the merge (read at
  base), that open PRs get it on their next push, and that this PR needs the owner's own
  `/bosun approve <head sha>` (correction 1). If the first notice says the label was not set, the
  owner runs `gh label create bosun:sensitive` once.
