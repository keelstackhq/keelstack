# Stack improvement plan (2026-12-24)

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Read this file and your own stream file only.

**Goal:** fix the security, data-loss, reliability, dependency and DX findings of the whole-stack audit at `9d79cd9`, shipped as ONE PR to main.
**Architecture:** 7 streams with disjoint file ownership. Each stream works on its branch; the lead merges them into `claude/project-thread-a869nx`, regenerates `Cargo.lock` if needed, bumps the Rust toolchain, runs all checks and opens the PR.

| Stream | Branch | Session model | Owns |
| --- | --- | --- | --- |
| [S1 gate](s1-gate.md) | `claude/stack-gate` | opus | bosun verdict/risk/review-ci/merge code, `.github/workflows/review.yml`, `.bosun/bosun.toml`, bosun specs 04, 07, 08 |
| [S2 guard](s2-guard.md) | `claude/stack-guard` | opus | all other `bosun/**`, incl. guard, channel, HTTP client, completions; `hoist/docs/setup-script.sh` |
| [S3 hoist](s3-hoist.md) | `claude/stack-hoist` | opus | `hoist/**` except `hoist/docs/setup-script.sh` |
| [S4 workspaces](s4-workspaces.md) | `claude/stack-workspaces` | sonnet | `berth/**`, `keel/**` |
| [S5 cache-render](s5-cache-render.md) | `claude/stack-cache-render` | opus | `hoard/**` except `hoard/action/**`; `splice/**`; root `Cargo.toml`, `deny.toml` |
| [S6 web](s6-web.md) | `claude/stack-web` | sonnet | `hull/**`, `site/**` |
| [S7 ci](s7-ci.md) | `claude/stack-ci` | sonnet | `.github/**` except `review.yml`; `scripts/**`; `hoard/action/**`; root docs |

## Priorities

- **P0** data loss, credential loss, a gate that does not hold: S1 T1-T3, S3 T1-T2, S4 T1-T2, S5 T1-T2, S6 T1.
- **P1** security hardening, vulnerable dependencies, reliability.
- **P2** missing features, DX, docs. Drop a P2 item rather than hold up the stream; say so in the report.

## Global constraints (every stream)

- Branch from your `claude/stack-*` branch on the remote, push only to it. No PR, no push to main, no tag, no release, no force-push (D-006, D-022). The lead opens the one PR.
- Findings come from code reading at `9d79cd9`. Confirm each before fixing. Not real: skip it and say why.
- Test first: the test must fail for the stated reason. Never weaken, skip or delete a test.
- Edit only files your stream owns. Need another file: leave it and put the exact change in the report. Exception: your own crate's `Cargo.toml`, and `Cargo.lock` only as cargo rewrites it.
- `clap_complete` is already in the root `[workspace.dependencies]`. No other new dependency unless your file names it.
- No version bump, no edit of any `CHANGELOG.md`. One line `- <entry>` in `changelog.d/claude-stack-<stream>.md` (root).
- Behaviour changes update the tool's spec in the same commit. Exit codes: D-020.
- Dependencies: only versions at least 3 days old. Pin exactly; actions by full SHA with a tag comment.
- Subagents: haiku for search, sonnet to implement, opus only for P0 and trust code; one opus review of the whole branch at the end. Max 3 in parallel. Caveman style, short reports.
- Never print, commit or read a real secret. Tests use fakes. No live writes to GitHub settings, Cloudflare, Fly, npm or crates.io.
- Checks before the push: `cargo fmt --all --check`, clippy and tests of the crates you touched, or the `pnpm` checks of your folder. Push at the end of each finished task group so work is never lost (CI runs on PRs only).
- Done = pushed, plus a report of at most 25 lines: items done, items skipped with reason, changes needed elsewhere, checks run with counts.

## Held or not planned

- Too young on 2026-12-24: thiserror 2.0.24, rustix 1.1.7, zstd 0.14.6, aws-sdk-s3 1.167.0, vite-plus 1.12.0, storybook 11.1.0, wrangler 4.177.0, install-action 2.91.7.
- age 1.4.0: `age-keygen` makes post-quantum keys (`age1pq1…`) by default, which `hoist` and `bootstrap-secrets.sh` refuse. Stay on 1.3.2 until both accept them.
- Majors with no security reason, later: preact 11, storybook 11 and hono 5 in `site`; sigsum-verify 1.0; cargo-zigbuild 0.25; Node 26.
- No fix exists: curve25519-dalek (needs crypto_box 0.10 stable), chrono unmaintained notice.
- Owner only: #155 credential dates; the API key and `BOSUN_REVIEW_CI` for CI reviews.
- Not worth it now: M8 study #40/#41 (needs 20 recorded reviews and an API key), delta verdict after base merges, streaming gate output, `hull/template-secrets` as a real template.
