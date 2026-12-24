# Releasing

## One-time after the PR that added `release-tags`

Before merging the next version-bump PR, the owner runs `hoist apply --area github` once on main.
It creates environment `release-tags`, re-keys the tag deploy key into it (a new key; the old key
and the old `RELEASE_TAG_KEY` secret of `release` are deleted by apply itself), and sets the
required reviewer on `release`. If a version-bump PR merges first, job `preflight` fails the run
before any registry is touched (no required reviewer on `release`, or no `RELEASE_TAG_KEY` in
`release-tags`); nothing is published, so run `hoist apply --area github`, then re-run. If the key
goes missing after `preflight` (deleted meanwhile), crates.io and npm are already published when
the tag job fails: re-run the same version after `hoist apply`; crates, npm and the draft skip what
exists, and only the tag and the release are made. Never bump the version again for that.

## How to release keelstack

One version for every tool (lockstep, D-023), one tag `vX.Y.Z`, one workflow
(`.github/workflows/release.yml`). Nobody holds a registry token: crates.io and npm trust the
workflow (trusted publishing).

1. `bash scripts/release-pr.sh X.Y.Z` on a clean checkout. It makes the branch `release/vX.Y.Z`,
   folds the changelog and progress fragments of every folder, bumps every version
   (`scripts/bump-version.sh`: `Cargo.toml`, `Cargo.lock`, npm launchers and platform packages,
   pnpm lock pins, changelogs) and commits. It prints the `git push` and `gh pr create` lines.
2. Open the PR, get it through CI and review, merge it. The merge changes the workspace version,
   which starts `release.yml` (`plan` reads the version, then dispatches the real run on `main`).
3. Tap `release` once in the run's "Review deployments" box (the owner, D-028: the owner taps
   `release` once per release). The run is three stages. Job `draft` (no environment, no
   dependency code) makes the draft GitHub release with every asset and `SHA256SUMS`. Job
   `publish` is the only job in environment `release`: after the tap it publishes the crates and
   every npm package (trusted publishing, no token) from the draft's assets, every file checked
   against `SHA256SUMS`. Job `release` then makes the release commit from the draft's bundle,
   pushes the tag, publishes the draft and moves the major tag (`v0`); it runs in environment
   `release-tags` (default branch only, no reviewers by design: it holds the tag deploy key, runs
   no dependency code, and a workflow on main is already an owner-approved `.github` change), so
   it asks for nothing. One release, one tap.
4. The run builds five targets first (no tap needed). `hoist release check` lists, per package,
   whether it is on its registry at the workspace version.
5. Pin the new bosun in `.bosun/version` and the setup script when needed (`bosun/docs/releasing.md`).
6. Move the pins of the released actions (`keelstackhq/keelstack/<tool>@<sha> # vX.Y.Z`, the
   `pins.toml` files and CircleCI hoard pins in `hull/`)
   in a follow-up PR: a release commit cannot name its own SHA, so `bump-version.sh` leaves them.
   `node hull/scripts/check-pins.mjs` lists the template pins that are behind.

A failed run is re-run the same way (`gh workflow run release.yml --ref main -f sha=<merge commit>
-f version=X.Y.Z`): the run builds again, but if the draft release of the tag exists, the draft
is reused as it is and the new build output is not used at all: the registries and the tag get the
bytes the draft has (so npm and the GitHub release never differ), and crates, npm, the tag and the
release skip what exists. To start over with new binaries, delete the draft first (`gh release
delete vX.Y.Z`) before any registry was published from it; after a publish the version on the
registries is final, so cut the next version instead.

### A new package or crate

Trusted publishing cannot create a package, so a never-published one is skipped with a notice,
the run stays green and the `v0` tag is held. Once per new package, on the owner's computer:

1. `hoist release bootstrap` (`--dry-run` first). It publishes the npm placeholder, registers the
   npm trusted publisher (needs your npm login and 2FA), publishes a new crate from its tag, and
   ends with what is left.
2. Crates only (crates.io has no API): open
   `https://crates.io/crates/<name>/settings/new-trusted-publisher` and enter owner
   `keelstackhq`, repository `keelstack`, workflow `release.yml`, environment `release`.
3. Re-run the workflow (bootstrap prints the exact line); do it within 2 days, npm drops an unused
   trusted publisher after that.

## How a consumer repo releases with hoist

1. `hoist init` writes `.github/workflows/release.yml`; `hoist apply` creates the `release`
   environment (deployment branch = default branch, you as required reviewer: `[release]
   reviewers = ["<login>"]` in `hoist.toml`) and the tag ruleset.
2. New packages: `hoist release bootstrap` once (as above, crates need the manual trusted
   publisher). If a workflow runs dependency code in the environment that holds the tag key,
   split them: `[github] tags_key_environment = "release-tags"` (hoist spec §6). `hoist release check` shows what is missing.
3. Each release: `hoist release prepare` opens the release PR (versions, changelog); merge it.
   The workflow runs `hoist release publish` in the `release` environment (after your tap): tag,
   GitHub release, npm and crates.io through trusted publishing, no token. A workflow that tags
   by other means (like keelstack's) calls `hoist release publish --only crates,npm`.
4. Re-run the workflow after a failure: every step checks before it writes.

Spec: `hoist/docs/superpowers/specs/2026-10-16-hoist-design.md` §9.
