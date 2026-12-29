# Changelog

All notable cross-cutting changes to keelstack (the monorepo root). The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

## 0.34.0 - 2026-12-29

- hoist: `hoist sync` needs no Cloudflare token made by hand. Declare `account` and `permissions` under `[cloudflare]` in `sync.toml`, or in `projects/cloudflare.toml` for all projects, and sign in once with Cloudflare's CLI (`cf auth login`): each run gets its own token with exactly these permissions, only the reading half for `plan`, and hoist deletes it at the end. `CLOUDFLARE_API_TOKEN` still wins, for CI.

## 0.33.0 - 2026-12-29

- hoist: `hoist sync` is ready for a first real project: `managed_by` marks a secret that another tool writes (`import` and `overview` now show hoist's own credentials that way), `optional` a secret that may be missing, `credentials` also keeps `<PREFIX>_ACCOUNT_ID`, a store file that does not exist yet no longer stops `plan`, the `rotate` prompt refuses the first line of a PEM key, `apply` and `rotate` stop before any write when a Fly.io restart needs a missing flyctl, and `import` for a project takes only names with its folder's name as a whole word
- site: the home page has an Infrastructure section for `hoist sync` (resources and secrets from one `sync.toml`); new docs page `/docs/infra/`.

## 0.32.0 - 2026-12-28

- release: the GitHub release notes hold the root changelog section (it was left out), a release run starts the keelstack.dev deploy itself, and hull's templates and the bosun channel pin the hoard, hoist and splice actions and tools at v0.31.0.
- hoist: `hoist sync` works like Terraform for a project's resources and secrets, from one `sync.toml`. `plan|check|apply` creates missing R2 buckets, KV namespaces, D1 databases, queues, Pages projects and Fly.io apps, generates missing secrets and R2 access keys, and keeps secrets in line at GitHub, Cloudflare (Workers, Pages) and Fly.io. `rotate NAME` replaces a value in the store and everywhere it is used; `import` writes down what already exists. The values stay in a store you choose: an `ee` file, a `.env` file, sops, the environment or any command. The bosun guard refuses `hoist sync apply` and `rotate` for agents.
- hoist: `hoist sync` works for many projects from one private repo. Each project has `projects/<name>/sync.toml`, which names its repo and status. `hoist sync overview` compares all of them with GitHub, Cloudflare and Fly.io and writes `INVENTORY.md`: what each project has, what is missing, and what belongs to no project. `hoist sync import` gets `--match` and `--repo`, and in such a repo it takes only the project's own names and leaves out what another project has.

## 0.31.0 - 2026-12-25

- hull: the Rust templates set `codegen-units = 1` next to `lto = "thin"` in `[profile.release]` (faster, smaller binaries; slower release builds).
- advice: security and performance rules for agents in `advice/` (D-036): `bosun advice build|show|check|sources`, hooks that show the MUST rules before an edit, an "Advice rules for this diff" review pack section, `keelstack.dev/advice.md`, `/security.md`, `/performance.md` and `/advice.json`, a CI job `ci-advice`, a weekly source check and an Advice block in the hull `AGENTS.md`.
- bosun: CI review (`review.yml`) no longer skips PRs of private organization members; bot and fork PRs are still reviewed in a session.
- site: the home page shows the security and performance rules and the plan-and-track board; new docs page `/docs/plan-and-track/`.
- hoist: `hoist fleet rollout` deploys a Fly cell again after its first deploy failed or was interrupted, instead of refusing until a manual `fly deploy`; when an unlisted or unfinished release may be live it still refuses and names the manual command.
- hoist: `publish` exits 3 on a registry read or network error before any write and on an all-unknown dry run, `system rotate` records a failed old-token revoke in pending_ref and treats a Fly token-not-found as revoked; yanked-pins check retries 429/5xx; site service count is generated.
- hoard: Vite+ cache is kept per repo and ref, archive restore is size-bounded, retries and 10 s shutdown; splice action never overwrites human commits, YAML block scalars stay intact; `completions` for both, `hoard doctor|prune --json`; `storage=fs` is pruned to `max-size` (5 GB) at shutdown, so `<fs-root>/cache/` must belong to hoard only; Rust dependency bumps.
- hoard action: bump vite (override 8.3.8), undici 6.29.2, semver 7.8.6, vitest 5.1.2, biome 2.6.11, typescript 7.1.2, pnpm 10.34.10; rebuilt dist.
- CI: full checkouts instead of `filter: blob:none` (its unretried lazy blob fetch turned main red), `pnpm audit --prod` for hull, the hoard action and site, and newer pinned actions and tools (pnpm 10.34.10, npm 12.2.3, zig 0.17.1, Go 1.27.5); release: only "release not found" counts as unreleased; a draft is deleted only when no lockstep crate or npm package has the version; cargo-deny-npm: the expected sha256 of both tarballs are required inputs; system-check: the issue table neutralises HTML and markdown links; bump-version.sh works with `set -u` on bash < 4.4; Dependabot: monthly grouped updates for cargo, npm and GitHub Actions, 3 days cooldown; docs: manual secrets-repo steps, halt and `keel migrate` flags match the CLIs.
- bosun: the review gate holds under `unattended` (green only on clean independent verdicts, a CI rejection blocks its head until the head changes, `review-loop` asks for a separate reviewer session instead of saying `ready` too early, CI review reports steering text as a blocker), review mode b posts in `checks` mode through separate review and post jobs and needs only `ANTHROPIC_API_KEY` (`BOSUN_REVIEW_CI = false` turns it off), agents start the separate review themselves after every push, an owner review on a bot PR is no owner approval, `BOSUN_REQUIRED_CHECKS` only adds checks, and `bosun merge` works for private repos.
- bosun channel: `verdict.yml` judges the PR again with `risk-check` after it records a verdict.
- bosun channel and `bosun adopt --policy`: `unattended` (D-033) is allowed; it needs a pin of 0.28.0 or later.
- bosun: the guard reads variables, arrays and URLs in code from the same command's assignments, covers contents writes, GraphQL and reviews in interpreter code, needs the exact `branch` key, allows `localhost` servers and webhooks beside API mentions, and starts `signer.yml` only in the session's own repo.
- bosun: `deps = "report"` counts npm's `1 high severity vulnerability` as an advisory, not a crash.
- bosun: the guard spends at most 64 KB of expanded text on one command and refuses a GitHub API or HTTP call it has no room to read; a reused name in straight-line code has its last value; JS `{method}` is read; `localhost` is not exempt beside `api.github.com`.
- bosun: `deps = "report"` covers advisories only: a crashed audit tool and cargo-deny bans, licences and sources failures fail the deps gate.
- bosun: the session-start PR line skips the repo's default branch, not only `main`/`master`.
- bosun: `bosun completions <bash|zsh|fish>` prints a shell completion script.
- bosun: the guard reads GitHub API calls through split quotes, backslashes, line continuations and percent-encoding, and refuses a non-GET API path the shell builds (`$`, backtick).
- bosun: the guard refuses the `gh api`, `curl`, GraphQL and MCP twins of owner steps: dispatches, deployment approvals, secrets, variables, rulesets, protection, environments, releases, and contents writes without a literal non-default branch.
- bosun: the guard refuses approving reviews (`gh pr review --approve`, REST, GraphQL, MCP); COMMENT and REQUEST_CHANGES pass.
- bosun channel: every action in the generated workflows is pinned by commit SHA (checkout v7.0.1, setup-node v7.2.0, pnpm/action-setup v6.1.1, create-github-app-token v3.5.0, hoard v0.30.0).
- setup scripts: the cargo fallback after a bad checksum or failed download builds the pinned version (`--version`).
- bosun: GitHub list reads fail closed: a 2xx page that is not the expected list is an error, so halt checking can no longer read it as "not halted".
- hoist: a new credential is never revoked after an ambiguous write (timeout, 5xx, failed deploy or partial write), release reviewers are never dropped silently, reads and idempotent writes retry transient HTTP errors, fleet deploy commands have a deadline, the `secrets` action takes a `sha256` input, `secrets repo init` prints the manual steps, `hoist completions <shell>` is new, and action and tool pins are current.
- all tools: built with Rust 1.100, now also the minimum version to install from source.
- site: sitemap.xml, robots.txt and a social card image (og:image, twitter:card) on keelstack.dev.
- site: the deployed build is the production one again (it shipped React's development bundle).
- hull: generated release workflows publish from a job that runs no repo code, refuse tags off the default branch, keep no checkout token, pin keelstack actions at v0.30.0 and never automerge action updates.
- hull: generated Workers and static sites send security headers (static sites: a CSP that only reports until you rename it) (not a SPA served by rust-service), rust-service has a request timeout (`REQUEST_TIMEOUT_SECS`), base images are pinned by digest, template pins updated (vite-plus 1.11.1).
- site: CSP with script hashes, HSTS and Permissions-Policy on keelstack.dev; vulnerable npm dependencies updated; pnpm 12.30.1.
- berth and keel: berth no longer deletes uncommitted work or unreachable commits without `--force`, tells a reused pid from the owner and adds completions; **breaking:** `[db].project` must contain `{task}` or `{task_snake}` and hook timeouts must be 1..604800; keel replaces an expired PAT with `--token-stdin`, no longer reads errors as "missing", times tools out after 600s and adds completions.

## 0.30.0 - 2026-12-23

- hull: `coordination` piece (D-035): multi-agent coordination over GitHub issues — `COORDINATION.md`, `.github/labels.json` + `scripts/coordination.mjs labels|check`, issue forms; concept and upkeep in `docs/multi-agent.md`.
- hull: `coordination` piece (D-035): agents claim issues and files through git before they start (`scripts/claims.mjs list|check|take|release`, `COORDINATION.md` section 9, standing areas in `docs/coordination/areas.json`).
- hull: `coordination` piece: a late push no longer revives a claim that another agent took over (`Claim-Ends`), and `claims.mjs` reads standing areas and shared branches from origin instead of a possibly old work branch.

## 0.29.0 - 2026-12-18

- hoist: opt-in proxied (orange-cloud) DNS for a Fly origin (`proxied = true` with `targets = "fly"`: proxied A/AAAA, the `_acme-challenge` CNAME from `fly certs show`, and an origin-lock Transform Rule from `origin_lock_header` / `origin_lock_env`, value from env never printed); `[cloudflare.r2]` CORS (`cors_origins`, `cors_methods`, `cors_headers`, `cors_max_age`, bucket without retention allowed); `[[postgres]]` in system.toml with a read-only `system check --live` of Fly Managed Postgres cluster, databases, roles and secret names.
- hull: `rust-service`, `postgres` and `fly` pieces for the pnpm template (axum service next to `preact-app`, sqlx migrations with a database per test and a CI Postgres service container, Fly production/staging config deployed without a token in GitHub), plus the `service` combo.
- hull: `expo-app` piece (Expo SDK 58 / React Native 0.88 with Expo Router, jest-expo tests, a CI check for a single react-native version and framework-free shared packages, local-only native builds with sops-provided signing) and the `mobile` combo.
- hull: every template pin moved to its newest stable version (Rust 1.100.1, cargo-nextest 0.9.154, cargo-deny 0.22.3, vite-plus 1.10.0 with its own `vite-plus-core` build, Storybook 11, Hono 5, GitHub Actions, CircleCI downloads re-checksummed, Postgres 19); Node 24 and `@types/node` 24 stay (LTS runtime); new `hull/scripts/check-pins.mjs` and the weekly `hull-pins` workflow fail when a pin falls behind, with dated holds in `hull/scripts/pins-allow.json`.
- hull: `specs` piece for spec-driven feature parity across web, mobile and desktop (one spec per feature with Gherkin acceptance criteria, tests tagged with AC ids, JUnit-based `scripts/spec-parity.mjs check|matrix|drift`, OpenAPI/AsyncAPI drift check that accepts generated contracts, CI step), plus decision D-034.
- hoist: `hoist fleet plan|rollout --digest sha256:...` rolls one image digest over the cells of `cells.toml` wave by wave with a health gate per cell; the first failure stops, rolls that cell back to its previous image (`--rollback-wave` also its wave) and leaves later waves untouched. Drivers `fly` and `command` (any platform); schema `hoist/schema/cells.schema.json`, example `hoist/examples/cells.toml`.
- keel: pins.toml refreshed to 0.28.0 (npm integrity re-read from the registry), hull/template-rust tool pins (splice, bosun, hoist) at 0.28.0, and a `keel up` test proving an existing README.md, AGENTS.md and docs/ survive the render untouched.

## 0.28.0 - 2026-12-14

- Follow-up sweep: hoist `release check` exits 3 when no registry could be read, re-key deletes the old key after a failed old-secret delete and flags a leftover `RELEASE_TAG_KEY`, a missing `[release] reviewers` login is an update, `org apply` redeploys the Search Console Worker when its script changed; release.yml preflight fails before any registry when `release` has no required reviewer or `release-tags` lacks its key, backport dist-tags are checked; main-health fails on a yanked hull template crate pin; site: control plane and secrets sections.

## 0.27.2 - 2026-12-09

- Rust template: rust-cache saves on main only, an honest CI budget text, timeouts on every release job, and `hoist apply` in the environment docs.
- hull: every hull test file now removes the temp dirs it makes (`mkTmp` helper; `renderCombo` and the action-pin renderer clean up).
- Bump the yanked `serde` 1.0.229 pin to 1.0.230 (workspace and rust-cli templates).

## 0.27.1 - 2026-12-08

- hull-rust: the `ci` job timeout is 15 minutes (was 10); a cold build after a Cargo.lock change plus the rust-cache save timed out.

## 0.27.0 - 2026-12-01
