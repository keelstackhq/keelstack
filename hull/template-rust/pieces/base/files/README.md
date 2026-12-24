# Rust workspace

Generated from hull's `template-rust`
(`splice new gh:keelstackhq/keelstack//hull/template-rust`): a Cargo
workspace with a pinned toolchain, cargo-deny, cargo-nextest, one CI job, releases through hoist
and an AI layer (`AGENTS.md`, `CLAUDE.md`, `.claude/`). No Node toolchain is needed to build.

## Develop

`rustup` installs the pinned toolchain; CI also needs cargo-deny and cargo-nextest (`pins.toml`).

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Agents start at `AGENTS.md`.

## After `splice new`

Add the org decisions as a splice channel (D-004), then refresh the index:

```bash
splice channel add gh:keelstackhq/keelstack//decisions/channel --track main --piece import-project
node scripts/agents-index.mjs
```

`.github/workflows/splice.yml` keeps the template and both channels fresh (weekly PR).

Tool versions: `pins.toml`.

## Measure CI time

Budget for job `ci`: a cold build runs up to the job timeout (15 min); no typical-PR number is
measured yet. With GitHub CI (no `circleci-only` piece), measure the last 20 runs:

```bash
gh run list -w ci.yml -L 20 --json databaseId
gh run view <id> --json jobs   # completedAt - startedAt of job "ci"
```

With `circleci-only` there is no `ci.yml`: read the duration of the CircleCI job `ci-ok` in the
CircleCI pipeline (budget there: 75 s on a typical PR, 30 s docs-only).

## Releasing

`release.yml` runs hoist on every push to `main`. It does nothing until the repository variable
`HOIST_RELEASE` is `enabled`. A repo-specific step before publishing (toolchain setup, an npm
build) goes in the seed `scripts/release-pre.sh`; the publish job runs it right before
`hoist release publish`. One-time human steps are in `docs/agents/project.md` (Blocked).

## Secrets

Run `hoist apply` first: it creates the `splice-bot` and `release-pr` environments with a
`main` branch policy (a workflow run would auto-create unprotected ones). Then store
`SPLICE_BOT_TOKEN` (`splice.yml`) and `HOIST_RELEASE_TOKEN` (`release.yml`, job `prepare`) only as
secrets of those environments. Never store them as repository secrets: any pull request that edits a workflow
could read those.

### Update bot and release PR: pick a token mode

A PR opened with `github.token` gets no CI (events by `GITHUB_TOKEN` trigger no workflows), cannot
push changes to `.github/workflows/*` (needs the `workflows` permission), and so cannot merge when
a ruleset requires `ci-ok`. Pick one:

1. GitHub App (no personal token): install an App with Contents and Pull requests write, and for
   the update bot Workflows write (required: `splice.yml` requests it, and the token step fails
   without it). In environment `splice-bot`, set the variable `SPLICE_APP_CLIENT_ID` (the App's
   Client ID) and the secret `SPLICE_APP_KEY` (its private key). For the release PR, set
   the repository variable `HOIST_RELEASE_APP_CLIENT_ID` (`prepare` in environment `release-pr` and
   `publish` in environment `release` both read it; an environment variable is visible only in its
   own environment) and the secret `HOIST_RELEASE_APP_KEY` in both environments `release-pr` and
   `release`.
2. PAT: `SPLICE_BOT_TOKEN` / `HOIST_RELEASE_TOKEN` as environment secrets (Contents and Pull
   requests write; plus Workflows write for `SPLICE_BOT_TOKEN`).
3. Session mode (update bot only): set the repository variable `SPLICE_BOT=off`. The job is
   skipped (scheduled and manual runs); an agent session runs `splice update --all` on a branch and
   opens the PR itself. Its push is not by `GITHUB_TOKEN`, so CI runs; pushing changes to workflow
   files needs a credential with the workflow scope.

Order: App, then PAT, then `github.token`. The PAT's exact scopes, a pre-filled creation link and
the `gh api` commands that create `splice-bot` (branch `main`): hull `docs/start-checklist.md`,
item 6 (environments).

`publish` pushes the release tags and creates the GitHub Release. With a tag ruleset covering them
(`*-v*`, which matches `{name}-v{version}` tags and any crate name containing `-v`), put the App
(the repository variable `HOIST_RELEASE_APP_CLIENT_ID` and the key in environment `release`) on
the ruleset's bypass list, else the push is rejected: `github.token` cannot bypass a ruleset.
The token is present in the `publish` step, where `cargo publish` runs your crates' build scripts,
so the App gets Contents write only and goes only on the tag ruleset's bypass list.
