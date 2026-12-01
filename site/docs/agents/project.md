# Project notes

> Since D-024 this folder is `site/` in keelstackhq/keelstack (see `site/AGENTS.md`): the old repo's
> workflows, bosun config, splice update bot and Turborepo are gone; CI is `ci-site` and deploy is
> `.github/workflows/deploy-site.yml` at the repo root (environment `site`). Every home-page fact is
> generated from the monorepo (`apps/site/src/data/facts.ts`). The history below is the old repo's.

Notes for AI agents that are specific to this repository. `CLAUDE.md` imports this file; edit it
freely, template updates never touch it.

- What this project is: the landing page of keelstack, the family of developer tools under the
  `keelstackhq` org (hull, splice, hoard; see D-001). One static Astro site in `apps/site`
  and its docs as the npm package `@keelstackhq/docspack` (`packages/docspack`),
  deployed to the Cloudflare Pages project `keelstack-landing` by `.github/workflows/deploy.yml`
  (push to `main`, or run it by hand). Nothing else lives here.
- Generated from: `keelstackhq/hull@e485214f8c7f5bebb25c31d480a9d6b6e6b45e68` with
  `node scripts/render.mjs new --template template --out <dir> --piece base --piece astro-site:site --data scope=keelstackhq --json`
  (Node 24, pnpm 12.11.2). No main `.splice/lock.toml`: only the decisions channel is under
  splice (see Update bot below).
- Commands beyond `pnpm check` and `pnpm run ci`:
  - `pnpm --filter @keelstackhq/site dev`: local dev server.
  - `pnpm --filter @keelstackhq/site build`: static output in `apps/site/dist`.
  - `pnpm --filter @keelstackhq/site preview`: serve `dist` locally.
  - Deploy: `pnpm turbo run deploy --filter=@keelstackhq/site` (Pages, branch `main`), from the
    `deploy` job in environment `production`, which holds `CLOUDFLARE_API_TOKEN` and
    `CLOUDFLARE_ACCOUNT_ID` (deployment branches: `main` only). No PR previews: the template's
    `preview.yml` is deleted on purpose (it read the Cloudflare secrets in any same-repo PR) until
    hull's two-phase preview arrives through splice; `pnpm deploy:preview` still works by hand.
- Conventions and decisions:
  - Page copy comes from the hull, splice and hoard READMEs and specs. Never invent features,
    numbers or release dates; mark gaps `TODO(copy)`. The domain is `keelstack.dev` (`apps/site/src/lib/site.ts`).
  - Use the `keelstackhq` names (D-001) even where an older README still says `keelstack`.
  - Static first: one React island, `PiecePicker` (`client:visible`) in Get started; every other
    cascivo component renders to static HTML. Fonts are self-hosted Archivo + JetBrains Mono via
    Fontsource (woff2 for latin, latin-ext and vietnamese ship in `dist`, but browsers fetch only the latin
    file via `unicode-range`; no third-party requests). Light only, no dark variant. Budget: HTML +
    CSS + fonts for `/` under 150 KiB (153,600 B) transferred; the island JS is counted separately.
  - cascivo comes in through `@astrojs/react` and `@cascivo/astro` (D-030: layer order, light theme,
    theme script), so `apps/site/astro.config.mjs` (template-owned) diverges from the template on
    purpose; keep that change when `splice update` ships.
  - `apps/site/tsconfig.json` (`allowImportingTsExtensions`, for the Node-run docs generator) and
    `apps/site/turbo.json` (`build`/`test` inputs add `$TURBO_ROOT$/agents/**` and `docs-src/**`)
    diverge from the template on purpose; keep both when `splice update` ships.
  - Design spec: `docs/superpowers/specs/2026-10-16-landing-redesign-design.md` (supersedes
    `2026-10-16-landing-page-design.md`).
  - Update bot: `.github/workflows/splice.yml` (`keelstackhq/splice/action@8dcdf9a9faf35cd5b504c326c9107f8da689264e # v0.5.1`, `scope: all`,
    Mondays 06:17 UTC and by hand) runs `splice update --all`. With no main `.splice/lock.toml`
    that covers only the decisions channel (D-004); hull updates need a main lock first.

## Steps

1. Render hull `base` + `astro-site:site`, commit alone.
2. `pnpm install` and `pnpm run ci` green on the rendered repo.
3. Adopt org decisions (`bash ../decisions/adopt/adopt.sh .`), commit alone.
4. Project notes (this file).
5. Design spec in `docs/superpowers/specs/`.
6. Build the page in `apps/site/src/**`.
7. Verify: `pnpm run ci`, build, screenshots at 360, 390 and 1280 px (light only).
8. One PR to `main`, CI (`ci` + `ci-ok`) green; a human merges.

## Progress

- 2026-10-16 Step 1: rendered from hull `e485214`; render exit 0.
- 2026-10-16 Step 2: `pnpm install` and `pnpm run ci` pass (11/11 tasks).
- 2026-10-16 Step 3: org decisions adopted (D-001..D-003).
- 2026-10-16 Step 4-5: project notes and design spec.
- 2026-10-16 Step 6: page built (hero, tool cards, fit, get started + copy island, footer, 404).
- 2026-10-16 Step 7: `pnpm run ci` 11/11; build 2 pages, about 17 KB gzipped per page;
  screenshots at 390/1280 px, light/dark, no overflow or console errors. Review nits fixed.
- 2026-10-16 Step 8: `main` created as an empty root commit by the owner; branch rebased onto it
  and opened as PR #1.
- 2026-10-16 Deploy: `deploy.yml` publishes to Cloudflare Pages `keelstack-landing`; the site's
  `deploy`/`deploy:preview` scripts use `wrangler pages deploy` instead of the template's Workers
  default (`wrangler.jsonc` is ignored by Pages).
- 2026-10-16 Redesign: light cascivo page with the PiecePicker island, self-hosted fonts and
  `/llms.txt`; `apps/site/astro.config.mjs` now diverges from the template for `@astrojs/react`.
- 2026-10-18 Domain: `keelstack.dev` (configured on Cloudflare by the owner); canonical URL and
  `og:url` set from `apps/site/src/lib/site.ts`, except on the 404 page.
- 2026-10-22 Update bot: `splice.yml` added; `splice update --all` (splice 0.2.0) reports the
  decisions channel up to date; `splice update` alone exits 2 (no `.splice/lock.toml`).
- 2026-10-22 splice 0.2.0: Get started and the hero show the real `splice new` command, pinned to
  `@keelstackhq/splice@0.2.0` and hull `--ref v0.1.1` (`apps/site/src/lib/command.ts`); the hero
  lines are copied from that run's output (57 files: 35 owned, 8 shared, 14 seed, then
  `pnpm install`). Re-run it and update `terminal` in `content.ts` when bumping either version.
  The org repos are public (anonymous git reads of all four succeed).
- 2026-10-22 hoard 0.1.0: the hoard card shows `v0.1.0` and the README's `keelstackhq/hoard@v0`
  step (pin `@v0` while hoard is 0.x).
- 2026-10-22 hull v0.2.0: pin moved to `--ref v0.2.0`; re-ran the command (exit 0, lock hull 0.2.0
  @ `8f7eea2`): 53 files (31 owned, 8 shared, 14 seed; the `.claude/agents/*` files moved to the
  rigging channel), then `pnpm install`; the generated repo passes `pnpm check` 13/13.
- 2026-10-26 Docs 1/5: `/docs/` section (spec `docs/superpowers/specs/2026-10-26-docs-section-design.md`):
  Markdown pages in `apps/site/src/pages/docs/`, `Docs.astro` layout, page data and sources in
  `src/data/docs.ts`, Docs nav link, `/llms.txt` Docs section, Overview page.
- 2026-10-26 Docs 2/5: `/docs/getting-started/` (new or existing repo to the full setup); long
  inline code wraps in docs pages.
- 2026-10-26 Docs 3/6: `/docs/tasks/` and `/docs/ci/`; the series grew to 6 PRs with a playbook page.
- 2026-10-26 Docs 4/6: `/docs/risk/` and `/docs/releases/` (signed and delegated approvals stay upcoming:
  bosun branches `feat/signed-approvals`, `feat/delegate-approvals`, unmerged).
- 2026-10-26 Docs 5/6: `/docs/playbook/` (orchestrator, children, waves, owner decisions; parts only
  the orchestrator's brief backs are labelled Practice); docs pin splice 0.2.1.
- 2026-10-26 Docs 6/6: `/docs/troubleshooting/`; the docs section is complete (8 pages, listed in
  `/llms.txt`). Open copy gaps:
  - Resolved 2026-11-01: running your own org's decisions channel (decisions README, #12).
  - TODO(copy): `bosun init --stack ts-pnpm` first-PR-green is unverified (bosun UC-M7-2).
  - Resolved by the refresh (2026-10-26): signed and delegated approvals (bosun 0.2.1), the
    bosun-main behaviour that shipped in 0.2.1 and 0.2.2.
- 2026-10-26 Hero and tool cards on splice 0.2.1 (re-ran the hero command: output identical to
  0.2.0, 53 files: 31 owned, 8 shared, 14 seed) and hoard v0.3.0; docs: signed chat approvals are
  on bosun main (#226), not released.
- 2026-10-26 Docs refresh: every page follows bosun 0.2.2 and splice 0.2.1 (one-job channel CI,
  base-config restore, signed and delegated approvals, fragments, prepare without
  HOIST_RELEASE_TOKEN); D-007 and D-008 described as pending (decisions PR #6); playbook rules
  and troubleshooting entries from the orchestrator are labelled Practice. Open TODO(copy):
  D-007/D-008 once merged; bosun issues #234-#238 are cited from the orchestrator (the API is
  not enabled for bosun in this session).
- 2026-10-27 Docs for AI agents and facts refresh: `/llms-full.txt`, `/docs/<page>.md`, a "For AI
  agents" note on `/docs/`, `/llms.txt` lists all six tools and links the Markdown pages; hull
  v0.3.0 (hero re-run: 54 files, 32 owned, 8 shared, 14 seed), bosun 0.2.3 (ts-pnpm two jobs),
  D-007/D-008 settled; signed approvals documented with the exact comment format and key
  enrollment. hull v0.3.0 ships the bosun hooks, so that TODO(copy) is resolved.
- 2026-10-27 Agents round 1/2: landing lists all six tools (cards, For agents row, footer, llms.txt),
  new pages Start here (ordered path) and Cloud environment (bosun's setup script, network
  allow-list, secrets and keys; a test pins its versions to the site's), troubleshooting for bosun
  main after 0.2.3 (#249, #250).
- 2026-10-27 Agents round 2/2: the docs as a docspack package (`@keelstackhq/docspack`, built with
  the site, tarball at keelstack.dev/docspack/), Getting started step 8 and llms.txt name it.
  TODO(copy): an npm publish of the package (owner step).
- 2026-10-27 docspack release: `docspack-release.yml` (push to `main` touching
  `apps/site/docspack.json`, or by hand) checks npm for the version, then builds and publishes in
  environment `release` with OIDC, no `NPM_TOKEN`. Owner bootstrap under Blocked.
- 2026-10-27 docspack package: the docs package moved to `packages/docspack` (version `0.1.0`,
  `"hull": { "release": "ts-lib" }`), released by hull v0.3.0's `release.yml` and
  `release-plan.mjs` (hand copies of hull main `c355525`: with no main `.splice/lock.toml`,
  `splice update` does not refresh them) on a `docspack-v<version>` tag; `docspack-release.yml`
  is gone. The site still serves the 2026.10.27 tarball and Getting started still installs it
  until 0.1.0 is on npm; a follow-up PR then switches the docs to npm and removes
  `apps/site/scripts/docspack.mjs` and `apps/site/docspack.json`. Owner setup under Blocked.
- 2026-10-27 Secrets: the deploy job runs in environment `production` and the template-owned
  `preview.yml` is deleted, so pull requests cannot read the Cloudflare secrets (owner steps
  under Blocked). Restore previews only with hull's two-phase preview.
- 2026-10-28 docspack 0.1.1: the owner published 0.1.0 by hand (no provenance) and configured the
  trusted publisher; 0.1.1 adds the MIT license (`LICENSE`, as in splice, bosun, berth and hoard)
  and is the first release through `release.yml`, which keeps the trusted publisher alive. Getting
  started and `/llms.txt` install from npm; the site no longer packs or serves a tarball
  (`apps/site/scripts/docspack.mjs` and `apps/site/docspack.json` removed).
- 2026-10-28 `splice.yml` runs in environment `splice-bot` (hull's name), so pull requests cannot
  read `SPLICE_BOT_TOKEN` (owner steps under Blocked).
- 2026-10-28 Docs refresh: splice 0.3.1 (bare `--data` keys, rule 9.28; post steps without token
  env vars; update hints), hull v0.3.1 released and v0.4.0 on `main` (CircleCI and CircleCI-only,
  `scripts/ci-extra.sh`, actions pinned by SHA with `docs/actions.md`, `secrets` piece, App token
  or `SPLICE_BOT=off` for the update bot, `splice-bot`/`prod` main-only environments), `hoist
  secrets` and container images (hoist 0.3.0, pending), hoard 0.4.0 on CircleCI and 0.5.0
  `restore` (pending), bosun `main` after 0.2.3 (risk.yml off review events, `/bosun recheck`,
  wider R-gov/R-secrets/R-ci, doctor environments, setup script). Sources cite bosun's split spec.
  TODO(copy): when a pending release ships, drop its "not tagged yet" / "not released yet" in
  `apps/site/src/pages/docs/*.md` (`grep -n "not tagged yet\|not released yet"`) and bump the
  versions. All done: hull v0.4.0 and hoist 0.3.0 (2026-10-28), bosun 0.3.0 and hoard v0.5.0
  (2026-10-29, below).
- 2026-10-28 docspack 0.1.2: version bump for the 2026-10-28 docs refresh. Done: tagged
  `docspack-v0.1.2` at `19e4ae5` and published (npm `latest`).
- 2026-10-28 Docs on hull v0.4.0 (tag `v0.4.0` @ `50092c9`) and hoist 0.3.0 (npm): versions bumped,
  their "not tagged yet" / "not released yet" labels dropped; the `secrets` piece decrypts through
  `keelstackhq/hoist/secrets`.
- 2026-10-28 Landing on splice 0.3.1 and hull v0.4.0 (re-ran the hero command: exit 0, lock hull
  0.4.0 @ `50092c9`, 57 files: 34 owned, 8 shared, 15 seed, then `pnpm install`; the shown lines
  are unchanged), hoard v0.4.0 (runs on CircleCI too) and hoist v0.3.0 (`secrets`). hoard 0.5.0
  is not released yet: its card stays on v0.4.0.
- 2026-10-29 docspack releases from the Actions tab: `release.yml` takes `workflow_dispatch` on
  `main`; its `tag` job (environment `release-tag`, main-only) creates `docspack-v<version>` from
  `packages/docspack/package.json` with the release App's token (`HOIST_RELEASE_APP_CLIENT_ID`,
  `HOIST_RELEASE_APP_KEY`, as in hull's template-rust), and that tag's push run publishes behind
  `release`. The tag-push trigger is unchanged; every action is pinned by SHA (hull v0.4.0's pins).
  `packages/docspack/src/release-workflow.test.ts` pins the workflow's shape. `release.yml` is
  template-owned: keep the `workflow_dispatch` trigger and `tag` job when hull's copy is brought
  in again. Owner setup under Blocked (docspack releases, steps 2 and 3).
- 2026-10-29 Start a project: `/docs/start-project/` is hull's `docs/start-checklist.md`, copied
  verbatim into `apps/site/src/data/hull/` with its source commit and sha256
  (`node apps/site/scripts/start-checklist.mjs <hull tag or commit>` re-copies it and rewrites
  the page; `start-checklist.test.ts` fails on drift). Pinned to hull `v0.5.0` (`b5587b9`; the
  file is unchanged since `1bbb3ff`). Linked from Get started and the docs index; Getting started
  describes the `ready` check and its onboarding questions. docspack 0.1.3 ships the page.
- 2026-10-29 Landing on hull v0.5.0 (re-ran the hero command: exit 0, lock hull 0.5.0 @ `b5587b9`,
  60 files: 36 owned, 8 shared, 16 seed, then `pnpm install`; the shown lines are unchanged).
- 2026-10-29 Docs on bosun 0.3.0 and hoard v0.5.0 (npm and tags checked): versions "as of
  2026-10-29", the bosun install pin and "follows bosun" lines on 0.3.0, every "not released yet"
  label dropped (bosun 0.3.0 ships them all; hoard v0.5.0 ships `restore`). hoard's `@v0` points at v0.5.0. Landing cards: hull v0.5.0, bosun v0.3.0, hoard v0.5.0.
  The Cloud page embeds bosun's `docs/setup-script.sh` verbatim from bosun `b31187e` (#333, pins
  bosun 0.3.0 with sha512-checked tarballs), stored in `apps/site/src/data/bosun/` with its ref
  and sha256; `docs.test.ts` checks the copy, the page and the pin against the bosun card.
- 2026-10-29 `scripts/setup-release-tag.sh`: the owner's one-time docspack release setup (variable,
  main-only `release-tag` environment, key secret from stdin, ruleset bypass, installation check),
  idempotent with `--dry-run`; `packages/docspack/src/setup-release-tag.test.ts` runs it against a
  fake `gh` and shellcheck.
- 2026-10-29 Greenfield repo with bosun: `/docs/greenfield-bosun/` (bosun 0.3.0 and hull v0.5.0:
  the file tree after `bosun init`, spec in `docs/superpowers/specs/` and plan in `plans/` with an
  example that `bosun plan check` 0.3.0 accepts, the owner/agent order, plan → work, and a first
  session prompt labelled Practice). Linked from Get started (landing), Getting started, the docs
  index and the Start a project intro (`apps/site/scripts/start-checklist.mjs`). Landing: a
  `ready` row under For agents; hull's card names GitHub Actions or CircleCI; bosun's card lists
  plan and spawn.
- 2026-10-30 hull v0.5.1 (`bfe2596`): the hero command pins `--ref v0.5.1` (re-ran: exit 0, lock
  hull 0.5.1 @ `bfe2596`, 60 files: 36 owned, 8 shared, 16 seed; the shown lines are unchanged);
  hull card and the docs' version lines on v0.5.1; Start a project re-copied at `v0.5.1` (its
  checklist now puts the plan in `plans/<name>.md`, requires `--stack` and merges the setup PR
  before `hoist apply`); the greenfield page follows it (plan first, approve the setup PR's head
  with the Claude Code form). docspack 0.1.4 ships it (`docspack-v0.1.3` was tagged at `0fb8555`, before this).
- 2026-11-01 hull v0.5.2 (`a25ae56`) and bosun 0.4.0 (`7eb2fa4`), from feedback of a first user repo:
  start-here step 9 (agents turn on auto-merge at PR open; the owner merges only an
  `already_clean` PR; the orchestrator does not merge through bosun), getting-started (`ready` in
  template-rust too, `bosun init` writes `merge_queue = false`, Routines hourly), risk (tokenless
  `approve --list`, `answer --chat`, the new R-deps and R-secrets rules, lockfile carry), ci and
  tasks (`allow:`, `plan pr`, `partial`, `wait` keepalive), greenfield and Start a project at
  v0.5.2, hero `--ref v0.5.2` (re-ran: 60 files, 36 owned, 8 shared, 16 seed; lines unchanged).
  docspack 0.1.5. The Cloud page embeds bosun's 0.4.0 `docs/setup-script.sh` from bosun `0d5b909`
  (#357; the four launcher sha512 values match npm), and the landing bosun card is v0.4.0.
  The decisions channel for other orgs followed once keelstackhq/decisions #12 merged
  (`67fec03`): Getting started step 2 documents `--piece portable` (the `all orgs` decisions:
  D-007, D-010, D-011) and an org's own decisions repo in the same channel shape.
- 2026-11-02 Adopt an existing repo: `/docs/adopt/` is hull's `docs/adopt.md` copied verbatim at
  hull `v0.6.0` (`9b4a0e4`), after a "Use Claude" prompt (assess with a sha256 check,
  forms, `splice@0.4.0 adopt --dry-run --json`, `--force` only on the owner's word). keelstack.dev
  hosts hull's `ready.mjs` from the same commit at `/assess/v0.6.0.mjs`
  (sha256 `c4253003…`), stored as `apps/site/src/data/hull/ready.mjs.txt` (now `assess/v0.6.0.mjs.txt`) and served by
  `src/pages/assess/[file].ts`; `node apps/site/scripts/adopt.mjs <ref> v0.6.0 [--releasing]`
  re-copies both, `adopt.test.ts` checks them. `public/_redirects` sends adopt.md's relative
  `start-checklist.md` link to `/docs/start-project/`. Linked from Get started, Getting started,
  the docs index and Start a project. docspack 0.1.6. Re-run at the
  `v0.6.0` tag without `--releasing` once hull v0.6.0 and splice 0.4.0 were out (sha256 unchanged).
- 2026-11-02 hull v0.6.1 (`031bdc1`): `/docs/adopt/` re-copied at the tag (adopt.md adds the
  `--assess --json` output table, schema `hull.assess/1`; the prompt stops on another schema).
  keelstack.dev hosts every assessment tag: `src/data/hull/assess/<tag>.mjs.txt`, recorded under
  `hosted` in `adopt.json`; `/assess/v0.6.1.mjs` (sha256 `77f7f697…`) is current and
  `/assess/v0.6.0.mjs` (`c4253003…`) stays served for old links. docspack 0.1.7.
- 2026-11-05 hull v0.6.2 (`c71f820`): `/docs/adopt/` re-copied at the tag; `/assess/v0.6.2.mjs`
  (sha256 `cfb3ee4a…`) is current, v0.6.0 and v0.6.1 stay served. docspack 0.1.8.
- 2026-11-06 hull v0.7.0 (`76f6ae8`):
  `/docs/adopt/` re-copied; `/assess/v0.7.0.mjs` (sha256 `cfb3ee4a…`, same bytes as v0.6.2) is
  current, earlier tags stay served. docspack 0.1.9.
- 2026-11-06 Operating model: `/docs/operating-model/` (manifest of eight principles, bosun mechanism and status per principle from bosun `docs/operating-model.md` at PR #421 head `fb3d545`, and the bootstrap mode keelstackhq runs); Manifest nav link and a For agents row on the landing. docspack 0.1.10.
- 2026-11-08 Start in 5 minutes (bosun 0.10.0, bosun `main` `b8db50c`, README from bosun PR #455):
  a home-page section after the stats (nine human steps and a For agents block with the JSON fields
  and exit codes), `/docs/start/`, a Start nav link and `/llms.txt` "Start in 5 minutes". Steps 3 to 6
  and 8 need bosun `main` after 0.10.0 (adopt's commands and link, keygen, doctor's fixes): TODO(copy) drop
  that note when the next bosun release ships. Operating model synced to bosun `main` (R-weaken
  owner-only, held outcomes, gate-missed, trailers, autonomous policy, untrusted-text marking and
  review_models being built). Cloud page: `bosun setup-snippet` pasted once, per-repo script at
  `b8db50c` (bosun 0.10.0); bosun card v0.10.0. docspack 0.1.11.
- 2026-11-09 bosun 0.11.0 (tag `v0.11.0`, bosun `main` `ba4ed9c`): the Start in 5 minutes note
  about bosun `main` and its TODO(copy) are gone (adopt's commands and link, keygen and doctor's
  fixes shipped); bosun card v0.11.0; Cloud page script re-copied at `ba4ed9c` (pins 0.11.0);
  operating model on bosun 0.11.0 (reviewer model and `review_models`, untrusted-text marking,
  review-pack delta). docspack 0.1.12.
- 2026-11-09 hull v0.8.0 (main `720442f`; no `v0.8.0` tag yet, only `release/v0.8.0`): `/docs/adopt/`
  re-copied at that commit; `/assess/v0.8.0.mjs` (sha256 `cfb3ee4a…`, same bytes as v0.6.2) is
  current, earlier tags stay served. New `/docs/update/` (hull's eight-step update path; the same
  list under "Stays current" on the home page and in `/llms.txt`, pinned by `update.test.ts`).
  docspack 0.1.13. The adopt prompt pins `--ref` to the commit until the tag exists.
- 2026-11-09 Update bosun: `/docs/update/`, the home "Stays current" block and `/llms.txt` carry
  the bosun path (`bosun pin --latest --check` / `--pr`, setup-snippet once, `splice update
  --channel bosun`) next to hull's, plus hull's "splice 0.3.0+" and "merge only when `ci-ok` is
  green" lines. The bosun guide link (`bosun/docs/update.md` on `main`) lands with bosun #477;
  check it resolves. docspack 0.1.14.

- 2026-11-09 hull v0.8.0 tagged (`v0.8.0` -> `720442f`): `adopt.mjs v0.8.0 v0.8.0` re-run at the tag
  (adopt prompt `--ref v0.8.0`; same bytes) and `start-checklist.mjs v0.8.0` (adds a link to
  Adopt an existing repo). Hero command pins `--ref v0.8.0` (re-ran with splice 0.3.1: exit 0, lock
  hull 0.8.0 @ `720442f`, 61 files: 36 owned, 8 shared, 17 seed; the shown lines are unchanged);
  hull card v0.8.0; Getting started and Start here name hull v0.8.0. Greenfield still describes
  a repo rendered from hull v0.5.2 (file tree not re-checked). docspack 0.1.15.
- 2026-11-09 Version sweep (npm and tags checked): splice 0.4.0 (hero re-run: same 61 create lines),
  bosun 0.11.0, hoist 0.4.1, hoard v0.5.0, berth 0.1.0 in the hero, cards, docs index, Start here
  and Getting started; Greenfield renders from hull v0.8.0 (`splice new` re-run OK). docspack 0.1.16.
- 2026-11-09 Greenfield on bosun 0.11.0: ran `bosun init --stack ts-pnpm --plan ... --owner ... --no-pr`
  0.11.0 on a hull v0.8.0 render; the tree now lists `.bosun/session-rules.toml`,
  `.bosun/intake.toml` and `.npmrc`, described from bosun's adopt guide and layout spec (bosun
  `01770b8`). The example plan lists tests under `apps/api/tests/` and `bosun plan check` 0.11.0
  passes with no warnings (real output on the page). Every other step was checked against
  `bosun --help`, each subcommand's `--help`, `bosun doctor` 0.11.0 and bosun's docs: `bosun pr
  --ready` (`--auto-merge` is an alias), `bosun keygen --enroll`, the doctor's kill-switch
  command and Routines (`data.routines`), `--keep-plan-tasks-open`. docspack 0.1.17 in the repo; npm `latest` is 0.1.7 (the docs
  text claims only "0.1.1 or later"): an owner release of `docspack-v0.1.17` publishes all of it.
- 2026-11-14 Scenario paths: `/docs/start` is a picker (A new repo, B adopt, C change mode, D upgrade,
  E where agents run, F approvals) with one block each, the landing has "Pick your path" cards, and
  the adopt, cloud (short setup script first), risk (cheat sheet, CI signer, digest), update and
  migrate pages share constants in `apps/site/src/data/scenarios.ts`; one version table in
  `apps/site/src/data/versions.ts` (hull v0.10.0, splice 0.4.0, bosun 0.15.0, hoist 0.4.1). hull v0.10.0
  adopt and start-checklist re-copied, assess sha256 `2fb956cb…`; bosun `docs/setup-script.sh`
  re-copied at bosun `834c4c8`. Hero re-run at hull v0.10.0 (62 files: 37 owned, 8 shared, 17 seed;
  lines unchanged); greenfield re-checked with `bosun init` and `plan check` 0.15.0 (adds
  `signer.yml`). risk, tasks, ci and the operating model re-synced to bosun 0.15.0 (`834c4c8`),
  linking spec sections instead of copying. docspack 0.1.18.
- 2026-11-14 Round 2 (agent-first): `/docs/start` has one Setup block (bosun install, token) that
  the scenario blocks assume; adopt.md's Use Claude prompt points at the one assess block under
  The short path (hull's verbatim guide keeps its own copy); `/llms.txt` is an index under 6 KB
  (no copied command blocks; all exact blocks live in `/docs/start.md`); migrate ref `834c4c8`;
  dead anchor and `adopt.md` relative-link redirect fixed; `_headers` caches `/_astro/*` immutable.
  Versions rechecked against tags and npm (hull v0.10.0, splice 0.4.0, bosun 0.15.0 = main
  `834c4c8`, hoist 0.4.1). docspack 0.1.19.
- 2026-11-14 Round 3: `/docs/start` Setup lists prerequisites and the exit-5 rule, blocks A, C, D point
  to it, the nine-step long form is folded into block B; Start a project and Adopt say hull's
  `TODO(owner)` is hull's marker (scripts emit the line, tests pin it); Archivo latin preloaded.
  The dry run's gaps are closed: `/migrate.md` (linked from llms.txt), `/migrate/` step 1 for web and
  Slack only, bosun pinned from `versions.ts`, Routines and D-017 explained, block A with
  `gh repo create` and hoist install/apply. docspack 0.1.22 (also "less strict" for "lighter mode" in risk, tasks, operating model; absolute links in `/migrate.md`).
- 2026-11-14 Round 4: block A commits the render before `gh repo create` (splice `new` only runs `git init`);
  dry runs of B, D, E (web, Slack) and F fixed in `/docs/start`, adopt, risk, update (D is one runnable
  block, F has the signed-approval block and prerequisites, Slack IDs and stdin explained, bosun Slack spec
  at `834c4c8`); axe clean (focusable scrolling code blocks, no nested aside); unused exports removed.
  docspack 0.1.23.
- 2026-11-14 Round 5 (simplify): `/docs/start/<a-f>.md` is Setup plus one scenario block, cut from
  `docs/start.md` by `src/lib/start-md.ts`; `/llms.txt` links those (no docs summaries, no tool pitches,
  under 3.5 KB) so an agent reads about 1.0 to 1.7k tokens per scenario instead of 5.2k (chars/4).
  One canonical place: the setup script and network rule live in Start block E (migrate and cloud
  link it), the approval rules in `/docs/risk/` (Start F links them), migrate commands in block C.
  One footer line "Last verified against bosun / hull / splice" from `versions.ts` (`Verified.astro`
  in `Base.astro`, and at the end of each docs Markdown page); per-page "as of" lines removed. Phone:
  the nav is not sticky and Get started shows the command and Copy on the first screen. docspack 0.1.24.
- 2026-11-15 R6 migration-ready: hull v0.11.0 (`2e678a2`), splice 0.5.0, hoist 0.5.0, hoard v0.6.0,
  berth 0.2.0, bosun 0.15.0 (tag commits and the verified date in `versions.ts`); `/assess/v0.11.0.mjs`
  (sha256 `ff1bceb1…`, hull's `ready.mjs` at the tag; older tags stay served). Hero re-run: 67 files,
  41 owned, 8 shared, 18 seed (lines unchanged). Fixed: rigging no longer needed (hull v0.11.0 ships the
  subagents), `ready` is advisory, `bosun pin` refuses in repos with the bosun channel (use `splice update`),
  `hoist --adopt` for existing repos. bosun's setup script still pins splice 0.4.0, hoist 0.4.1, berth 0.1.0.
  docspack 0.1.25.
- 2026-11-15 R7 versions: hull v0.12.0 (`5a72442`), splice 0.5.1 (`8dcdf9a`, action pinned), hoist 0.5.1
  (`5f21d0d`), berth 0.2.1 (`cab67fa`); hoard v0.6.0, bosun 0.15.0 unchanged (SHAs from `git ls-remote
  --tags`, peeled). `/assess/v0.12.0.mjs` (sha256 `ff1bceb1…`, same bytes as v0.11.0; v0.11.0 stays
  served); start checklist and adopt re-copied at v0.12.0 (janitor now optional upstream, site note
  dropped). Hero re-run with splice 0.5.0 (0.5.1 not on npm yet): 67 files, 41/8/18, lines unchanged.
  docspack 0.1.26.
- 2026-11-15 Docs index: the tools table's Released column was left on hull v0.11.0, splice 0.5.0, hoist 0.5.0, berth 0.2.0; now v0.12.0, 0.5.1, 0.5.1, 0.2.1, and `tools.test.ts` pins every cell to `versions.ts` so it cannot drift.
- 2026-11-15 bosun 0.16.0 (`2b8aaab`): `versions.ts`, Start/Getting started pins, docs index and the Cloud page; `data/bosun/setup-script.sh` re-copied at the tag (pins splice 0.5.1, hoist 0.5.1, berth 0.2.1; bosun's own repo pins bosun 0.15.0, so the test allows one minor behind). The janitor is opt-in in 0.16.0 (already worded so). Re-synced to bosun `5865515` (the post-release pin, `.bosun/version` and the setup script pin 0.16.0): the script is re-copied from it (installs bosun 0.16.0; the pin test is exact again); risk, tasks, ci, operating model and greenfield follow bosun 0.16.0 (janitor opt-in, one-off cap and `pr --one-off`, plan ticks, wider R-secrets/R-ci/R-gov/R-deps/R-unseen, no `bosun:allow-secret`, `autonomous_allow`); greenfield tree and `plan check` re-run on 0.16.0, unchanged. docspack 0.1.27.
- 2026-11-15 bosun 0.17.0 (`0d2bcd7`, npm published; no source change since 0.16.0 beyond the version): `versions.ts`, pins, docs index and the Cloud page; `data/bosun/setup-script.sh` re-copied from bosun `bd1f650` (the post-0.17.0 pin; installs 0.17.0, sha512 values from npm); spec links point at the `v0.17.0` tag. risk.md checked claim by claim against bosun's `docs/spec/08-risk.md`, `risk_default.toml` and the consumer `risk.toml.jinja` at the tag; fixed: R-gov CODEOWNERS in any directory and `CLAUDE.local.md`, R-ci `action.yaml`, `.gitlab/ci/**`, `.buildkite/**`, the rust and ts-pnpm additions (not `deny.local.toml`), critical-floor CODEOWNERS paths.
- 2026-11-15 Design polish (layout and UX only, no facts or versions changed): home Pick your path in
  1/2/3 columns with arrows, stat strip in 1/2/4 columns, sticky For agents panel, Get started links as a
  list, hero terminal wraps with a hanging indent; docs get an "On this page" rail (1200 px and up) or
  disclosure, the Start scenario list shows as lettered A to F cards, the 404 lists popular pages; the
  verified line is an `aside` landmark; `--flag` no longer renders as an en dash (satteri processor,
  dashes off) and R-gov globs no longer render bold. docspack 0.1.28.
- 2026-11-16 Docs rail scroll-spy: `pickCurrent` in `apps/site/src/lib/scroll-spy.ts` (tested) picks the
  heading nearest the top; the first on a page that cannot scroll or before any heading passes the offset,
  the last only at the bottom when it is on screen (short pages no longer highlight the last heading).
- 2026-11-16 Agent docs and one version source: pages with pins are templates in `apps/site/docs-src/`
  (`{{ks.*}}` tokens from `src/lib/render.ts`: `versions.ts`, `docRefs`, `scenarios.ts` blocks);
  `node apps/site/scripts/gen-docs.ts` writes the committed `src/pages/docs/*.md` (header "generated
  ... edit that") and root `agents/README.md` + `agents/versions.json`; edit `docs-src/`, never the
  output; `generated.test.ts` (`gen-docs.ts --check`) fails on drift, and on literal current pins in
  `docs-src/` outside `.literal-allow` (history and "verified against" lines stay literal).
  `/agents.md` (from `/llms.txt`) is the one doc an agent in a target repo reads: decide A-F, human-only
  checklist with agent checks, steps, verify, rollback (≤ 10 KB, every command block a builder).
  hull v0.12.1 (`f59ed2b`; adopt and start checklist re-copied; hero re-run: 67 files, 41/8/18, lines
  unchanged), splice 0.6.0 (`feea849`), bosun 0.18.0 (`659e827`; no `--help` change since 0.17.0);
  Cloud setup script re-copied from bosun `aa6c4c6` (installs bosun 0.18.0, splice 0.6.0, hoist 0.5.1,
  berth 0.2.1). The splice action pin is `docRefs.spliceAction` (what bosun's channel seeds, v0.5.1),
  not the splice tag. "follows bosun 0.17.0" page lines not re-checked against 0.18.0. docspack 0.1.31.

- 2026-11-16 Agent docs follow-ups: pnpm stated per path in `/agents.md`; the bosun-alone hoist step
  follows `bosun adopt` and installs hoist from `versions.ts`; the `/agents.md` test calls the route
  (no `dist` needed); path A's Rust check command is the steps of template-rust's `verify` skill at
  hull v0.12.1 (TODO(copy) resolved). docspack 0.1.32.
- 2026-11-17 hull v0.13.0 (`3f4a65f`): `/assess/v0.13.0.mjs` (sha256 `189a681d…`, new `ready.mjs`) is current,
  earlier tags stay served; adopt and start checklist re-copied at the tag, docs regenerated. The hero
  command output was not re-run (hero still shows the v0.12.1 run's lines). docspack 0.1.33.
- 2026-11-17 bosun 0.19.0 (`26fe786`): `versions.ts`; Cloud setup script re-copied from bosun `43ecc36` (installs 0.19.0, same splice, hoist, berth pins); docs regenerated. No page describes the guard's fetch/pull forms.
- 2026-11-18 bosun adopted (0.20.0, `[mode] name = "autonomous"`, `ts-pnpm`; D-016, D-017): `.bosun/**`, `governance/owners.toml`, five bosun workflows next to `ci.yml` (`ci-ok` stays), channel-owned and unchanged except SHA pins (checkout and pnpm as in `ci.yml`, setup-node v4.4.0 as bosun's `@v4`, hoard `570e6c5`). The site docs and `versions.ts` still say bosun 0.19.0.
- 2026-12-01 Hero launch items: instance names are hull's own `name`/`target` defaults (`site`, `tool`,
  `desktop`; `ui` and `docs` are single-instance), not placeholders. Fixed two wrong outputs, checked
  with splice built from `main`: the picker named single-instance pieces (`--piece ui-storybook:ui`,
  `--piece docs:docs`, exit 2 "not `multiple`"); now `Piece.arg` is the bare id for them. The hero rows
  showed `web/` and `api/`; they now show each piece's rendered target from `facts.ts` (`apps/web/`,
  `apps/api/`). All seven offered pieces in one command render (exit 0, 124 files).

## Blocked

Each item needs a human:

- **Branch protection.** Protect `main` and require the `ci-ok` status check (Settings → Branches
  or Rulesets); enable the merge queue if wanted (the workflow listens to `merge_group`).
- **Renovate.** Install the Renovate GitHub App on `keelstackhq/keelstack`; `renovate.json` is
  already present.
- **Cloudflare secrets to `production`.** Settings → Environments → New environment `production`,
  Deployment branches: Selected → `main`; add `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`
  to it; then delete both repository secrets (Settings → Secrets and variables → Actions).
- **`SPLICE_BOT_TOKEN` to `splice-bot`.** `splice.yml` now runs in the environment `splice-bot`
  (hull's template name). Settings → Environments → New environment `splice-bot`, Deployment
  branches: Selected → `main`; add `SPLICE_BOT_TOKEN` to it; then delete the repository secret
  (Settings → Secrets and variables → Actions). Without the secret the bot falls back to
  `GITHUB_TOKEN`.
- **docspack releases.** `packages/docspack` is released like a hull ts-lib: a pushed tag
  `docspack-v<version>` runs `.github/workflows/release.yml`, which publishes from the environment
  `release` with npm trusted publishing (no npm token). Done by the owner: the `release`
  environment, the trusted publisher, 0.1.0 (by hand). npm facts, checked against docs.npmjs.com
  on 2026-10-28: a new trusted publisher expires unless it publishes within 2 days, so release
  0.1.1 through the workflow now.
  1. Each release: a PR bumps `version` in `packages/docspack/package.json`; after the merge,
     Actions → release → Run workflow (branch `main`; `version` optional, it must equal
     `package.json`). Its `tag` job (environment `release-tag`) refuses off `main`, on a wrong
     version or when `docspack-v<version>` exists, and creates that tag on `main`'s head with the
     release App's token. The tag's own push run then publishes: approve `release` there (Review
     deployments → Approve and deploy). A version already on npm is skipped. Pushing the tag by
     hand still works: `git tag docspack-v<version> origin/main && git push origin docspack-v<version>`.
     `release` stays limited to the release tags: never add branch `main` to it. That would be safe
     only with the owner as its required reviewer, since any workflow run on `main` could then
     deploy to it.
     Steps 2 and 3 in one go, once the App exists (repo admin, authenticated `gh`, `--dry-run` first):
     `bash scripts/setup-release-tag.sh --app-id <App ID> --client-id <Client ID> --key <app.pem>`.
     It is idempotent, reads the key file on stdin, leaves `release` tags-only and prints a summary.
  2. Release App (once; hull's names, as in template-rust's `release.yml`): a GitHub App with
     Contents: read and write only (no Workflows), installed on `keelstackhq/keelstack` (reuse the
     org's release App if it exists). Repository variable `HOIST_RELEASE_APP_CLIENT_ID` = its
     Client ID. Environment `release-tag`: Deployment branches → Selected → `main`; environment
     secret `HOIST_RELEASE_APP_KEY` = the App's private key (never a repository secret). Without
     the variable the `tag` job stops with that hint.
  3. Tag ruleset `release-tags` (only repository admins and the release App may create, move or
     delete `*-v*` tags; the default workflow token can't). Put the App's numeric App ID (App
     settings → About; not the Client ID) in `<APP_ID>`; on an existing ruleset, add the same
     bypass entry:
     ```bash
     gh api -X POST repos/keelstackhq/keelstack/rulesets --input - <<'EOF'
     { "name": "release-tags", "target": "tag", "enforcement": "active",
       "conditions": { "ref_name": { "include": ["refs/tags/*-v*"], "exclude": [] } },
       "rules": [{ "type": "creation" }, { "type": "update" }, { "type": "deletion" }],
       "bypass_actors": [{ "actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always" },
                         { "actor_id": <APP_ID>, "actor_type": "Integration", "bypass_mode": "always" }] }
     EOF
     ```
  4. Optional: deprecate the stray versions so nobody installs them:
     `npm deprecate @keelstackhq/docspack@2026.10.27 "old build; use latest"` and the same for
     `@keelstackhq/docspack@0.0.0-stage`.

<!-- splice:decisions:begin — managed by `splice update --channel decisions`; edit the source -->

## Org decisions

Cross-repo decisions from keelstackhq/decisions; follow them. To change one, open a PR there.
`splice update --channel decisions` refreshes this snapshot; commit it alone as `chore: sync org decisions`.

@docs/agents/org-decisions.md

<!-- splice:decisions:end -->
