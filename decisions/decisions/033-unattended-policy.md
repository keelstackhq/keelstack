# D-033: Unattended policy

- Date: 2026-12-14
- Scope: all
- Status: accepted
- Supersedes: —

## Context

The CI signer refuses every PR that changes a CI input (`bosun/src/gates/ci_ok.rs`) and a cloud session holds no key, so each such PR waits for the owner (D-028 "batched"). The owner found the wait costs more than it protects and wants no approval, only a notice that sensitive files were touched.

## Decision

With `[approvals] policy = "unattended"` in `.bosun/bosun.toml` (read at the PR's base; an open PR gets it on its next push) no PR needs an owner approval or a signature. `risk-check` passes and lists the matched rules and files as a notice: check summary, `$GITHUB_STEP_SUMMARY`, PR body `## Sensitive files (no approval needed)`, label `bosun:sensitive`.

- Still required: green `ci-ok`, one clean independent verdict (D-028), `main-open`.
- Still blocking (owner's own `/bosun approve <sha>` comment or review): a secret value in the diff, a diff GitHub lists incompletely, R-prod-write, a base config that does not parse, `bosun halt`.
- Turn-on guard: a PR whose head config sets unattended (or does not parse) while its base does not, and that changes `.bosun/bosun.toml`, needs the owner's own approval, under every base policy, never a signature. The PR that turns it on in keelstackhq/keelstack waits for that one last approval.
- `bosun approve` refuses to sign under it. Release taps, tags, environments and secrets stay as in D-006 and D-028. Go back with `policy = "quorum"` (no owner needed).
- Amends D-014 ("CI-workflow PRs are owner-class"), D-021 ("gated paths still need owner approval"), D-022 (trust root and signature), D-027 (delegation unused), D-028 ("the owner approves what the signer refuses"). No row removed. D-006, D-009, D-019, D-025 and D-032 stand.

## Consequences

keelstackhq/keelstack has it on. A PR can change its own CI, the gate workflows and the gate code with one verdict; the notice and the label are the audit trail. Risks kept: a PR passes a `ci-ok` it defined; a PR can weaken `risk.yml`, `verdict.yml`, `main-open.yml`, `risk.rs`, `.bosun/risk.toml`, owners and keys, and later PRs are judged by the weakened copy (mitigation after the fact: label, body note, revert); one reviewer session is the single judge; files without a patch are listed, not scanned for secrets; a normal PR with auto-merge on still merges during a halt; a reviewer escalation or the review-loop limit can still ask the owner. Needs the release after 0.27.2.
