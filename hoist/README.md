# hoist

Provision and verify a repo's GitHub and Cloudflare setup from what the repo already says
(workflows, `wrangler.jsonc`, `package.json`, `renovate.json`, optional `hoist.toml`). A single
static Rust binary. Part of the keelstackhq family (hull, splice, hoard, hoist, berth, bosun).

Status: M3 (releasing) done. `apply`, `secrets set|rotate`, `release prepare` and `release
publish`, `sync apply|rotate` write (after a preflight); every other command, including `import`, `release plan` and
`release publish --dry-run`, `release publish --only ... --dry-run` and `release check`, only sends GET requests.
Design: `docs/superpowers/specs/2026-10-16-hoist-design.md`.

## Install

From source (Rust 1.100, see `rust-toolchain.toml`):

```bash
cargo install --path .
```

Once released (see Releasing): `npm install -g @keelstackhq/hoist`, `cargo install keel-hoist`,
or a binary from the GitHub Release.

## Commands

```bash
hoist explain                 # desired model and the file each item came from
hoist plan [--adopt] [--area github|cloudflare|npm|crates|release]  # diff desired vs live, no writes
hoist check [--adopt] [--area ...]  # plan plus verification (required checks, Pages URL)
hoist apply [--yes] [--prune | --adopt] [--area ...] [--secrets-to SINK | --emit-secrets]  # write the plan, then verify like check
hoist auth check              # what each token can read vs what hoist needs
hoist secrets set NAME        # seal --from-file PATH, else env NAME, else a hidden prompt (one line) into an Actions secret; PEMs: --from-file
hoist secrets rotate [NAME|ID] # mint, verify and seal a new CLOUDFLARE_API_TOKEN, revoke the old; ID: a system.toml credential (spec §17.8)
hoist secrets check [--remote] # secrets repo or secrets.toml; never decrypts (spec §15.9)
hoist secrets exec --env E --keys A,B -- cmd  # CI only: run cmd with those secrets (spec §15.7)
hoist secrets edit FILE         # secrets repo: sops edit with your own age key, then the git commands
hoist secrets grant OWNER/REPO --env E [--name N] [--replace | --public AGE1]  # secrets repo: a consumer env's key, sealed; prints the git commands
hoist secrets repo init OWNER/NAME [--require-check C] [--dry-run]  # a private secrets repo with its ruleset
hoist secrets revoke NAME [--delete-secret]  # secrets repo: remove a recipient, new data keys, list the values to rotate
hoist secrets rotate-key NAME [--public AGE1]  # secrets repo: routine rotation of a consumer key, new data keys
hoist secrets sync [--rotate]  # secrets repo: .sops.yaml from access.toml, re-key changed files; --rotate: new data keys, then exit 2 until you rotate the values
hoist sync plan|check [--target ID]  # sync.toml: which resources and secrets differ at GitHub, Cloudflare and Fly.io; GET only (spec §19)
hoist sync apply [--target ID] [--yes] [--prune]  # create what is missing, write the secrets from your store (ee, .env, sops, env, any command)
hoist sync rotate NAME  # a new value in the store and everywhere it is used
hoist sync import [--write]  # list what already exists; --write adds it to sync.toml
hoist sync overview [--write]  # all projects of a central repo (projects/*/sync.toml): what each has, what none has; GET only
hoist import [--write] [--area ...]  # hoist.toml overrides that match the live state; --write writes them
hoist init [--sha SHA] [--force] [--dry-run]  # write release.yml (thin call of the release action) and, if the repo has no `ci-ok` job, ci.yml; never commits
hoist changeset add my-crate:minor -m "what changed"  # write .changeset/<branch>.md (or --empty); no HTTP
hoist changeset init [--from-commits]  # write .changeset/config.json and README.md; --from-commits adds hoist-migrate.md; no HTTP
hoist changeset status [--since REV]  # PR check: each changed package has a changeset (exit 1 if not); no HTTP
hoist release plan            # next versions from .changeset/ (if config.json) or conventional commits, read-only (exit 0)
hoist release prepare         # open/update the release PR on branch hoist/release, or close it
hoist release publish [--assets DIR] [--dry-run]  # tags, GitHub Releases, npm, crates.io, deploys (CI only)
hoist release publish --only crates,npm [--npm-dir D] [--npm-tag T] [--provenance]  # registries only, no tags (CI; idempotent, exit 2: a package is not on its registry yet)
hoist completions bash|zsh|fish|elvish|powershell  # completion script on stdout (no --json)
hoist release check           # read-only: per package, published?, newest vs workspace, trusted publisher (unknown)
hoist release bootstrap [--dry-run] [--yes]  # first publish + trusted publishers, locally with your logins
```

`hoist release prepare` needs a clean tree on the default branch and full history. It rebuilds
the branch `hoist/release` from the default branch (versions, dependents, `CHANGELOG.md`,
lockfiles; in changesets mode it also deletes the consumed `.changeset/*.md`), force-pushes it to `origin` with the checkout's git credentials and opens or updates
the PR; when nothing releases it closes the PR and deletes the branch. A package whose manifest
version is above its last tag but not tagged yet (the PR was merged, publish has not run) is
"awaiting publish": `release plan` shows it `pending` and `prepare` proposes no second bump for it.
When the remote `hoist/release` already has the same tree, the push is skipped ("unchanged").
Without `origin/HEAD` (actions/checkout) the default branch comes from the GitHub API. Exit 3 before any write, 1
when a write fails (the report lists what was done). PRs opened or pushed with the default
`GITHUB_TOKEN` do not trigger CI: pass a token that can (`GH_TOKEN`, and the same token to
`actions/checkout`) for the release PR to run checks. The GitHub token needs Pull requests: write.

`hoist release publish` runs only in GitHub Actions on the default branch, at `GITHUB_SHA`, in a
job that declares `environment: <[release] environment>` (else exit 3 before any request). For
every package whose version has no tag on an earlier commit it creates the tag on `GITHUB_SHA`
through the API and a draft GitHub Release with the changelog section, uploads the binaries
`<DIR>/<bin>-<target>` plus `SHA256SUMS`, then publishes the draft. Then npm packages are
published with `npm publish --access public` (npm ≥ 11.5.1, OIDC trusted publishing, no token;
a stable publish then removes a leftover `next` dist-tag unless it is newer than the published version (skip with `HOIST_KEEP_NEXT_TAG=1`; an npm OIDC publish token may not be allowed `dist-tag rm`, in which case the item notes it: verify on the next release);
`[publish] npm = { access = "restricted" }` exits 3: restricted npm packages are not supported
yet, because anonymous registry reads cannot see them)
and crates with `cargo publish -p <name> --locked` using a short-lived crates.io token exchanged
for the job's OIDC token and revoked afterwards; targets in the package's directory with
`[deploy] on = "release"` run `pnpm --filter <name> run deploy`. The job needs `permissions:
id-token: write` (else exit 3). A package that is not on its registry yet is `pending` with the
human step `first-publish:<name>` (exit 2); the others still publish. Finished steps are skipped
on a re-run, and every step is verified afterwards, registries by up to 10 reads over about 5
minutes, since npm can take minutes to serve a new version (exit 1 on a failed step or
verification; the table lists each failed check under `failed checks:`). The GitHub token needs
Contents: write. `--dry-run` sends GET requests only and runs anywhere; without `--assets` it plans
the binaries without reading them (release.yml `detect` runs it before any build). npm, cargo and pnpm run without `GH_TOKEN`/`GITHUB_TOKEN`, and
`cargo publish` output is shown with the crates.io token replaced by `***`. A launcher waits
(`pending`) while one of its platform packages is not published yet.

Requirements of the publish job: npm ≥ 11.5.1 and Node ≥ 22.14.0 (npm's trusted publishing
needs both; hoist checks only the npm version, and fails the step when it is older), `permissions:
id-token: write`, and `actions/checkout` with `fetch-depth: 0`.

If a publish job fails, fix the cause outside the repo (a registry setting, a trusted publisher,
a token) and **re-run the failed job**; do not push a fix commit. After a new commit the release
tag is no longer on HEAD, so that version counts as released and its remaining steps are skipped.
Finished steps are skipped on the re-run.

GitHub Releases are created as drafts, and the release is published only after every asset and
`SHA256SUMS` are uploaded (`PATCH {"draft": false}`), so the flow also works with immutable
releases (a published release cannot change). A re-run repairs a draft; a published release with a
missing or different asset is not touched (exit 1: release a new version). Enabling immutable
releases is optional (repository settings).

First publish and trusted publishers are human steps, because both registries need the package to
exist and only a person can register a publisher. `hoist plan --area release --area npm --area
crates` lists them as human steps (`first-publish:<name>`, `npm-trust:<name>`,
`crates-trust:<name>`); the registered publisher itself is `unknown`, since hoist cannot read it
with a CI token.

Do both with `hoist release bootstrap`, locally, after the release workflow has tagged the
first version (`npm login`, `cargo login`, npm ≥ 11.15.0, a terminal for npm's 2FA; see
"Releasing" below). It publishes each missing npm package (launchers and every platform package
included) once as a placeholder `0.0.0` from a temp dir, publishes each missing crate at its
release tag, and registers the npm trusted publishers (`npm trust github <package> --file
release.yml --repo <owner>/<repo> --env release --allow-publish`). Never publish a real npm
version by hand: npm versions are immutable, and a platform package published from the checkout
has no `bin/` (hoist copies the binary in only during `release publish`). crates.io trusted
publishers stay a human step: the crate's Settings, Trusted Publishing, add repository
`<owner>/<repo>`, workflow `release.yml`, environment `release`. Then re-run the failed
`release publish` job within 2 days (npm expires an unused trusted publisher). `hoist apply
--area release` creates the `release` environment with you as its required reviewer (`hoist plan`
shows it as `release/environment`, and as `update` when the environment exists without a required reviewer); run it before the first workflow run. The approvers are the logins in `[release] reviewers` (resolved before any write; an unknown login is exit 3), else the token's user, which needs a user token (an App installation token has no user: exit 3 before any write); a bot token user is never made the sole approver: the environment is created without one and the human step `release-reviewer` (exit 2) asks for a required reviewer; where the plan allows no required reviewers (private repo) the environment is created without one and reported as `drift` (only when GitHub's 422 names reviewers or protection rules; any other 422 is a failed write).

`hoist import` sends GET requests only. It prints the `hoist.toml` lines (kind `override`, key
`<file>:<table>.<key>`) that make `plan` match the live settings: `[github] visibility` (when
pinned), `allow_auto_merge`, `delete_branch_on_merge`, `actions_permissions`, `required_checks`
and `merge_queue` (from the live `hoist: default branch` ruleset), and `[deploy] project` for a
Pages target whose inferred project is missing when exactly one live project starts with the
target name. Other live rulesets show as comments. A field it cannot read is `unknown` and is
not imported. `--write` edits the files in place (a missing file is created; comments, order and
other keys are kept; equal values leave the file untouched). `--area github|cloudflare` limits
the reads like `plan`: `import --area github` needs no Cloudflare credentials. Exit codes: 0
nothing to import or written, 1 overrides found without `--write`, 3 config, auth or API error.

Global flags: `-C <dir>` (repo to inspect), `--json`, `--no-color`, `-v`. `--json` prints exactly
one compact (single-line) object on stdout; logs go to stderr. Actions are `create`, `update`, `ok`, `drift`,
`pending`, `unknown` (`unknown` means hoist could not read the resource, for example a 403).
A rejected token (401) or a repo the token cannot see (404) is an error (exit 3), not `unknown`.
With `--json`, an exit-3 error (usage errors too) still prints one object on stdout:
`{"version":1,"command":…,"ok":false,"exit_code":3,"items":[],"human_steps":[],"error":{"message":…,"fix":…}}`;
the text stays on stderr. A usage error also prints the hoist version and a `which -a hoist` hint
(an older hoist earlier on `PATH` may be the one that rejected the flag); the exit code stays 3.

`check` accepts a required check that is a commit status rather than a job: the built-in bosun
set (`main-open`, `review-verdict`, `risk-check`) plus `[github] statuses = ["name"]`; such a
check verifies when some workflow job has `statuses: write` (or `write-all`) in its effective
`permissions` (a job's own replace the workflow's; none at all counts only with
`actions_permissions = "write"`), else it fails. Each `statuses` entry must also be in
`required_checks` (else exit 3). An entry of `required_checks` may pin the App that posts the check:
`{ context = "risk-check", app = "my-app-slug" }` (resolved with `GET /apps/<slug>`; an unresolvable App is exit 3) or
`{ context = "x", integration_id = 123 }`; the ruleset then carries that `integration_id`, and a different live source is an `update`.
A plain string leaves the source alone. Known limit: hoist cannot tell which job posts which status, so any
one job with `statuses: write` makes every listed status verify. Mark
secrets a workflow names but that may stay unset with `[github] optional_secrets = ["NAME"]`:
they show as `optional_secret` items (action `ok`), not as pending human steps.

Secrets are checked for presence only: a workflow secret counts as present when it is a
repository secret or an organization secret the repo can use. Environment secrets are not
checked in M1. The merge queue is expected on when a workflow has a `merge_group` trigger
(override with `[github] merge_queue`).

### Repository variables

A workflow's `${{ vars.NAME }}` (or `vars['NAME']`, any case; the name is upper-cased) is a
repository variable that must exist. hoist reads `GET .../actions/variables` and the organization
variables the repo can use (a 403 there counts as none, with a note; a 404 is none) and reports a
`variable` item per name. A missing one with no value in `hoist.toml` is `pending` with a human
step (exit 2 on `check`) that gives the command:
`gh variable set NAME --repo <owner>/<repo> --body '<value>'`. A variable read only by jobs with an
`environment:` also counts as present when that environment (if it exists) holds it
(`GET .../environments/<env>/variables`, reason "present (environment production)"), and its
command is then `gh variable set NAME --env <env> --repo <owner>/<repo> --body '<value>'`; a job
without an environment needs the repository variable. An organization variable is not checked for a
job with an environment, and `[github.variables]` compares the repository-level value only. Give the value in `hoist.toml`
instead and `hoist apply` sets it (a missing variable is `create`, a different value `update`);
values are not secret and show in the report. Names must be letters, digits and `_` (no leading digit,
no `GITHUB_` prefix, no two keys that differ only in case), else exit 3:

```toml
[github.variables]
API_URL = "https://api.example.com"

[github]
optional_variables = ["REGION"]    # may stay unset: an `optional_variable` item, never a step
```

### Monorepo keys (root `hoist.toml`)

```toml
[github]
apps = ["my-gate-app"]             # `app:<slug>` human step (https://github.com/apps/<slug>/installations/new) until installed
secret_scope = "environment"

admin_bypass = false               # opt-in: the repository admin role may merge a PR past `hoist: default branch` (mode `pull_request`, never a direct push)
tags_bypass = "actions"            # who bypasses `hoist: tags`: "actions" (default) or "deploy_key"; other values exit 3

[github.tag_ruleset]               # a second ruleset, `hoist: tags`
patterns = ["v*"]
bypass = ["github-actions"]        # with tags_bypass = "actions": required, the only value (else exit 3); with "deploy_key": leave it unset

# tags_bypass = "deploy_key": the only bypass actor of `hoist: tags` is a write deploy key, so no workflow token can
# move a release tag. `hoist apply` adds the key `hoist: release tags` and seals its private key as the secret
# RELEASE_TAG_KEY of the `[release] environment` (default `release`); item `github/tag_deploy_key`.
# If the organization disallows deploy keys, `apply` exits 2 with the step `deploy-keys-policy` (allow them, apply again).

[workspace]                        # root only: members beside pnpm-workspace.yaml (dirs or a trailing `/*`)
members = ["tools/npm/tool", "site"]

[release]
reviewers = []                     # no required reviewer on the release environment (no `release-reviewer` step)
workflow = "release.yml"           # the workflow file in the trust commands and checked by `release/workflow`

[registry.npm."@scope/other"]      # published outside the release model: trusted publisher and first publish like any package
workflow = "other-npm.yml"
[registry.crates."other-crate"]
workflow = "other-crates.yml"
```

In a target's `hoist.toml`, `[deploy] environment = "site"` (with `secret_scope = "environment"`) keeps the
deploy secrets hoist writes (`CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`) in that environment
even before a workflow reads them; `[publish] crates = false` keeps a binaries-only crate off crates.io.
`[workspace]` in a target file is an unknown key (exit 3). `hoist explain` lists `github/tag_ruleset hoist: tags`.

### GitHub environments

Every environment a workflow names is planned, created and checked: a job's `environment:` (a
name or `{name: ..., url: ...}`), or `with: {environment: <name>}` on a job that calls a reusable
workflow. An environment name that is an expression (`${{ ... }}`) cannot be known before the run:
it is an `unknown` `environment` item naming the `file:line` (once per expression); list the real names in `hoist.toml`.
(`environment: ${{ inputs.X }}` in a local reusable workflow is skipped when every caller passes a literal `with: X:`.)
Limits: a remote callee (`uses: owner/repo/.github/workflows/x.yml@ref`) is not read, a `with:` expression is not a name,
and only an input named `environment` counts; list such environments in `hoist.toml`.
A preview-deploy environment needs `branches = ["*"]` (any branch) or `branches = []` (no restriction); the default is the default branch only.
Each environment is created with a deployment branch policy for the default branch.

```toml
[github.environments.production]
branches = ["main", "release/*"]   # default: the default branch; [] = no branch restriction
tags = ["v*"]                      # optional: tag deployment policies, so a tag-triggered job may use the environment

[github.environments.splice-bot]
manage = false                     # hoist leaves this one alone (an `ok` "not managed" item)

[github.environments.canary]       # listed only here: created too
```

`tags` also works for the `release` environment (a tag-triggered publish job cannot use a branch-only
environment). Each pattern is a deployment policy of type `tag`; branch and tag policies are read
and compared by type, so a branch policy named `v*` does not satisfy a wanted tag. An existing
`release` environment that lacks a wanted tag is an `update` in the `release` area; `apply` adds
only the missing tag policies (its reviewers stay).

Unknown keys under `[github.environments.<name>]` are an error (exit 3).

An environment that exists is read (GET only: the environment list, and its
`deployment-branch-policies` when it uses custom policies). One that lacks a wanted branch is
`update` ("the deployment branch policy lacks `hotfix/*`; also allowed (kept): `legacy`"); one with
no policy at all is `update` too (any branch can deploy). `apply` adds the missing policies (a
`POST` each, no `PUT`: reviewers and the other settings stay) and never deletes extra ones; an
environment with no custom policy is updated with a `PUT`, after a `GET` of it: its wait timer,
self-review rule and reviewers are read and sent back, so they are kept (an environment hoist cannot
read first is not changed). Under `--adopt` the gap is `drift` and
nothing is written. The `release` environment is not read for branch policies.

## Org (`hoist org`)

`hoist org plan|check|apply [--file PATH] [--area github|cloudflare|npm|crates|search_console|fly] [--yes]`
diffs an org's GitHub, Cloudflare, npm, crates.io, Search Console and Fly.io setup against
`org.toml` (default `./org.toml`, separate from `hoist.toml`; a ready-to-fill one is
`examples/org.toml`). These six services are the whole control plane (D-029). `plan` and `check`
send GET requests only (`plan` exits 0, `check` uses the usual exit codes); `apply` writes
Cloudflare records and Pages domains, the Search Console bridge Worker (deployed from the binary,
`[search_console.worker]`) and its verification, property and sitemaps, Fly apps and
certificates, and the GitHub `provision` environment only inside GitHub Actions with an app
token; everything else is a listed human step (create the Fly org and token, the Google service
account, the npm org). Secret values (Fly app secrets, the bridge Worker's two secrets) never go
through argv: Fly secrets are only checked by name (`fly secrets set NAME -a APP`), the Worker
secrets come from `HOIST_BRIDGE_TOKEN` / `HOIST_BRIDGE_SA_KEY(_FILE)` or a hidden prompt. The
`org.toml` format and the items are in spec section 16.3 and 16.2 (Fly 16.7, bridge 16.8); the
credentials, headers and API bases are in the table of section 16.5 (`NPM_TOKEN`,
`CARGO_REGISTRY_TOKEN`, `HOIST_SEARCH_CONSOLE_TOKEN`, `HOIST_SEARCH_CONSOLE_BRIDGE`,
`FLY_API_TOKEN`, `HOIST_FLY_API`). In a sandbox whose proxy injects the credentials, set each
token to `proxy-injected`.

## System description (`hoist system`)

`hoist system init|check|explain|stamp [--file PATH]` works on `system.toml` (D-031), a cleartext
description of the repo's external systems, credentials (purpose, owner, scopes, storage,
consumers, expiry, rotation) and keyless trusts, never values. `init [--print]` drafts it from
workflows, `hoist.toml`, `secrets.toml`, `access.toml`, `org.toml` and `keel.toml` and writes only
if absent; `check` fails on undeclared or unused secrets, expiry, missing metadata, `max_ttl` and
long-lived credentials where keyless exists; `explain [--catalog PATH] [--write|--check]` renders `SYSTEM.md`.
With the org catalog of alternatives (`--catalog`, env `HOIST_CATALOG`, or `catalog.toml` next to
`system.toml`; the decisions channel piece `catalog` ships it) each provider's `alternatives` are
listed with name, docs, keyless options and migration notes; without a catalog the output is
unchanged. These send no HTTP and read no secret value.

`check --live` also asks each provider, GET only (Fly: read-only `fly tokens list` and
`fly secrets list`): Cloudflare tokens (status, expiry, permission groups), GitHub repo and
environment secrets (declared storage present, undeclared secrets, age against `rotate_every`,
a PAT's expiry header), Fly tokens and app secrets, npm and crates.io tokens, Google service
account keys. Tokens come from env (`CLOUDFLARE_API_TOKEN`, `GITHUB_TOKEN`, `FLY_API_TOKEN`,
`NPM_TOKEN`, `CARGO_REGISTRY_TOKEN`, `GOOGLE_OAUTH_ACCESS_TOKEN`, or a storage key with a name
that provider owns, such as `GH_PAT` or `FLY_ACCESS_TOKEN`); hoist never reads any other storage key,
which is `unknown` with the env name to export. A missing token or a 401/403 is `unknown` with a
fix, never a failure.

`hoist secrets rotate ID` rotates a credential of `system.toml`: `strategy = "auto"` (Cloudflare,
Fly) creates the new credential, tests it, writes it into every storage (GitHub storages sealed,
`fly-secret` on stdin of `fly secrets import --stage`, then `fly secrets deploy`); `assisted`/`manual` print the
steps (exit 2). Rotation order: new credential created and tested, stored everywhere, `system.toml`
stamped, and the old credential revoked last, so a failure before the revoke leaves the old one
working. The new one is revoked only when no storage can hold it; else both stay, `rotation.pending_ref`
records the new id, and running the command again finishes. `hoist system stamp ID --created YYYY-MM-DD [--expires YYYY-MM-DD|never] [--by WHO]
[--via TEXT] [--ref PROVIDER_REF] [--file PATH]` records a rotation done by hand (`--via` is
`created_via`, `--ref` the provider's id for the credential, never a value). `SYSTEM.md` and
`system.toml` are written atomically (temp file, rename; mode kept; a symlinked `SYSTEM.md` is
written through). Exit codes: 0 ok, 1 drift (or stale `SYSTEM.md`, failed rotation), 2
rotation due or human steps, 3 usage or config error. Format: spec section 17; schema:
`schema/system.schema.json`.

## Resources and secrets sync (`hoist sync`)

`sync.toml` says what must exist at Cloudflare and Fly.io and which secrets belong where; the values
stay in a store you choose.

| You want to | Command |
| --- | --- |
| Start from what already exists | `hoist sync import --write` |
| See what differs | `hoist sync plan` |
| Create what is missing and write the secrets | `hoist sync apply` (asks first) |
| Replace a secret everywhere | `hoist sync rotate STRIPE_KEY` |

```toml
version = 1
store = "ee"

[stores.ee]               # ~/.config/envvars/my-app-prod, the file you pick with `ee`
type = "ee"
file = "my-app-prod"

[[resource]]
type = "cloudflare-r2"    # also -kv, -d1, -queue, -pages-project, fly-app, or all in a wrangler config
name = "my-app-uploads"
credentials = "UPLOADS"   # make an access key, keep it in the store as UPLOADS_ACCESS_KEY_ID and so on

[[target]]
type = "github"           # the repo behind origin; `environment = "prod"` for one environment
secrets = ["SENTRY_AUTH_TOKEN"]

[[target]]
type = "cloudflare-worker" # or cloudflare-pages with `project`
worker = "my-app-api"
secrets = ["DATABASE_URL", "STRIPE_KEY"]

[[target]]
type = "fly"
app = "my-app"
secrets = [
  "DATABASE_URL",
  "UPLOADS_SECRET_ACCESS_KEY",
  { name = "STRIPE_SECRET", key = "STRIPE_KEY" },
  { name = "SESSION_KEY", generate = "hex" }, # made by hoist when the store has none
  { name = "SENTRY_DSN", optional = true },   # may be missing
]
```

- Cloudflare needs no token made by hand. Declare the account and the permissions, and sign in once with Cloudflare's
  CLI (`npm install -g cf`, `cf auth login`). Each run then gets its own token with exactly these permissions
  (`plan`: only the reading half), and hoist deletes it at the end. `CLOUDFLARE_API_TOKEN` still wins, for CI.

  ```toml
  [cloudflare]              # for all projects of one repo: projects/cloudflare.toml, without this line
  account = "<account id>"
  permissions = ["Workers R2 Storage Write", "Workers Scripts Write"]
  ```

- Stores: `ee`, `dotenv`, `sops`, `env` and `command` (any tool that prints a value, such as
  `["op", "read", "op://prod/{key}"]`). A secret or a target can name another store.
- Providers never give a secret back. hoist keeps a keyed hash of what it pushed in
  `~/.local/state/hoist/sync/`, so it writes only what changed. Without that file it writes all again.
- `apply` replaces a value that is already at the provider when the store has one. Read the plan first.
- hoist creates and corrects resources. It never deletes one.
- `{ name = "NPM_TOKEN", managed_by = "hoist secrets set" }`: another tool writes this secret. hoist sync only
  looks whether it is there. `import` writes this for the credentials of hoist's other commands.
- `rotate` makes the new value itself (`generate`, `credentials`) or asks for it, puts it in the store,
  then sends it to every place. It revokes an old R2 access key when nothing uses it any more. If a
  place fails, `hoist sync apply` finishes the job.
- A Fly target restarts the app's machines once, with flyctl (`deploy = false`: it does not). Pages takes the values
  with its next deployment.
- `--prune` deletes secrets hoist pushed that are no longer in the file, and no others.
- In an agent session `apply` and `rotate` are refused and `plan` compares names only.

### All projects in one private repo

`projects/<name>/sync.toml` holds one project, and `projects/shared/sync.toml` the keys several projects use.
`projects/cloudflare.toml` holds the Cloudflare account and permissions of all.
Public project repos then show nothing of their infrastructure.

| You want to | Command, in that repo |
| --- | --- |
| Add a project | `hoist sync import --file projects/shop/sync.toml --repo acme/shop --write` (names with the word `shop`; `--match TEXT` for others) |
| Work on it | `hoist -C projects/shop sync plan`, `apply`, `rotate` |
| See everything | `hoist sync overview`, or `--write` for `INVENTORY.md`: per project, and what is in no project |

An agent can add a project: `Read https://keelstack.dev/docs/add-project.md and add acme/shop.`

Each file names its project with `repo = "owner/name"`, and may have `status = "paused"` or `"retired"`.

All types and fields: `examples/sync.toml`. Rules: spec §19 (`cf`: §19.11).

## Fleet rollout (`hoist fleet`)

`hoist fleet plan|rollout --digest sha256:<64 hex> [--file PATH]` rolls one image digest over the
cells of `cells.toml` (JSON Schema `schema/cells.schema.json`, example `examples/cells.toml`),
wave by wave (default `staging, trial, shared, dedicated`). Each cell is health-gated (GET its
`health_url` until 2xx, optionally with the digest in the body); the first failure stops the
rollout and rolls that cell back to its previous image (`--rollback-wave` also the healthy cells
of its wave); later cells are untouched, exit 1. Each command has a deadline
(`command_timeout_secs`, default 900): a hung one is killed with its process group, counts as
failed and is rolled back. `plan` runs nothing. Drivers: `fly`
(`fly deploy --image <image>@<digest> --app APP -c CONFIG`; previous image from the newest successful one in `fly releases`;
releases that all failed count as a first deploy) and
`command` (your own `deploy`, `rollback` and `current` argument lists with `{image}` `{digest}`
`{cell}` `{previous}`), so ECS, Cloud Run, k8s or anything else work. Secrets are never in the
file; commands run with your environment (`sops exec-env`). Spec §18.

## Apply

`hoist apply [--yes] [--prune] [--area ...]` plans, writes, then verifies like `check`.

1. Preflight, before the first write (any failure exits 3): GitHub writes need
   `permissions.admin: true` on `GET /repos/{owner}/{repo}` ("the token needs admin on
   <owner>/<repo>"); Cloudflare writes need an account id and a token that `GET /user/tokens/verify`
   reports `active`; when a deploy token is to be minted, its permission groups are resolved here.
2. Confirmation: on a terminal the change list goes to stderr and `y` or `yes` continues. Any other
   answer writes nothing and reports every change as `not applied: declined` (exit 1). Without a
   terminal and without `--yes`, exit 3 ("use --yes in non-interactive runs"). With no changes,
   nothing is written and the `check` result is reported.
3. Writes run in dependency order: Cloudflare project, domain, minted token (sealed into
   `CLOUDFLARE_API_TOKEN`), `CLOUDFLARE_ACCOUNT_ID` secret, environment, ruleset, repo settings,
   Actions permissions, then token revocations (`--prune` only: stale
   `hoist:<owner>/<repo>:*` tokens, never the live deploy token). Every write is idempotent.
4. Partial failure: the first failed write stops apply and exits 1. The report marks each change
   `applied`, `failed: <error>` or `not attempted`, plus the plan's other items. Run `apply` again
   to continue; changes already in place are `ok`. One exception: GitHub Free refuses rulesets
   on a private repo (a 403 "Upgrade to GitHub Pro or make this repository public"), and classic
   branch protection and the merge queue too. Then the ruleset item is `pending` ("NOT enforced:
   required checks `ci-ok`; GitHub Free: …; upgrade the plan … or make the repo public") with the
   human step `plan-limit:rulesets` (branch protection is not enforced on this plan), the other
   writes still run, and a plan limit alone makes apply exit 2, not 1 and never a silent 0. `plan`
   and `check` report the same item and step when the ruleset read gets that 403 (`check` exits 2).
   A required check the live ruleset pins to another GitHub App (`integration_id` not 15368) is
   verified as "posted by app <id>" without a workflow job.
5. After the writes hoist re-reads the live state and runs the `check` logic; that is the final
   report (`command: "apply"`). A Pages project or domain created in this run is not probed
   (`ok`, "created in this run; verified by `hoist check` after the first deploy"). If the re-read
   fails, the report lists the applied changes plus a `post_apply_check` item (exit 1).

Exit codes: 0 in sync, 1 a failed write, a declined prompt, or a change or failed verification
still open, 2 a human step is pending (for example a domain whose zone is not on the Cloudflare
account, a secret hoist cannot produce, or a token due for rotation), 3 preflight, usage, config or
auth error before the first write.

Settings hoist does not model are never touched, with one exception: a ruleset update replaces
the whole `hoist: default branch` ruleset, so rules hoist does not write are dropped from it.
Deletes happen only with `--prune`.

`--adopt` sets up an existing repo without loosening anything: live required checks, a merge
queue, read-only workflow permissions and a more private visibility are kept ("kept stricter live
setting", exit 0), and a ruleset update that would drop rules hoist does not write is drift
(exit 1) and not written. A missing deploy token is minted only when no older hoist deploy token
exists (else a `hoist secrets rotate` step, exit 2), and an existing Pages project with another
production branch is drift. It refuses `--prune`. `plan
--adopt` and `check --adopt` preview and check the same view (spec §7.6).

### DNS records

`[cloudflare.dns]` in `hoist.toml` keeps a host's address records in a Cloudflare zone:

```toml
[cloudflare.dns]
zone = "example.com"
host = "app.example.com"               # the zone itself or a name under it
targets = ["203.0.113.7", "2001:db8::7"]  # A for IPv4, AAAA for IPv6; or "fly"
# fly_app = "my-app"                   # with targets = "fly": fly ips list -a my-app --json
# no_mail = true                       # SPF `v=spf1 -all` and DMARC `v=DMARC1; p=reject`
```

Items are `cloudflare/dns_record`, keyed `<name> <TYPE> <content>`: `create` for a missing
record, `ok`, `drift` for a proxied (orange cloud) record or an A/AAAA at the host that is not a
target, `update` for an SPF or DMARC record with other content. Records are DNS only by default:
`proxied = true` is an error with IP targets, because a proxied record breaks Let's Encrypt HTTP
challenges and replaces the client IP. The one opt-in is a Fly origin (`targets = "fly"`,
`proxied = true`): proxied A/AAAA, the `_acme-challenge` CNAME from `fly certs show --json`, and
an optional origin lock (`origin_lock_header`, `origin_lock_env`: a Transform Rule that sets a
shared-secret header; the value comes from that env var, e.g. under `sops exec-env`, and is never
printed; the app compares the header, spec §6.3). `apply` creates the missing records, turns the proxy off, rewrites SPF/DMARC content. A stray A/AAAA record stays `drift` ("pass --prune to delete"); only
`apply --prune` deletes it, and the confirm prompt names each one (`--adopt` never deletes). A CNAME at the host is drift
with the human step `dns-cname:<host>`: delete it by hand. `targets = "fly"` reads
`fly ips list --json` (program `HOIST_FLY`, run in the repo directory), skipping private addresses. DNS needs a token with
Zone Read and DNS Write on the zone, no account id.

Without a Cloudflare token, or when the zone cannot be read, each wanted record is `unknown`
with the human step `dns:<name> <TYPE> <content>` ("in zone <zone> add <TYPE> <name> <content>, DNS only
(grey cloud), TTL auto"); `check` and `apply` then exit 2 and the other areas still run.

### R2 bucket

`[cloudflare.r2]` in `hoist.toml` keeps a backup bucket in line (spec §6.2); it needs the
Cloudflare account id like every Cloudflare resource:

```toml
[cloudflare.r2]
bucket = "app-backups"   # required; 3-63 of a-z, 0-9, -
retention_days = 30      # required unless cors_origins is set; 1-3650; objects under `prefix` expire after this many days
prefix = "db/"           # optional (default ""): the lifecycle rule's object prefix
cors_origins = ["https://app.example.com"]   # optional: CORS rule `hoist: cors` (an app bucket)
cors_methods = ["GET", "PUT", "HEAD"]        # optional, default as shown
cors_headers = ["content-type"]              # optional, default as shown
cors_max_age = 3600                          # optional, seconds
```

With `cors_origins` and no `retention_days` the bucket has no lifecycle rule and no token; items
are `r2_bucket` and `r2_cors`.

Unknown keys exit 3. `plan` and `check` report `r2_bucket`, `r2_lifecycle` and `r2_token` items
in the `cloudflare` area (GET only). `apply` creates the bucket, sets the lifecycle rule
`hoist: retention` (every other rule is kept), and mints a token named
`hoist:<owner>/<repo>:r2:<bucket>` that reads and writes that bucket only. Its S3 credentials are
four `NAME=value` lines: `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`, `R2_BUCKET`, `R2_ENDPOINT`.
They are shown once, so a run that mints needs exactly one destination, or it exits 3 before any
write:

```bash
hoist apply --secrets-to gh-env:backups   # sealed secrets of GitHub environment `backups` (must exist)
hoist apply --secrets-to fly:my-app       # `fly secrets import --stage` and `fly secrets deploy`, lines on stdin (HOIST_FLY: the fly program)
hoist apply --emit-secrets | ...          # the lines on stdout; refused on a terminal, a file (and always on non-Unix builds) and with --json; the report goes to stderr
```

If delivery fails, hoist exits 1. It revokes the new token when nothing can hold the credentials; else the
token stays and the human step `cloudflare:r2-token-kept` says how to finish. If the revoke fails, the human
step `cloudflare:revoke` says to delete the token named `hoist:<owner>/<repo>:r2:<bucket>` in the
dashboard. To replace the credentials, delete
the token in the Cloudflare dashboard and apply again. The token has no expiry and `--prune`
never revokes it.

### Minted token

When the Cloudflare area is hoist-managed and the repo has a deploy target, `apply` mints the
Cloudflare token CI deploys with, named `hoist:<owner>/<repo>:deploy`, and seals it into the
GitHub secret `CLOUDFLARE_API_TOKEN` (hoist also sets `CLOUDFLARE_ACCOUNT_ID`). The scope is the
whole Cloudflare account, not one project: Cloudflare cannot scope a Pages permission to a single
project. Permission groups are `Pages Write` and/or `Workers Scripts Write`. The token expires
after 365 days; `plan` and `check` report it as pending within 30 days of expiry or when it is
not active. If `CLOUDFLARE_API_TOKEN` was set by hand, hoist leaves it alone (`ok`) and tells you
to run `hoist secrets rotate`. hoist does not mint when it cannot list tokens (`unknown`).

The live deploy token is the newest one issued at or before the secret's last update (GitHub's
`updated_at`). `--prune` keeps it and any deploy token issued after the secret was written (left
by a failed mint; `hoist secrets rotate` revokes those). When hoist cannot tell which token is
live (including tokens issued in the same second, or within 60 s of the secret's update while
another token exists), `--prune` revokes nothing and the token item is pending with a rotate step naming the ids.

## Immutable releases

`[github] immutable_releases = true` (opt-in; unset leaves the setting alone) makes `check` and
`plan` report drift until GitHub's immutable releases are on, and `apply` turns them on
(`false` turns them off). Spec §5.

## Secrets

`secret_scope = "environment"`, `hoist secrets set|rotate|grant|revoke|sync` and secrets repos:
see [docs/SECRETS.md](docs/SECRETS.md) and the spec (§8, §15).

## Releasing

hoist releases itself with `hoist release` (`.github/workflows/release.yml`, on every push to
`main` and by hand); no step that holds `GH_TOKEN` compiles anything:

- `detect` reads the version in `Cargo.toml`; it is pending when no tag `v<version>` exists or
  that tag points at HEAD (a re-run).
- `build` (pending only) builds `hoist-<target>` (`.exe` on Windows) for
  `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `x86_64-apple-darwin`,
  `aarch64-apple-darwin` and `x86_64-pc-windows-msvc` and uploads them as workflow artifacts.
- `publish` (pending only, environment `release`, `contents: write`, `id-token: write`) runs
  the shipped `dist/hoist-x86_64-unknown-linux-musl release publish --assets dist`: tag `v<version>`, the GitHub Release with the binaries
  and `SHA256SUMS`, the crate `keel-hoist` on crates.io and the npm launcher
  `@keelstackhq/hoist` with its five platform packages `@keelstackhq/hoist-<os>-<cpu>` (in
  `npm/`, listed by `pnpm-workspace.yaml`), all through trusted publishing (npm 12.2.0, Node 24).
- `prepare` (after `publish` when that ran) builds hoist in a step without `GH_TOKEN`, then runs
  `hoist release prepare`: it opens, updates or
  closes the release PR on `hoist/release`. Merging that PR releases. The step passes
  `HOIST_RELEASE_TOKEN`, `HOIST_RELEASE_APP_ID` (a repository variable) and `HOIST_RELEASE_APP_KEY`
  as env; exit 2 (PR open without a release token, so it runs no checks) becomes a warning and the
  step succeeds. Other exit codes fail the step.

Settings: `hoist.toml` (`[publish] crates` and `github_release` targets with `bin = "hoist"`),
`npm/hoist/hoist.toml` (`[publish] npm = { launcher = true }`). The optional repository secret
`HOIST_RELEASE_TOKEN` (a token with Contents and Pull requests: write) makes the release PR run
CI (or the env pair `HOIST_RELEASE_APP_ID` and `HOIST_RELEASE_APP_KEY` of a GitHub App with Contents and
Pull requests: write, from which `release prepare` mints an installation token); pass them to the
job as env. `release prepare` pushes the `hoist/release` branch with the same token (through git's environment, never argv), so the push also triggers checks. Without them, in Actions, the PR is opened with `GITHUB_TOKEN`, gets no checks, and
`release prepare` exits 2 with the human step `release-token`, which names what to create: a
fine-grained personal access token (this repo; Contents and Pull requests: Read and write) saved as
the secret `HOIST_RELEASE_TOKEN` under Settings > Secrets and variables > Actions, or the App pair.
On a repo with its own `release.yml` (no `# hoist:managed` first line), `hoist init` leaves it and
exits 2 (`release-workflow`): keep yours and make sure its publish job uses the release environment (`[release] environment`),
or run `hoist init --force` to replace it (keep a copy) and delete any other workflow that tags or
publishes.

The first release needs a person once, because trusted publishing can only be set up for a
package that already exists on its registry. Run `hoist apply --area release` first, so the
`release` environment has its branch policy before the first workflow run; optionally add
`HOIST_RELEASE_TOKEN`. Let the release workflow tag the version (its publish step fails for the
packages that are not set up yet), then, on your machine:

```bash
npm login && cargo login                    # your own accounts; npm >= 11.15.0 (`npm trust`)
hoist release bootstrap --dry-run           # read-only: what is missing, what would be written
hoist release bootstrap                     # lists the writes, asks [y/N], then runs them
```

`hoist release bootstrap` publishes each missing npm package once as a placeholder `0.0.0`
(only `package.json` and `README.md`, from a temp dir; nothing from `npm/` in the checkout),
publishes each missing crate at its release tag from a temporary `git worktree` (worktrees left
by an interrupted run are removed first; `git worktree prune` only drops registrations whose
directories are gone), then registers
the npm trusted publishers with `npm trust github <pkg> --file <workflow> --repo <o>/<r> --env
<env> --allow-publish`. npm prompts for 2FA, so run it in a terminal; without one (`--yes` in a
script) the trust commands are listed as human steps instead. crates.io trusted publishers are a
human step with the crate's settings link. Packages that exist are never touched, so a re-run
continues where a failed run stopped. It refuses to run in GitHub Actions and never reads npm or
crates.io credentials. Its last line is the next step: once every package exists and every npm
trusted publisher is registered, re-run the failed `release publish` job at the tag.
`[registry.npm."<name>"]` packages of the root `hoist.toml` get the same placeholder and trusted
publisher, with their own workflow file (`--file <that entry's workflow>`); `[registry.crates]`
entries only get the crate settings link (no placeholder crates). Do the publish within 2 days
(48 h): npm expires a trusted publisher no publish has used by then ("If the configuration is not
validated within 2 days, it expires and can no longer be used or edited"; revoke it, create a new
one, publish within 2 days). Every npm trust item and the last line print the deadline: `npm drops
this trusted publisher unless a publish uses it by <RFC 3339>: run the <workflow> workflow` (for
the release workflow: re-run the failed publish job, or push to main / merge the release PR;
`workflow_dispatch` does not publish in hull's file). The npm publisher fields are organization `keelstackhq`,
repository `hoist`, workflow `release.yml` (file name only) and environment `release`. While the
repository is private, npm publishes without provenance; it adds provenance by itself once the
repository is public.

### The release action

`hoist init` writes the three-job `release.yml` that uses it (detect, publish, prepare), pinned to the
release commit of this binary; a file you edited is kept unless `--force`. For an npm launcher
`init` writes no file and reports the human step `release-workflow-build` (build the binaries, then
`hoist release publish --assets <dir>`; hull's `template-rust` release.yml does this). `init` also
flags other workflows (not the `[release] workflow`, nor a `[registry.npm|crates."<name>"]`
`workflow`, which publishes its package outside the release model) that run `npm publish`, `pnpm publish`,
`yarn npm publish` or `cargo publish` without `--dry-run` (`release-workflow-race:<file>`): two publishers race.

An npm package that needs a build first sets `[publish] npm = { build = "pnpm build" }` in its
`hoist.toml`: `hoist release publish` runs it (`sh -c`, in the package directory, output on stderr)
before packing, only when the version is not yet on npm; a failure fails the publish (exit 1).
The build gets neither the GitHub token nor the OIDC request variables
(`ACTIONS_ID_TOKEN_REQUEST_TOKEN`/`_URL`), so code it runs cannot mint an id token and publish.
Anything that runs in the publish job outside hoist (a setup step, a repo hook) has them: install
there with `--ignore-scripts`, or build in a job without `id-token: write` and pass the output on
as an artifact.
`--dry-run` never runs it.
One step per job instead of building hoist yourself: `uses: keelstackhq/keelstack/hoist/release@<full sha> # vX.Y.Z`
with `command: detect | prepare | publish` (`assets:` for publish; `token:` is hoist's `GH_TOKEN`;
`detect` sets output `pending`). It installs the hoist release of that commit from its GitHub
Release asset, checked against `SHA256SUMS`; no npm, Node or Rust. `SHA256SUMS` comes from the same
release as the binary, so the `sha256:` input is the only independent anchor: pin it.
`prepare` exiting 2 (PR open, no release token) is a warning in the action; the CLI still exits 2.
Linux x64 and arm64 runners. For `prepare`, pass a token that triggers workflows (App token or
`HOIST_RELEASE_TOKEN`), else the release PR runs no checks.

### Container images

hoist does not push OCI images yet. A `[deploy]` script cannot either: it runs in the `publish`
job, which has no `packages: write`. Add a separate `image` job to `release.yml` that runs after
`publish`, only in a run that released, from the release tag, with `packages: write`,
`attestations: write` and `id-token: write`. It pushes `ghcr.io/<owner>/<image>:<version>` for
`linux/amd64,linux/arm64` only when the registry answers 404 for that tag (a version tag never
moves), and `actions/attest-build-provenance` attests only the digest it built. A tag that is
already there must carry that attestation, or the job fails. Deploy by digest. The full pattern is
in the design spec, §9.7.

## Permissions

| Token      | Reads (`plan`, `check`, `import`)                              | Writes (`apply`, `secrets`)                                           |
| ---------- | -------------------------------------------------------------- | --------------------------------------------------------------------- |
| GitHub     | Administration, Secrets, Variables, Environments, Actions, Metadata: read | Administration, Secrets, Variables, Environments, Actions: write; Contents: read |
| Cloudflare | Pages, Workers scripts, API tokens: read; Zone Read for `[cloudflare.dns]` | "API Tokens: Edit" (to mint), plus the Pages and Workers write access; DNS Write for `[cloudflare.dns]` |

GitHub writes need admin on the repository. A GitHub App installation token (`GH_TOKEN` from
`actions/create-github-app-token`, no PAT) works too: the App must be installed on the repository
with those write permissions. Actions' built-in `GITHUB_TOKEN` also passes the preflight but
cannot apply (its writes fail, exit 1). With an App token, `[github] apps` installs read as
`unknown` (hoist lists installs through `/user/installations`, a user-token endpoint). The Cloudflare token is used only on your machine;
CI gets the minted, narrower token.

## Exit codes

| Code | Meaning                                                          |
| ---- | ---------------------------------------------------------------- |
| 0    | in sync                                                          |
| 1    | drift, a failed write or a failed verification                   |
| 2    | human step pending                                               |
| 3    | usage, config, auth or API error (the message says how to fix it) |

## Environment

| Variable                | Use                                                                                 |
| ----------------------- | ----------------------------------------------------------------------------------- |
| `GITHUB_TOKEN`          | GitHub token (see Permissions)                                                      |
| `GH_TOKEN`              | used when `GITHUB_TOKEN` is unset; then `gh auth token`                             |
| `CLOUDFLARE_API_TOKEN`  | Cloudflare token (see Permissions), needed when the repo has a deploy target        |
| `CLOUDFLARE_ACCOUNT_ID` | Cloudflare account id (or set it in `hoist.toml`); not needed for `--area github`   |
| `HOIST_GITHUB_API`      | GitHub API base, default `https://api.github.com`                                   |
| `HOIST_CLOUDFLARE_API`  | Cloudflare API base, default `https://api.cloudflare.com/client/v4`                 |

Token values are never printed or logged.
