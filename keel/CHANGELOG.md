# Changelog

All notable changes to keel. The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

## 0.34.0 - 2026-12-29

## 0.33.0 - 2026-12-29

## 0.32.0 - 2026-12-28

## 0.31.0 - 2026-12-25

- keel up/migrate: a failed PR lookup reuses the open settings branch, `migrate --finish` failures show bosun's message and fix, only keel's own worktree is removed (no repo-wide `git worktree prune`), and the migrate lock file is no longer truncated.
- keel: `up` no longer fails before the first Fly certificate exists (`fly certs list`), a failed `git ls-remote` or an unreadable PR answer is an error, and `KEEL_TOOL_TIMEOUT_SECS` covers every tool call (`git push`/`commit`, `npm install` default to 3600 s).

## 0.30.0 - 2026-12-23

## 0.29.0 - 2026-12-18

## 0.28.0 - 2026-12-14

- `keel migrate` takes a per-target lock, reads registry integrity outside the repo (same registry as `npm pack`) and restores a deleted `.gitignore` for its commit guard.

## 0.27.2 - 2026-12-09

## 0.27.1 - 2026-12-08

- `keel up --enforcement local|github` fixes the path without reading the owner plan (a repo with `[ci] enforcement = "local"` takes the free-private path on its own), the enforcement and mode-preset changes are committed and pushed to the migration PR before `gate-app` runs, and a `plan-unknown` finding names `--enforcement local`.
- keel up: a failed `gh` PR lookup reuses the open settings branch instead of opening another; `migrate --finish` failures name their cause; the finish worktree is `up-finish`.

## 0.27.0 - 2026-12-01

- keel: the free-plan check reads the plan of a user owner from `gh api user` when that is the logged-in user (`users/OWNER` hides it); `pr_view` percent-encodes the branch. hoist: `secrets grant` on a private repo with an unreadable plan is refused unless `--allow-unknown-plan`.
- keel: a private repo on GitHub Free is a supported path (D-032): preflight warns what GitHub does not enforce and what replaces it, `keel up` sets `bosun enforcement --set local` and skips the gate App, signer, owner run, environments and environment secrets with a reason; gh calls are REST-only (cloud sessions), `keel owner` runs the pinned bosun, PR B waiting is a pending `approve-pr-b` item, drift seeding only touches `.md` files with a real line diff, and the free-plan check reads the repo owner's plan.
