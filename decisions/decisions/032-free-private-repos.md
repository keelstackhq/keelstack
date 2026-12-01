# D-032: Private repos on GitHub Free are a supported mode

- Date: 2026-12-01
- Scope: all
- Status: accepted (owner, 2026-12-01: private repos on GitHub Free, no Team account)
- Supersedes: —

## Context

The owner decided that private repos on GitHub Free (no Team plan) must work. There GitHub does not
enforce rulesets or branch protection, has no environment protection rules or environment secrets
protection, and has no auto-merge. Required checks (D-011), the gate App / CI signer (D-022) and
environment taps therefore gate nothing. D-019 already has a local path, `bosun merge`, for repos
without CI.

## Decision

- **Mode:** a private repo on GitHub Free is supported. CI still runs on GitHub (Actions or
  CircleCI), but nothing on GitHub enforces it.
- **No gate App, no CI signer.** bosun judges risk, review verdict and owner approval locally; the
  orchestrator merges only with `bosun merge <pr>` (D-019 path, extended to this local-enforcement
  mode: it also requires the CI checks on the head to be green when CI exists). Auto-merge and every
  other agent merge path stay refused by the bosun PreToolUse hook; children never merge.
- **Approval** is the owner's own GitHub review or `/bosun approve <sha>` comment (D-025), checked
  locally by `bosun merge`; never a chat answer.
- **keel preflight** (`keel` bootstrap) detects the plan and visibility, selects this path, and says
  plainly what is NOT enforced (required checks, environment branch policies) and what replaces it
  (bosun local gates, orchestrator guard, owner approval comment).
- **Secrets:** none in GitHub environments or repo secrets that would be unprotected. Secrets stay
  in sops repos (D-010) or local. hoist does not create environments with protection rules there.
- D-019, D-022 and D-011 stay otherwise; public repos and Team/Enterprise plans keep the GitHub gate.

## Consequences

- bosun: a local-enforcement setting in `.bosun/bosun.toml` that routes merges to `bosun merge`.
- keel: preflight output states the unenforced items and the replacements; hoist skips protection
  and environment secrets for such repos.
- The local checks and the orchestrator guard are the only barrier; a human with write access can
  bypass them. Accepted by the owner for these repos.
- Off the table: a gate App, signer or environment-secret flow on a Free private repo.
