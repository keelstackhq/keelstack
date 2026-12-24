# Agents in keelstack

One monorepo for the keelstackhq tools (D-023). Agents write all the code; bosun runs the process.

## Layout

| Folder | What | Package / checks |
| --- | --- | --- |
| `bosun/` | orchestration CLI | `keel-bosun` |
| `splice/` | template renderer; owns the contract `splice/docs/template-format.md` | `keel-splice` |
| `hull/` | templates (`hull/template`, `hull/template-rust`), pnpm, not in the Cargo workspace | `pnpm --dir hull` |
| `hoist/` | GitHub/Cloudflare provisioning, release + secrets actions | `keel-hoist` |
| `hoard/` | CI cache server + GitHub Action (`hoard/action`) | `keel-hoard` |
| `berth/` | per-agent workspaces | `keel-berth` |
| `keel/` | bootstrap CLI | `keelstack-cli` (binary `keel`) |
| `site/` | landing page (keelstack.dev), own pnpm workspace; every fact on it is generated from the folders above (D-024) | `pnpm --dir site run ci` |
| `advice/` | security and performance rules for agents, compiled by bosun (`bosun advice`) | `cargo run -p keel-bosun -- advice build --check` |
| `decisions/` | org decisions, read in place: `decisions/DECISIONS.md` | `bash decisions/scripts/check-index.sh` |

Root only: `Cargo.toml` (workspace, version, pins), `Cargo.lock`, `rust-toolchain.toml`,
`deny.toml`, `.cargo/config.toml` (writable `TMPDIR=/tmp` for tests). No per-folder copies.

## Commands (run from the repo root)

```sh
cargo fmt --all --check
cargo clippy -p <crate> --all-targets --locked -- -D warnings   # or --workspace
cargo test -p <crate> --locked                                  # or --workspace
pnpm --dir hull install && pnpm --dir hull test && pnpm --dir hull lint && pnpm --dir hull format:check
```

Run the checks of every folder you touch and of the folders that depend on it (keel calls splice,
bosun and hoist; hull templates are rendered by splice). CI builds and tests only affected
folders and has one required check, `ci-ok` (D-007: run it locally first, push once per PR).

## Releases (lockstep)

- One version for every tool: `[workspace.package] version` in the root `Cargo.toml`, mirrored
  by every npm launcher and platform package. Change it only with
  `bash scripts/release-pr.sh X.Y.Z` (folds fragments, runs `scripts/bump-version.sh`, updates
  `Cargo.lock`, commits on `release/vX.Y.Z`), then a version-bump PR. How to release: `docs/releasing.md`.
- One tag `vX.Y.Z` and one GitHub release with every binary, created by the release workflow
  only. Agents never create tags or releases, never push tags, never publish by hand (D-006).

## Decisions that shape the work

- D-022 as amended by D-028: the orchestrator signs (or the CI signer signs) and merges every PR
  as soon as required checks are green and ONE clean independent verdict (>= 0.9, no blocker)
  is on the exact head. Only blockers (security, data loss, broken main, broken release) block;
  other findings go to the rolling `bosun:followups` issue (`bosun followups add`). A red main
  only warns. The owner approves what the signer refuses (.github/**, scripts, R-ci, secrets,
  environments), batched, and taps `release` once per release. Children never merge, tag,
  release or force-push.
- D-028: one requirement, one issue, one branch, one big PR; in-session implementer subagents by
  default; child sessions only for separate requirements, checked every 20-30 min.
- D-033: `[approvals] policy = "unattended"` (read at the PR's base): sensitive PRs need no
  approval or signature; `risk-check` lists rules and files (label `bosun:sensitive`). Still
  stops: secret value, incomplete file listing, R-prod-write, unparsable base config, halt;
  `ci-ok`, one clean verdict, `main-open` and the `release` tap stay. Never sign under it.
- D-023: one monorepo, one version, one release; D-003 ended (one contract file); old repos are
  archived, their `gh:keelstackhq/<tool>` sources still render. New sources:
  `gh:keelstackhq/keelstack//hull/template`, `gh:keelstackhq/keelstack//decisions/channel`
  (only for repos outside the monorepo), actions `keelstackhq/keelstack/<tool>@vX`.
- D-030: cascivo is the default UI layer: `@cascivo/react` + `--cascivo-*` tokens first; Preact via
  `preact/compat` (CSR only), Astro via `@astrojs/react` islands + `@cascivo/astro`; another UI
  library, Tailwind or CSS-in-JS needs a decision.
- All other decisions: `decisions/DECISIONS.md`. Change one with a PR to `decisions/` (D-002).

## Advice (security, performance)

- Rules live in `advice/` (D-036). Before changing code run `bosun advice show <paths>`.
- MUST rules bind. A rule that cannot hold needs a waiver in `.bosun/advice.toml` (reason and
  expiry), never a silent skip.
- REQUIRED in the PR body when the PR changes code or dependency files (CI `ci-advice` fails when an
  evidence rule of the changed paths has no line):

  ```
  Advice:
  - <RULE-ID>: <evidence or n/a, reason>
  ```

  List the rules that shaped the change. `bosun advice check --pr-body <file> --base origin/main`
  names each missing id and what to write (it reads committed changes).
- Security beats performance.
- To add a source: `/advice <url>`, or follow `advice/CLAUDE.md`.

## Where notes live

- Per folder: `<folder>/CLAUDE.md` (+ `bosun/AGENTS.md`, `keel/AGENTS.md`); read it before editing.
- The loop for one task: `bosun/AGENTS.md` ("The loop for one task"); `.claude/loop.md` is the
  short form. Subagents: `.claude/agents/` (explorer haiku, implementer sonnet, reviewer opus,
  ci-fixer sonnet).
- Several agents in parallel on one repo (orchestrator, workers, GitHub issues as the board): `docs/multi-agent.md` (D-035).
- Secrets (who holds what, how to rotate, what agents may not do): `docs/secrets.md`.
- Owner: `docs/owner.md` (what you must do). Credentials list: `SYSTEM.md`, generated from
  `system.toml`. Review rules read into every review: `REVIEW.md`. Approvers: `governance/`.
- Bosun repo settings (pins, limits, risk, approvers, session rules): `.bosun/`. Plans: `plans/`.
- Import history and old repos: `MIGRATION.md`, `MIGRATION-ARCHIVE.md`.
