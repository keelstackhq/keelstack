# Plan: free private repos and review follow-ups

project: keelstack
pr: one

One PR (D-028) for: free-private mode (A), keel in Claude cloud sessions (B), release notes (C),
secrets docs (D) and the review follow-ups (E). One implementer per task, test first; one
reviewer per item. Changelog lines go in each folder's `changelog.d`.

## FP: Free private repos, cloud sessions, follow-ups
area: repo
shape: single

### Tasks

- T1: decision record D-032 proposal (free private repos) and index
  touch: decisions/**
  risk: high
- T2: bosun free-private path (judge and merge itself, owner setup/migrate/gate-app advance skip), E5, E6, E8, E13
  touch: bosun/**
  risk: high
- T3: keel free-private preflight and skips; cloud-session gh via REST (B); E2, E3, E4, E7, E10, E12, E14
  touch: keel/**
  depends: T2
  risk: high
- T4: splice repoint lock warning (E9) and post_cwd/is_install_cmd tests (E11)
  touch: splice/**
- T5: verdict.yml.jinja App token permission only in checks mode (E1)
  touch: bosun/channel/**, hull/**, .github/workflows/verdict.yml
  depends: T2
  risk: high
- T6: release notes fold root changelog.d; keel and splice CHANGELOG.md (C)
  touch: scripts/**, .github/workflows/release.yml, CHANGELOG.md, changelog.d/**, keel/CHANGELOG.md, keel/changelog.d/**, splice/CHANGELOG.md, splice/changelog.d/**
  depends: T3, T4
  risk: high
- T7: docs/secrets.md sops repo process, cargo-deny-npm.yml, free-private section (D)
  touch: docs/secrets.md
  depends: T1

### Done when

- UC-FP-1: a private repo on Free passes `keel preflight` with a plain list of what is not enforced; no gate App, signer or environment secrets are asked for.
- UC-FP-2: with the free-private mode bosun judges risk, verdict and approval itself and `bosun merge` works with CI on GitHub.
- UC-FP-3: keel runs with a fake `gh` that refuses GraphQL and `gh auth status`.
- UC-FP-4: `bosun plan check` passes; every touched folder's checks and dependents pass.
