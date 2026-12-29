# hoist — Design Spec

Date: 2026-10-16 · Status: draft for review

Names: repo `keelstackhq/hoist`, binary `hoist`, Cargo package `keel-hoist` (lib `hoist`; the crate
`hoist` is taken, checked 2026-10-16), npm launcher `@keelstackhq/hoist` with platform packages
`@keelstackhq/hoist-{linux-x64,linux-arm64,darwin-x64,darwin-arm64,win32-x64}` (the splice pattern).

## 1. Goal

One command takes a repo generated from `keelstackhq/hull` from "files on disk" to "set up and
shipping": it provisions what the repo needs in GitHub and Cloudflare, and it releases and
publishes its packages to npm, crates.io, GitHub Releases and Cloudflare.

Why: every hull repo so far ended with the same hand-written Blocked list (branch protection on
`ci-ok`, Actions permissions, secrets, Renovate, Cloudflare project, domain), and splice and hoard
each describe a hand-run release. hull owns files, splice keeps files current, hoard caches CI;
nothing owns the systems around the repo.

Success:
- After `splice new`, `hoist apply` turns the whole Blocked list into done or into explicit human
  steps with links, and `hoist check` reports zero drift.
- A release is "merge the release PR"; publishing uses OIDC trusted publishing, so no long-lived
  publish token exists.
- Re-running any command on a repo that is in sync changes nothing.

### Non-goals (v1)

- A provider for everything. hoist covers GitHub, Cloudflare (Pages, Workers, custom domains, API
  tokens, and the resources of §19.7), Fly.io apps, npm, crates.io and GitHub Releases, nothing else.
  Breadth (other clouds, managed databases) stays with Terraform/OpenTofu. No provider plugin system.
  (Amended 2026-12-27: the owner wants the infrastructure a project needs created by the same tool.)
- Managing files in the repo. Workflows and configs are rendered by hull and kept current by
  splice; hoist only reads them (and the release PR edits versions, changelogs and lockfiles).
- A hosted service or bot server. Everything runs as a CLI, locally or in GitHub Actions.
- A GitHub App of its own (v2 candidate, §8.4).

## 2. Positioning against Terraform/OpenTofu

hoist overlaps with Terraform's GitHub and Cloudflare providers. It does not compete on breadth;
it is better at one job, setting up and shipping a hull repo, because:

1. **No state file.** Desired state comes from the repo; actual state is read live from the APIs
   on every run. Every resource has a natural key (repo, ruleset name, project name, token name),
   so no state backend, locking or state drift exists.
2. **Secrets are never stored.** Plans track presence and update time only. Values come from the
   environment or a hidden prompt and are sealed straight into GitHub.
3. **Inferred from the code.** Most of the desired state is derived from files the repo already
   has (§4); `hoist.toml` holds only what cannot be inferred. Nothing is described twice.
4. **Cross-system wiring is one intent.** "This site deploys to Pages" becomes: project, scoped
   Cloudflare token, GitHub secret, and a check that the workflow references that secret name.
   Trusted publishers are registered against the exact workflow file and environment that
   publishes.
5. **Behaviour checks, not attribute checks.** After `apply`, each resource verifies that it works
   (§7.4): the required check is really reported by a CI job, the deploy URL answers, TLS is live,
   the trusted publisher matches the workflow.
6. **Human steps and releases.** Steps no API can do (installing a GitHub App, buying a domain)
   are first-class pending steps with links and re-verification. Releasing and publishing are in
   scope; Terraform has neither.
7. **Agent- and PR-native.** One JSON object on `--json`, stable exit codes, a skill for agents,
   plan output usable as a PR comment, drift checks as a scheduled workflow.
8. **Adopts existing repos.** `hoist import` writes overrides from the live state.

Coexistence: every area can be marked `managed = "external"` (§5); hoist then verifies but never
writes, so two tools never own the same setting. `hoist export --tofu` (M4) writes equivalent
OpenTofu HCL for teams that must standardise on Terraform.

## 3. CLI

```
hoist explain [--json]                 desired model and the file each item came from
hoist plan    [--json] [--area A]      diff desired vs live, no writes
hoist apply   [--yes] [--prune] [--area A] [--secrets-to SINK | --emit-secrets] [--json]  (the sink flags: §6.2)
hoist check   [--json]                 plan + verify, read-only; exit 1 on drift
hoist import  [--write] [--area A]     derive hoist.toml overrides from live state
hoist auth check [--json]              permissions each token has vs needs
hoist secrets set NAME                 value from env NAME or hidden prompt; never argv
hoist secrets rotate [NAME]            for tokens hoist minted (§8.3)
hoist init [--sha SHA] [--force] [--dry-run]  write release.yml (§12.5)
hoist changeset add NAME:TYPE… -m TEXT [--id ID] | --empty   write .changeset/<id>.md (no HTTP)
hoist changeset init [--from-commits]  write .changeset/config.json and README.md; --from-commits also writes hoist-migrate.md, the bumps pending since each tag (no HTTP)
hoist changeset status [--since REV]   each package changed since merge-base(REV, HEAD) is named in
                                       a changeset the diff adds (or the diff adds an empty one);
                                       REV default origin/<baseBranch>; items changeset/package
                                       <pkg> ok|drift, exit 1 on drift; branch hoist/release
                                       (GITHUB_HEAD_REF or HEAD; on CI only if the PR head repo
                                       is this repo) exempt; changesets read from HEAD, not the
                                       working tree; bad file exit 3; no HTTP
                                       (changesets spec §6; launcher dirs count for their crate)
hoist release plan    [--json]         next versions and changelogs, no writes
hoist release prepare                  open/update the release PR (CI, push to main)
hoist release publish [--assets DIR] [--dry-run]  tag, release, publish (CI, release PR merged)
hoist release publish --only crates,npm [--npm-dir DIR]... [--npm-tag T] [--provenance]
                                                    registry-only publish of every package (§9.3.1)
hoist release check                                 read-only: per package published?, newest vs workspace, trust (§9.6.1)
hoist release bootstrap [--dry-run] [--yes]       first publish + trusted publishers (local, once; §9.6)
hoist completions <shell>              bash, zsh, fish, elvish or powershell script on stdout
hoist export --tofu <dir>              M4
```

`completions` needs no repo, config or token and sends nothing. It is the one command whose stdout
is not a report: with `--json` it is a usage error (exit 3, the usual error object).

Areas: `github`, `cloudflare`, `npm`, `crates`, `release`. Global flags: `-C <dir>`, `--json`,
`--no-color`, `-v`.

### Exit codes

`0` in sync / success · `1` drift, a failed write or a failed verification ·
`2` human step pending · `3` usage, config, auth or API error (message says how to fix it).

`release plan` writes nothing: like `plan` it is a preview and exits `0` whether or not a package
would release (one `release/version` item per package, `create`, `pending` "awaiting publish
of <version>" (§9.2, R26) or `ok`; R17), and `3` for a config error, a failing
`git`, or a shallow clone or missing tags (no local tag matches a package while `origin` has
one; "fetch full history and tags (fetch-depth: 0)"; it never proposes bumping every package).
Tool paths come from `HOIST_GIT`, `HOIST_NPM`, `HOIST_CARGO`, `HOIST_PNPM`. `git` runs with
`GIT_TERMINAL_PROMPT=0` and `GCM_INTERACTIVE=never`, so it never waits for credentials. `npm`,
`cargo` and `pnpm` run without `GH_TOKEN` and `GITHUB_TOKEN` in their environment (R27); git
keeps them.

### Output

Human output is a table: resource, action (`create`, `update`, `ok`, `drift`, `pending`,
`unknown`), reason, source (file and line or `hoist.toml` key). `--json` prints exactly one object (compact, one line, to save agent tokens)
on stdout: `{ "version": 1, "command", "ok", "exit_code", "items": [ { "area", "kind", "key",
"action", "reason", "source", "verify" } ], "human_steps": [ { "id", "title", "url", "status" } ] }`.
Logs go to stderr. Secret values never appear in either (§8.5). With `--json`, every exit-3 path
(clap usage errors included) also prints one object on stdout, so a caller always parses JSON:
`{ "version": 1, "command", "ok": false, "exit_code": 3, "items": [], "human_steps": [], "error": {
"message", "fix" } }`. The text still goes to stderr, and exit 3 keeps its meaning. `--help` and
`--version` print their text and exit 0. A clap usage error also prints, on stderr, a hint with the
running hoist version and `which -a hoist`, since an older hoist earlier on `PATH` rejects flags
this one knows; the exit code stays 3.

`hoist check` verifies each required check against the workflows: a job id or name, or a commit
status. Commit statuses (posted by workflows, not jobs) are the built-in bosun set `main-open`,
`review-verdict`, `risk-check` plus `[github] statuses`. A status verifies when some workflow
job's token may post statuses: `statuses: write` or `write-all` in the job's `permissions`, else
in the workflow's (a job's own `permissions` replace the workflow's; `~` is no override), or no
`permissions` at all with `actions_permissions = "write"`. The detail names the `file:job`s
("a commit status (...); `statuses: write` in gate.yml:judge"); hoist cannot tell which job posts
which status (known limit: any one job with `statuses: write` lets every listed status verify). A status with no such job fails ("is a commit status (...), but no workflow job has
`statuses: write` to post it"). A `statuses` entry missing from `required_checks` is a config
error (exit 3). Any other name that is no job fails as before.

`[github] optional_secrets = ["NAME", …]` marks workflow-named secrets that may stay unset (names
are case-insensitive). They are reported as `github/optional_secret` items, action `ok`
("optional; present" or "optional; not set"), never `pending` and never a human step. Other
secrets a workflow names and hoist cannot produce stay `pending` with the `secret:<NAME>` step.

## 4. Inference: the repo model

hoist builds a typed model from the repo before reading any API.

| Source | Inferred |
|---|---|
| `git remote get-url origin` (GitHub URL) | owner/repo |
| `git symbolic-ref refs/remotes/origin/HEAD`, else `main` | default branch |
| `.github/workflows/*.yml`: a job named `ci-ok` (or `[github] required_checks`) | required status checks |
| `${{ secrets.NAME }}` in workflows (excluding `GITHUB_TOKEN`) | secrets that must exist |
| `${{ vars.NAME }}` or `${{ vars['NAME'] }}` in workflows (any case; names upper-cased) | repository variables that must exist (§6) |
| `environment: NAME` (or `environment: {name: NAME}`) on a job, or `with: {environment: NAME}` on a job that calls a reusable workflow (`uses:`) | GitHub environments. A value with `${{` is not a name: it is an `unknown` `github/environment` item (key: the expression, source: `file:line`) that says to list the names in `hoist.toml` (§5); listed once per expression. `environment: ${{ inputs.X }}` in a local reusable workflow is not reported when every local caller passes a literal `with: X:` (the callers' values are the environments) |
| `renovate.json` present | Renovate app installed (check only) |
| `merge_group:` trigger in a workflow (unless `[github] merge_queue` is set) | merge queue on the default-branch ruleset |
| `apps/*/wrangler.jsonc` with `assets` and no `main` | Cloudflare target (Pages unless overridden) |
| `apps/*/wrangler.jsonc` with `main` | Cloudflare Workers script |
| `package.json` with `"private": false` or `publishConfig` | npm package |
| `Cargo.toml` `[package]` without `publish = false` | crate |
| `[package.metadata.hoist] targets` or `hoist.toml` `[publish]` | binary release targets |
| root `Cargo.toml` with `[package]` and no `[workspace]`, or root `package.json` with neither `workspaces` nor `pnpm-workspace.yaml` | the root is the single package (tag format `v{version}`; `[publish]` goes in the root `hoist.toml`) |
| `version` in each package manifest (`MAJOR.MINOR.PATCH`; pre-release versions exit 3) | package versions, with `path:line` of the `version` key |
| npm `dependencies`, `optionalDependencies`, `peerDependencies` naming workspace packages; Cargo `[dependencies]` entries with a `path` (or `workspace = true` where `[workspace.dependencies]` has one) | internal deps |
| workspace globs from `pnpm-workspace.yaml` and `Cargo.toml` `[workspace]` | package graph |

Rules:
- Reusable-workflow `environment` inputs have limits: a callee reached through a remote `uses:`
  (`owner/repo/.github/workflows/x.yml@ref`) is never read, so its environments must be listed
  in `hoist.toml`; a `with:` value that is an expression is not a name (`unknown`, as above); and
  only an input named `environment` (the caller's `with: {environment: NAME}`) is read as an
  environment, any other input name, even one the callee feeds to `environment:`, is not.
- Inference is deterministic and offline; `hoist explain` prints every item with its source.
- An item that cannot be inferred and is required (for example a Pages project name for a
  Cloudflare target) is a config error (exit 3) that names the `hoist.toml` key to set. Defaults
  exist only where they are safe (project name defaults to `<repo>-<target>`).
- A workflow that references a secret no provisioner can produce becomes a "user secret": hoist
  checks presence and `hoist secrets set` fills it.

## 5. `hoist.toml` (overrides)

Optional. A root file and one per target directory (`apps/<name>/hoist.toml`,
`packages/<name>/hoist.toml`, `crates/<name>/hoist.toml`), found via the workspace globs. Unknown
keys are an error. Every key overrides or completes an inferred value.

Root:

```toml
[github]
visibility = "private"            # private | public | internal
required_checks = ["ci-ok"]       # default: inferred; entries may pin the posting App: §6.1
# statuses = ["deploy-gate"]     # required checks posted as commit statuses, not jobs (§7.4)
# optional_secrets = ["SENTRY_DSN"] # workflow secrets that may stay unset (§7.3)
# optional_variables = ["REGION"]   # workflow variables that may stay unset (§6)
merge_queue = false               # default: inferred from a merge_group trigger
actions_permissions = "read"      # default GITHUB_TOKEN permission: read | write
allow_auto_merge = true
delete_branch_on_merge = true
# immutable_releases = true      # opt-in: GitHub immutable releases on; unset = not managed
managed = "hoist"                 # hoist | external (verify only)
secret_scope = "repo"             # repo | environment: where hoist keeps its secrets (§8.6)

# apps = ["my-app"]               # GitHub Apps that must be installed on the repo (§6)
# admin_bypass = false            # opt-in: the admin role may merge a PR past `hoist: default branch` (§6)
# tags_bypass = "actions"         # actions | deploy_key: who bypasses `hoist: tags` (§6); other values exit 3
# tags_key_environment = "release" # deploy_key: environment holding RELEASE_TAG_KEY (default: [release] environment); must be declared under [github.environments] (else exit 3)

[github.tag_ruleset]              # optional: the `hoist: tags` ruleset (§6)
# patterns = ["v*"]               # tag name patterns (required, non-empty)
bypass = ["github-actions"]     # with tags_bypass = "actions": required, exactly this (the GitHub Actions app); empty or missing = exit 3 naming the key; with "deploy_key": must be unset

[github.variables]                # repository variables hoist sets (§6); names are upper-cased
# API_URL = "https://api.example.com"   # names: [A-Za-z_][A-Za-z0-9_]*, no GITHUB_ prefix, no case-only duplicates (else exit 3)

[github.environments.production]  # optional, per GitHub environment (§6)
# branches = ["main", "release/*"] # deployment branch policies; default: the default branch; [] = no restriction
# tags = ["v*"]                    # tag deployment policies ({"name": pattern, "type": "tag"}), beside the branches; also for the release environment
# manage = false                   # leave this environment alone

[cloudflare]
account_id = ""                   # default: env CLOUDFLARE_ACCOUNT_ID
managed = "hoist"

[release]
versioning = "per-package"        # per-package | fixed
tag_format = "{name}@{version}"   # single-package repos default to "v{version}"
environment = "release"
# reviewers = ["alice", "bob"]    # GitHub logins that approve the release environment; default: the token's user; [] = none
# workflow = "release.yml"        # the workflow file trusted publishers name and `release/workflow` checks

# Root only: workspace members beside pnpm-workspace.yaml (a Cargo-only monorepo has none).
# [workspace]
# members = ["tools/npm/tool", "site", "libs/*"]   # dirs or a trailing `/*`, read like pnpm packages

# Root only: registry packages published outside the release model (their own workflow).
# [registry.npm."@scope/other"]
# workflow = "other-npm.yml"
# [registry.crates."other-crate"]
# workflow = "other-crates.yml"
```

`[workspace] members` (root `hoist.toml` only; in a target file it is an unknown key, exit 3) lists extra directories, literal or with a trailing `/*`, that hoist reads like `pnpm-workspace.yaml` packages: as Pages/Workers targets (§4) and as npm packages (§9). They come after the pnpm ones, deduped. A launcher's platform packages are found next to its directory as always (§9.3).

`[github] admin_bypass = true` (default `false`) makes the repository admin role (`RepositoryRole` 5, mode `pull_request`) the wanted bypass actor of `hoist: default branch`; without it the ruleset wants none (§6). `[github] tags_bypass` (default `"actions"`) picks the `hoist: tags` bypass: `"actions"` is the GitHub Actions app (every workflow job with `contents: write` may then move release tags); `"deploy_key"` is the repo's write deploy keys, of which hoist adds one, `hoist: release tags`, and seals its private key into the secret `RELEASE_TAG_KEY` of the `[release] environment` (default `release`), so only a job in that environment can push tags. `"deploy_key"` needs `[github.tag_ruleset]` with `bypass` unset (else exit 3); any other value exits 3 naming `tags_bypass`.

`[github] apps` adds GitHub App slugs to the desired apps (source `hoist.toml:github.apps`), checked like Renovate's (§6). `[release] reviewers = []`, written explicitly, means the release environment has no required reviewer (D-022): no `release-reviewer` step, an existing release environment without a reviewer rule is `ok`, one that still has a required reviewer is `update` (the reason names the live reviewers to drop; `apply` PUTs it with `reviewers: []` and the live wait timer, self-review rule and branch policy kept), `apply` creates it with no reviewers (and never calls `GET /user`). `[github] optional_variables` names are always listed as `optional_variable` items, even when no workflow reads them. `[release] workflow` names the workflow file used in the npm and crates trust commands and checked by `release/workflow` (that file must have a job with `environment: <env>`), instead of the first job found. `[registry.npm."<name>"]` and `[registry.crates."<name>"]` (root only, `workflow` required) name packages published outside the release model; each gets the `trusted_publisher` and `first_publish` items and steps of §6, with that workflow and the release environment. A crate whose own `[publish]` says `crates = false` (hoard) is not published to crates.io: it has no crates item and no trust step.

`[github.environments.<name>]` (keys `branches`, `manage`; anything else is exit 3 naming the dotted key and the file) overrides how one GitHub environment is treated. A name listed only there is created too (source `hoist.toml:github.environments.<name>`). `manage = false` makes the item `ok` ("not managed"): nothing is read, planned or written for it. `branches` lists the deployment branch policies the environment must have (default: the default branch); `[]` means no branch restriction (`deployment_branch_policy: null`). The release environment (§6) takes `branches` too but is never unmanaged. A preview-deploy environment (a job that deploys every pull request branch) needs a policy that lets those branches in: `branches = ["*"]` allows every branch (the policy pattern `*`), `branches = []` removes the restriction altogether (`deployment_branch_policy: null`); the default (the default branch only) makes such a job fail at the environment gate.

`[release] reviewers` is a list of GitHub user logins. `hoist apply` resolves each with `GET /users/<login>` in the preflight, before any write (an unknown login is exit 3), and writes them as the release environment's required reviewers. Absent, the token's user (`GET /user`) is the reviewer. When that user is a bot (`type` is `Bot` or the login ends in `[bot]`) it is never the sole approver: the environment is created without reviewers, the item `release/environment` is `pending` and the human step `release-reviewer` (add a required reviewer to the `release` environment; url `https://github.com/<o>/<r>/settings/environments`) makes the exit code 2.

`versioning = "fixed"` means one shared version for the repo (the highest current version, bumped by the highest bump); every package releases at it, a version pin above it moves every package, the first release (no tag yet) keeps the highest manifest version, and `skip` in `.hoist/release.toml` is refused (exit 3).

Per target:

```toml
[deploy]
provider = "cloudflare-pages"     # cloudflare-pages | cloudflare-workers
project = "keelstack-landing"
dir = "dist"
domain = ""                       # optional custom domain
environment = ""                  # GitHub environment holding the deploy secrets (secret_scope = "environment", §8.6)
on = "push"                       # push (main) | release

[publish]
npm = { access = "public", launcher = false, build = "pnpm build" }
crates = {}
github_release = { targets = ["x86_64-unknown-linux-musl", "aarch64-apple-darwin"], bin = "tool" }
```

`[publish]` schema (strict):
- `npm`: `access = "public"` (the default; `"restricted"` exits 3 at model read, R25:
  "restricted npm packages are not supported yet: anonymous registry reads cannot see them"),
  `launcher` (bool, default `false`), `build` (string, optional): a shell command that
  `release publish` runs (`sh -c`, in the package's directory) before it packs and publishes that
  package (see §9.3 step 3).
- `crates`: an empty table; its presence means "publish to crates.io".
- `github_release`: `targets` (list of target triples) and `bin` (binary name, default: the package name).

`[publish]` is strict (unknown keys exit 3). Defaults: an npm package gets `npm = {}`
(`access` defaults to `public`, `launcher` to `false`), a crate gets `crates = {}`, and
`[package.metadata.hoist] targets` in `Cargo.toml` fills `github_release.targets`. A single-package
repo (the root is the package) puts `[publish]` in the root `hoist.toml`; in a workspace a root
`[publish]` is an error (exit 3), it belongs in the package's own `hoist.toml`. A `[release]
tag_format` must contain `{version}`. A crate without `version` is unpublished and not a package.

hull renders a per-target `hoist.toml` only where inference needs help (Pages project name,
release targets). `hoist.toml` files are seed files: splice never overwrites them.

## 6. Resources

A fixed set of typed resources. Each has a natural key, a read, a diff, a write and a verify.

| Area | Resource | Key | Write | Verify |
|---|---|---|---|---|
| github | repo settings | owner/repo | PATCH repo | settings read back |
| github | branch ruleset | name `hoist: default branch` | create/update ruleset (only this one: other rulesets, such as `hoist: secrets repo`, are never touched): target `~DEFAULT_BRANCH`, enforcement `active`, rules `deletion`, `non_fast_forward`, `required_status_checks` (and `merge_queue` when on; `merge_queue = false` writes no queue rule, and a live queue rule is then `update`), `bypass_actors` = `[]`, or with `[github] admin_bypass = true` `[{actor_id: 5, actor_type: "RepositoryRole", bypass_mode: "pull_request"}]` (the repository admin role may merge a PR past the rules, e.g. a mainfix while `main-open` fails; it never pushes directly). An update is a read-merge-write like the tag ruleset's: `apply` `GET`s the ruleset by id and `PUT`s it with the live rules (with their parameters), conditions (includes, excludes) and bypass actors kept; hoist's parts change: enforcement `active`, target `branch`, `~DEFAULT_BRANCH` added to the includes when missing, `deletion` and `non_fast_forward` added when missing, the required checks set (a live strict policy and each kept check's pinned source stay), the merge queue rule added with hoist's settings or removed as wanted (a live one keeps its settings), and the admin role added when `admin_bypass` wants it (never under `--adopt`). hoist never removes a bypass actor; a ruleset gone (404) is created, an unreadable one (403) is a usage error and nothing is written | required check is a job name in a workflow on the default branch |
| github | tag ruleset | name `hoist: tags` (`[github.tag_ruleset]`, §5) | create (`POST .../rulesets`) or update (`PUT .../rulesets/<id>`) a ruleset with target `tag`, enforcement `active`, `conditions.ref_name.include` = `refs/tags/<pattern>` per pattern, rules `creation`, `update`, `deletion` and `bypass_actors` = `[{actor_id: 15368, actor_type: "Integration", bypass_mode: "always"}]` (the GitHub Actions app, github-actions[bot]), or with `tags_bypass = "deploy_key"` `[{actor_id: null, actor_type: "DeployKey", bypass_mode: "always"}]` (GitHub's `DeployKey` actor takes no id and stands for every write deploy key of the repo; OpenAPI `repository-ruleset-bypass-actor`: "If `actor_type` is `DeployKey`, this should be null"). In `deploy_key` mode the Actions app is hoist's own earlier actor (told apart by `actor_type` `Integration` and `actor_id` 15368): a live one is `update` ("the GitHub Actions app is still listed") and the merge drops it; every other actor is the owner's and stays. In `actions` mode an app listed twice is `update` and the merge writes it once; read from the rulesets list hoist already reads (details by id, GET-only). hoist models only these parts: enforcement not `active`, a target other than `tag`, a wanted tag include missing, any exclude (it can unprotect a release tag), a missing `creation`/`update`/`deletion` rule, or the Actions app missing or not `always` are `update`. Owner-added includes, rules and bypass actors are no drift: the `ok` reason lists them ("owner-added, kept: tags …; rules …; bypass actors …", and "only by github-actions and the bypass actors the owner added" when there are extra actors). An update is a read-merge-write: `apply` `GET`s the ruleset by id, then `PUT`s it with the live includes, rules (with their parameters) and bypass actors kept, the missing wanted ones appended, the Actions app's mode set to `always`, `exclude` emptied and enforcement `active`; a ruleset gone (404) is created with `POST`; an unreadable one (403) is a usage error and nothing is written. Under `--adopt` an update that would clear live excludes is `drift` ("…; not written: an update would drop excludes `<x>` (--adopt never loosens)"). GitHub Free's 403 is `pending` with the human step `plan-limit:rulesets` like the default-branch ruleset (§6); no `[github.tag_ruleset]`: not managed; other rulesets are never touched | read back |
| github | tag deploy key | title `hoist: release tags` (only `tags_bypass = "deploy_key"`) | `apply` reads the key environment's (`tags_key_environment`, else `[release] environment`) secrets public key (a 404 or 403 is a usage error, nothing written), makes an ed25519 keypair in memory (ring; OpenSSH public line `ssh-ed25519 <base64>`, unencrypted `openssh-key-v1` private key, never printed, logged or written to disk), `POST /repos/{o}/{r}/keys` `{title: "hoist: release tags", key, read_only: false}`, then seals the private key into the environment secret `RELEASE_TAG_KEY` (written before the tag ruleset); a definitely refused seal (§8.3) `DELETE`s the key just added (id from the POST answer). A rejected write names GitHub's `message` plus each `errors[]` entry (resource, field, code, message; never the request body). A 422 whose message names a deploy key ("Deploy keys are disabled for this repository", an organization policy) is no failure: the human step `deploy-keys-policy` (`allow deploy keys for <o>/<r> (organization settings), then re-run keel up`, url `https://github.com/organizations/<o>/settings`) leaves the key and the `hoist: tags` ruleset write skipped and both items `pending` (exit 2), the other writes still apply; any other 422 stops the run (exit 1). Read GET-only: `GET /repos/{o}/{r}/keys` and `GET .../environments/<env>/secrets` (404: no environment, no secret). Key and secret both present: `ok` (no rotation; `drift` when `tags_key_environment` differs from the release environment and the release environment still holds a `RELEASE_TAG_KEY`, read with one more GET); neither: `create`; the key without its secret in the key environment (a lost secret, or `tags_key_environment` moved): `update`, a re-key: a new key is added and sealed into the key environment, then the old key and a leftover `RELEASE_TAG_KEY` of the `[release] environment` are deleted; only the secret, a read-only key or two keys of that title: `drift` naming the fix (delete the key and the secret, run `hoist apply` again), never a guess. Another write deploy key can bypass the tags too: `drift` naming it ("delete them or make them read-only"). A workflow's `secrets.RELEASE_TAG_KEY` is this item, not a user secret | key and secret listed |
| github | Actions permissions | repo | PUT default workflow permissions | read back |
| github | environment | name | create the environment with its deployment branch policies (default: the default branch; `[github.environments.<name>] branches`, §5; `[]` = none). An existing one is read GET-only: the list entry's `deployment_branch_policy` (absent: not judged; `null`: any branch; `protected_branches`; `custom_branch_policies`: then `GET .../environments/<name>/deployment-branch-policies`, unreadable: `unknown`). A wanted branch the environment lacks is `update` (reason names the missing and the extra live policies); `apply` POSTs the missing policies only when custom policies are already on (no PUT: reviewers stay), else, for an existing environment, first `GET`s it and PUTs it (`deployment_branch_policy` custom or `null`) with its `wait_timer`, `prevent_self_review` and `reviewers` carried back (a PUT resets what it omits; the release environment's resolved reviewers win; an unreadable existing environment is a usage error, nothing written), then POSTs; extra policies are never deleted. `[github.environments.<name>] tags = ["v*"]` (also for the `release` environment, so a tag-triggered publish job may use it) adds one policy `{"name": pattern, "type": "tag"}` per pattern (`custom_branch_policies` true, even with `branches = []`); the read side keeps each live policy's `type` (absent: branch), so a branch policy never satisfies a wanted tag and the reason says "tag `<p>`" for a missing one. The `release` environment is read for its policies only when it has `tags`: an existing one that lacks a wanted tag is `update` in the `release` area ("present, but tag `<p>` cannot deploy; would add the tag deployment policy"; `drift` under `managed = "external"`; any branch may deploy: no gap; unreadable: `unknown`); `apply` POSTs only the missing tag policies when custom policies are on (no PUT: its reviewers stay), else (protected branches, or a reviewer change too) PUTs it as above, then POSTs | read back |
| github | secret | name | PUT sealed secret (presence only) | listed with recent `updated_at` |
| github | variable | upper-cased name | `[github.variables] NAME = "value"`: `POST .../actions/variables` `{name,value}` when missing (`create`), `PATCH .../actions/variables/<name>` when the repository value differs (`update`: reason `live "a", want "b"`); equal is `ok`; an organization variable of the same value is `ok`, a different one is shadowed by a new repository variable (`create`). A variable a workflow reads (`vars.NAME`) with no value in hoist.toml is `pending` with the human step `variable:<NAME>` (`gh variable set <NAME> --repo <o>/<r> --body '<value>'`, or give it in hoist.toml; url `https://github.com/<o>/<r>/settings/variables/actions`); A variable read only by jobs with an `environment:` is also present when that environment exists and holds it (`GET .../environments/<env>/variables`; reason "present (environment <env>)"; an unreadable list is `unknown`), and the human step then names `gh variable set <NAME> --env <env> --repo <o>/<r> --body '<value>'`; any reading job without an environment needs the repository variable. Limits: an organization variable is not looked at for a variable read only by jobs with an `environment:` (only the environment's and the repository's lists are), and `[github.variables]` compares and writes the repository-level value only. The environment names and the repository slug in the human-step command are shell-quoted when they hold anything but letters, digits and `_-./:@%+=,`. `[github] optional_variables` shows it as an `optional_variable` item (`ok`). Read GET-only: `GET .../actions/variables` (paginated) and `GET .../actions/organization-variables` (404: none; 403: none plus a note in the reason), only when a variable is named; an unreadable repository list is `unknown`. Values are not secret and may appear in reasons | listed |
| github | app installation | app slug (Renovate, or `[github] apps`) | human step `app:<slug>` (Renovate: `https://github.com/apps/<slug>`; `[github] apps`: `https://github.com/apps/<slug>/installations/new`) | installation visible to the repo |
| cloudflare | Pages project | project name | create project (production branch = default branch) | deploy URL answers 200 after the next deploy |
| cloudflare | Workers script | script name | none (created by first deploy) | script exists after deploy |
| cloudflare | custom domain | hostname | attach to project | DNS resolves, TLS valid, 200 |
| cloudflare | API token | name `hoist:<owner>/<repo>:<purpose>` | create account-level token (Pages/Workers Write; Cloudflare cannot scope Pages to one project) | token verify endpoint ok, expiry > 30 days |
| npm | trusted publisher | package name | human step `npm-trust:<name>` (`npm trust github <name> --file <workflow> --repo <o>/<r> --env <env> --allow-publish`, `https://www.npmjs.com/package/<name>/access`) | none: a CI token cannot read it (`unknown`) |
| npm | first publish | package name | human step `first-publish:<name>` while `GET {npm}/<name>` is 404 | the registry has the package |
| crates | trusted publisher | crate name | human step `crates-trust:<name>` (`https://crates.io/crates/<name>/settings`) | none: a CI token cannot read it (`unknown`) |
| crates | first publish | crate name | human step `first-publish:<name>` while `GET {crates}/api/v1/crates/<name>` is 404 | the registry has the crate |
| release | environment | `[release] environment` | the github environment write (branch policy = default branch, `[release] reviewers` (§5) or, by default, the token's user as required reviewer; a bot token user is not made the sole approver: no reviewer and the human step `release-reviewer`); an existing environment with no required-reviewers rule, or one that lacks a configured `[release] reviewers` login, is `update` (`ok` with `reviewers = []`, which writes none and never asks for one; with `reviewers = []` an environment that still has a required reviewer is `update`, written with `reviewers: []`); the reviewer ids are resolved in the preflight (an App installation token has no user and no `reviewers`: exit 3 before any write); a 422 with GitHub's plan-limit text ("Please ensure the billing plan supports the required reviewers protection rule") is retried without a reviewer only when a fresh read shows that the environment is absent or has no required-reviewers rule (its wait timer is kept), and reports `drift` naming the missing reviewer; an environment with reviewers or that cannot be read, and any other 422 (an unknown reviewer), is a failed write (exit 1), never retried without reviewers | read back |
| release | workflow | `[release] environment` | none (`pending` "no workflow job uses environment `<env>`: add `environment: <env>` to your publish job, or run `hoist init`"; with `[release] workflow` the check is for a job of that file) | a workflow job declares `environment: <env>` |

Settings hoist does not model are never touched.

The `npm`, `crates` and `release` areas exist only when a package publishes to npm or crates.io
or has `github_release` (§4); a repo without such packages plans exactly as before. Then the
release environment joins the workflow-inferred environments once and is reported in the
`release` area only (not again under `github`); `apply` creates it with the same environment
write, plus one required reviewer: the user the token belongs to (`GET /user`; an App
installation token has none, so `apply` exits 3 and says to use a user token). The workflow file in the trust commands is `[release] workflow` when set, else the file of the first job that declares
`environment: <env>` (`release.yml` when none does). `[registry.*]` packages (§5) join the trust and first-publish items with their own workflow file. The crate `first-publish:<name>` step names `hoist release bootstrap` (§9.6) as the way to do the first publish. Registry reads are anonymous GETs (crates.io
with `User-Agent: hoist/<version> (+https://github.com/keelstackhq/hoist)`; a scoped npm name is
`@scope%2Fname`); a registry 5xx or transport error makes that package's `first_publish` item
`unknown`, never exit 3. `--area npm` and `--area crates` read only their registry; `--area
release` reads GitHub. Only `plan`, `check` and `apply` read the release model (R18): an error in
it (a pre-release version, a bad `tag_format`) exits 3 only with an explicit `--area
npm|crates|release`; with no `--area` it is one item `release/model` (`unknown`, the error as
reason) and the GitHub and Cloudflare areas proceed; `--area github|cloudflare` ignore it.
`auth check`, `import`, `secrets` and `explain`'s environment list never read it.

The ruleset diff covers enforcement (anything but `active` is an `update`), the default-branch
target, the required checks, the merge queue, the `deletion` and `non_fast_forward` rules
(reason "rules: missing `deletion`, `non_fast_forward`") and the bypass actors: with
`admin_bypass = true` a missing admin role is `update` ("bypass actors: missing the repository
admin role (pull_request)"; under `--adopt` `drift`, not written: adding a bypass loosens); any
live actor not wanted (the admin role without `admin_bypass`, a team, an app) is `drift` in both
modes ("bypass actors not wanted: …; hoist never removes one"), kept by every update. The
secrets-repo ruleset (§15) differs on purpose: any bypass actor there is drift. GitHub Free has no rulesets, classic branch
protection or merge queue for a private repo (GitHub's OpenAPI text: protected branches are
available "in public repositories with GitHub Free … and in public and private repositories with
GitHub Pro, GitHub Team, …"); a 403 whose message contains "Upgrade to GitHub Pro" or "make this
repository public" (case-insensitive) on the ruleset read or write makes the ruleset item
`pending` with the human step `plan-limit:rulesets` (no drift hoist can fix, so `check` does not exit 1 for it, but nothing protects the branch, so it exits 2, never a silent 0; `apply` never writes it; the step says branch protection is not enforced on this plan and to upgrade or make the repo public, then apply again): "NOT enforced: required checks `<c>`[, merge queue]; GitHub Free: private repos get no
rulesets, branch protection or merge queue; upgrade the plan (GitHub Pro for a personal repo,
Team for an organization) or make the repo public", plus, when the merge queue is wanted, "a
merge queue also needs an organization repo (a private one on GitHub Enterprise Cloud)".
There is no fallback to weaken to. Any other 403 stays `unknown` (read) or a failed write. A
secret is present when it is a repository
secret or an organization secret the repo can use (`GET .../actions/organization-secrets`); a
403 on the organization list counts as none and the reason says so. Environment secrets are not
checked in M1.

### 6.1 Required-check sources (plan: `docs/superpowers/plans/2026-10-28-required-check-sources.md`)

Implemented: the table form, the `GET /apps/{slug}` resolve, the pinned write and the diff; not yet: the `github-actions` resolve for verify (verify reads the live ruleset's pins, below) and `import` writing pins. A check's source is the GitHub App that posts it, written in the ruleset
as `integration_id` (the App's id; GitHub Actions is an App too). A required check named only
by its context is satisfied by any status or check run of that name, from any token. A check
whose result gates merges (an approval gate run by a GitHub App, say) must come from one source,
so the ruleset pins it.

`[github] required_checks` takes a table beside a plain string:

```toml
[github]
required_checks = [
  { context = "ci-ok", app = "github-actions" },
  { context = "risk-check", app = "keelstackhq-bosun-gate" },
  { context = "main-open", integration_id = 987654 },
  "lint",                                   # any source
]
code_owner_review = false                   # default
```

- A table has `context` and exactly one of `app` (a slug, `[a-z0-9-]+`) or `integration_id` (a
  positive integer). Any other key, both, neither, or a context listed twice is a config error
  (exit 3, naming the file and the entry).
- A string is unpinned, as today: hoist does not judge its source and a live pin on it is kept
  (a read-merge-write), so plain strings keep working unchanged. To drop a pin, remove it by hand
  in the ruleset. An inferred `ci-ok` (no `required_checks`) stays unpinned.
- `app` is resolved with `GET /apps/{slug}` (a GET, so reads stay GET-only), once per slug and
  run, by `plan`, `check`, `apply` and `import`, only when the github area is read. When any entry
  is pinned by `integration_id`, hoist would also resolve `github-actions` (not built: verify uses
  the live pin, 15368 is GitHub Actions). A private App answers
  only an authenticated request by a token that can see it. Not found (404), 401, 403 or any other
  failure is exit 3: "GitHub App `<slug>` cannot be resolved (<status>); check the slug, or for a
  private App use a token that can see it, or pin it with `integration_id`". hoist never writes a
  check unpinned because its App did not resolve. `explain` reads nothing and shows the slug or
  id.
- The write is `{context, integration_id}` in `required_status_checks`. GitHub may refuse an
  id it does not accept for the repo (to verify, plan); that is a failed write (exit 1).
- The diff compares (context, integration_id) pairs: a missing, extra or different source is an
  `update` (`drift` when `managed = "external"`) with the reason "`risk-check`: live source
  any, want app `keelstackhq-bosun-gate` (id 123456)".
- Verify (§7.4): an unpinned check, or one pinned to GitHub Actions (the id `github-actions`
  resolves to), keeps the job-name check. A check pinned to another App is not a workflow job
  name, and hoist does not see its runs: its item is `ok` with the reason "posted by App
  `<slug>` (id N); hoist does not see its runs", or "posted by App id N; …" for an entry pinned
  by `integration_id` (a slug that does not resolve already exited 3).
- Verify, as built: in `check` (§7.4) a required check whose live ruleset entry has
  an `integration_id` other than GitHub Actions (15368) is `ok` with the reason "posted by app
  <id>" and is not looked up as a workflow job (an app posts it, hoist does not see its runs).
  A check with no pin or pinned to 15368 keeps the job-name rule; `[github] statuses` still
  needs a `statuses: write` job unless the live entry is pinned to another app.
- Pin by id (`hoist check` only; `plan` and `apply` stay fail-closed): when `GET /apps/<slug>`
  fails (404, 403, a cloud proxy refusal, transport), a slug equal to `slug` in
  `.bosun/gate-app.toml` (keys `id`, `slug`) takes its `id`; `integration_id` in hoist.toml needs no
  read. A slug still unresolved does not exit 3 in `check`: the `ruleset` item is `unknown` ("pinned
  source not verified: ...") and the check's verify is `ok` ("pinned to app ...; not verified
  live"); a real mismatch of ids stays an `update` (exit 1). Any other refused read is `unknown`.
- What a pin to GitHub Actions proves: the check came from some workflow run, not from a
  personal token or another App; any workflow run counts, `GITHUB_TOKEN` included. It does not
  say which workflow: a PR that adds or edits a workflow under `.github/workflows/` still posts as
  GitHub Actions, so a gate pinned to Actions also needs workflow files to be owner-gated
  (bosun's risk-check on `.github/workflows/**`, or `code_owner_review` below).
- `hoist import` (not built) would write a live pinned check as `{ context = "…", integration_id = N }`
  (there is no read from id to slug) and an unpinned one as a string; today it writes strings, and
  `plan` after `import` stays clean because a string leaves the live source alone. A
  live ruleset that lists one context twice is an `unknown` item ("context `<c>` is required
  twice; hoist.toml lists each once") and no `required_checks` override.

`code_owner_review = true` adds a `pull_request` rule to `hoist: default branch` with
`require_code_owner_review: true`, `required_approving_review_count: 0`,
`dismiss_stale_reviews_on_push: true`, and `require_last_push_approval` and
`required_review_thread_resolution` false (GitHub needs all five). A change to a path that
CODEOWNERS covers then needs a code owner's GitHub review. Stale reviews are dismissed: otherwise
a push after the code owner's approval (to a CODEOWNERS path too) would merge on that approval.
Any `pull_request` rule also makes every change to the default branch go through a PR: hoist's
only bypass actor is the repository admin role in `pull_request` mode (it may merge a PR past the
rules, not push), so only a bypass actor added by hand can push to it directly (hoist's PUT drops
it; `--adopt` refuses that update). hoist manages the ruleset when `required_checks` or
`code_owner_review` asks for it; with no checks, the body has no `required_status_checks` rule,
and `explain` and the reasons say "code-owner review" instead of "no required checks". The wanted
`pull_request` rule is exactly the five parameters above when on, and no rule when off: a live
rule that differs (one added by hand while off, none while on, another count or flag) is an
`update` (`drift` when external), since the next write replaces the ruleset's rules. `import`
writes `code_owner_review = true` when the live ruleset's `pull_request` rule is exactly the
wanted one. Any other live `pull_request` rule (another count or flag, or no code-owner review)
cannot be written in hoist.toml: `import` prints the comment
`# live ruleset "hoist: default branch" has a pull_request rule hoist cannot express; apply replaces it`
and no override.

Its verify is local, on the checkout (CI runs it on the default branch): the first of
`.github/CODEOWNERS`, `CODEOWNERS` and `docs/CODEOWNERS` that exists (GitHub's order) has a last
rule matching `.github/workflows/ci.yml` that names at least one owner; else drift
"code_owner_review is on, but CODEOWNERS gives `.github/workflows/ci.yml` no owner". Only a GitHub
review counts: comments and signatures of other tools do not, and GitHub forbids approving one's
own PR, so a repo with one owner whose agents open PRs as that owner needs a bypass merge for
every PR touching those paths. It stays off by default for that reason.

### 6.2 R2 bucket for backups (`[cloudflare.r2]`)

```toml
[cloudflare.r2]
bucket = "app-backups"      # required; R2 bucket name rules (3–63 of [a-z0-9-], no leading/trailing -)
retention_days = 30         # required unless cors_origins is set; 1–3650: objects under `prefix` expire after this many days
prefix = "db/"              # optional (default ""): the lifecycle rule's object prefix
cors_origins = ["https://app.example.com"]  # optional: browser CORS rule (`*` or scheme://host[:port], no path)
cors_methods = ["GET", "PUT", "HEAD"]       # optional, default as shown (GET PUT POST DELETE HEAD)
cors_headers = ["content-type"]             # optional, default as shown: allowed request headers
cors_max_age = 3600                         # optional, 1–86400 seconds
```

**CORS (app bucket).** With `cors_origins` the bucket gets one CORS rule `hoist: cors`
(`GET /accounts/{a}/r2/buckets/{b}/cors`, written by `PUT` of the whole list with every other rule
kept; item kind `r2_cors`, key = bucket: `create` / `update` ("origins differ", "methods differ",
"headers differ", "maxAgeSeconds differ") / `ok`). Without `retention_days` the section is an app
bucket: no lifecycle rule and no token (`r2_bucket` and `r2_cors` only). `cors_methods`,
`cors_headers` and `cors_max_age` without `cors_origins` are exit 3.

Unknown keys are an error (exit 3). The section needs `[cloudflare] account_id` (or
`CLOUDFLARE_ACCOUNT_ID`) like every Cloudflare resource. Items, all in area `cloudflare`:

| Kind | Key | Read (GET only) | Actions | Apply |
|---|---|---|---|---|
| `r2_bucket` | `<bucket>` | `GET /accounts/{a}/r2/buckets/{bucket}` (404: missing) | `create`, `ok`, `unknown` (403) | `POST /accounts/{a}/r2/buckets` `{name}` |
| `r2_lifecycle` | `<bucket>` | `GET /accounts/{a}/r2/buckets/{bucket}/lifecycle` (`result.rules`) | `create` (no rule with id `hoist: retention`, or the bucket is missing), `update` (the rule differs: reason names the field), `ok`, `unknown` | `GET` the rules again, replace or append the rule with id `hoist: retention`, `PUT` the whole list (every other rule kept as read) |
| `r2_token` | `hoist:<owner>/<repo>:r2:<bucket>` | `GET /user/tokens`, name match | `create` (no such token), `ok` ("exists; the secret is shown only at creation"), `unknown` | mint, then deliver the credentials (below) |

The hoist rule is `{"id": "hoist: retention", "enabled": true, "conditions": {"prefix": <prefix>},
"deleteObjectsTransition": {"condition": {"type": "Age", "maxAge": retention_days × 86400}},
"abortMultipartUploadsTransition": {"condition": {"type": "Age", "maxAge": 86400}}}`
(`maxAge` is in seconds). It is equal when `enabled`, the prefix and both `maxAge`s match.

The token is a user API token (`POST /user/tokens`) with one policy: permission groups `Workers R2
Storage Bucket Item Read` and `Workers R2 Storage Bucket Item Write` (ids resolved by name in the
preflight), resource `com.cloudflare.edge.r2.bucket.<account_id>_default_<bucket>` = `*`. So it
reads and writes that bucket only. Its S3 credentials are: access key id = the token id, secret
access key = lower-case hex SHA-256 of the token value. hoist never stores them and cannot read
them back; to replace one, delete the token in the dashboard and apply again. The token has no
expiry (hoist cannot rotate it, so a silent lapse would break backups), and `apply --prune` never
revokes it (the name is not stale: its credentials live in the consumer).

Delivery. The credentials are four `NAME=value` lines: `R2_ACCESS_KEY_ID`,
`R2_SECRET_ACCESS_KEY`, `R2_BUCKET`, `R2_ENDPOINT` (`https://<account_id>.r2.cloudflarestorage.com`).
When `apply` would mint the token it needs exactly one of:
- `--secrets-to gh-env:<env>`: seal the four into GitHub environment `<env>` as secrets (the
  environment must exist; checked in the preflight).
- `--secrets-to fly:<app>`: run `fly secrets import --stage -a <app>` (program: `HOIST_FLY`, default
  `fly` on PATH) with the lines on stdin, never argv, then `fly secrets deploy -a <app>` (§17.8); `fly version` must run in the preflight.
- `--emit-secrets`: print the lines on stdout. Only when stdout is a pipe (on non-Unix builds a file cannot be told from a pipe, so `--emit-secrets` is always refused there: use `--secrets-to`) (a FIFO: a terminal and
  a redirect to a regular file are both refused, so the lines reach neither scrollback nor disk),
  never with `--json`; the report then goes to stderr so stdout holds only the lines.
Neither given (when minting), both given, a bad sink or `--emit-secrets` to a terminal or a file, or with
`--json`: exit 3 before any write; both, a bad sink and the two `--emit-secrets` refusals are
refused even when no token is minted. (`HOIST_ASSUME_TTY=1`, for tests only, makes stdout count as
a terminal.) `fly` always runs in the repo directory (`-C`), never the process's working directory. A `gh-env` sink with `--area cloudflare` still reads its own GitHub token. The lines are never written to a file. If delivery fails after the mint, the run
fails (exit 1). When nothing can hold the credentials (the first write was definitely refused, §8.3, or
`fly` did not start) hoist revokes the new token. Otherwise it keeps the token and adds the human step
`cloudflare:r2-token-kept`: after a failed `fly secrets deploy`, run that command; else check the
destination and, if a value is missing, delete the token and apply again with the same sink (while the
token exists, `apply` delivers nothing). The message names the token by its name
(`hoist:<owner>/<repo>:r2:<bucket>`), never its id (it is the access key id). If the revoke fails too, the report carries the
human step `cloudflare:revoke` (url `https://dash.cloudflare.com/profile/api-tokens`): delete the
token with that name in the dashboard. This is the one place a secret value may reach
stdout (§8.5), and only with `--emit-secrets`.

### 6.3 DNS records (`[cloudflare.dns]`)

```toml
[cloudflare.dns]
zone = "example.com"        # required: the Cloudflare zone
host = "app.example.com"    # required: the zone itself or a name under it
targets = ["203.0.113.7", "2001:db8::7"]   # A for IPv4, AAAA for IPv6; or "fly"
fly_app = "app"             # with targets = "fly": `fly ips list -a <app> --json` (default: no -a)
proxied = false             # optional; true only with targets = "fly" (see "Proxied Fly origin" below)
origin_lock_header = "X-Origin-Verify"   # with proxied = true: header Cloudflare sets on every request
origin_lock_env = "ORIGIN_LOCK"          # with proxied = true: NAME of the env var holding its value
no_mail = true              # optional: SPF `v=spf1 -all` on host, DMARC `v=DMARC1; p=reject` on _dmarc.host
```

`targets = "fly"` reads `fly ips list --json` (program `HOIST_FLY`, default `fly`; a read, so
allowed in `plan`/`check`) and takes every `Address` whose `Type` is `v4`, `shared_v4` or `v6`;
a failure makes the records `unknown` with the reason. `proxied = true` with IP `targets` is
exit 3: a proxied record breaks Let's Encrypt HTTP challenges and replaces the client IP; the only
supported proxied mode is a Fly origin (next).

**Proxied Fly origin (opt-in).** `proxied = true` needs `targets = "fly"`. The A/AAAA records from
`fly ips list` are wanted proxied (orange cloud): a DNS-only one is `drift` ("DNS only (grey cloud);
want proxied (orange cloud)", `PATCH {proxied: true}`), `create` posts `proxied: true`. HTTP-01
cannot pass the proxy, so hoist also wants the DNS-01 record Fly names: `fly certs show <host>
[-a <app>] --json` gives `DNSValidationHostname` and `DNSValidationTarget`; item
`_acme-challenge.<host> CNAME <target>`, always DNS only (`create`, `update` via `PATCH`, `ok`). If
the certificate does not exist yet or `fly` fails the item is `unknown` ("add the certificate
first: fly certs add <host>"; an owner step). Cloudflare SSL mode must be Full (strict) (not
checked). Reads add `GET /zones/{z}/dns_records?name=_acme-challenge.<host>`.

**Origin lock.** Fly cannot easily do Authenticated Origin Pulls with its own certificates, so the
lock is a shared secret header: `origin_lock_header` + `origin_lock_env` (both or neither; both need
`proxied = true`; the header is letters, digits and `-`; the env var name is a name, never the
value) make hoist own one Transform Rule (`description` `hoist: origin lock`, phase
`http_request_late_transform`, action `rewrite`, expression `(http.host eq "<host>")`, header
`set`) via `GET`/`PUT /zones/{z}/rulesets/phases/http_request_late_transform/entrypoint` (the
other rules are kept). Item kind `dns_record`, key `origin-lock <host>`: `ok`; `create`/`update`
with the differences named (`disabled`, `expression differs`, `header X is not set`, `header X value
differs`, never a value); `pending` plus human step `dns-origin-lock:<host>` when the rule must be
written but the env var is empty (run `hoist apply` under `sops exec-env`, D-secrets flow: the
value lives in sops, hoist reads it from the environment only). With the env var unset and the
rule present and equal otherwise, the item is `ok` ("value not compared"). The value is never in
an item, step, error or log. The app (any platform) reads the same header name and value from its
own env and refuses requests without it, e.g. `ORIGIN_LOCK_HEADER` / `ORIGIN_LOCK_VALUE`.
The token needs `Zone > Transform Rules > Edit` in addition.

Reads: `GET /zones?name=<zone>` (zone id), then `GET /zones/{z}/dns_records?name=<host>` and, with
`no_mail`, `?name=_dmarc.<host>`. Items, kind `dns_record`, key `<name> <TYPE> <content>`:

| Live | Action | Apply |
|---|---|---|
| no record with that name, type and content | `create` | `POST /zones/{z}/dns_records` `{type, name, content, ttl: 1, proxied: false}` (TXT: no `proxied`) |
| the record, `proxied: false` | `ok` | — |
| the record, `proxied: true` | `drift` ("proxied (orange cloud); want DNS only") | `PATCH /zones/{z}/dns_records/{id}` `{proxied: false}` |
| an A/AAAA at host whose content is not a target | `drift` ("not a target; pass --prune to delete") | only with `apply --prune`: `DELETE` it, and the confirm prompt names each one. Without `--prune` it stays `drift`, unwritten. `--adopt` never deletes (`--adopt` with `--prune` is exit 3) |
| a TXT at host starting `v=spf1` / at `_dmarc.host` starting `v=DMARC1` with other content | `update` | `PATCH` its content |
| a CNAME at host | `drift` plus human step `dns-cname:<host>` (delete it by hand) | nothing |

Details beyond the table: `fly_app` without `targets = "fly"`, an empty `targets` list or any
other `targets` string is exit 3, as is a `fly_app` that is not an app name (the `fly:<app>` rule). `fly` runs in the repo directory (`-C`) and
without `CLOUDFLARE_API_TOKEN`, `GITHUB_TOKEN` and `GH_TOKEN` in its environment. IPv6 contents compare as addresses, TXT contents without their
surrounding quotes. Only the first SPF (DMARC) record at the name is updated; a second one is
`drift` (no write). While a CNAME sits at the host the address items are `pending`
("blocked by the CNAME at <host>; delete it first"), not written, and kept in a failed or
declined `apply`'s report. `[cloudflare] managed =
"external"` turns every `create`/`update` into `drift` and writes nothing. With `targets = "fly"`
and a failing `fly`, one item `<host> A/AAAA` is `unknown` (the `no_mail` records are still
read). `plan` stays exit 0; `check` and `apply` exit 2 when only the `dns:` human steps remain.

`check` exits 1 on any `create`, `update` or `drift`. Unlike other drift, `apply` writes the
`dns_record` drift above (except the CNAME). Without a Cloudflare token, or when the zone cannot
be read (403/404), each wanted record is `unknown` and one human step per record
`dns:<name> <TYPE> <content>` titled "in zone <zone> add <TYPE> <name> <content>, DNS only (grey cloud),
TTL auto" (url `https://dash.cloudflare.com/`), so the exit code is 2; the plan still runs for
the other areas.

The deploy token and `auth check` list the extra needs: `Zone Read` and `DNS Write` on the zone
for `[cloudflare.dns]`, `Workers R2 Storage Write` and `API Tokens Write` for `[cloudflare.r2]`.
`auth check` probes `GET /zones?name=<zone>` (ok only when the result names the zone: a token
without access to it gets an empty result, reported as "zone not visible to this token") and, for
`[cloudflare.r2]`, `GET /accounts/<a>/r2/buckets` and `GET /user/tokens` (GET only).

## 7. Provisioning

### 7.1 Plan

1. Build the repo model (§4) and merge `hoist.toml` overrides.
2. Read the live state of every resource in the selected areas. Reads run in parallel per area,
   respect `Retry-After` and rate-limit headers (§7.7), and never write.
3. Diff per resource: `create`, `update` (with field-level before/after, secrets as
   `present/missing`), `ok`, `drift` (live differs from desired and the area is external),
   `pending` (human step), `unknown` (no permission to read; reason quotes the API message).
   A rejected token (401) on any read, or a 404 on the repo itself (the token cannot see it),
   is an error (exit 3), never `unknown`: a dead token must not read as in sync. The Cloudflare
   account id is required only when the Cloudflare area is read; `explain` (offline) shows a
   missing one as the `unknown` item `cloudflare/account_id` and exits 0.
4. Deletes appear only with `--prune`, and only for resources hoist would itself create (by key
   prefix `hoist:` or by being in the model). The live deploy token is the newest
   `hoist:<owner>/<repo>:deploy` token issued at or before the `updated_at` of the GitHub secret
   `CLOUDFLARE_API_TOKEN`; `plan` and `check` report that one, and `--prune` never revokes it nor
   a deploy token issued after the secret was written (an orphan of a failed mint; `hoist secrets
   rotate` revokes those). A single deploy token without dates counts as live. When the live
   token cannot be told apart (no `updated_at`, a missing `issued_on`, no deploy token issued
   before the secret was written, two candidates with the same `issued_on`, or the newest
   candidate within 60 s of `updated_at` while another candidate exists, which allows for clock
   skew between Cloudflare and GitHub), `--prune` revokes nothing and the `api_token` item is
   `pending` with the human step `rotate:CLOUDFLARE_API_TOKEN` naming the token ids.

### 7.2 Apply

1. Preflight before the first write (fine-grained GitHub tokens cannot list their own write
   permissions): GitHub writes need `permissions.admin: true` in `GET /repos/{o}/{r}` (else exit 3,
   "the token needs admin on <o>/<r> (Administration: write)"). A GitHub App installation token
   (`ghs_…`, e.g. from `actions/create-github-app-token`; no PAT) reads the repo without
   `permissions`: then the repo must be listed by `GET /installation/repositories` (owner/name
   compared without case; else exit 3), and a permission the App lacks shows as a failed write
   (exit 1). No write-free check of the App's permissions exists for its token: `GET
   /repos/{o}/{r}/installation` (which lists them) needs a JWT signed with the App's private key
   (GitHub's OpenAPI description), and hoist never holds that key. Cloudflare writes need an account
   id and a token that `GET /user/tokens/verify` reports `active` (else exit 3). When a deploy
   token is to be minted, the Cloudflare permission groups are resolved here too (a GET), so a
   failure there exits 3 with nothing written. With no changes, apply writes nothing and reports
   the `check` result.
2. Confirmation prompt unless `--yes`: on a terminal the change list goes to stderr and `y`/`yes`
   continues; any other answer writes nothing and reports every change as `not applied:
   declined` (exit 1). Without a terminal and without `--yes`, exit 3 ("use --yes in
   non-interactive runs"). CI passes `--yes`.
3. Writes run in dependency order (token → secret → environment → ruleset; project → domain;
   with `secret_scope = "environment"` environments come first, since secrets are kept in them).
   Each write is idempotent. On a failure, hoist stops and exits 1; the report lists each change
   as `applied`, `failed: <error>` or `not attempted`, plus the plan's other items (pending,
   unknown, ok). Re-running continues where it stopped. A ruleset write refused by the plan
   (GitHub Free, §6) does not stop the run: its item is `pending` with the §6 reason and the
   human step `plan-limit:rulesets` (a plan limit is not drift hoist can fix), the other writes
   run, and the exit code is 2 unless another item fails (1).
4. After the writes, apply re-reads the live state and runs the `check` logic (§7.4); that is the
   final report (`command: "apply"`). If that re-read or check fails after writes, the report
   lists the applied changes plus a `post_apply_check` item with the error (exit 1); exit 3
   is only for errors before the first write. A `create`/`update` still present is exit 1. Human steps
   (apps, user secrets, rotation, a domain whose zone is not on the account) make it exit 2
   when nothing failed.

### 7.3 Human steps

A step no API can perform (installing a GitHub App, buying or delegating a domain, a registry
action without an API) is a `pending` item with a title, a URL and a check. A trusted publisher
is the exception: no check can read it with a CI token, so its item is `unknown` ("registered by
a person; hoist cannot read it with a CI token") and its human step stays listed without holding
`check` at exit 2 (R6); a missing publisher shows at publish time. A first publish (the
registry does not have the package yet) is `pending` with the step `first-publish:<name>`. `apply` exits 2 while
any step is pending; the next `plan`, `apply` or `check` re-runs the check and marks it done.
Steps never block unrelated writes. A repository variable a workflow reads and nothing sets is
such a step (`variable:<NAME>`, §6): its title carries the exact `gh variable set` command.

### 7.4 Verification

Each resource has a behaviour check (table in §6). Only resources that exist are verified: while
a Pages project does not exist yet, it and its domain are planned (`create`) and not probed.
An existing Pages project or an attached domain whose URL answers 404 is a failed verification
(exit 1) with the reason "no deployment answers yet". A Pages project or domain that `apply`
created in the same run is not probed: it is `ok` with the reason "created in this run; verified
by `hoist check` after the first deploy". Verification failures are drift (exit 1)
with a reason that says what to fix (for example "required check `ci-ok` is not the name of any
job in `.github/workflows/*.yml` on `main`").

### 7.5 Import

`hoist import` reads the live state, compares it with the inferred model and prints the
`hoist.toml` overrides that would make `plan` show no changes; `--write` writes them. Unknown live
settings are listed as comments, not imported.

Imported keys: `[github] visibility` (only when already set), `allow_auto_merge`,
`delete_branch_on_merge`, `actions_permissions`, `required_checks` and `merge_queue` (from the
live `hoist: default branch` ruleset; `merge_queue` only when that ruleset has required checks),
and per Pages target `[deploy] project` when the inferred project is missing and exactly one live
Pages project name starts with the target name. Other live rulesets become comments
(`# live ruleset "<name>" is not managed by hoist`) in the printed text; `--write` does not write
them. A field whose live read is unknown or forbidden gives an `unknown` item with the read's
reason and no override. Items have kind `override`, key `<file>:<table>.<key>` and the TOML line
as reason; action `drift` without `--write`, `create` (key added) or `update` (key replaced) with
it. In table mode without `--write` the TOML text follows the table; `--json` prints only the
object. `--write` edits with `toml_edit`: a missing file is created, a key with a different value
is replaced in place keeping its comments, equal values leave the file byte-identical, and every
write goes through a temp file plus rename in the same directory; every file is rendered before
any is replaced (a failure writes nothing), permissions are kept and a symlinked `hoist.toml` is
refused. A `hoist: default branch` ruleset that is not `active` or does not target the default
branch gives a comment item (`# live ruleset "hoist: default branch" enforcement "<x>" is not
importable; apply sets "active"`, likewise `target "<include>" ... apply sets
"~DEFAULT_BRANCH"`), since neither has a `hoist.toml` key; it does not change the exit code. Exit codes: `0` nothing to import or a
successful `--write`, `1` overrides exist and `--write` was not given, `3` config, auth or API
error. GET requests only. `--area github|cloudflare` (repeatable) limits the reads like `plan`:
without the `cloudflare` area import makes no Cloudflare reads and needs no Cloudflare token or
account id; without `github` it needs no GitHub token.

### 7.6 Adopt

`hoist apply --adopt` sets up an existing repo without removing or loosening anything (bosun's
zero-touch onboarding, mode `adopt`). After the live read, a live setting stricter than the
desired one becomes the desired value, so `plan`'s diff, the writes and the final check agree;
its item says "kept stricter live setting: …" and is `ok` (exit 0) when nothing else differs:
- live required checks of `hoist: default branch` beyond the wanted ones are kept (the write
  is the union; a kept check is not verified as a workflow job name), and so is a live merge
  queue;
- read-only workflow permissions are kept when `hoist.toml` asks for write;
- a visibility more private than `hoist.toml` asks for is kept (private < internal < public).

Environments are only ever created, never rewritten (as without `--adopt`): a missing branch policy on an existing environment is `drift` ("not written"). hoist's
`hoist: default branch` update is a read-merge-write (§6) that keeps other rule types, a strict
status-check policy, pinned check sources, live merge queue settings, extra includes, excludes
and every bypass actor; only a live target other than branches would be lost, so then the
ruleset is `drift` (exit 1, "an update would drop a target other than branches") and nothing is
written for it. A missing admin role with `admin_bypass = true` is `drift` under `--adopt`
(adding a bypass loosens; nothing is written for it), and an unwanted live bypass actor is
`drift` with or without `--adopt` (never removed). The `hoist: tags` update keeps
every owner addition (read-merge-write, §6) but clears excludes, so under `--adopt` an update of
a tag ruleset with excludes is `drift` too. A missing `CLOUDFLARE_API_TOKEN` is minted only when no
`hoist:<owner>/<repo>:deploy` token exists; otherwise it is `pending` with the step
`rotate:CLOUDFLARE_API_TOKEN` (`hoist secrets rotate` mints it and revokes the older ones), since
adopt revokes nothing and a second token would leave the live one unclear. An existing Pages project whose production branch differs is `drift`
("not written"): adopting does not change what a site deploys. `allow_auto_merge` and
`delete_branch_on_merge` are written as `hoist.toml` asks: they are not protections, and bosun
needs auto-merge on an adopted repo.
`[github] immutable_releases` (opt-in, no default) is the `repo_setting` item `immutable_releases`: read
with `GET /repos/{o}/{r}/immutable-releases` (`enabled`; 404 is off only when the repo read shows `permissions.admin: true`, else `unknown`; 403 `unknown`), only when the
key is set; drift is `update`; `apply` writes `PUT` (true) or `DELETE` (false) on that path. `import`
does not print it.
`--adopt` with `--prune` is a usage error (exit 3). `hoist plan --adopt` and `hoist check --adopt`
show and check the same view, GET-only.

### 7.7 Retries

Every `GET`, `PUT`, `PATCH` and `DELETE` gets up to 3 attempts in total after a transport error, a 502, 503
or 504 (0.5 s, then 1 s apart) or a rate limit (429, or 403 with `Retry-After` or `x-ratelimit-remaining: 0`).
`POST` is never retried. A rate-limited call waits for `Retry-After`, else until `x-ratelimit-reset`, else 1 s.
A wait of more than 60 s is not slept: the call fails at once and names the time to try again (RFC 3339).
`HOIST_MAX_SLEEP_MS` caps every sleep. When an attempt without a clear answer (transport error, 502, 503,
504) is followed by a 4xx, the call fails with that 4xx but still counts as ambiguous (§8.3): the first
attempt may have taken effect.
Two such answers mean done: a 404 to the retried `DELETE` of a DNS record, a release asset, an environment
policy or the crates.io publish token, and a 401 to the retried revoke of that token.

## 8. Auth and secrets

### 8.1 Local credentials

- GitHub: `GITHUB_TOKEN` or `GH_TOKEN`, else `gh auth token` if `gh` is installed (run with exactly the arguments `auth token`; the token is
  read from its stdout, never an argument, and never printed; a failing or empty `gh` counts as no
  token; `auth check` reports the source `gh auth token`), else exit 3 with
  the needed fine-grained permissions. An App installation token works the same way for `apply` and `secrets
  set|rotate` (the App needs Administration, Secrets, Variables, Environments and Actions: write; §7.2).
  GitHub's OpenAPI description (github/rest-api-description, read 2026-11-03) makes `permissions`
  optional on `GET /repos/{o}/{r}` (schema `full-repository`), and its example for `GET
  /installation/repositories` has none; not verified with a live call. hoist handles both: an
  App token with `admin: true` passes that check, and any other answer takes the installation
  route.
  Actions' own `GITHUB_TOKEN` is an installation token too: it passes that preflight and then
  fails its writes. With an App token, `[github] apps` read as `unknown` (`/user/installations`
  needs a user token). Reads (`plan`, `check`, `import`, `auth check`) use
  Administration, Secrets, Variables, Environments, Actions, Metadata: read (Variables only when a
  variable is named; `auth check` then probes `github:variables:read`). `apply` and `secrets` writes use
  Administration, Secrets, Variables, Environments, Actions: write and Contents: read; M2 checks only
  `permissions.admin` on the repo before writing (§7.2), since fine-grained tokens cannot list
  their own permissions.
- `hoist auth check` exits 3 only without a GitHub token. A missing Cloudflare token (when the
  repo has a deploy target) or account id is an `unknown` item and the GitHub probes still run;
  a probe that gets a 401 turns that service's `token` item `unknown` ("token rejected (401)").
- Cloudflare: `CLOUDFLARE_API_TOKEN` or a hidden prompt. For token minting it needs the
  "API Tokens: Edit" permission; it is used only locally.
- npm, crates.io: only to register trusted publishers, when an API exists for it (§13).

### 8.2 Minted CI credentials

hoist creates the Cloudflare token CI uses, scoped to the account (Cloudflare cannot scope a Pages
permission to one project; §13), named `hoist:<owner>/<repo>:deploy`, and stores it as the GitHub secret the
workflows reference (`CLOUDFLARE_API_TOKEN`, plus `CLOUDFLARE_ACCOUNT_ID`). The name is the key;
no id is stored anywhere.

`hoist secrets set NAME` takes the value from `--from-file <path>` (one trailing newline trimmed; wins over env and prompt; refused for hoist's own credential names), else env `NAME`, else a hidden prompt on a terminal (one line: a value starting `-----BEGIN` is refused with exit 3, nothing stored; use `NAME="$(cat f.pem)"` or `--from-file`), else
exits 3; there is no value flag. Nothing typed after `NAME` is accepted or echoed: extra
arguments exit 3 with a fixed message, and an invalid name shows only the text before a `=`
(`NAME=VALUE`). `NAME` must match `^[A-Z_][A-Z0-9_]*$` and not start with
`GITHUB_` (exit 3 before any request). It needs admin on the repo (same preflight as `apply`),
seals the value and PUTs the secret (the value is read last, just before the PUT; item source is
`env NAME` or `prompt`). `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID` and `GH_TOKEN` are also
hoist's own credentials, so their env var is never sealed: they take the value only from the
terminal prompt, and without a terminal exit 3 before any request (for `CLOUDFLARE_API_TOKEN` the
message adds that `hoist apply` can mint a scoped deploy token); a failed PUT exits 1 with item reason `failed: <error>`.

### 8.3 Rotation and expiry

`hoist secrets rotate` mints a new token, replaces the GitHub secret, verifies the new token with
Cloudflare's token verify endpoint, then revokes the old token. (Deploy checks need a deploy run,
which M4's workflows provide.) `check` flags minted tokens that expire within 30 days.

Only `CLOUDFLARE_API_TOKEN` is rotatable (no name means all rotatable; another name exits 3). Before
any write, rotate runs `apply`'s GitHub-admin and Cloudflare preflights, requires hoist-managed
Cloudflare with a deploy target and an account id, and requires a readable token list; otherwise it
exits 3. The old ids are every `hoist:<owner>/<repo>:deploy` token in that pre-mint list. The
Cloudflare permission groups are resolved (a GET) before the mint, so a 403 there exits 3 with
nothing written. Order: mint, verify the new value (`GET /user/tokens/verify` with the new token),
seal it into the secret, revoke the old ids. Verification tries up to 3 times about 1 s apart
(capped by `HOIST_MAX_SLEEP_MS`) while the new token is not active or answers 401. After the first
write failures exit 1: a failed mint writes nothing else; a failed verify or a refused seal revokes the new
token and leaves the old secret untouched (an unclear or partial seal: below); a failed revocation (old token, or the new one during
cleanup) is an item naming the token id, never a value, plus the human step "revoke Cloudflare token
<id> in the dashboard". Items: `github/secret/CLOUDFLARE_API_TOKEN` (`ok`, "rotated"; `update`, "failed: ..." when
not rotated) and one `cloudflare/api_token/hoist:<owner>/<repo>:deploy` item per revoked or
failed token, keyed by name like `plan`'s item, with the id in the reason (`ok`, "revoked token
<id>", or `update`, "failed: revoking token <id>: ..."). A transport error on the mint says the
token may exist and that the secret still holds the previous token; run rotate again.

**A credential that may be in use is never revoked.** This holds for every sink (this rotation, the
deploy token of `apply`, §6.2, §17.8, the tag deploy key). A write is *definitely refused* only on a 4xx; a
transport error or timeout, a 5xx, any other status, or a 2xx with an unreadable body is *ambiguous*: the
value may be stored. The new credential is taken back only when its first write was definitely refused and
nothing was written before it. After an ambiguous write, or when some of several environments took the
value, the new credential and the old ones stay, and the message (here also the human step
`partial:CLOUDFLARE_API_TOKEN`) names the new id, where it is or may be stored, and the rerun: `hoist secrets
rotate`, which mints a fresh token and, once that is stored everywhere, revokes the kept one and the older
ones. A tag deploy key kept this way is named by id: `hoist apply` re-keys if the secret is missing; with an
older key of the same title the message says which key to delete by hand. An ambiguous `POST` of that key
says a write key of that title may exist. `apply` tries to revoke every replaced deploy token and names
each one that failed.

### 8.4 Drift check in CI

The default `GITHUB_TOKEN` cannot read rulesets or the secret list. `drift.yml` uses a read-only
fine-grained token in the secret `HOIST_READ_TOKEN` (hoist can create the secret; the token itself
is a human step). Without it, `check` still runs and reports those resources as `unknown`. A
keelstack GitHub App would remove this token (v2).

### 8.5 Never leaking

- Secret values come only from environment variables or a hidden prompt, never from argv.
- Values are sealed with the repo public key (libsodium sealed box, as GitHub requires) and
  zeroised after use.
- One HTTP layer redacts `Authorization` headers and never logs bodies of secret endpoints.
- Plans and JSON show only `present`, `missing` or `updated <date>`.
- Tests inject a canary secret and assert it never appears in stdout, stderr, JSON or logs (§11).

### 8.6 Secret scope

`[github] secret_scope = "environment"` (default `"repo"`, today's behaviour) keeps secrets out of
the repository: hull renders it for new repos and bosun's provision workflow sets it for adopted
ones. Then:
- Each secret the workflows read belongs to the environments of the jobs that read it (a
  workflow-level `env:` reaches every job of its file): hull's deploy job in `prod`, its
  preview-deploy job in `preview`, release jobs in `release`. hoist creates those environments
  (inferred from the jobs, deployment branch: the default branch only).
- `[deploy] environment = "<env>"` of a Pages or Workers target (§5) puts the secrets hoist
  writes for it (the minted `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`) in that
  environment, even when no workflow job reads them yet (source `<dir>/hoist.toml:deploy.environment`);
  the environment is created like the others (default branch only). `[deploy] environment` without `[github] secret_scope = "environment"` is a config error (exit 3, naming the key and the target's hoist.toml). Jobs that do read them add their
  own environments: the homes are the union.
- A reference is `secrets.X`, `secrets['X']` or `secrets["X"]` anywhere inside a `${{ … }}`, in
  any case (`Secrets.x` is `X`: GitHub secret names are case-insensitive). Any other `secrets` use
  in an expression (`toJSON(secrets)`, `secrets[matrix.n]`, `secrets[format(…)]`) names no secret:
  it is `drift` (kind `secret_reference`, "unresolvable secret reference in <file>:<job>"). A job that calls a reusable
  workflow of this repo (`uses: ./.github/workflows/…`) adds nothing itself: the called file's
  own jobs, with their environments, are scanned like any other. A job that passes `secrets:
  inherit` to a workflow in another repository is `drift` (kind `workflow_call`): hoist cannot see
  which secrets it reads, and this scope passes no repository secrets.
- A job that reads a secret with no `environment:` cannot get it: that secret is `drift`
  ("read by <file>:<job> with no `environment:`"), and nothing is written for it.
- A secret counts as present only when every one of its environments holds it (`GET
  /repos/{o}/{r}/environments/{env}/secrets`; a missing environment holds none, an unreadable
  one makes the secrets `unknown` and the deploy token's date unknown, so `--prune` revokes
  nothing). The `updated_at` in its first environment drives the deploy-token checks (§7.1).
  `plan` never reports it `ok` while one of them lacks it.
- What hoist writes (the minted `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`) is sealed into
  every one of its environments; `hoist secrets set NAME` does the same (value from env `NAME`,
  never argv) and refuses (exit 3) a secret that no job with an environment reads. A secret hoist
  cannot produce (`SPLICE_BOT_TOKEN`, in `splice-bot`) is a human step naming that command.
- A repository copy of such a secret is a `pending` item with the human step
  `repo-secret:<NAME>` to delete it; hoist never deletes it.
- Environments are written before the secrets kept in them (§7.2). When the release environment
  holds one of the secrets, `--area github` makes it too.
- A seal that fails after some environments took the new deploy token keeps that token (and the
  old ones): the run fails (exit 1) naming the environments written, and a rerun of `apply` (or
  `secrets rotate`) finishes. When the environments' `updated_at` differ by more than a minute,
  the live token is unclear and `--prune` revokes nothing.
- Every environment hoist creates deploys from the default branch only, the preview one too:
  hull's preview-deploy runs on `workflow_run`, which runs on the default branch.

## 9. Releasing

### 9.1 Change detection

Conventional commits since the package's last tag (the org already uses `feat:`, `fix:`, `ci:`,
`docs:`, `chore:`). A commit counts for every package whose files it touches; internal dependents
of a bumped package get a patch bump. `fix` → patch, `feat` → minor, `!` or `BREAKING CHANGE:` →
major; below 1.0.0 a breaking change bumps minor. `docs`, `ci`, `chore`, `test` alone release
nothing. `.hoist/release.toml` may pin a version or skip a package for the next release.

Changesets mode (`.changeset/config.json` exists; changesets spec §3, §5): bumps come from
`.changeset/*.md` instead of commits, dependents and `fixed`/`linked` groups follow changesets'
rules (no always-patch, no 0.x rule), pins and skips still apply; `prepare` uses the same plan.
`release plan` always adds item `release/source` (`ok`): key `commits` by default (reason
`commits: conventional commits since each tag`), key `changesets` in changesets mode (reason
`changesets: <ids>`).

### 9.2 Release PR

On every push to the default branch, `hoist release prepare` opens or updates one PR (branch
`hoist/release`, title `release: <name>@<version>, …` in dependency order). The flow:

1. Preflight, exit 3: a clean working tree (no untracked files), HEAD on the default branch, a
   GitHub token, not a shallow clone (and no missing tags, §9.1). The plan, every file edit and
   `GET /repos/{o}/{r}/pulls?head=<o>:hoist/release&state=open` also happen before any write, so
   an editor error or an unreadable PR list is exit 3 with nothing written.
   R24: the default branch is `origin/HEAD`; when the checkout has none (actions/checkout),
   it is `default_branch` from `GET /repos/{o}/{r}`, read before any write (`release plan`
   keeps the local fallback `main`).
   **PR token.** The PR requests (list, create, update, close) use, in order: `HOIST_RELEASE_TOKEN`;
   an installation token of a GitHub App minted from `HOIST_RELEASE_APP_ID` and
   `HOIST_RELEASE_APP_KEY` (PEM; `GET /repos/{o}/{r}/installation`, then `POST
   /app/installations/{id}/access_tokens` limited to this repo with `contents` and
   `pull_requests` write; the token is never printed and is revoked with `DELETE /installation/token` once the PR calls are done, a failed revoke ignored); else the ordinary token. In Actions
   (`GITHUB_ACTIONS=true`) the ordinary token is `GITHUB_TOKEN`, which starts no workflows, so a
   PR opened or updated with it runs no checks: the run still opens it, adds the human step
   `release-token` (create the secret `HOIST_RELEASE_TOKEN`, or the two App secrets, and pass
   them to the job) and exits 2. When a release token (`HOIST_RELEASE_TOKEN` or the minted installation token) is in use, the branch push uses it too, so the push fires `synchronize` and the required check reports: git gets it only through its environment (`GIT_CONFIG_COUNT` and `GIT_CONFIG_KEY_n`/`GIT_CONFIG_VALUE_n`, appended after any already set: an empty `http.<server>/.extraheader` (`<server>` is `GITHUB_SERVER_URL` when it is an `https://` URL, so GitHub Enterprise Server works, else `https://github.com`) to reset the one `actions/checkout` persists, then `AUTHORIZATION: basic base64(x-access-token:<token>)`), never argv; the push's stdout and stderr are redacted (the header value and its credential word), so a `GIT_TRACE_CURL` trace shows no token. Without one, the push uses the checkout's credentials, as before.
2. Nothing releasable: an open release PR is closed (`PATCH … {"state":"closed"}`) and the remote
   branch deleted (`git push origin --delete refs/heads/hoist/release`). A branch that is already
   gone counts as deleted: `git ls-remote --exit-code origin refs/heads/hoist/release` exit 2
   skips the delete, and a delete rejected with "remote ref does not exist" / "non-existent ref"
   is success. Item `release/pr` is `ok`, exit 0.
3. Otherwise: `git checkout -B hoist/release`; write the edits (versions; internal dependents'
   requirements: npm `^<new>` unless the spec is `workspace:`, Cargo the exact new version in the
   dependent's `Cargo.toml` and, for `workspace = true` deps, in the root
   `[workspace.dependencies]`; `CHANGELOG.md` per package). Changesets mode (changesets spec
   §5.2, §8): only the ranges the plan rewrites change, keeping their operator, also dev ranges
   of packages that do not release; CHANGELOG blocks are `### Major|Minor|Patch Changes` with
   `- <sha>: <summary>` lines and `- Updated dependencies [<sha>]` (none when `changelog` is
   false), a `## Unreleased` body moves under the new heading; every changeset whose packages
   all release (empty ones too) is deleted in the release commit, and the body lists them under
   `## Changesets`. Then `pnpm install --lockfile-only` when an
   npm package changed and `cargo update -w` when a crate changed (their stdout goes to stderr);
   `git commit -m "release: <list>"` (identity `github-actions[bot]` when the checkout has none);
   `git push --force origin HEAD:refs/heads/hoist/release` (the branch belongs to hoist and is rebuilt from the
   default branch each time; with a release token git gets it through its environment as above, else it uses the checkout's credentials; never a token in argv); check
   out the default branch again. R27: when the remote `hoist/release` exists
   (`git ls-remote --exit-code`) and, after `git fetch origin refs/heads/hoist/release`, its tree
   equals the new commit's tree, the push is skipped and `release/step/push` is `ok`
   "unchanged" (the success report carries the `push` step item).
   An inherited Cargo version (`version.workspace = true`) is bumped in the root
   `[workspace.package] version` only when every workspace member inheriting it, published or
   not, gets the same new version; otherwise exit 3 before any write, naming the crates (R15,
   R16).
4. `POST /repos/{o}/{r}/pulls` (base = default branch) or `PATCH /pulls/{n}` with the new title and
   body. The body lists each package `from → to` with its tag, the changelog entries and the tags
   `publish` will create. Items: `release/version/<name>` per released package (`update`, "in
   release PR #n") and `release/pr/hoist/release` (`create` or `update`). Exit 0.
5. A failure after the first write is exit 1. The report has one `release/step` item per step
   (`branch`, `files`, `lockfiles`, `commit`, `push`: `ok` with what was done, `update` "failed:
   <error>", or "not attempted"), `release/step/restore` (the default branch is checked out again
   with `-f` and files hoist created are removed; `unknown` if that fails) and `release/pr`
   ("not attempted" or "failed: <error>").

Awaiting publish (R26): a package whose manifest version is above its last tag and has no tag
of its own (the release PR was merged, `release publish` has not tagged it yet) gets no bump:
`release plan` shows it `pending` "awaiting publish of <version>", `prepare` proposes nothing for
it (so a run before publish does not bump it twice) and closes the PR when nothing else
releases. Its dependents are not bumped for it. A launcher awaits with its crate. With
`versioning = "fixed"` nothing releases while any package awaits publish.

PRs opened or pushed with the default `GITHUB_TOKEN` do not trigger workflows; pass a token that
can (`GH_TOKEN`, and the same token to `actions/checkout`) for the release PR to run checks.

### 9.3 Publish

When the release PR is merged, `hoist release publish` runs in the `release` environment, in
dependency order, each step skipped if already done (re-runs are safe). A package is pending when
no local tag for its manifest version exists on an earlier commit (`git tag --list` minus
`git tag --points-at HEAD`): a tag on HEAD is this release's own, so a re-run re-checks every
step of that package instead of skipping it. With nothing pending the report is one
`release/publish/pending` item, `ok`, exit 0. Per pending package:

1. tag: `GET /repos/{o}/{r}/git/ref/tags/<tag>`; at `GITHUB_SHA` it is done, at another commit
   the run stops ("tag exists at another commit", exit 1), else `POST /git/refs` creates a
   lightweight tag on `GITHUB_SHA` (no `git push`). An annotated tag (`object.type == "tag"`) is
   peeled with `GET /git/tags/<sha>` and its `object.sha` is the commit compared, in the step and in
   verification;
2. GitHub Release: `GET /releases/tags/<tag>`; published with every asset matching is done.
   Otherwise reuse the draft for the tag from `GET /releases?per_page=100&page=N` (paging stops
   at the first matching draft or a short page) or create one (`POST /releases`, `draft: true`, `name` = the tag,
   body = the package's `CHANGELOG.md` section `## <version> (` or a bare `## <version>` line
   up to the next `## `, else
   "Release <tag>."), upload the missing assets and then `SHA256SUMS` (lines `<hex>  <file>`) to
   `{HOIST_GITHUB_UPLOADS}/repos/{o}/{r}/releases/{id}/assets?name=<file>` as
   `application/octet-stream`, then `PATCH /releases/{id} {"draft": false}`. R20: an existing
   asset counts only when `state == "uploaded"` and its `digest` (`sha256:<hex>`, else its `size`)
   matches the local file; a draft's stale asset is deleted
   (`DELETE /releases/assets/{id}`) and uploaded again, a 422 (`already_exists`) on upload re-lists
   `GET /releases/{id}/assets` and applies the same check, and a published release with a missing
   or mismatched asset gets no write: exit 1 "published release <tag> lacks/mismatches <asset>;
   releases are immutable — release a new version". Assets are
   `<assets>/<bin>-<target>` (`.exe` for `*-windows-*`) per `github_release` target, `bin`
   defaulting to the package name; a package without targets gets a release without assets and
   without `SHA256SUMS`. A missing file (or no `--assets` when one is needed) is exit 3 before any
   request; `--dry-run` without `--assets` (release.yml `detect`, before any build) reads no
   binary: the release item is `create` "would create a draft, upload N assets (+ SHA256SUMS; not
   built yet, so not checked: publish needs `--assets DIR`), then publish it" and a launcher's
   platform steps are planned without their binaries (exit 0, as any dry run);
3. npm (packages with `[publish] npm`): `GET {npm}/<pkg>/<version>` 200 is done ("already on
   npm"). Otherwise `GET {npm}/<pkg>` 404 makes the step `pending` with the human step
   `first-publish:<name>` and no publish (trusted publishing needs an existing package); the
   run goes on with the other steps and packages. Else `npm --version` must be ≥ 11.5.1 (the
   first `MAJOR.MINOR.PATCH` in its output; unreadable counts as older; else the step fails),
   then the package's `build` command, if `[publish] npm = { build = "..." }` sets one, runs with
   `sh -c` in the package directory (stdout to stderr; the GitHub token, the `HOIST_RELEASE_*`
   variables and the OIDC request variables `ACTIONS_ID_TOKEN_REQUEST_TOKEN`/`_URL` removed from
   its env, so its dependencies' scripts cannot mint an id token and publish; hoist never prints
   the env); for a launcher it runs once, in the launcher's directory, before its first
   platform package is published. A non-zero exit fails the step like any failed write (exit 1, the
   remaining steps "not attempted"). An already-published version is never built, and `--dry-run`
   never runs it: the reason of the step it runs before (a launcher's first platform package, else
   the npm step) says `after build: <cmd>`, once. Then
   `npm publish --access <access>` runs in the package directory with no extra env: npm
   does the OIDC exchange itself and adds provenance. After a published stable version (no `-`
   in it) `npm dist-tag ls <name>` runs and, when it lists `next`, `npm dist-tag rm <name> next`:
   a prerelease's leftover tag, only when the listed `next` version is not newer than the one just published (a `2.0.0-beta.3` channel stays while 1.4.2 goes out; an unreadable one stays). Absent tag: nothing runs; `HOIST_KEEP_NEXT_TAG` set: skipped; a
   failure (removing a tag may need a token OIDC does not give) is noted in the item's reason
   and never fails the publish;
4. crates.io (crates with `[publish] crates`): the same done / `pending` checks on
   `{crates}/api/v1/crates/<name>[/<version>]`. Else an Actions OIDC token for audience
   `crates.io` (`GET $ACTIONS_ID_TOKEN_REQUEST_URL&audience=crates.io`, `Authorization: bearer
   $ACTIONS_ID_TOKEN_REQUEST_TOKEN`, `.value`) is exchanged with `POST
   {crates}/api/v1/trusted_publishing/tokens {"jwt": …}` for a short-lived token (`.token`),
   `cargo publish -p <name> --locked` runs at the repo root with it in `CARGO_REGISTRY_TOKEN`
   (env only, never argv; R21: its stdout and stderr are captured and every secret value passed
   in its env is replaced by `***` before they reach hoist's stderr), then `DELETE {crates}/api/v1/trusted_publishing/tokens` revokes it,
   also when cargo fails. A failed revoke is a `release/crates_token/<tag>` item, `unknown`, and
   does not fail the publish;
5. deploy: for a target in the package's directory with `[deploy] on = "release"`,
   `pnpm --filter <package name> run deploy` at the repo root. Deploys have no done-check, so a re-run of
   publish at the same commit runs them again.

Tool stdout is echoed to stderr, also when the tool fails. Before any request, when a pending package publishes to npm or
crates.io, `ACTIONS_ID_TOKEN_REQUEST_URL` and `ACTIONS_ID_TOKEN_REQUEST_TOKEN` must be set, else
exit 3 "the job needs `permissions: id-token: write`". A registry read that fails (not 200/404),
of the version or of the package, fails the step before any OIDC request or publish. Tokens and the OIDC JWT never reach stdout,
stderr (also with `-v`), JSON or error messages.

Binaries come from a matrix job in hull's `release.yml` that builds `[publish] github_release`
targets and uploads them as workflow artifacts; `publish` attaches them.

npm launcher (splice's pattern): an npm package with `[publish] npm = { launcher = true }` is a
launcher. Its command is the single key of `bin` in its package.json (or its unscoped name when
`bin` is a string); the crate whose `github_release.bin` (or name) equals it supplies the
targets. Each target maps to a platform package `<launcher dir>-<platform>/` next to the launcher
(`npm/<dir>-<platform>/` for a launcher in `npm/<dir>`): `x86_64-unknown-linux-musl` →
`linux-x64`, `aarch64-unknown-linux-musl` → `linux-arm64`, `x86_64-apple-darwin` → `darwin-x64`,
`aarch64-apple-darwin` → `darwin-arm64`, `x86_64-pc-windows-msvc` → `win32-x64`. No such crate,
a crate without targets, a target without a mapping, a `bin` with several commands or a missing
platform `package.json` (it needs `name` and `version`) exits 3 at model read. Platform packages
are never released on their own: they leave the model even when the workspace globs match them,
and leave every dependency list. The launcher shares its crate's version: it releases exactly
when the crate does, at the crate's new version (its own commits release nothing; a pin on it is
an error naming the crate), and has no tag, changelog or GitHub Release of its own, so
`v{version}` tag formats stay collision-free. `release plan` shows it as
`<from> -> <to> (follows <crate>)`; `release prepare` sets the launcher's and its platform
packages' `version` and the launcher's `optionalDependencies` on them (exact version) and lists
it in the PR table with no tag. R23: `optionalDependencies` must name exactly the platform
packages at plain versions; prepare exits 3 before any write on a `workspace:` spec (npm publish
does not rewrite it), an entry that is no platform package, or a missing entry. `release publish` runs the launcher as a
job right after its crate's job, whenever the crate is pending (R19): first each platform package
in target order, then the launcher, each an npm step with the same done / `pending` checks as
step 3, so a re-run skips what is already on npm. While any platform package is `pending`, the
launcher's step is skipped: `pending` "platform packages not published yet" (R27). A platform step copies
`<assets>/<bin>-<target>[.exe]` to `<platform dir>/bin/<bin>[.exe]` (directory created, mode 0755
on unix) only when it publishes, right before `npm publish`, and removes it again (and a `bin/`
it created) afterwards, on success or failure, so the checkout stays clean; a failed copy or
removal fails the step. Before any write, the launcher and every platform package must carry the
crate's version, and the launcher's `optionalDependencies` must name exactly the platform
packages, each at that version, else exit 3 "run `hoist release prepare`". Items:
`release/npm/<platform pkg>@<version>` per platform, then `release/npm/<launcher>@<version>`.
A platform package must ship `bin/`: when the repo's `.gitignore` ignores `bin/` (npm then
leaves it out too), give the platform package.json a `files` field that includes `bin/`. R22:
`plan`/`check` list a `trusted_publisher` item (`unknown`, step `npm-trust:<pkg>`) and a
`first_publish` item (step `first-publish:<pkg>` when absent) for every platform package too,
right after its launcher, since each needs its own manual first publish and trust registration.

Items: `release/tag/<tag>`, `release/github_release/<tag>` and, where configured,
`release/npm/<tag>`, `release/crates/<tag>` and `release/deploy/<tag>` per pending package, `ok`
with "already …" or "created …"/"published …"/"ran …", or `pending` (first publish). The first
failed step stops the run: that step is `update` "failed: <error>", later steps (of every
package) `update` "not attempted", exit 1. Human steps alone (first publishes) exit 2. `--dry-run` skips the
preflight, sends only GETs and reports each step as `create`, `update` (a draft that needs
assets), `ok` or `drift` (a tag at another commit, or an incomplete published release); registry
steps are `ok` (version there), `pending` (no package yet, with the human step), `create` or
`unknown` (registry unreadable), deploys `create`; it always exits 0 (R17) apart from exit 3
errors.

#### 9.3.1 Registry-only mode (`--only`)

`hoist release publish --only crates,npm` (either one, or both) is the publish a workflow that
tags and releases by other means calls (keelstack's `release.yml`: job `draft` makes the draft release and its checked assets once, job `publish` (environment `release`, the owner's one tap, `contents: read` + `id-token: write`) runs it as its crates and npm steps from the draft's assets, job `release` (environment `release-tags`, the tag key) tags and publishes the draft; a
consumer repo whose tag step is its own). It skips the tag, GitHub Release and deploy steps and
does not use local tags to decide what is pending: every package of the release model is looked
at, each at its manifest version, so a re-run of the same version is a no-op (`ok`, "already on
<registry>"). Items are keyed `<name>@<version>`. Rules:

- Order: the model's order (dependencies first); a launcher's platform packages (binaries copied
  from `--assets`, as in §9.3) before the launcher. `--dry-run` needs no `--assets`.
- A package that is not on its registry yet is `pending` with the `first-publish:<name>` human
  step (exit 2), as in §9.3; every package that depends on it (a crate on a crate, a launcher on
  its platform packages) is `pending` too, "waits for <dep>", so nothing is published half way.
  Everything else still publishes. Exit 2 therefore means "published all that could be; run
  `hoist release bootstrap`, then re-run" (release.yml turns it into a `skipped` job output and
  holds the major tag).
- `--npm-dir DIR` (repeatable, needs `--only npm`) adds pre-staged npm packages after the
  model's, in the given order (name and version from their `package.json`; its
  `optionalDependencies` naming an earlier `--npm-dir` package make it wait for that one):
  keelstack's splice packages, which a script stages from release assets.
- `--provenance` first runs `npm pkg set repository.type=git repository.url=git+https://github.com/<o>/<r>.git`
  (and `repository.directory=<dir>` for a package inside the repo) so the manifest names the
  repository the workflow runs in, then `npm publish --provenance`; `--npm-tag T` adds `--tag T`
  (a backport uses a `v<major>.<minor>-latest` tag so `latest` never moves back).
- `cargo publish` runs with `--no-verify` and `npm publish` with `--ignore-scripts`: CI built and tested the commit, and no dependency script runs next to the credentials. An npm launcher (with its platform packages) also waits for its crate: held in this run, or, with `--only npm` alone and a crate that publishes to crates.io, absent from it (a read error is exit 1, never a hold).
- `--npm-tag` and `--provenance` need `--only` (exit 3 otherwise). `npm pkg set` edits each package.json in place; it is restored after the publish, whether or not npm succeeded. `--npm-dir` order does not matter: a staged package's `optionalDependencies` on other staged packages are published first, and a pinned version that is not the staged one is exit 3.
- Preflight (§9.4) is the same except that `HEAD` need not equal `GITHUB_SHA` (a registry-only run has no tag to create at a commit, so the check that ties the tag to the started commit has nothing to protect): the job checks out
  the release tag, which is the release commit and not the commit the workflow started on. No
  full-history requirement (nothing reads tags).

### 9.4 Safety

Publishing runs only from the default branch in the `release` environment. Before anything else
(no write is sent; the only request is R24's `GET /repos/{o}/{r}` when the checkout has no
`origin/HEAD`) `publish` checks, in order, and exits 3 naming the failed condition:
`GITHUB_ACTIONS=true`; `GITHUB_REF` is `refs/heads/<default branch>`; `HEAD` equals `GITHUB_SHA`;
the job named by `GITHUB_WORKFLOW_REF` (`<o>/<r>/.github/workflows/<file>@<ref>`, the file name)
and `GITHUB_JOB` declares `environment: <[release] environment>` in that workflow file. A shallow
clone is exit 3 as in §9.1. hoist provisions that
environment (branch policy) and registers trusted publishers for exactly that repo, workflow file
and environment, so a fork or another workflow cannot publish. No publish token exists.

### 9.5 Verification

After publishing: the version is visible on each registry, the release has all assets and
checksums, the tag points at the merge commit. Each step item gets `verify`: the tag's sha
equals `GITHUB_SHA`, the release is published with every expected asset plus `SHA256SUMS`, and
for npm and crates.io `version_exists` answers 200 within 10 reads, the gaps 2, 4, 8, 16, 30,
then 60 s four times (about 5 minutes; npm took over a minute to serve hoist 0.1.0; the sleep is
capped by `HOIST_MAX_SLEEP_MS`). Deploy items carry no `verify`. A failure is exit 1 with what
is missing in `verify.detail`; the table prints every item whose `verify.ok` is false under
`failed checks:` (`<resource>: <detail>`), after the items and before the human steps.

### 9.6 Bootstrap (first publish, local)

Trusted publishing needs a package that already exists (§13), and only a person can create it.
`hoist release bootstrap [--dry-run] [--yes] [--json]` does that once per repo from the
maintainer's machine, with the maintainer's own logins, so `release publish` can take over in CI.

1. **Preflight** (exit 3 before any write, naming the failed condition):
   - refuse when `GITHUB_ACTIONS=true` (bootstrap uses personal credentials; CI uses OIDC);
   - read the release model, including launcher platform packages (§9.3);
   - read the registries anonymously: a package that exists is reported `ok` and never touched;
     a registry that cannot be read is exit 3 (bootstrap never writes on a guess);
   - check the tools the missing packages need: `npm whoami` succeeds and npm ≥ 11.15.0 (for
     `npm trust`) when any npm package is missing or untrusted; `cargo --version` when a tagged
     crate is missing;
   - unless `--yes` or `--dry-run`, list the planned writes and ask for confirmation on a TTY;
     without a TTY and without `--yes`, exit 3 ("use --yes in non-interactive runs").
2. **npm placeholders.** Packages are the release model's plus every root `hoist.toml`
   `[registry.npm."<name>"]` entry (§5); the placeholder and trusted-publisher steps are the same
   for both, a registry entry naming its own workflow file. `[registry.crates]` entries get no
   placeholder crate and no publish: a missing one is `pending`, an existing one gets the
   crate trust link with the entry's workflow. For each missing npm package hoist writes, in a new temp directory, a
   `package.json` with only `name`, `version: "0.0.0"`, `description` ("placeholder for trusted
   publishing; releases come from <repo URL>"), `repository` and `license` (copied from the
   package's own manifest when present), plus a `README.md` saying the same, and runs
   `npm publish --access public` there. Nothing from the checkout is published, so a platform
   package can never ship without its binary. `restricted` packages are refused (§5, R25).
3. **Crates.** No placeholder crates (crates.io's usage policy discourages name reservation).
   For each missing crate hoist finds the release tag for its current manifest version
   (`tag_for`), creates a temporary `git worktree` at that tag, and runs
   `cargo publish -p <name> --locked` there; the worktree is removed afterwards, on success or
   failure. Before adding it, hoist removes the worktrees an interrupted run left for that crate
   (registered paths named `hoist-bootstrap-<name>-<pid>`) and runs `git worktree prune`, which
   only drops registrations whose directories are already gone. No tag for that version → item `pending` "run the release first; bootstrap publishes
   the tagged version".
4. **Trusted publishers.** The workflow file and environment are the ones `plan` reports for
   `release/workflow` (§7.3); a `[registry.*]` package uses its entry's `workflow` instead. For each npm package, hoist runs `npm trust list <pkg> --json` and
   skips it when a GitHub entry for this repo, workflow file and environment exists. Otherwise,
   on a TTY it runs `npm trust github <pkg> --file <workflow> --repo <o>/<r> --env <env>
   --allow-publish` with inherited stdio (npm prompts for the 2FA code); without a TTY it adds a
   human step with that exact command. For crates the crates.io trusted-publishing settings
   page `https://crates.io/crates/<name>/settings/new-trusted-publisher` is a human step (no
   documented API, §13): bootstrap never adds it, the step text names the repository, workflow
   file and environment to enter.
   Every npm trust item (registered now, `would register`, or the human step's `pending` reason)
   says `npm drops this trusted publisher unless a publish uses it by <now + 48 h, RFC 3339>:
   run <trigger>` (§13), where the trigger is `the <workflow> workflow` (for the release
   workflow: re-run the failed release publish job, or push to main / merge the release PR);
   the stderr hint repeats it once per trigger. `HOIST_NOW` sets "now" in tests.
   Crate trust is reported `unknown` (unreadable) and never needs a confirmation or sets the
   exit code. The prompt and the `--yes` requirement cover only real writes (placeholders,
   crates, npm trust on a TTY); a run left with human steps alone skips the prompt and exits 2.
5. **Report.** One item per package and step (`release/bootstrap_npm`, `release/bootstrap_crate`,
   `release/bootstrap_trust`), then a hint on stderr after the table (in `--json` it is not
   printed): when every package exists and every npm trusted publisher is registered (crate
   trust, `unknown`, does not count) `next: publish the release again with `gh workflow run
   <workflow>` (a workflow with inputs takes `-f sha=<commit> -f version=<X.Y.Z>`), or re-run the
   failed "release publish" job at <tag>`, because the CI publish needs the trusted publisher; otherwise
   `next: finish the steps above, then run bootstrap again`. A registration that `npm trust list`
   does not confirm afterwards is a failed write.

Rules: every step checks before it writes, so a re-run is safe; the first failed write stops the
run (exit 1 with done / failed / not attempted); human steps alone exit 2; `--dry-run` sends only
GETs and runs only read-only tool commands (`npm whoami`, `npm --version`, `npm trust list`,
`git tag`, `cargo --version`). hoist never reads, stores or prints npm or crates.io
credentials: `npm` and `cargo` use their own login state, and their output goes to stderr.

### 9.6.1 Check (`hoist release check`)

Read-only, GET requests only. For every registry package (the §9.6 set: model packages, launcher
platform packages, `[registry.*]` entries) it reads the registry anonymously and reports
`release/registry` `<name>@<version>`: `ok` when that version is on the registry ("on npm at X
(newest Y)"), `update` when the workspace version is ahead of the registry's newest (the release
workflow publishes it; exit 1), `drift` when the registry is ahead of the workspace (exit 1),
`pending` when the package is not on the registry at all (the
`first-publish:<name>` human step, "run `hoist release bootstrap`"; exit 2), `unknown` when the
registry cannot be read (when every package is `unknown`, nothing was checked: exit 3). Existing packages also get a `release/trusted_publisher` item,
`unknown`: npm lists them only with a login (`npm trust list <pkg>`) and crates.io has no API
(§13); `release bootstrap --dry-run` reads npm's with the maintainer's login.

### 9.7 Container images (a pattern, not a publish kind yet)

hoist publishes npm packages, crates and GitHub Release binaries. It does not build or push OCI
images, and a `[deploy]` script cannot push one either: deploys run inside the `publish` job,
whose permissions are `contents: write` and `id-token: write` only (no `packages: write`).
Adding `packages: write` to that job would hand it to every registry tool it runs. So an image
is its own job in `release.yml`, after `publish`, only in a run that released, at the release tag.
`release.yml` runs on every push to `main` and `publish` succeeds when nothing is pending, so the
job is gated on an output that says this run released (hoist's own `release.yml` has a `detect`
job with `pending` and `version` outputs; the pattern adds `tag`):

```yaml
  image:
    needs: [detect, publish]
    if: needs.detect.outputs.pending == 'true' && needs.publish.result == 'success'
    runs-on: ubuntu-latest
    environment: release                 # the reviewer approves this job too
    concurrency:                         # one check-then-push per version at a time
      group: image-<image>-${{ needs.detect.outputs.version }}
      cancel-in-progress: false
    permissions:
      contents: read
      packages: write                    # push to ghcr.io
      attestations: write                # store the provenance attestation
      id-token: write                    # sign it (Sigstore, keyless)
    env:
      IMAGE: ghcr.io/<owner>/<image>     # lowercase, see "Names"
      VERSION: ${{ needs.detect.outputs.version }}
    steps:
      - uses: actions/checkout@<sha>     # every action pinned by commit SHA
        with: { ref: "${{ needs.detect.outputs.tag }}" }   # the tag, never a PR or branch head
      - uses: docker/setup-qemu-action@<sha>               # linux/arm64 on an x86 runner
      - uses: docker/setup-buildx-action@<sha>
        with: { version: "v<x.y.z>" }    # pinned: the push guard matches buildx's error text
      - uses: docker/login-action@<sha>
        with: { registry: ghcr.io, username: "${{ github.actor }}", password: "${{ secrets.GITHUB_TOKEN }}" }
      - id: existing                     # a version tag is never pushed twice
        run: |                           # bash: only a 404 for this tag means it is free
          err="$RUNNER_TEMP/inspect.err"     # stderr apart: a warning never lands in the output
          if out=$(docker buildx imagetools inspect "$IMAGE:$VERSION" --format '{{.Manifest.Digest}}' 2>"$err"); then
            [[ $out =~ ^sha256:[0-9a-f]{64}$ ]] || { echo "unexpected digest: $out" >&2; exit 1; }
            echo "digest=$out" >> "$GITHUB_OUTPUT"
          elif [ "$(tail -n 1 "$err")" != "ERROR: $IMAGE:$VERSION: not found" ]; then
            cat "$err" >&2; exit 1           # denied, 401, rate limit, network: never push blind
          fi
      - if: steps.existing.outputs.digest != ''   # already pushed: it must carry our attestation
        env:                             # step outputs reach scripts as env, never as ${{ }}
          GH_TOKEN: ${{ github.token }}
          DIGEST: ${{ steps.existing.outputs.digest }}
        run: >
          gh attestation verify "oci://$IMAGE@$DIGEST"
          --repo <owner>/<repo> --signer-workflow <owner>/<repo>/.github/workflows/release.yml
      - id: push
        if: steps.existing.outputs.digest == ''
        uses: docker/build-push-action@<sha>
        with:
          context: .
          platforms: linux/amd64,linux/arm64
          push: true
          tags: ${{ env.IMAGE }}:${{ env.VERSION }}
          labels: org.opencontainers.image.source=https://github.com/<owner>/<repo>
      - if: steps.push.outcome == 'success'          # only an image this job built
        uses: actions/attest-build-provenance@<sha>
        with:
          subject-name: ${{ env.IMAGE }}
          subject-digest: ${{ steps.push.outputs.digest }}
          push-to-registry: true
```

- **Names.** `ghcr.io/<owner>/<image>`, all lowercase: `<owner>` the GitHub owner lowercased,
  `<image>` the package name without an npm scope (`@acme/app` → `app`). The tag is the bare
  version (`1.2.3`), not the git tag (`v1.2.3`, `app-v1.2.3`). A moving `<major>.<minor>` or
  `latest` tag, if wanted, is added only by this job, after the version tag.
- **Never re-pushed, never signed after the fact.** The `existing` step skips the build when
  `<version>` is already in the registry, and pushes only when the registry answers 404 for the
  tag: containerd reports exactly `<ref>: not found` for a manifest 404 (`core/remotes/docker/
  resolver.go`), and buildx prints it as the last line `ERROR: <ref>: not found` (that prefix is
  buildx's, so the job pins buildx's version). Anything else (`denied`,
  401, a rate limit, the network) fails the job. A tag that exists must already carry a
  provenance attestation signed by this repo's `release.yml`, or the job fails: the job attests
  only a digest it built in this attempt, never one it found. So a run whose push succeeded but
  whose attestation failed cannot be repaired by a re-run: that version's image stays
  unattested, deployments (which verify, below) refuse it, and the fix is the next version. A
  version tag never moves. `concurrency` keeps two runs for one version from both seeing "not
  found" and pushing.
- **First push of a new image (to verify).** Checked 2026-10-28: for an existing package, GHCR
  answers a missing tag with 404 `MANIFEST_UNKNOWN`. For a package that does not exist yet, an
  anonymous token request is refused with 403 `DENIED`. What it answers the job's `GITHUB_TOKEN`
  (with `packages: write`) for a package that does not exist yet is not verified. If it is
  `denied`, the first run fails closed and the guard needs another signal before hull renders
  the job (the plan lists it).
- **Pull by digest.** Deployments reference `ghcr.io/<owner>/<image>@sha256:<digest>`; tags are
  for people. Verify with `gh attestation verify oci://ghcr.io/<owner>/<image>@sha256:<digest>
  --repo <owner>/<repo> --signer-workflow <owner>/<repo>/.github/workflows/release.yml` (with
  `--owner` alone, any workflow of any of the owner's repos would pass).
- **Visibility.** A package pushed with the workflow's `GITHUB_TOKEN` is linked to the repo and
  gets the repo's access; it stays private until a person makes it public in the package
  settings. The `org.opencontainers.image.source` label (on each platform image) records the link
  for other pushes.
- **What runs.** Only the release workflow, after `publish`, from the tag. No image is built or
  pushed from `pull_request` jobs; preview images, if any, go to another name without `packages:
  write` on PR code.
- **Owners.** `release.yml` is hull's (§10), so adding the job is a hull change that the owner
  approves (workflow change). A typed `[publish] container` kind is proposed in
  `docs/superpowers/plans/2026-10-28-container-publish.md`.

## 10. Integration with hull, splice and decisions

- hull renders: per-target `hoist.toml` where inference needs help (seed), `release.yml` and
  `drift.yml` (owned), and the site/worker `deploy` scripts from `[deploy]` (Pages or Workers). The
  `preview.yml` link extraction covers `*.pages.dev` as well as `*.workers.dev`.
- splice: no change. `hoist.toml` files are ordinary template files; the template contract is
  unaffected.
- decisions: new D-004 "repo setup and releases go through hoist" in `keelstackhq/decisions`.
- Generated `CLAUDE.md`: one line pointing to `hoist plan` / `hoist check`.
- Rollout: example-app (import, apply, zero drift), keelstack (Pages deploy via hoist), then hoist
  releases itself, then splice and hoard replace their hand-written release steps.

## 11. Testing

- Unit: inference on fixture repos rendered from hull's combos (`base`, `web`, `site`, `docs`);
  diffing as pure functions (desired, actual) → plan; insta snapshots of table and JSON output.
- HTTP: an in-process fake server replays recorded GitHub, Cloudflare, npm and crates.io responses
  for create, update, no-op, 403, 404, 429 with `Retry-After`, and partial failure followed by a
  re-run. Runs on every PR with no network.
- Secrets: every test run injects a canary secret; a test asserts it never appears in any output.
- Live contract tests: nightly, against a sandbox repo in the org and a test Cloudflare account:
  apply → check (zero drift) → teardown. Never on PRs.
- Dogfood: example-app and keelstack for provisioning; hoist's own releases for publishing.

## 12. Distribution

Like splice: static musl/macOS/Windows binaries on GitHub Releases, the npm launcher
`@keelstackhq/hoist` with platform packages, `cargo install keel-hoist`. hoist releases itself
with `hoist release` from M3 on. `rustls` only, no OpenSSL; no `unsafe`.

hoist's own setup: the root `hoist.toml` sets `[publish] crates = {}` and `github_release`
(targets `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `x86_64-apple-darwin`,
`aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, `bin = "hoist"`) for the root crate
`keel-hoist` (tags `v{version}`); `npm/hoist` is the launcher (`npm/hoist/hoist.toml`:
`[publish] npm = { launcher = true }`; `bin/hoist.js` maps `process.platform`-`process.arch` to
`@keelstackhq/hoist-<platform>`, spawns its `bin/hoist[.exe]` with inherited stdio and exit code,
and exits 1 listing the supported platforms otherwise) with platform packages
`npm/hoist-<platform>`; each package has a `README.md` for its npm page.
`npm/hoist/test/install.test.js` packs temp copies with fixture release assets (CI: the
cargo-built binary), installs the tarballs offline and runs the installed `hoist`. `pnpm-workspace.yaml` lists `npm/*` so inference sees them
(`linkWorkspacePackages: true`, so `pnpm install --lockfile-only` in `prepare` resolves the
unpublished platform versions locally). `.github/workflows/release.yml` runs on pushes to `main`
and `workflow_dispatch`; no step that holds `GH_TOKEN` compiles anything:
`detect` (pending when `Cargo.toml`'s version has no tag `v<version>` or that tag is on HEAD, the
R19 rule; not the head commit message, which reads "Merge pull request …" after a merge), `build`
(pending only; a 5-target matrix on native runners uploading `hoist-<target>[.exe]`, checkout
with `persist-credentials: false`, `CC_<musl target>=musl-gcc` on the musl targets), `publish`
(pending only; `environment: release`, `contents: write`, `id-token: write`, checkout with
`persist-credentials: false`, Node 24 and npm 12.2.0, artifacts into the ignored `dist/`, then
the shipped `dist/hoist-x86_64-unknown-linux-musl release publish --assets dist`) and `prepare`
(`cargo build --release --locked` in a step without `GH_TOKEN`, then `target/release/hoist
release prepare`; `contents: write`, `pull-requests: write`, `fetch-depth: 0`, `GH_TOKEN` =
`HOIST_RELEASE_TOKEN` or `GITHUB_TOKEN`; it runs after `publish` when that ran, so the new tag is
seen and no bogus release PR is opened for the version just merged). Since 0.5.0 the `prepare`
step also passes `HOIST_RELEASE_TOKEN` (secret), `HOIST_RELEASE_APP_ID` (repository variable) and
`HOIST_RELEASE_APP_KEY` (secret) as env, so `release prepare` picks its PR token by the order in
§9.2, and it maps exit 2 (PR open, human step `release-token` pending) to a `::warning::` ("release
PR opened without a release token; it runs no checks. Create HOIST_RELEASE_TOKEN or the App
secrets.") and step exit 0: the same mapping as the action (§12.4), with a different hint text;
any other exit code is the step's. The
CLI still exits 2.

### 12.4 The `release` composite action

`release/action.yml` (next to `secrets/`) gives a consumer one step for `detect`, `prepare` and
`publish`: `uses: keelstackhq/hoist/release@<full sha> # vX.Y.Z` with `command`, and for publish
`assets` (the built binaries dir). It installs the hoist release named by the version in the
action commit's `Cargo.toml` from its GitHub Release asset `hoist-<target>` (Linux x64 or arm64,
musl; no npm, Node or Rust), checked against the release's `SHA256SUMS` and, when given, the
`sha256` input. `detect` runs `release publish --dry-run --json` and sets output `pending`
(`true` when any item is not `ok`). `token` is hoist's `GH_TOKEN`; for `prepare` give it a token
that triggers workflows (App token or `HOIST_RELEASE_TOKEN`; or give `app-id` and `app-key`), else the release PR runs no checks.
`download-token` reads the release assets when the hoist repo is private. `SHA256SUMS` is from the same release as the binary: only the `sha256` input is an independent anchor. `prepare` exit 2 becomes a `::warning::` and step exit 0 in the action (the CLI keeps exit 2). npm may refuse `dist-tag rm` under an OIDC publish token (§9.3 post-step; verify on the next release).

### 12.5 `hoist init`: the release workflow

`hoist init [--sha <40-hex>] [--force] [--dry-run]` writes `.github/workflows/release.yml`, a thin
file of three jobs (`detect`, `publish` in `environment: <[release] environment>`, `prepare`) that
call `keelstackhq/hoist/release@<sha> # v<version>` (§12.4) and `actions/checkout` at a full SHA.
`apply` stays remote-only (GitHub and Cloudflare); `init` is the one command that writes a repo
file, and it never commits or pushes (the report says so). The action SHA is the commit of hoist's
own tag `v<version of this binary>`, read with one GET (`--sha` skips it). Triggers: push to the
default branch and `workflow_dispatch`. Needs a `[publish]` package. A repo with an npm launcher
gets no generated file (hoist cannot generate the build steps): the item is `pending` and the
human step `release-workflow-build` (exit 2) says the release workflow must build the crate's
binaries for the `github_release` targets into one directory, then run `hoist release publish
--assets <dir>` (or call the action with `assets`); hull's `template-rust` release.yml does exactly
that. A release.yml without the marker is still "your own release workflow, kept" (below), launcher
or not.

In every run, workflow files other than the release workflow (`[release] workflow`, default
release.yml) and the `[registry.npm|crates."<name>"] workflow` files (by file name; they publish
their package outside the release model, §5) (`.github/workflows/*.yml|*.yaml`) are scanned line by line (comment lines and lines
with `--dry-run` skipped) for `npm publish`, `pnpm publish`, `yarn npm publish` or
`cargo publish`. Each file that matches adds a human step `release-workflow-race:<file>` (exit 2; one id per file): "remove
<file> or stop it publishing: `hoist release publish` publishes these packages, two publishers
race".

The first line is `# hoist:managed sha256=<hash of the rest>`. Missing: `create`. Untouched
(hash matches): rewritten when the generated text differs (`update`), else `ok`. Edited by hand
with the marker but a different hash: `ok`, "left alone", unless `--force`. No marker (the repo's
own release workflow; read as bytes, so a non-UTF-8 file without the marker also counts as the
repo's own. A non-UTF-8 file that starts with the marker is read as missing and is rewritten
without `--force`): `pending` ("your own release workflow, kept") with the human step `release-workflow`,
exit 2, file untouched unless `--force`. The step's title says: to use hoist's release flow run
`hoist init --force` (it replaces the file; keep a copy first) and delete any other workflow that
tags or publishes, else two would race; to keep yours, nothing to do here (`plan`/`check` still
need a job with `environment: <env>`, §6 `release/workflow`). `hoist check` and `plan`
report a missing file as the `release/workflow` item `pending`, naming `hoist init` (any workflow
job that uses the release environment satisfies it; a hand-made file is fine), and a file with the
marker as `release/workflow-file`: `ok`, or `drift` when it was edited since or is pinned to another
hoist version. A file without the marker gets no such item.
A repo without a `ci-ok` job (and no `[github] required_checks`) has no gate on its default branch.
`init` then writes a second managed file, `.github/workflows/ci.yml` (same marker rules; push to the
default branch, `pull_request`, `merge_group`; one job `ci-ok` that checks out and runs the root
toolchains' tests, one step each: `cargo test --locked` for a root `Cargo.toml` (`cargo test`
without a `Cargo.lock`) and `npm ci && npm test` for a root `package.json` with a `test` script
(a repo with both gets both steps), as item `github/ci-ok-job`. It is written only when no other
workflow file exists and a test command is known; otherwise the item is `pending` with human step
`ci-ok` (add a job named `ci-ok` whose `needs` lists the test jobs, or set `required_checks`) and
the title says why: the `test` script is the `npm init` placeholder (`no test specified`, always
fails) and there is no Cargo.toml, or npm tests exist but no `package-lock.json`. With a
Cargo.toml and a placeholder npm script, `ci.yml` is written with the cargo step only and a
separate human step `ci-ok-npm-test` (exit 2) asks for a real `scripts.test`. If a managed `ci.yml` exists and another
workflow also defines `ci-ok`, two checks would share the name: the item is `pending` with human
step `ci-ok-duplicate` (delete `ci.yml`), hoist stops managing `ci.yml` (never rewritten, not even
with `--force`) and `init` exits 2. A human step without a URL prints without a trailing `: `.
`init` exits 2 (`required_checks = []` opts out of both). hoist never edits a hand-written workflow and never writes an always-green gate.
Not generated: build steps. The default branch and environment names are
written quoted and must be plain (letters, digits, `. _ -`, and `/` in a branch), else exit 3, so a
name cannot add YAML keys. `--dry-run` is a preview like `plan`: exit 0 and nothing written.

## 13. Facts to verify before the milestone that needs them

Checked or to check with real API calls and dated in `docs/PROGRESS.md`:

- GitHub: rulesets API fields for required status checks and merge queue; default workflow
  permissions endpoint; environment branch policies; reading app installations for a repo with a
  user token (may need the installation list of the org).
- Cloudflare: Pages project create/read API, custom domain attach, API token create with resource
  scoping to specific Pages projects (may only scope to the account; then document it).
- npm and crates.io releasing: see "Researched 2026-10-17" below.
- Bootstrap (§9.6), checked 2026-10-20 in the npm 11.15.0 and 12.2.0 sources
  (`lib/commands/trust/list.js`, `lib/trust-cmd.js` `logOptions`): `npm trust list <pkg> --json`
  reads `GET {registry}/-/package/<name>/trust` and prints one pretty-printed JSON object per
  config, separated by blank lines (a stream, not an array; nothing when there are none), each
  flat: `{id, type, file, repository, environment, permissions}`. hoist reads every object of
  the stream, matches on repository, workflow file and environment, and treats an unparsable
  answer as "not trusted". Not verified: whether `npm publish` of a `0.0.0` placeholder is
  accepted for a new scoped package under the org's settings.

Checked 2026-10-22 for the npm launcher (https://docs.npmjs.com/trusted-publishers, read that
day; GitHub repo metadata):
- `keelstackhq/hoist` is a private repository. npm does not generate provenance for packages
  published from private repositories ("even when publishing public packages"); trusted
  publishing itself still works. So the publish job never forces provenance (no
  `--provenance`, no `NPM_CONFIG_PROVENANCE`): it appears by itself once the repo is public.
- npm expires an unvalidated trusted publisher configuration when no publish uses it within 2
  days (48 h): "If the configuration is not validated within 2 days, it expires and can no longer
  be used or edited"; to fix it, revoke it, create a new one and publish within 2 days (checked
  2026-11-23: https://github.blog/changelog/2026-10-02-unvalidated-npm-trusted-publishing-configurations-now-expire
  and https://docs.npmjs.com/trusted-publishers). Bootstrap prints the deadline (§9.6).
  A new npm trusted publisher configuration must complete its first successful publish within 2
  days, or it expires and must be deleted and recreated. Register trust (bootstrap) only when
  the failed `publish` job can be re-run right after.
- The trusted publisher's workflow field is the file name only (`release.yml`), the environment
  is optional (hoist sets `release`); GitHub-hosted runners only.
- npm's own example disables the package-manager cache in release builds; the publish job sets
  neither `cache` nor `registry-url` on `setup-node` (`registry-url` writes an `.npmrc` with a
  `NODE_AUTH_TOKEN` placeholder). `tests/self_release.rs` guards these and `id-token: write`.
- `npm pack` keeps the executable bit of `bin/hoist` set by `release publish` (0755), and
  `npm install --offline <launcher.tgz> <platform.tgz>` skips the other platforms' optional
  dependencies; `npm/hoist/test/install.test.js` exercises both (npm 10.9.4 locally, the
  bundled npm of the CI job's Node 24; the publish job installs npm 12.2.0).

Researched 2026-10-17 (docs and source, not yet exercised against the real services). The plan
carried no URL list; the sources below are the pages that document each fact. Checked on
2026-10-17: the docs.npmjs.com, github.blog and docs.github.com pages answer 200; the crates.io
and github.com pages answered 403 through the sandbox proxy and were not read in this task.

- npm trusted publishers can be created only by a logged-in user with 2FA, with `npm trust github
  <pkg> --file <workflow> --repo <o>/<r> --env <env> --allow-publish` (npm ≥ 11.15.0) or the web
  UI; a CI token can neither create nor read them (hence `trusted_publisher` is `unknown`, R6,
  and registration is the human step `npm-trust:`). The package must exist first, so the first
  publish is manual. `npm publish` (npm ≥ 11.5.1, Node ≥ 22.14.0) performs the OIDC exchange
  itself when the job has `id-token: write`; provenance is automatic for public repos with public
  packages. Sources: https://docs.npmjs.com/trusted-publishers,
  https://docs.npmjs.com/cli/v12/commands/npm-trust/,
  https://github.blog/changelog/2025-07-31-npm-trusted-publishing-with-oidc-is-generally-available/.
- crates.io trusted publishing is stable; the crate must exist first (manual first publish).
  Token exchange: an Actions OIDC JWT with audience `crates.io` is posted to
  `POST /api/v1/trusted_publishing/tokens`; the response holds a short-lived token that is revoked
  after use. The publisher configs API exists in source only, so registration is the human step
  `crates-trust:`. Sources: https://crates.io/docs/trusted-publishing,
  https://blog.rust-lang.org/2025/07/11/crates-io-development-update-2025-07,
  https://github.com/rust-lang/crates.io (`src/controllers/trustpub`),
  https://github.com/rust-lang/crates-io-auth-action.
- Registry reads: `GET {npm}/<pkg>/<version>` answers 200 when the version exists and 404
  otherwise; `GET {crates}/api/v1/crates/<name>/<version>` likewise, and needs a `User-Agent`
  (403 without); `GET {npm}/<pkg>` and `GET {crates}/api/v1/crates/<name>` answer 404 when the
  package does not exist. Sources: https://github.com/npm/registry/blob/main/docs/REGISTRY-API.md,
  https://crates.io/data-access.
- Actions OIDC: `GET $ACTIONS_ID_TOKEN_REQUEST_URL&audience=<aud>` with `Authorization: bearer
  $ACTIONS_ID_TOKEN_REQUEST_TOKEN` answers `{"value": "<jwt>"}`. Source:
  https://docs.github.com/en/actions/reference/security/oidc.
- GitHub Releases: a draft is created, assets are uploaded to `{uploads}/repos/{o}/{r}/releases/
  {id}/assets?name=`, then `PATCH {"draft": false}` publishes; this works with immutable
  releases, which lock assets and the tag once published. Tags are lightweight refs created with
  `POST /repos/{o}/{r}/git/refs`. Sources: https://docs.github.com/en/rest/releases/releases,
  https://docs.github.com/en/rest/releases/assets, https://docs.github.com/en/rest/git/refs,
  https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/immutable-releases.

Unverified (hoist's choices rest on these; the first real release exercises them): whether
`pnpm publish` supports OIDC (hoist calls `npm publish`); the crates.io exchange body field name
`jwt`, the response field `token`, the revoke call (`DELETE /api/v1/trusted_publishing/tokens`
with `Authorization: Bearer <token>`) and the token lifetime; the shape of the npm trust read
response (hoist does not read it). Also unverified: the `GET` of the Actions OIDC token from a
real job, and every release write endpoint against real GitHub.

Read-only dogfood 2026-10-17 on hoist itself (`hoist release plan`, `release publish --dry-run`,
`plan --area release --area npm --area crates`; session `GITHUB_TOKEN`, sandbox proxy; registries
read anonymously): both registries answered 404 for `keel-hoist` and every `@keelstackhq/hoist*`
package (nothing is published yet); the `release` environment read was 403 through the proxy
(`unknown`). `publish --dry-run` with `--assets DIR` needs all binaries there (exit 3
naming the first missing one; without `--assets` the binaries are planned unchecked, §9.3); with placeholder files it reports the planned tag, draft release
with 6 assets and `pending` first publishes, exit 0.

Verified 2026-10-16 (M1 dogfood on `keelstackhq/keelstack`, session `GITHUB_TOKEN`, through the
sandbox HTTPS proxy; Cloudflare not run, no token):

- The rustls platform verifier works through the proxy: `GET /repos/{owner}/{repo}` returned 200.
- Private repo, this token: `GET /repos/{o}/{r}` 200 (`allow_auto_merge` and `delete_branch_on_merge`
  readable, both false). `GET .../rulesets` and `.../branches/main/protection` 403 with the message
  "Upgrade to GitHub Pro or make this repository public to enable this feature." (a plan limit,
  not a missing permission). `GET .../actions/secrets`, `.../actions/permissions/workflow` and
  `.../environments` 403 "Access to this GitHub Actions path is not permitted through this proxy."
  (the proxy blocks them). `GET /user/installations` 403 (so app installations are unreadable
  with this token).
- Not yet verified: rulesets, secrets, environments and Actions permissions field shapes against a
  real repo; merge queue fields; Cloudflare Pages API, custom domains and token scoping.

Verified 2026-10-16 (M2 Task 11 read-only dogfood on `keelstackhq/example-app`, session
`GITHUB_TOKEN`, no Cloudflare token, `plan`/`check`/`auth check`/`import` without `--write`, no
write sent):

- Same proxy and plan limits as M1: rulesets 403 (plan limit), Actions secrets, Actions
  permissions and environments 403 (proxy), `/user/installations` 403. `repo_setting` reads work
  (`allow_auto_merge` and `delete_branch_on_merge` both false).
- `import` needs the Cloudflare token whenever the repo has a deploy target (it has no `--area`),
  so on example-app it exits 3; on a copy without `wrangler.jsonc` it exits 1 with two overrides
  (`allow_auto_merge = false`, `delete_branch_on_merge = false`) and three `unknown` items.
- Not verified (no write approval, no Cloudflare token, no plan or proxy access): every write
  endpoint (repo PATCH, ruleset POST/PUT body and merge queue rule, workflow permissions PUT,
  environment PUT and branch policy 303/422, secret PUT with the sealed box and key re-read, Pages
  project and domain POST, the Cloudflare zone error wording, `POST /user/tokens` with the chosen
  permission group names, `DELETE /user/tokens/{id}`, `/user/tokens/verify` activation delay after
  minting) and the Cloudflare permissions the local token needs besides "API Tokens: Edit".

M2 Task 6 decision (not yet verified against the real API): the minted deploy token is scoped to
the account (`com.cloudflare.api.account.<id>`: `*`) with the permission groups `Pages Write`
and/or `Workers Scripts Write`, matched by exact name from `GET /user/tokens/permission_groups`.
Cloudflare cannot scope a Pages permission to one project. The token expires after 365 days; plan
reports it `pending` with the human step `rotate:CLOUDFLARE_API_TOKEN` (`hoist secrets rotate`)
within 30 days of expiry or when it is not active (R16), never `update`. `HOIST_NOW` (RFC 3339)
overrides "now" for tests only.

## 14. Milestones

1. **Read-only** — repo model, `explain`, `plan`, `check`, `auth check` for GitHub and Cloudflare;
   fake-server tests. Useful on its own as a drift report.
2. **Provisioning** — `apply` with verification, human steps, `import`, Cloudflare token minting,
   sealed secrets, `secrets set/rotate`.
3. **Releasing** — `release plan/prepare/publish`, npm and crates.io trusted publishing, GitHub
   Releases with binaries, the `release` environment; hoist releases itself.
4. **Integration** — hull renders `hoist.toml`, `release.yml`, `drift.yml` and deploy scripts;
   D-004; rollout to example-app, keelstack, hull, splice, hoard; `export --tofu`.
5. **Secrets repos** — `secrets.toml`, `access.toml` and the `hoist secrets` commands of §15.4;
   CircleCI contexts, the GitHub action and CircleCI command (§15).

Each milestone gets its own plan in `docs/superpowers/plans/`.

Next, after M3 and `release bootstrap` (its own spec, across hull, splice and hoist): **adopting
existing repos.** A read-only report per repo that scores how far it is from hull (structure,
tool versions, configs, workflows, release setup, GitHub/Cloudflare state) and what can be
changed automatically versus by a person; a batch mode across all of a maintainer's repos; then
an automated migration on top of the report (render the matching hull pieces, merge or replace
configs, `hoist import`, `release bootstrap`), one reviewable PR per repo.

## 15. Secrets repos

Moved to [2026-10-16-hoist-secrets-repos.md](2026-10-16-hoist-secrets-repos.md) (same §15.x numbers).

## 16. Org scope (`hoist org`)

Issue #65, decision D-026. hoist's scope is "a repo's **and its org's** GitHub, Cloudflare,
registry, Search Console and Fly.io setup" (D-029 closes the list at those six services). The org half is `hoist org plan|check|apply`, driven by
`org.toml` (separate from `hoist.toml`; it can live in a private owner repo). It reuses the
engine: `Item`/`HumanStep`/`Report`, the `--json` envelope, `check`'s exit policy (0 in sync,
1 drift or failed write/verification, 2 human step pending, 3 usage/config/auth/API error),
`http.rs` (retries, no redirects on writes, `seg()`), the GitHub token lookup (§8.1) and the
Cloudflare client. No new tool, no PAT. Fly.io joined by D-029 (§16.7).

### 16.1 CLI

```
hoist org plan  [--file PATH] [--area A]...   # GET only, exit 0 (or 3)
hoist org check [--file PATH] [--area A]...   # GET only, check's exit policy
hoist org apply [--file PATH] [--area A]... [--yes]
```

`--file` defaults to `org.toml` in `-C DIR` (else `.`). `A` is `github`, `cloudflare`, `npm`,
`crates`, `search_console` or `fly`. `apply` confirms on a terminal like `hoist apply`; without one it
needs `--yes` (else exit 3 before any write). `command` in `--json` is `org plan`, `org check`,
`org apply`. Missing file: exit 3 naming the path. Unknown keys: exit 3 naming key and file.

### 16.2 `org.toml`

Every section is optional; an absent section produces no items and no reads.

```toml
[github]
org = "acme"                                 # required in the section
apps = ["claude", "acme-provisioner"]        # app slugs: installed on all repositories

[github.provision]                           # the central provisioning repo (H1, H3, H5)
repo = "provision"
environment = "provision"
branch = "main"                              # the only deployment branch; no reviewers
secrets = ["SPLICE_BOT_TOKEN", "CLOUDFLARE_API_TOKEN", "PROVISIONER_KEY"]   # names only
variables = []                               # names only

[github.cloud_environment]                   # H4: not readable by any API hoist has
name = "acme"

[cloudflare]
account_id = "…"                             # else env CLOUDFLARE_ACCOUNT_ID
[[cloudflare.zones]]
name = "example.dev"
[[cloudflare.zones.records]]
type = "TXT"                                 # A, AAAA, CNAME or TXT
name = "example.dev"                         # FQDN inside the zone
content = "v=spf1 -all"
proxied = false                              # default false; TXT never proxied
[[cloudflare.pages_domains]]
project = "site"
domain = "example.dev"

[npm]
scope = "acme"                               # without `@`
packages = ["@acme/tool"]
[npm.trusted_publisher]                      # optional; checked for every package
repository = "acme/tool"
workflow = "release.yml"
environment = "release"

[crates]
crates = ["acme-tool"]
owners = ["github:acme:owners", "someone"]   # logins or github:<org>:<team>
[crates.trusted_publisher]                   # optional; read only (§16.6)
repository = "acme/tool"
workflow = "release.yml"
environment = "release"

[search_console]
bridge = "https://sc-bridge.example.workers.dev"   # else env HOIST_SEARCH_CONSOLE_BRIDGE
[[search_console.sites]]
domain = "example.dev"
zone = "example.dev"                         # Cloudflare zone for the TXT record
sitemaps = ["https://example.dev/sitemap.xml"]
[search_console.worker]                      # optional: hoist deploys the bridge Worker (§16.8)
name = "sc-bridge"                           # needs an account id ([cloudflare] or env)

[fly]                                        # §16.7
org = "acme"                                 # Fly organization slug
[[fly.apps]]
name = "acme-api"
region = "fra"                               # optional, checked against the machines
secrets = ["DATABASE_URL"]                   # names only
certificates = ["api.example.dev"]           # custom domains
```

Validation (exit 3): `github.org` non-empty; `github.provision.repo` required (`environment` defaults to
`provision`, `branch` to `main`); no TXT record with `proxied = true`; record `type` in the list; record `name` equal to
or under its zone; `pages_domains` need `account_id`; site `zone` equal to or a parent of
`domain`; sitemaps are `https://` URLs on `domain` or a subdomain of it; npm packages are
`@<scope>/…`; `[fly]`: `org` and app names are Fly slugs (lower-case letters, digits, `-`), unique app
names, `region` three lower-case letters, secret names `[A-Za-z_][A-Za-z0-9_]*`, certificates host
names with a dot; `search_console.worker.name` lower-case letters, digits, `-`.

### 16.3 Items

| area | kind | key | how it is read (GET) | not ok |
| --- | --- | --- | --- | --- |
| github | org | `<org>` | `/orgs/{org}` | 404: `pending`, step `github:org` |
| github | app | `<slug>` | `/orgs/{org}/installations` (`app_slug`, `repository_selection`) | absent or `selected`: `pending`, step `github:app:<slug>` (H2, H3) |
| github | repo | `<org>/<repo>` | `/repos/{org}/{repo}` | 404: `pending`, step (H5) |
| github | environment | `<repo>/<env>` | `/repos/…/environments/{env}`, `…/deployment-branch-policies` | absent: `create`; branches not exactly `[branch]` or reviewers set: `update` (H5) |
| github | env_secret / env_variable | `<repo>/<env>/<NAME>` | `…/environments/{env}/secrets`, `…/variables` (names) | absent: `pending`, step (H1, H3) |
| github | cloud_environment | `<name>` | none | always `unknown` + step `github:cloud_environment` with status `confirm` (H4) |
| cloudflare | zone | `<zone>` | `/zones?name=` | absent: `pending`, step (add site, set nameservers) |
| cloudflare | dns_record | `<type> <name> <content>` | `/zones/{id}/dns_records?name=` | absent: `create`; same type+name, other content (not TXT): `update`; wrong `proxied`: `update` |
| cloudflare | pages_domain | `<project>/<domain>` | `/accounts/{a}/pages/projects/{p}/domains` | absent: `create`; project 404: `pending` |
| npm | scope | `@<scope>` | any listed package found | none found: `unknown`, step `npm:scope` (create the npm org) |
| npm | package | `<name>` | `{registry}/<name>` (anonymous) | 404: `pending`, step: `hoist release bootstrap` |
| npm | trusted_publisher | `<name>` | `{registry}/-/package/<name>/trust` with `NPM_TOKEN` | no token, 401 or 403: `unknown`; no matching config: `pending`, step `npm trust …` |
| crates | crate_owner | `<crate>/<owner>` | `/api/v1/crates/{c}/owners` (anonymous) | missing: `pending`, step `cargo owner --add` |
| crates | trusted_publisher | `<crate>` | `/api/v1/trusted_publishing/github_configs?crate=` with `CARGO_REGISTRY_TOKEN` | no token, 401 or 403: `unknown`; none matching: `pending`, step (crates.io settings page) |
| search_console | verification | `<domain>` | bridge `GET /sv/webResource` (`dns://<domain>` listed) | absent: `create` |
| search_console | property | `sc-domain:<domain>` | bridge `GET /wm/sites` | absent: `create` |
| search_console | sitemap | `<url>` | bridge `GET /wm/sites/{site}/sitemaps` | absent: `create` |
| search_console | worker | `<name>` | `/accounts/{a}/workers/scripts/{name}/settings` | absent: `create` (§16.8) |
| search_console | worker_secret | `<name>/BRIDGE_TOKEN`, `<name>/SA_KEY` | `…/scripts/{name}/secrets` (names) | absent: `create` when a value source exists (env or terminal), else `pending` + step |
| fly | org | `<org>` | `/apps?org_slug={org}` (Machines API) | 404: `pending`, step `fly:org:<org>`; 401/403/no token: `unknown` |
| fly | app | `<name>` | the same list | absent: `create` |
| fly | region | `<app>` | `/apps/{app}/machines` (`region`) | no machine in the region: `pending`, step; no machines yet: `ok` |
| fly | secret | `<app>/<NAME>` | `/apps/{app}/secrets` (names) | absent: `pending`, step `fly:secret:…` (hoist never sets values) |
| fly | certificate | `<app>/<host>` | `/apps/{app}/certificates` (`hostname`, `status`) | absent: `create`; not issued: `pending`, step `fly:certificate:…` |

Any 403, any missing token or any unreadable parent makes the affected items `unknown` with
the reason (the GitHub, npm and crates readers and the bridge: never an error). A 401 from
GitHub, Cloudflare or the bridge is exit 3 (a dead token must not read as in sync); a 401 from
a registry trust read is `unknown` (§16.6). Human-step ids are `<area>:<kind>:<key>`;
statuses are `pending` (exit 2) or `confirm` (listed, does not change the exit code). Every
step title says how hoist verifies it. Sort order: area, kind, key.

H1-H5 of the provision checklist map to: H1 env secrets `SPLICE_BOT_TOKEN`,
`CLOUDFLARE_API_TOKEN`; H2 app `claude`; H3 app `<provisioner>` and env secret
`PROVISIONER_KEY`; H4 `cloud_environment`; H5 repo + environment. `hoist org check --area
github` replaces the README checklist.

### 16.4 Apply

Order: Cloudflare (records, Pages domains), the bridge Worker (§16.8), Search Console, Fly (§16.7), then GitHub. Each write is one
request; a failed write is exit 1 with the API's message and later writes in the same area
still run. After writing, apply re-reads and reports like `check` (§16.3), so the exit code is
the state after the run.

- **Cloudflare**: `POST /zones/{id}/dns_records` (`ttl` 1, `proxied` for non-TXT), `PATCH` an
  existing record's `content`/`proxied`, `POST /accounts/{a}/pages/projects/{p}/domains
  {name}`. hoist never creates zones and never deletes a record.
  A declared non-TXT record with the same name and type as live ones pairs with a live record
  whose normalised content (trimmed, unquoted, canonical IP, hostname lower-case without trailing
  dot) matches, else with the first live record no other declared record claimed (`update`
  content/proxied); with none left it is a `create`, and each live record is patched at most once.
  So a live same-name same-type record that no declared record matches is patched to a declared
  value (hoist then manages it) and is never deleted; "never deletes" holds for every record.
  Identical declared records are one: the repeat is `ok` ("repeat of an identical declared
  record; claims nothing") and claims nothing. Identical means the same type, name (any case, no
  trailing dot), normalised content and, except for TXT, `proxied`. Two declared records that
  differ only in `proxied` are a config error (exit 3): Cloudflare holds one record per type,
  name and content. Live records are read once per name as compared (any case, no trailing dot). When the zone or the record list cannot be read, the repeat adds
  no second `unknown` item. A TXT value compares joined: a live `"a" "b"` (quoted chunks) matches
  a declared `ab`. A record list without `result_info.total_pages` is read page by page until a 404, an empty, a
  short or a repeated page; any other failure of a later page (403, a 5xx, a body that is no
  list) is what it is on page 1 (`unknown` or exit 3), never a silent partial list. Records are
  queried by the name as compared (`?name=` lower case, no trailing dot).
  A declined prompt writes nothing, marks each pending create/update `not applied: declined` and
  exits 1 (the would-be writes stay drift).
- **Search Console** (per site, in order): if not verified, `POST /sv/token`
  (`{"site":{"type":"INET_DOMAIN","identifier":<domain>},"verificationMethod":"DNS_TXT"}`) →
  `token`; create the TXT record `<domain> <token>` in `zone` through the Cloudflare client
  unless it is there; `POST /sv/webResource?verificationMethod=DNS_TXT`. A refusal of that
  insert after a new record is DNS propagation: the item is `pending` with step
  `search_console:verification:<domain>` "re-run `hoist org apply` in a few minutes" (exit
  2). Then `PUT /wm/sites/{seg(site)}` and `PUT /wm/sites/{seg(site)}/sitemaps/{seg(url)}`.
  `plan`/`check` never POST to the bridge (the token request is a POST, so it is apply-only).
- **GitHub**: writes (the `provision` environment with its one deployment branch, no reviewers)
  run only inside GitHub Actions with an app installation token (`GITHUB_ACTIONS=true` and a
  `ghs_` token, e.g. from `actions/create-github-app-token` with the provisioner app): the
  documented path is a workflow in the provision repo, environment `provision`, that runs
  `hoist org apply --area github --yes`. The default Actions `GITHUB_TOKEN` also starts with
  `ghs_`, so hoist cannot tell it apart: with it the write fails with 403 (exit 1). Anywhere else (laptop, cloud session) the GitHub items
  stay as planned (`create`/`update`), nothing is written, and the report hint says so. Every
  other GitHub item is a human step: hoist lists and verifies, never performs (create the org,
  install apps, set secret values).

### 16.5 Credentials

Static-header APIs work when a proxy injects the credential (e.g. a cloud environment's
network secret): the process holds a dummy value, the proxy replaces the header. hoist never
needs the real value and never prints one.

| client | env var | header sent | dummy when proxy-injected |
| --- | --- | --- | --- |
| GitHub | `GITHUB_TOKEN`, `GH_TOKEN`, `gh auth token` | `Authorization: Bearer` | not supported for org apply (needs an app token in Actions); read-only reads work with any injected token |
| Cloudflare | `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID` (not secret) | `Authorization: Bearer` | `CLOUDFLARE_API_TOKEN=proxy-injected` |
| npm | `NPM_TOKEN` (optional, trust reads only) | `Authorization: Bearer` | `NPM_TOKEN=proxy-injected` |
| crates.io | `CARGO_REGISTRY_TOKEN` (optional, trust reads only) | `Authorization: <token>` on GETs (no `Bearer`, as cargo sends it) | `CARGO_REGISTRY_TOKEN=proxy-injected` |
| Search Console bridge | `HOIST_SEARCH_CONSOLE_TOKEN` | `Authorization: Bearer` | `HOIST_SEARCH_CONSOLE_TOKEN=proxy-injected` |
| Fly.io | `FLY_API_TOKEN` | `Authorization: Bearer` | `FLY_API_TOKEN=proxy-injected` |

API bases: `HOIST_GITHUB_API`, `HOIST_CLOUDFLARE_API`, `HOIST_NPM_REGISTRY`,
`HOIST_CRATES_API`, `HOIST_FLY_API` (default `https://api.machines.dev/v1`), and the bridge from `search_console.bridge` or
`HOIST_SEARCH_CONSOLE_BRIDGE` (env wins; tests point it at the fake). A missing Cloudflare
token makes Cloudflare items `unknown` in `plan`/`check`; `apply` with a `[cloudflare]` section
in scope exits 3 without it (the writes cannot be known without reading). A missing bridge URL
or token makes Search Console items `unknown` in `plan`/`check` and is exit 3 in `apply`.

### 16.6 Answers to the open questions of #65

- **Scope**: D-026 (`decisions/decisions/026-hoist-org-scope.md`).
- **crates.io trusted publishing by API token** (not verified against the live API; checked
  only against the crates.io source and docs as of 2026-11): the read is
  `GET /api/v1/trusted_publishing/github_configs?crate=<name>` and the docs describe API-token
  access, but whether a token without a browser session is accepted is **unknown** until run
  on a canary. hoist therefore only reads it and treats 401/403 as `unknown`; adding a config
  stays a human step on the crate's settings page. Verified: crate owners read anonymously.
- **npm trust via a granular token with 2FA bypass**: unknown; the trust read uses the same
  endpoint as `npm trust list` (§13). `hoist release bootstrap` is unchanged.
- **Search Console bridge**: a minimal reference Worker ships in
  `hoist/examples/search-console-bridge/` (docs, not a tool or a hull piece). The owner deploys it
  in their own Cloudflare account with the service-account key as a Worker secret and one
  static bearer token. It forwards only `/sv/*` (Site Verification v1) and `/wm/*`
  (Webmasters v3) to Google with a minted, cached access token. Since D-029 hoist deploys it
  itself (§16.8); deploying by hand with wrangler still works.

### 16.7 Fly.io (`[fly]`, D-029)

Fly.io is section `[fly]` of `org.toml`, with the engine of the other sections (items, human
steps, `--json`, D-020 exit codes). It uses the Machines HTTP API (`Service::Fly`, base
`HOIST_FLY_API`, default `https://api.machines.dev/v1`), not the `fly` CLI (which `dns` and the R2
sink still use), so a proxy-injected static credential works (§16.5): the process holds
`FLY_API_TOKEN=proxy-injected`, the proxy sets the real `Authorization: Bearer`.

- Reads (GET only): `/apps?org_slug=`, `/apps/{app}/machines`, `/apps/{app}/secrets`,
  `/apps/{app}/certificates`. No token, 401, 403 or an unreadable answer is `unknown` with the
  reason (a 401 is not exit 3 here: Fly answers 401 for tokens scoped to another org). An org that
  answers 404 is `pending` with the human step `fly:org:<org>`. Without a token one
  `confirm` step `fly:token:FLY_API_TOKEN` says how to create it (`fly tokens create org`).
- Writes (`apply`, after the confirmation or `--yes`): `POST /apps {app_name, org_slug}` for a
  missing app, then `POST /apps/{app}/certificates/acme {hostname}` for a missing certificate
  (also for an app created in the same run). A refused write is exit 1 with the API's message.
  `apply` with a `[fly]` section and no token is exit 3.
- Never done: setting a secret value (values would have to pass through hoist; the step prints
  `fly secrets set NAME -a APP`, which prompts or reads stdin, and hoist verifies the name),
  deleting anything, creating the org or its token, moving machines (a region mismatch is a
  `pending` step: set `primary_region` and deploy), IP allocation (GraphQL only; not covered).
- The secrets and certificates endpoints of the Machines API are as documented by Fly (2026-11);
  like §16.6's registry reads they are verified against fakes only until a first real run.

### 16.8 Search Console bridge deploy (`[search_console.worker]`, D-029)

`[search_console.worker] name = "<script>"` makes `hoist org` deploy the bridge: the Worker source
ships inside the binary (`src/org/bridge_worker.js`; `examples/search-console-bridge/` keeps the
README and a `wrangler.toml` that points at it). It needs the Cloudflare account id and a
Cloudflare token with Workers Scripts: Edit, and uses the Cloudflare client.

- Items: `search_console/worker` (`GET …/scripts/{name}/settings`; absent is `create`) and
  `search_console/worker_secret` for `BRIDGE_TOKEN` and `SA_KEY` (`GET …/scripts/{name}/secrets`,
  names only).
- Writes, in order: `PUT /accounts/{a}/workers/scripts/{name}` (multipart: `metadata` with
  `main_module` and `compatibility_date`, and the module), `POST …/subdomain
  {"enabled":true}` (workers.dev), then `PUT …/secrets {name, text, type:"secret_text"}` per
  missing secret. The upload carries the tag `hb-<12 hex digits of the script's SHA-256>` and `keep_bindings: ["secret_text"]`; an existing Worker whose settings lack the current tag is `update` (drift in `check`) and redeployed with its secrets kept. The tag is read from `GET .../settings` `result.tags`.
- Secret values: env `HOIST_BRIDGE_TOKEN` (32+ characters), `HOIST_BRIDGE_SA_KEY` or
  `HOIST_BRIDGE_SA_KEY_FILE` (the service-account JSON, validated for `client_email` and
  `private_key`), else a hidden prompt (`rpassword`) on a terminal. Values are read and validated
  before the first request (a bad one is exit 3, nothing written), go only into the request body
  and never into argv, items, JSON or logs. Without a source the secret item is `pending` with one
  step (`search_console:worker_secret:<name>/<SECRET>`) telling the owner to run apply in a
  terminal or set the variable.
- The sites (§16.3) read through the bridge only when the Worker and both secrets are `ok`; until
  then they are `unknown` ("run `hoist org apply` again once search_console/worker is ok"), so
  one `apply` deploys and a second one verifies and registers the sites. `search_console.bridge`
  (or `HOIST_SEARCH_CONSOLE_BRIDGE`) is the Worker URL `https://<name>.<account>.workers.dev`;
  `HOIST_SEARCH_CONSOLE_TOKEN` is the same value as `BRIDGE_TOKEN` (the proxy injects it).
- Human steps that remain: the Google Cloud project, the two APIs, the service account and key;
  the account's workers.dev subdomain (once, in the Cloudflare dashboard).

## 17. System description (`system.toml`, `hoist system`)

Decision D-031. Every repo carries a machine-readable description of the external systems it
uses and of every credential it holds, so no secret grows unknown. `system.toml` at the repo root
is cleartext TOML and holds **names and metadata, never values**. hoist owns the format; the JSON
Schema is `hoist/schema/system.schema.json` (draft 2020-12, `additionalProperties: false`
everywhere). This section was asked for as "§16"; §16 was already `hoist org`, so it is §17.

### 17.1 CLI

```
hoist system init    [--print]                 # draft system.toml from the repo; writes only if absent
hoist system check   [--file PATH] [--live]    # offline checks (17.4); --live adds per-provider reads (17.5)
hoist system explain [--file PATH] [--catalog PATH] [--write | --check]  # SYSTEM.md on stdout; --write writes it, --check diffs it
hoist system stamp   ID --created DAY [--expires DAY|never] [--by WHO] [--via TEXT] [--ref REF] [--file PATH]
hoist secrets rotate ID                        # rotate a system.toml credential (17.8)
```

`--file` defaults to `system.toml` in `-C DIR`. `command` in `--json` is `system init`,
`system check`, `system explain`, `system stamp`; the envelope is the usual one object
`{version:1, command, ok, exit_code, items, human_steps}`. Exit codes (D-020 with hoist's
overrides): 0 ok · 1 drift (a check failed; `explain --check`: SYSTEM.md is stale) · 2 a human
step is pending (rotation due) · 3 usage, config or API error (missing file, invalid TOML,
unknown key, bad enum/date/duration, duplicate id, reference to an undeclared provider).
Items have `area = "system"` (`secrets rotate` also reports `github`, `cloudflare`, `fly` items
for storages and tokens). No command prints a secret value: offline commands never read
one; `--live` and `secrets rotate` read token values from env only (never argv) and never print
them (canary tests).

### 17.2 `system.toml`

```toml
version = 1                      # required, must be 1

[system]                         # required
name = "keelstackhq/keelstack"   # required
owner = "urbanisierung"          # required: who answers for the system
description = "…"

[[provider]]                     # one per external system
id = "cloudflare"                # unique; github|cloudflare|fly|npm|crates|gsc|anthropic|…
capability = "dns+cdn"           # catalog capability (17.6): paas.container, dns+cdn,
                                 # registry.npm, registry.crates, vcs+ci, search-console, llm.api…
account = "keelstackhq"          # account, org or project at the provider
console = "https://dash.cloudflare.com/"
docs = "https://developers.cloudflare.com/"
clis = [{ tool = "wrangler", version = "4.40.0", mise = "npm:wrangler" }]
alternatives = ["bunny", "fastly"]   # catalog provider ids for the same capability

[[credential]]                   # one per secret (or non-secret value stored as a secret)
id = "site-deploy"               # unique slug [a-z0-9][a-z0-9._-]*
provider = "cloudflare"          # must name a [[provider]]
kind = "api_token"               # api_token|deploy_token|app_key|sa_key|ssh_key|age_key|other
role = "deploy"                  # deploy|dns-edit|publish|read|sign|review|config|…
purpose = "Deploy site/ to Pages project keelstack-landing"   # required; "TODO" fails check
owner = "urbanisierung"          # required
principal = "token keelstack-site"   # who the provider sees (token name, app, account)
scopes = ["Account.Cloudflare Pages:Edit"]
resources = ["pages:keelstack-landing"]
created_at = "2026-11-21"        # YYYY-MM-DD
created_by = "urbanisierung"
created_via = "Cloudflare dashboard > API Tokens > Create (template Edit Cloudflare Pages)"
expires_at = "2027-02-19"        # YYYY-MM-DD or "never"; required
max_ttl = "90d"                  # <n>d|w|m|y: expires_at - created_at must not exceed it
rotate_every = "90d"             # due once created_at + rotate_every <= now
rotation = { strategy = "assisted", command = "hoist secrets rotate site-deploy", steps = ["…"] }
storage = [{ kind = "gh-env-secret", repo = "keelstackhq/keelstack", env = "site", key = "CLOUDFLARE_API_TOKEN" }]
consumers = [{ workflow = "deploy-site.yml", job = "deploy", environment = "site" }]
provider_ref = "token id 0123…"  # the provider's id for it (no value)
status = "active"                # active|deprecated|revoked (default active)
keyless_exempt = "…"             # why keyless (17.4 `keyless`) does not apply here
notes = "…"

[[trust]]                        # keyless trust that replaces a long-lived credential
provider = "npm"
kind = "oidc-trusted-publishing" # oidc-trusted-publishing|github-app|wif
subject = "keelstackhq/keelstack:release.yml@environment:release"
replaces = "publish"             # the role it stands in for
```

- `storage[].kind`: `gh-secret` (repo secret: `repo`, `key`), `gh-env-secret` (`repo`, `env`,
  `key`), `sops` (`path`, `key`), `fly-secret` (`app`, `key`), `worker-secret` (`app` = the
  Worker, `key`). `key` is the secret's name there and is required for every kind.
- `consumers[]` is either `{workflow, job, environment?}` (a GitHub Actions job: `workflow` is the
  file name under `.github/workflows/`) or `{runtime = "fly:app" | "worker:name" | "…"}` (read
  outside Actions; not checked offline).
- `rotation.strategy`: `auto` (hoist rotates: `hoist secrets rotate NAME`), `assisted` (hoist
  prints the steps and does part), `manual` (only `steps`).
- Durations: `^[1-9][0-9]*[dwmy]$`; `m` and `y` are calendar months (`y` = 12 months).
- The secret names a credential stands for are its `storage[].key` values. `GITHUB_TOKEN` is
  never a credential.

**`[[postgres]]` (Fly Managed Postgres).** Creating the cluster, databases, roles and connection
secrets is an owner step (`docs/owner.md`); hoist only checks.

```toml
[[postgres]]
cluster = "acme-db"                     # required: name in `fly mpg list`
org = "acme"                            # optional: `fly mpg list --org`
app = "myapp"                           # required: Fly app that receives the secrets
databases = ["app_staging", "app_production"]   # must exist
roles = ["co_owner", "co_app", "co_system"]     # must exist (names are yours, not fixed)
secrets = ["DATABASE_URL", "DATABASE_DIRECT_URL"]   # default as shown; names only, set on `app`
```

`system check --live` runs `fly mpg list [--org o] --json`, then `fly mpg databases list <id>
--json` and `fly mpg users list <id> --json` (read-only, token in env only) and `fly secrets list`
for `app`. Items, kind `postgres`: `<cluster>`, `<cluster>/database:<n>`, `<cluster>/role:<n>`,
`<cluster>/secret:<NAME>`. Present: `ok`. Missing: `pending` plus a human step with the owner
action (exit 2). No token, an old flyctl or a failed command: `unknown` with the fix. Unknown
keys are exit 3; secret values are never read.

### 17.3 `hoist system init`

Drafts `system.toml` from what the repo already says: `${{ secrets.X }}` in
`.github/workflows/*.yml` (job, environment; §4), `hoist.toml` (`[github] optional_secrets`,
`tags_bypass = "deploy_key"` → `RELEASE_TAG_KEY` ssh_key in `tags_key_environment`), `secrets.toml`
(env var names → `sops` storage), `access.toml` (recipients → `age_key`, their `expires`),
`org.toml` (one provider per section; Fly app secret names → `fly-secret`) and `keel.toml`
(`[token]` → `SPLICE_BOT_TOKEN`-style secret in its environment). Providers are guessed from
the name (`CLOUDFLARE_*`/`R2_*` → cloudflare, `FLY_*` → fly, `NPM_*` → npm,
`CARGO_REGISTRY_*`/`CRATES_*` → crates, `ANTHROPIC_*` → anthropic, `*_APP_KEY`/`GH_*` → github,
else `other`); kinds from the name and source. Every unknown field is `"TODO"` (`purpose`,
`owner`, `created_at` omitted). Output is deterministic (sorted by id). It writes `system.toml`
only when absent (item `create`, exit 0); an existing file is left alone (item `ok`, exit 0,
hint `--print`). `--print` never writes and prints the draft on stdout (table mode; `--json`
reports the item only).

### 17.4 `hoist system check` (offline)

Reads `system.toml`, the workflows, `hoist.toml` and `secrets.toml`; no HTTP. Time comes from
`HOIST_NOW` (`timeutil::now_secs`). Item `kind`, action and meaning:

| kind | action | when |
| --- | --- | --- |
| `undeclared` | drift | a secret read by a workflow, listed in `[github] optional_secrets` or `secrets.toml` has no credential whose `storage[].key` names it |
| `unused` | drift | an `active` credential no workflow reads, with no `runtime` consumer and no key listed in `secrets.toml` or `optional_secrets` |
| `consumer` | drift | a listed `{workflow, job}` consumer does not read any of its keys, or a job reads one and is not listed |
| `expiry` | drift / pending | expired (drift); expires in ≤ 30 days (pending + human step `rotate:<id>`) |
| `rotation` | pending | `created_at + rotate_every <= now` (human step `rotate:<id>`) |
| `metadata` | drift | `purpose` empty or `TODO`, `owner` missing or `TODO`, `expires_at` missing, `created_at` missing (no dates for `role = "config"`: a non-secret value such as an account id kept as a secret) |
| `max_ttl` | drift | `expires_at - created_at > max_ttl`, or `expires_at = "never"` with a `max_ttl` |
| `keyless` | drift | a long-lived credential where keyless exists: npm/crates `publish` (OIDC trusted publishing), a GitHub `api_token` (a GitHub App), an `sa_key` of provider `gsc`, `google` or `gcp` (workload identity federation); or an `active` credential whose role a `[[trust]]` on its provider `replaces`. `keyless_exempt` (a reason) silences the first three, never a `[[trust]]` replacement (revoke the credential) |
| `credential` | ok | one summary item per credential when nothing above fired |

`deprecated` and `revoked` credentials are checked only for `undeclared` matching (a revoked
credential still read by a workflow is `consumer` drift). Exit policy as `hoist check`: 1 on any
drift, else 2 on any pending, else 0.

The weekly `system-check.yml` (hull templates and this repo) and this repo's PR CI (`ci-hoist`)
list every drift, but treat exit 1 whose drift items are all `metadata` (a fresh seed's TODO
owners and missing dates; `hoist system stamp` clears them) as a warning, not a failure: a new repo
is not red from week one. Dates are never seeded at render or `init` time (they come from the
provider's console). Any other drift kind, or exit 3, fails.
The weekly workflow is two jobs with one behaviour everywhere (title `system.toml: drift or
credentials to rotate`, label `system-check`, no cancel-in-progress): `check` (`contents: read`)
runs `system check --live --json` and the offline check and uploads both reports; `report`
(`issues: write`, no checkout, no repo code) edits the one issue with jq and gh, defusing `@`
and backticks, and fails on the live exit as above (2, a rotation due, passes).

### 17.5 `hoist system check --live`

`--live` runs one probe per provider (`src/system/live/*.rs`, trait `LiveProbe { provider,
answers, probe, sweep }`, `LiveResult::{Ok, Drift, Unknown}`) and adds one item `kind = "live"`
per active credential, plus sweep items. Probes send **GET requests only** (tests assert it) to
bases from `HOIST_GITHUB_API`, `HOIST_CLOUDFLARE_API`, `HOIST_NPM_REGISTRY`, `HOIST_CRATES_API`,
`HOIST_GOOGLE_API`; Fly runs the read-only `fly tokens list -a APP --json` and
`fly secrets list -a APP --json` (`HOIST_FLY`, token only in the child's env). A credential's own
value is used when an env var named by one of its `storage[].key` is set (a job that reads it);
else the provider token below. hoist only ever reads the token env names a provider owns
(`github`: `GH_TOKEN`, `GH_PAT` (`GITHUB_TOKEN` is the job's own, never a credential's value);
`cloudflare`: `CLOUDFLARE_API_TOKEN`; `fly`: `FLY_API_TOKEN`, `FLY_ACCESS_TOKEN`; `npm`:
`NPM_TOKEN`; `crates`: `CARGO_REGISTRY_TOKEN`; `google`/`gcp`/`gsc`:
`GOOGLE_OAUTH_ACCESS_TOKEN`), never an arbitrary env var: a storage key with any other name is
not read, and when no owned token is set the item is `unknown` naming that key and the env name
to export the value as. A missing token, a 401/403 or an API error is `unknown` with a fix,
never a failure of the check; exit codes stay 17.1 (`unknown` alone is exit 0).

| provider | token (env) | reads | drift when |
| --- | --- | --- | --- |
| `cloudflare` | `CLOUDFLARE_API_TOKEN` (+ `CLOUDFLARE_ACCOUNT_ID`) | `GET /user/tokens`, `/accounts/{id}/tokens`; `/user/tokens/verify` with the credential's own value | token (matched by `provider_ref`: id or `hoist:` name) missing, not `active`, expiry differs from `expires_at`, a declared `scopes` entry is not a permission group name |
| `github` | `GITHUB_TOKEN`/`GH_TOKEN`/`gh` | repo and environment secret lists of every `gh-secret`/`gh-env-secret` storage; `GET /user` header `github-authentication-token-expiration` with a PAT's own value | declared storage missing or older than `rotate_every` (`live_storage`); a secret in a listed scope no credential declares (`undeclared`); PAT expiry differs |
| `fly` | `FLY_API_TOKEN` | `fly tokens list`, `fly secrets list` (app from `fly-secret` storage or `resources = ["app:NAME"]`); with `[[postgres]]` also `fly mpg list`, `fly mpg databases list`, `fly mpg users list` (below) | token missing, revoked or other expiry; `fly-secret` missing; undeclared app secret |
| `npm` | `NPM_TOKEN` | `GET /-/npm/v1/tokens` | token (by key or masked prefix) missing; `readonly` against `role` (publish/read); expiry when listed |
| `crates` | `CARGO_REGISTRY_TOKEN` | `GET /api/v1/me/tokens` (crates.io may refuse API tokens here: `unknown`) | token missing or expired; declared scopes not granted |
| `google` (`gcp`, `gsc`) | `GOOGLE_OAUTH_ACCESS_TOKEN` | `GET /v1/projects/{p}/serviceAccounts/{principal}/keys?keyTypes=USER_MANAGED` | key (`provider_ref` = key id) missing, disabled, other `validBeforeTime`; other user-managed keys still active |

`provider_ref` is how a probe finds the credential: without it the item is `unknown` ("set
provider_ref …"). Providers without a probe stay `unknown` ("no live probe for <provider>").
A credential's own value (its storage key read from env) is only ever sent to its own
provider's API: the Fly sweep uses `FLY_API_TOKEN` or the value of a credential whose provider
is `fly`, never another provider's. Every `fly` child hoist runs starts from an empty env plus `PATH`, `HOME`, `TMPDIR`, the proxy
vars (`HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`, `ALL_PROXY`, upper and lower case), the CA vars
(`SSL_CERT_FILE`, `SSL_CERT_DIR`, `NODE_EXTRA_CA_CERTS`), fly's config dir (`FLY_CONFIG_DIR`,
`XDG_CONFIG_HOME`), the Windows process basics (names matched in any case there), and
`FLY_API_TOKEN`: the operator's, or the credential's own value where a probe sends it (never
`FLY_ACCESS_TOKEN` or another tool's token). An app whose secrets cannot be listed (no token, a failed
`fly secrets list`) is a `live` item `fly:<app>` (`unknown`, with the fix). `provider_ref`
matches an id first; a name that matches several tokens is `unknown` ("set it to the token id");
an npm masked-prefix match needs a `provider_ref` word of at least 8 characters.

### 17.6 Org catalog of alternatives

Data only. It ships in the decisions channel as the piece `catalog`
(`decisions/channel/pieces/catalog/files/catalog.toml`, owned file `catalog.toml` at the repo
root; add it with `--piece catalog`). `system.toml` `alternatives` and `capability` name its ids.
Unknown keys, `version` other than 1, a duplicate capability or alternative id and an
alternative whose `capability` no `[[capability]]` declares are exit 3.

```toml
version = 1
[[capability]]
id = "paas.container"            # unique
description = "Run a container behind HTTPS"
[[alternative]]
id = "fly"                       # provider id, unique
capability = "paas.container"    # must name a [[capability]]
name = "Fly.io"
docs = "https://fly.io/docs/"    # optional
keyless = ["oidc"]               # keyless auth the provider offers (may be empty)
migration = "flyctl deploy from the same Dockerfile; move secrets with `fly secrets import`"
```

The shipped capabilities are `vcs+ci`, `dns+cdn`, `paas.container`, `registry.npm`,
`registry.crates`, `search-console`, `llm.api`, `secrets.kv` and `signing`.

### 17.7 `hoist system explain`

Renders `SYSTEM.md` from `system.toml` alone, deterministically (same input, same bytes; no
dates from the clock): a header with name, owner and description; a mermaid `flowchart LR`
(repo → provider → credential → consumer); per provider a table (capability, account, console,
docs, CLIs, alternatives) and one table of its credentials (id, kind, role, purpose, storage,
consumers, created, expires, rotate); a "Rotation" section per credential with `strategy`,
`command` and numbered `steps`; keyless trusts. `--write` writes `SYSTEM.md` next to the file
(item `create`/`update`/`ok`); `--check` is exit 1 when `SYSTEM.md` differs (item `drift`).

With a catalog (17.6) each provider that lists `alternatives` gets, after its table, a table
`id | name | docs | keyless | migration` with one row per listed id, in the order listed; an id the
catalog does not know shows `not in the catalog`. The catalog is `--catalog PATH`, else the env var
`HOIST_CATALOG`, else `catalog.toml` next to the system file; a path from the flag or the env var
that cannot be read is exit 3, no catalog found leaves the output exactly as without this feature.
`--write` and `--check` use the same lookup, so run them the same way.

### 17.8 Rotation from `system.toml` and `hoist system stamp`

`hoist secrets rotate ID` where `ID` is a `[[credential]] id` of `system.toml` (else the §8.3
legacy `CLOUDFLARE_API_TOKEN` rotation, unchanged; an absent or invalid `system.toml` never
breaks the legacy name, any other name then reports the parse error, exit 3) follows `rotation.strategy`:

- `assisted` / `manual` (or no `rotation`): no request, no write; exit 2 with one item
  `system/rotation/ID` (`pending`) and human steps: each `rotation.steps` entry
  (`rotate:ID:N`, url the provider console), one per storage (where to put the new value), and
  `stamp:ID` ("record it: `hoist system stamp ID --created … --expires …`").
- `auto` (Cloudflare, Fly): four steps, dual-phase — **create** a new credential, **test** it at
  the provider (before any storage holds it, so a dead value never replaces a live one), **set**
  it into every storage (`gh-secret`, `gh-env-secret` sealed; `fly-secret` via
  `fly secrets import --stage -a APP` on stdin, then `fly secrets deploy -a APP`), then **revoke** the old one, only after the test and every
  write passed. Cloudflare: find the old token by `provider_ref`, `POST /user/tokens` (or the
  account endpoint) with its name, policies, `condition` (request.ip) and `not_before` (never
  widened) and `expires_on` = today + `max_ttl` (else
  `rotate_every`, else 90d), verify with `GET /user/tokens/verify` as the new token, `DELETE` the
  old. Roll (`PUT /user/tokens/{id}/value`) is not used: it invalidates the old value at once.
  Fly: a `provider_ref` that is a name is resolved to the token id from `fly tokens list` in the
  preflight (unresolvable: exit 3, "set provider_ref to the Fly token id"); `fly tokens create deploy -a APP --expiry <hours>h` (value read from stdout, never argv),
  test `GET /apps/APP` with it, `fly tokens revoke OLD_ID`. Preflight errors (no token, no
  `provider_ref`, a storage hoist cannot write such as `sops` or `worker-secret`, another
  provider) exit 3 before any write. Right after the create, before the test and any storage write,
  the new id is appended to `rotation.pending_ref` (and a name `provider_ref` pinned, below), so a
  killed rotation leaves no live token that `system.toml` does not name; if that write fails, the new
  token is revoked and the rotation stops, exit 1, nothing stored. The stamp replaces the new id
  with the old one, which is dropped once it is revoked; when the new token is revoked after a failure the file goes back to its earlier bytes, and
  when that revoke fails the id stays recorded. An unknown id is not recorded. A create that fails
  but may have made a token says so: a Cloudflare id without a value is revoked, or, if that fails,
  is human step `revoke-token:ID`; after a failed or empty `fly tokens create` the token list is read
  again and each new id is that human step (never revoked by hoist), else the message says one may
  exist. After the first write failures are items with exit 1 (a
  failed test, or a first write that is definitely refused (§8.3; also a `fly` that does not start),
  revokes the new credential; a partial set, an ambiguous write (§8.3; also any failure of a started
  `fly secrets import`) or a failed `fly secrets deploy` (the value is stored, the machines may still
  run the old one) keeps both, adds human step `partial:ID` naming the new token id and the storages
  where it is, may be and is not stored, and leaves the new id in `rotation.pending_ref` (space-separated ids,
  appended to any already there; never a value); a `provider_ref` that is a name is then set to
`token id OLD_ID` in the same write, since the new token reuses the old one's name). Cloudflare
lookup skips every id in `pending_ref`; an id match wins, else exactly one name match must
remain (several: exit 3, "set it to the old token's id", `hoist system stamp … --ref`). A rerun cannot reuse a pending token (its value is
  never kept), so it mints a fresh one and, once it is stored everywhere, revokes each pending id
  (never the one it just minted) and only then drops it from `pending_ref`; an id whose revoke
  fails stays recorded (plus the `revoke-token:ID` human step). Pending ids are deduped, and an
  id equal to the current token (`provider_ref`, or the id a name ref resolves to) is never
  pending: it is the old token, revoked once, last. On success hoist re-reads `system.toml`, edits that credential (toml_edit,
  comments kept) and writes it atomically (temp file, rename): `created_at` today, `expires_at`, `created_via = "hoist secrets rotate ID"`,
  `provider_ref` when the new id is known (`pending_ref` kept). Order: create, test, set, stamp,
  revoke pending ids, rewrite `pending_ref` to the ids still live (removed when none; a failed
  rewrite is item `system/pending_ref/ID`, exit 1, naming the value to set), revoke the old one
  last. A failed stamp is item `system/stamp/ID` (exit 1)
  with human step `stamp:ID` (`hoist system stamp ID --created … --expires … --ref NEW_ID`);
then the pending ids are not revoked (item `pending`, "kept ID"): `pending_ref` still names them,
so the next rotation revokes them (it also still names the new id, which is ignored once the `stamp:ID` step
has put it in `provider_ref`); the old token, replaced everywhere, is still revoked.

`hoist system stamp ID --created DAY [--expires DAY|never] [--by WHO] [--via TEXT] [--ref REF]`
records a rotation done by hand: it sets those keys of that credential only (other bytes kept;
it never touches `rotation.pending_ref`, so tokens a partial rotation left live stay recorded and
the next `hoist secrets rotate ID` revokes them; revoke them by hand and remove the key to end it sooner),
re-validates the file and writes `system.toml` (or `--file PATH`, relative to `-C`) (no HTTP, never commits). Item
`system/stamp/ID` (`update`, or `ok` when nothing changed); exit 0; unknown id or bad date exit 3
with nothing written.

`fly secrets deploy` fails on an app without machines ("no machines available to deploy"). When
`fly machine list -a APP --json` is then empty, the staged secret is what the first deploy takes: the
write counts as done. Machines that `fly secrets deploy` does not manage (`fly machine run`) still run the
old value, so they make it a failure: update or remove them, then rotate again.

`fly secrets import` and `fly secrets deploy` get 10 minutes each (here and in §6.2). At the deadline
`fly` is killed: a killed import may have stored the value (ambiguous), after a killed deploy it is
stored but maybe not live. The message of a failed deploy ends with the last 300 characters of its
stderr on one line, with the secret values passed in and `FLY_API_TOKEN` replaced by `[redacted]`.

## 18. Fleet rollout (`cells.toml`, `hoist fleet`)

keelstack K9 (CompanyOS plan §2.6): one image, many cells. `hoist fleet` rolls ONE image digest
over the cells listed in `cells.toml` (repo root, or `--file PATH`), wave by wave, health-gated.
Provider-neutral: the cell's `driver` says how to deploy; the engine is the same.

### 18.1 CLI

```
hoist fleet plan    --digest sha256:<64 hex> [--file PATH]
hoist fleet rollout --digest sha256:<64 hex> [--file PATH] [--rollback-wave]
```

- `plan` is a dry run: parses and validates the file, runs no subprocess and sends no HTTP;
  one item per cell, in rollout order, `update`, reason = the deploy command and the health gate.
  Exit 0 (3 on a bad file or digest).
- `rollout` runs the cells. Per cell: learn the previous image, deploy, health-gate. Items
  `fleet/cell/NAME`: `ok` (deployed, `verify` = the gate), `drift` (failed; the reason says
  what failed and what the rollback did), `pending` (not started: an earlier cell failed).
  With `--rollback-wave` the healthy cells of the failed cell's wave are rolled back too and
  reported `drift`. Exit 0 all healthy; 1 on the first failure (the rest is untouched; cells of
  earlier waves keep the new digest, they were healthy). Running the same command again after
  the fix is safe: deploying a digest a cell already runs is a no-op for the drivers.
- Stdout stays one report object; the deploy commands' own output goes to stderr.

### 18.2 `cells.toml`

JSON Schema `hoist/schema/cells.schema.json`; unknown keys, a missing driver table, an unknown
wave, a duplicate name, or an unknown placeholder exit 3 naming the file and key. Example:
`hoist/examples/cells.toml`.

- `version = 1`; `image` (registry path, no tag; `{image}` = `<image>@<digest>`, required by `fly`);
  `waves` (order; default `staging, trial, shared, dedicated`).
- `[[cell]]`: `name`, `wave`, `driver` (`fly|command`), `health_url` (http/https),
  optional `health_contains` (body must contain it; `{digest}`, `{cell}` replaced; absent: any
  2xx), `health_timeout_secs` (300), `health_interval_secs` (5), `command_timeout_secs` (900, not 0).
- `driver = "fly"`, `[cell.fly]` `app`, `config`: deploys with `fly deploy --image <image> --app APP
  [-c CONFIG]` (`HOIST_FLY` overrides the program; the config's `release_command` runs the
  migrations). Previous image: `ImageRef` of the newest successful release (`Status` `complete` or
  `succeeded`, highest `Version`) in `fly releases --app APP --image --json`. An empty list, or
  one with only `pending`, `failed` and `interrupted` releases, is a first deploy or its retry
  (nothing good to roll back to; a failed release may still serve and is replaced). The previous image is unknown when no release was successful but one
  may be live: a `running` or unknown status, a success without an image, or 25 releases (all that
  `fly releases` lists). The reason then names the `fly deploy` command to run once by hand.
- `driver = "command"`, `[cell.command]` `deploy`, `rollback`, optional `current`: argument lists
  (never a shell string; use `["sh","-c",...]` on purpose). Placeholders `{image}`, `{digest}`,
  `{cell}`; in `rollback` `{image}` and `{previous}` are the previous image. `current` prints the
  running image (last non-empty stdout line); `{previous}` needs it. Without `current` the
  rollback runs with an empty previous (e.g. `kubectl rollout undo`). This covers AWS ECS, Cloud
  Run, k8s or anything with a CLI.

### 18.3 Rules

- Order: waves as listed, file order inside a wave; cells in a wave run one after another.
- Health gate: GET `health_url` every interval until 2xx (and `health_contains`), else fail after
  the timeout. Anonymous GET, body read up to 64 KiB, never printed.
- First failure (deploy exit != 0, gate timeout, or previous image unknown, which deploys
  nothing): stop, roll the failed cell back to its previous image and gate it for 2xx, skip the rest.
- Command deadline: each `deploy`, `rollback` and `current`/`fly releases` command runs in its own
  process group for at most `command_timeout_secs`. On expiry hoist sends the group SIGTERM, so flyctl
  can release its machine leases, and SIGKILL after 5s (non-unix: kills the command only, at
  once) and counts it as failed, with a message naming the deadline; so a hung deploy is
  rolled back. Output is read for at most 1s after the command ends, even if a child keeps the pipe
  open. SIGINT and SIGTERM are passed on to the group; hoist kills what is left, then ends.
- Secrets: never in `cells.toml`, never printed. Subprocesses inherit the caller's environment
  (locally through `sops exec-env`, D-032); no GitHub environment secrets are used.

## 19. Resources and secrets sync (`sync.toml`, `hoist sync`)

One file says which resources must exist, which secrets belong where and which store holds their
values. `plan` shows the difference, `apply` makes it so, `rotate` replaces a value everywhere and
`import` writes down what already exists. It is for app secrets at GitHub, Cloudflare and Fly.io; the stack's own
credentials keep their commands (§8, §17.8), and secrets repos stay as they are (§15): a sops file can
be a store.

### 19.1 CLI

```
hoist sync plan  [--file PATH] [--target ID]...
hoist sync check [--file PATH] [--target ID]...
hoist sync apply [--file PATH] [--target ID]... [--yes] [--prune]
hoist sync rotate NAME... [--file PATH] [--yes] [--stdin]            # §19.8
hoist sync import [--file PATH] [--target ID]... [--match TEXT]... [--repo O/N] [--fly-org SLUG]... [--write]   # §19.9
hoist sync overview [--fly-org SLUG]... [--write]                    # §19.10
```

- `plan`, `check`, `import` and `overview` send GET requests only. `plan` exits 0; `check` exits 1 on `create`, `update` or
  `drift` (an `unknown` alone never fails, as in §3).
- `apply` lists the changes and asks (`--yes` without a terminal), writes, reads back and reports like
  `check`. A "no" exits 1.
- `apply` writes nothing at all, exit 1, when a value it must send is missing in its store, a place
  does not exist or may not hold secrets, or a place or resource cannot be read. `--target` picks the
  ones that work. A Worker that is not deployed yet is `pending` (exit 2) and does not stop the rest;
  a Fly app or Pages project that a picked `[[resource]]` makes counts as there.
- Order: resources, access keys, generated values, then secrets. A failure in the first three stops
  before any secret is sent. Only what was in the confirmed plan is written.
- `--target` takes an id (`fly/my-app`, `github/o/r:prod`) or a type (`github`, `cloudflare`,
  `cloudflare-worker`, `cloudflare-pages`, `fly`, or a resource type of §19.7).
- Items: `github/secret`, `github/environment-secret`, `cloudflare/worker-secret`,
  `cloudflare/pages-secret`, `fly/secret` with key `<place>/<NAME>`; `<area>/sync-target` for a
  place as a whole; `sync/target` for one that left the file; `sync/new-secret` for a value hoist
  makes; resources: `cloudflare/r2_bucket`, `r2_cors`, `r2_lifecycle`, `r2_token`, `kv_namespace`,
  `d1_database`, `queue`, `pages_project` and `fly/app`.
- **Agent sessions** (`CLAUDECODE`, `CLAUDE_CODE_REMOTE`): `apply` and `rotate` are
  refused (exit 2, a human step).
  `plan` and `check` read no store: they compare names, and a secret that exists is `unknown`. `import` reads names only, so it works.

### 19.2 `sync.toml`

JSON Schema `hoist/schema/sync.schema.json`, example `hoist/examples/sync.toml`. Unknown keys are an
error. It holds names only. An error gives the position of a wrong name and never quotes it, and a name
or key that starts like a known credential (`ghp_`, `sk-`, …) is refused.

- `repo = "owner/name"`: the project's repo, for `github` targets that name none (default: `origin`).
  `status`: `active` (default), `paused` or `retired`, used only by `overview` (§19.10).
- `[cloudflare]`: the account and the permissions of hoist's Cloudflare token (§19.11).
- `version = 1`; `store`: the default store; `[stores.<name>]`: §19.3; `[[target]]`: §19.5;
  `[[resource]]`: §19.7.
- `secrets` lists names, or `{ name, key, store }` when the store's key or the store differs. The
  store is the secret's, else the target's, else the file's.
- `{ name, generate = "hex" | "base64" | "base64url", bytes = 32 }` (16 to 512): when the store has no
  value, `apply` makes a random one, keeps it in the store and then sends it. It never does so when a
  place already has the secret (data may be encrypted with that value; `rotate` replaces it), or when
  a place left out with `--target` uses the same key.
- `{ name, optional = true }`: it works without this secret. With no value in the store and none at the
  provider it is `ok` and stops nothing; `rotate` sets it later. Not with `generate`.
- `{ name, managed_by = "hoist apply" }`: another tool writes this secret. hoist sync only looks whether it
  is there: `ok`, or `drift` when it is missing, which never stops `apply`. Nor does the place of a target
  with no secret of hoist sync's own, when it does not exist, is refused or cannot be read (`unknown` alone
  is exit 0, also after `apply`). `apply`, `rotate` and `--prune`
  never touch it. The text (letters, digits, spaces, `._/:@-`, up to 80) names the tool to use and is
  only printed. It takes no other field.
- A place is declared once. With `[github] secret_scope = "environment"` in `hoist.toml`, the own
  repo as a target needs an `environment` (§8.6).

### 19.3 Stores

Each store is read once per run. An empty value counts as missing. So does every value of an env file that
does not exist yet, with a warning that names the file: a new `sync.toml` can be planned at once.

| `type` | Reads | Notes |
| --- | --- | --- |
| `ee` | `~/.config/envvars/<file>` | The files the owner's picker `ee` (urbanisierung/ee) sources |
| `dotenv` | `file`, relative to `sync.toml` or `~/` | Refused when git does not ignore it, or the file it links to |
| `sops` | `file`, the same | `sops decrypt` with your own age key; refused in CI (§15.7.2 guards that) |
| `env` | hoist's environment | Never hoist's own credentials (`GITHUB_TOKEN`, `FLY_API_TOKEN`, …) |
| `command` | the stdout of `command` | One run per key, `{key}` replaced, no shell, 60 s, 1 MiB, one trailing newline removed |

- New values (`generate`, `credentials`, `rotate`) go into the store first. `ee` and `dotenv`: in place
  of the old one, else on a new line; the rest of the file stays, a new file is mode 0600. `sops`:
  `sops set` with the value on stdin (sops 3.13.3). `command`: the store's `write = [...]`, which
  reads the value on stdin. `env` cannot keep one.
- hoist parses env files and never runs them. An `ee` file is shell: quotes, escapes, `export`, `set -a`
  and values over several lines read as in `sh`; a value that needs a shell (`$X`, `$(…)`, a backtick,
  `~`) or a line that is no assignment is an error with its line number. In a `.env` file `$` is an
  ordinary character and `\n` in double quotes is a newline.
- `sops` and `command` run without hoist's own credentials in their environment, in their own process
  group and without stdin (but for a new value): unlock the tool first. Their messages are not shown. Unix only.
- `sync.toml` can name a program: read it before you run `hoist sync` in a repo you do not trust.

### 19.4 State

No provider gives a secret back, so hoist keeps what this computer pushed:
`$XDG_STATE_HOME/hoist/sync/<folder>-<hash>.json` (default `~/.local/state`), mode 0600, one per
`sync.toml` path. Per secret: an HMAC-SHA256 of the value (random key in the same file), the
provider's marker and the time. Never a value.

| Found | Action |
| --- | --- |
| Not at the provider | `create` |
| There, not in the state, no value in the store | `unknown`: left as it is until the store has a value |
| There, not in the state | `update`: this computer never pushed it |
| The value's hash differs | `update`: the store changed |
| The marker differs (GitHub `updated_at`, Fly digest) | `update`: changed outside hoist |
| An earlier write was not confirmed | `update` |
| All equal | `ok` |
| In the state, not in `sync.toml` | `drift`; `apply --prune` deletes it |
| The same, but the marker differs or hoist's write was never confirmed over a secret that was there before | `unknown`: hoist leaves it |

- Cloudflare gives no marker: a value changed there by hand is not seen.
- Secrets hoist never pushed are not mentioned and never deleted.
- Losing the file is safe: the next `apply` writes every secret once more. So does every run on a
  fresh CI runner.
- The state is saved before and after each target's write, so a stopped run never counts an
  unconfirmed write as done. A refused write leaves the entry as it was.
- A write that cannot be read back is a failure (exit 1); the next `apply` writes it once more.

### 19.5 Targets

| `type` | Fields | Write |
| --- | --- | --- |
| `github` | `repo` (default: the file's `repo`, else `origin`), `environment`, `allow_unknown_plan` | Sealed box, one PUT per secret |
| `cloudflare-worker` | `worker`, `account` (default: `CLOUDFLARE_ACCOUNT_ID`) | `PATCH …/scripts/<worker>/secrets-bulk`, up to 100 per request: one new version, live at once |
| `cloudflare-pages` | `project`, `environment` (`production`, `preview`), `account` | One `PATCH` of the project; live with the next deployment |
| `fly` | `app`, `deploy` (default `true`) | One `POST /apps/<app>/secrets`, then `fly secrets deploy` |

- Tokens as in §8.1 and §16.5: `GITHUB_TOKEN` (Secrets and Environments write), `CLOUDFLARE_API_TOKEN`
  (Workers Scripts or Pages edit), `FLY_API_TOKEN`.
- GitHub: a private repo on GitHub Free is refused (D-032). When the token cannot see the plan it is
  refused too, unless `allow_unknown_plan = true`. A repo that cannot be read gets nothing.
- A failed request of one target does not stop the other targets; exit 1.
- Fly: the values go through the API as JSON, so any value arrives as it is. A failed `fly secrets
  deploy` leaves them stored; the state keeps that, `check` stays 1 and the next `apply` only restarts.
  `deploy = false` never restarts: the app's next deploy takes them. A restart needs flyctl (`fly` on
  PATH, or HOIST_FLY): without it `apply` and `rotate` write nothing at all, exit 3.
- `fly secrets deploy` asks for at least the secrets version that flyctl's own last `fly secrets set`
  saved in its config; it cannot know hoist's write. hoist runs it with an own empty config folder
  (`$XDG_STATE_HOME/hoist/fly-config`): without a saved version Fly takes the current one.

### 19.6 In CI

`hoist secrets exec --env E --keys A,B -- hoist sync apply --yes` with an `env` store: `exec` keeps the
guards of §15.7.2. The provider tokens must be in that job too.

### 19.7 Resources

`[[resource]]` names what must exist. A resource is found by its name, so there is no state to lose and
nothing to import first. hoist creates what is missing and corrects the fields marked *kept*. **It never
deletes a resource**, also not with `--prune`.

| `type` | Fields | Notes |
| --- | --- | --- |
| `cloudflare-r2` | `name`, `location`; kept: `retention_days`, `prefix`, `cors_*` (§6.2); `credentials`, `store` | |
| `cloudflare-kv` | `name` (the title) | |
| `cloudflare-d1` | `name`, `location` | |
| `cloudflare-queue` | `name` | |
| `cloudflare-pages-project` | `name`; kept: `branch` (`main` when created without it) | |
| `fly-app` | `name`, `org` | |
| `wrangler` | `file` (default `wrangler.jsonc`) | The R2 buckets, D1 databases and queues it binds, in every `env` |

- `account` defaults to `CLOUDFLARE_ACCOUNT_ID`. `location` is a hint, used once at creation.
- `plan` shows the id of a KV namespace, D1 database and queue, for the wrangler config. A KV binding
  has only an id there, so its namespace needs a `[[resource]]` of its own. A binding with a
  jurisdiction is skipped with a warning.
- `credentials = "UP"` makes an S3 access key for this bucket only (API token
  `hoist:sync:<account>:r2:<bucket>`) and keeps `UP_ACCOUNT_ID`, `UP_BUCKET`, `UP_ENDPOINT`,
  `UP_ACCESS_KEY_ID` and `UP_SECRET_ACCESS_KEY` in the store. A key the store did not take is revoked.
- A bucket's rules and access key are declared in `hoist.toml` (`[cloudflare.r2]`) or here, not in both.
- The token needs edit rights for each type, and for `credentials` also "API Tokens edit".
- Not covered: R2, KV and D1 jurisdictions, Vectorize, Hyperdrive, Fly volumes and databases. DNS,
  custom domains, Fly certificates and GitHub environments stay with `hoist apply` and `hoist org`.

### 19.8 `rotate`

`hoist sync rotate NAME` gives a secret a new value in its store and in every place of `sync.toml` that
uses it, and writes nothing else. NAME is the secret's name, `store/key` when a name stands for several
values, or a bucket's `credentials` prefix. Without NAME it lists what there is.

- The new value: a random one for `generate`, a new access key for `credentials`, else a hidden prompt
  (`--stdin` with `--yes` in a script). It is never taken from the environment, where a shell that
  sourced the store has the old one, and never from the command line. The same value again is refused.
  The prompt reads one line, so it refuses the start of a PEM key: use `--stdin --yes < key.pem`.
- A `managed_by` secret is refused (exit 3) with the name of its tool.
- Every place is read first; one that cannot be read or written to stops it before any change.
- The store gets the value first, and hoist reads it back: a store that does not give the new value
  back stops it before any place changes (a new access key is revoked). When a place then fails, `hoist sync apply` finishes the job.
- The old access key is revoked once every place has the new one. When a place takes new values only
  with its next deploy (Pages, `deploy = false`) or failed, the old key stays and a human step names it. So does a key that no token of hoist's
  name is behind.
- For any other secret the old value works until you revoke it at its provider.

### 19.9 `import`

`hoist sync import` lists what exists and is not in `sync.toml`, as entries to add; `--write` adds them
(comments stay). It exits 1 when there is something to add.

- It looks at the file's `repo` (else the one behind `origin`) and its environments; every Cloudflare account of
  `CLOUDFLARE_ACCOUNT_ID` and `sync.toml`; the Fly.io organizations of `--fly-org`, else of `sync.toml`,
  else `personal`. `--target` narrows it. What cannot be read is `unknown` and the rest goes on.
- Left out: plain-text variables, repository secrets when `hoist.toml` does not allow them, and names
  `sync.toml` cannot hold.
- GitHub secrets that hoist's other commands write (`CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`,
  `RELEASE_TAG_KEY`, `SOPS_AGE_KEY`, `BOSUN_APP_KEY`, `BOSUN_SIGNER_KEY`, and `ANTHROPIC_API_KEY` in the
  environment `review`) get `managed_by`.
- A name found at two places, or already in `sync.toml`, gets a store key per place
  (`DATABASE_URL__APP1`): the values may differ, and one `rotate` must not replace both. Give them the
  same `key` when they are one secret.
- No provider shows a value, so an imported secret is `unknown` and left alone until its store has a
  value or `rotate` sets a new one.
- Without a `sync.toml`, `--write` starts one with an `ee` store named after the folder. `--repo`
  puts the project's repo into it; the file is then written even when nothing else was found.
- `--match TEXT` keeps only the Cloudflare and Fly.io names that contain TEXT, in any case.
- A Worker is no `[[resource]]`, so one without secrets is added as a target with `secrets = []`:
  the file then says whose Worker it is.

### 19.10 All projects in one repo, and `overview`

One private repo can hold the files of all projects, as `projects/<name>/sync.toml`, so that a public
project repo does not show its infrastructure. A key that several projects use goes into a file
without `repo`, such as `projects/shared/sync.toml`: one `rotate` then reaches all its places. For any sync file
in `projects/<name>/`, also through a link or `..`, three things change (not in a checkout that lies in a folder
called `projects`: with a `.git` of its own it is a repo like any other):

- `origin` is the repo that holds all projects, so it is never the default of a `github` target: without
  `repo` in the file that is an error (exit 3).
- `import` leaves out what the file of another project has. A file that cannot be parsed stops it.
- `import` without `--match` and `--target` takes the names that have the folder's name as a whole
  word: `app` takes `app-db` and not `whatsapp-db`. `--match TEXT` is any part, `--match ""` is all.

`secret_scope` and `[cloudflare.r2]` of the project's own `hoist.toml` (§6.2, §8.6) are not seen from here. List
the resources by name: a `wrangler` resource would need a path into a checkout of the project.

`hoist sync overview` compares all these files with everything the providers list: the repos the files
name, the Cloudflare accounts and Fly.io organizations as in `import` (`--fly-org` adds one), and each
declared Fly.io app that no list has. It prints a Markdown page, or writes
it to `INVENTORY.md` with `--write`; `--json` gives the items. It reads names only, also in repos that §19.5
refuses to write to, so agents may run it. The page has the projects with their resources, domains and
number of secrets, what is to do, what is in no project, each secret with its places (and its tool, for `managed_by`), and the domains.

| Finding | Action |
| --- | --- |
| In exactly one file and at the provider | `ok` |
| At the provider and in no file, or in more than one | `drift` |
| A secret at a project's place that no file lists | `drift` |
| Declared, but not there; for a `retired` project or an `optional` secret | `drift`; `ok` |
| Still there, but its project is `retired` | `drift` |
| Two projects send the same key of the same store | `drift` (`sync/shared-key`): `rotate` would reach only one |
| Could not be read | `unknown`, and the page says that it is not complete |

- Exit 1 on `drift`, also with `--write`; `unknown` alone is exit 0.
- Whose Worker, Pages project or Fly app it is: the project that declares it, else the one that has a target
  there, a file with `repo` first.
- When a secret was last set comes from GitHub, else from this computer's state (§19.4).
- Domains: the zones of the accounts, with who serves a host by a Pages or a Worker custom domain. Other DNS
  records, plain variables, Fly.io certificates and the types §19.7 does not cover are not looked at.

### 19.11 Cloudflare without a token by hand (`cf`)

`[cloudflare]` in `sync.toml`, or the same two fields in `projects/cloudflare.toml` for every project
beside it (§19.10), says what hoist may do:

- `account`: the account of every resource and target that names none, before `CLOUDFLARE_ACCOUNT_ID`.
- `permissions`: Cloudflare's own names (`cf user tokens permission-groups list`), of accounts and their
  zones. A project's list replaces the shared one.

With `permissions` and without `CLOUDFLARE_API_TOKEN`, hoist uses the sign-in of Cloudflare's CLI `cf`
(`cf auth login`, once per computer):

1. `cf` makes a user API token named `hoist sync (one run)` that ends after an hour. Its policies give
   the declared permissions on the accounts the files name, and no more. `plan`, `check`, `import` and
   `overview` get `X Read` for `X Write`; a permission without a reading half is left out there.
2. hoist checks the token, keeps it in memory only and uses it for its API calls.
3. It deletes the token at the end of the run, also after an error. A run that was killed leaves one
   behind; the next run deletes it when it has ended.

- `cf` also lists, makes and deletes the tokens behind `credentials` (§19.7) and reads the permission names, so
  the token of a run needs no right to make tokens. A token cannot get more than `cf`'s sign-in has.
- All other calls stay hoist's own: `cf` takes a request body only as an argument, which other programs
  on the computer can read. No secret value is ever an argument.
- The token is made when the first Cloudflare call needs it. A run without one never starts `cf`.
- `CLOUDFLARE_API_TOKEN`, when set, wins (CI); hoist then says on stderr that the declared permissions do
  not count. In an agent session hoist never uses the sign-in: Cloudflare is `unknown` without a token.
- `cf` runs in the folder of the sync file (it may have a profile there), without hoist's tokens in its environment.
  A `CLOUDFLARE_API_TOKEN` in a `.env` there does not count.
  `HOIST_CF` names another program: `cloudflare` when `cf` is Cloud Foundry's.
- No `cf`, no sign-in, or a name Cloudflare does not know: `plan` says `unknown` with the command to run;
  `apply` and `rotate` stop before any write (exit 3).
