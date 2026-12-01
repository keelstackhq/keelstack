# Changelog

All notable changes to keel. The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

## 0.27.0 - 2026-12-01

- keel: the free-plan check reads the plan of a user owner from `gh api user` when that is the logged-in user (`users/OWNER` hides it); `pr_view` percent-encodes the branch. hoist: `secrets grant` on a private repo with an unreadable plan is refused unless `--allow-unknown-plan`.
- keel: a private repo on GitHub Free is a supported path (D-032): preflight warns what GitHub does not enforce and what replaces it, `keel up` sets `bosun enforcement --set local` and skips the gate App, signer, owner run, environments and environment secrets with a reason; gh calls are REST-only (cloud sessions), `keel owner` runs the pinned bosun, PR B waiting is a pending `approve-pr-b` item, drift seeding only touches `.md` files with a real line diff, and the free-plan check reads the repo owner's plan.
