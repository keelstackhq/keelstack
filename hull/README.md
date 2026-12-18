# hull

An opinionated, AI-native monorepo template. Pick the pieces you need; hull owns the structure,
stack, tool versions and config, and keeps them current. Your app code stays yours. Part of
[keelstack](https://github.com/keelstackhq): tools for bootstrapping projects.

> Status: released as git tags `v<semver>` (latest in `CHANGELOG.md`). Design: `docs/superpowers/specs/2026-10-14-hull-design.md`;
> per-piece reference: `docs/pieces.md`.

## Quick start

Render with splice (needs Node 24 and pnpm 12; `base` is always included):

```bash
pnpm dlx @keelstackhq/splice new gh:keelstackhq/keelstack//hull/template my-repo \
  --piece preact-app:web --piece hono-worker:api --data scope=acme
cd my-repo && pnpm install && pnpm run ci
```

Update an existing repo: `splice check`, then `splice update --all` (`docs/updating.md`).

hull v0.4.0 and later need splice 0.3.0 or later for every command. Later, `splice add <piece>`
adds a piece, `splice update` moves to a newer hull (owned files replaced, shared files merged,
your source never touched) and `splice check` runs in CI. An existing repo switches to
CircleCI-only with `splice add circleci` then `splice add circleci-only`, which removes `ci.yml`.

hull's own dev renderer (`node scripts/render.mjs new ...`, `new` only, no `[[post]]` hooks; it
refuses `--piece base` like splice) exists for hull development. To render piece combinations and
run their CI command the way hull's CI does:

```bash
node scripts/dogfood.mjs --combo base
node scripts/dogfood.mjs --combo web --combo site
```

hull's CI renders its combos with splice; `node scripts/dogfood.mjs --renderer dev` uses the dev
renderer instead.

## Pure Rust repos

For a Rust-only project use the second template, `template-rust` (spec §15): a Cargo workspace
(`crates/*`), pinned toolchain, cargo-deny, cargo-nextest, one CI job with a docs-only exit,
releases through hoist, and the same AI layer. It has no Node, pnpm or Turborepo. Optional pieces `rust-service`, `sqlite` and `fly`
add an HTTP service with SQLite and Fly.io deploys (combo `rust-service-full`).

```bash
pnpm dlx @keelstackhq/splice new gh:keelstackhq/keelstack//hull/template-rust my-repo --piece rust-cli:cli
node scripts/dogfood.mjs --combo rust   # hull: render it and run its cargo CI steps
```

## Pieces

| Piece | What you get |
|---|---|
| `base` | pnpm workspace with a version catalog, Turborepo, TypeScript 7, Vite+ lint/format, Renovate, one-job CI, Claude Code layer |
| `preact-app` | Preact app on Vite+ with cascivo, deployable to Cloudflare Workers static assets |
| `ui-storybook` | Preact component package on cascivo with Storybook 10.6 |
| `astro-site` | Astro 7 static site with cascivo on React islands, sharing the Vite+ core |
| `hono-worker` | Hono on Cloudflare Workers with JSON request logs, Workers Logs, optional Sentry; OTel export unverified (see Logging) |
| `rust-tool` | Rust crate in a root Cargo workspace, orchestrated and cached by Turbo |
| `rust-cli` | Rust CLI skeleton with a JSON/exit-code contract, pinned toolchain and cargo-deny; distributable |
| `rust-service` | axum HTTP service in the Cargo workspace: `/healthz`, JSON logs, env-only config, `migrate` hook, portable static-musl OCI image that also serves a `preact-app` build |
| `postgres` | sqlx + rustls Postgres for a `rust-service`: `migrations/`, `<bin> migrate`, a temporary database per test, CI Postgres service container |
| `fly` | Fly.io as one deploy target for a `rust-service`: production and staging `fly.toml`, token-free-in-GitHub deploy script, AWS/GCP/k8s equivalents in `docs/deploy.md` |
| `npm-cli` | npm launcher plus per-platform packages that ship a `rust-cli` binary, published with provenance |
| `ts-lib` | ESM TypeScript library checked by publint and attw |
| `expo-app` | Expo SDK 58 (React Native) app with Expo Router, jest-expo tests and a single-react-native check; PR CI has no native build, builds are local (`pnpm build:native`) |
| `tauri-app` | Tauri v2 desktop shell around a preact-app, built on a schedule |
| `docs` | docspack: versioned docs for every tool, searchable by agents offline |

UI is cascivo by default (D-030): `@cascivo/react` in every UI piece, through `preact/compat` in
the Preact pieces (client-side only) and through React islands plus `@cascivo/astro` in
`astro-site`. The generated `AGENTS.md` gets a `## UI` section that points agents at
https://cascivo.com/llms.txt and the cascivo MCP server (`npx cascivo mcp init`).

## CI in seconds

One job plus a `ci-ok` check, on `pull_request` and `merge_group`. Turbo runs only affected tasks
and exits early when nothing relevant changed. Target: 45 s or less for a typical PR, 15 s or less
for docs-only, on GitHub's own runners. These are targets: the reference canary repo is not set up
yet, so no CI p50 has been measured. Heavy work (Tauri, Storybook build) stays off the PR path.
The Turborepo cache is [hoard](https://github.com/keelstackhq/hoard) (`keelstackhq/hoard`, v0.6.1, SHA-pinned), a
remote cache stored in the GitHub Actions cache: no account, no token.

### Custom runners

Not a template option. To use Blacksmith, Namespace or Depot, change `runs-on` in
`.github/workflows/ci.yml`; their sticky disks replace the pnpm store cache step.

## Upgrading to 0.2.0

hull 0.2.0 moves the four subagents (`.claude/agents/{explore,implementer,reviewer,ci-fixer}.md`)
out of `base` into the `rigging` channel. In that order:

```bash
pnpm dlx @keelstackhq/splice update      # removes base's unedited agent files (edited ones are kept and reported)
pnpm dlx @keelstackhq/splice channel add gh:keelstackhq/keelstack//hull/rigging --piece claude
```

`channel add` refuses while base's copies are still there, so run `update` first. Delete or move
any edited copy it reports before the `channel add`.

Since hull 0.11 `base` ships the four agents again and rigging's `claude` piece is empty (same id,
no files), so both can be installed without a claim conflict. A repo that added that piece: run
`splice update --channel rigging` first, then `splice update` for the template.

## Built for Claude Code

A canonical `AGENTS.md` (read by any agent) with a thin `CLAUDE.md` on top, subagents
(`.claude/agents/`, shipped in `base`; the `rigging` channel's `claude` piece is now empty: a project
`Explore` on haiku plus `implementer` sonnet, `reviewer` opus and `ci-fixer` sonnet), skills
(`verify`, `add-piece`, `docs-lookup`), a `/loop` default that iterates until checks pass, a
PreToolUse guard hook (denies publish, force or tag pushes and secret reads; asks before editing
template-owned files), a generated docs index (`docs/agents/index.md`), an opt-in Stop hook, and
superpowers + caveman enabled for the team.

## Logging

`hono-worker` writes one JSON line per request (`level`, `requestId`, `method`, `path`, `status`,
`durationMs`); never query strings, headers or bodies. Workers Logs indexes the fields. Sentry is
off unless `SENTRY_DSN` is set, and scrubs requests before sending. Optional OTel export (for
example Axiom) is configured in the Cloudflare dashboard; the syntax is unverified.

## Releasing hull

Releases are automatic (`.github/workflows/release.yml`). The version is the top
`## v<X.Y.Z> — <date>` heading of `CHANGELOG.md`; keep it `— unreleased` while changes accumulate.
A push to `main` whose top heading is a new dated version waits for approval of the `release`
environment, then tags that commit `v<X.Y.Z>` (annotated) and publishes a GitHub release: the
changelog section plus notes generated since the previous `v<semver>` tag. Nobody tags by hand.

## Known limits

- oxlint does not lint `.astro` templates; oxfmt `.astro` support is experimental and off.
  `astro check` does not support TypeScript 7, so astro-site typechecks with `tsc --noEmit`.
- cascivo is not used for Preact SSR/prerender, Preact islands in Astro, Workers SSR (`hono-worker`
  has no UI) or a `rust-cli` terminal UI (cascivo-tui is a follow-up).
- Storybook 10.6 lists Vite+ 0.x as its peer; hull accepts 1.x (`peerDependencyRules`), not tested upstream.
- Cloudflare preview URLs are public unless Access protects them, and do not work with Durable Objects.
- PR previews are versions of `<app>-preview` (alias `pr-<n>`), built by `preview.yml` (no secrets)
  and deployed by `preview-deploy.yml` (environment `preview`); no manual first deploy. Never
  create `<app>-preview` by hand; its secrets are readable by every PR.
- Store `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` only as secrets of the `preview`
  environment (and of the prod deploy environment, once `deploy.yml` ships), Deployment branches =
  Selected, `main`; never as repository secrets.
- Workers Logs free tier drops to 0.5 GB/day from 2026-12-01; lower `observability.head_sampling_rate`
  in `wrangler.jsonc` to stay under it.
- The template contract cannot emit GitHub's `${{ }}` from a `.jinja` file, so `ci.yml` and
  `preview.yml` are plain workflows with runtime guards (`hashFiles(...)`, a detect step) instead of
  being conditional on the chosen pieces. `desktop.yml` is a `.jinja` rendered only with `tauri-app`.
- Instance names are not checked across pieces: `rust-tool:web` and `preact-app:web` both become
  `@scope/web`. `scripts/render.mjs` warns in `messages`; rename one.
- Not verified yet: the Tauri desktop build (needs GitHub's runner), the Cloudflare preview deploy
  (needs an account), Renovate's handling of the `vite` override alias, and whether the empty
  `vars.SENTRY_DSN` in `wrangler.jsonc` overrides a `wrangler secret put SENTRY_DSN` value on deploy.
