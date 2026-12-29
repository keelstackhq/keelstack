# Secrets: how they work in the stack

Short version: nobody pastes a secret into a file, a chat or a command line. Agents never see
a secret value. Registries get no token at all.

Read next: `SYSTEM.md` (generated list of every credential, from `system.toml`),
`hoist/docs/SECRETS.md` (hoist commands), `docs/releasing.md` (the release run).

## Who may read what

| Who | Reads secret values? | How |
| --- | --- | --- |
| Owner | Only what they made | Their own computer, their own keys |
| CI job | Only the job's own environment | `secrets.NAME`, after the branch policy passes |
| Agent | Never | The guard hook and the deny list refuse it |
| Pull request from a fork | Never | GitHub gives forks no secrets |

## Where each secret lives

All are GitHub environment secrets. `hoist apply` makes the environments. By default each lets
only the default branch deploy (`hoist.toml`, hoist spec §5). The full list is in `SYSTEM.md`.

| Secret | Environment | Used by | Notes |
| --- | --- | --- | --- |
| `BOSUN_APP_KEY` | `bosun-app` | `risk`, `verdict`, `main-open`, `main-health`, `signer` (`mirror`, `judge`) | Key of the gate App. Posts checks. Variable `BOSUN_APP_CLIENT_ID` is not secret. |
| `BOSUN_SIGNER_KEY` | `bosun-signer` | `signer.yml` job `sign` only | Signs approvals when the quorum allows. Never beside the App key. |
| `RELEASE_TAG_KEY` | `release-tags` | `release.yml` job `release` | Deploy key. Only bypass of the tag ruleset. No reviewer, no dependency code. |
| `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID` | `site` | `deploy-site.yml` | Token can only write Pages. |
| `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`, `R2_ACCOUNT_ID`, `R2_BUCKET` | `hoard-r2` | `hoard-self-test.yml` | Cache self-test bucket only. |
| `ANTHROPIC_API_KEY` | `review` | `review.yml` | Optional CI review. |
| none | `release` | `release.yml` job `publish`, `cargo-deny-npm.yml` | The owner is the required reviewer and taps once per release. No token: see below. |

`cargo-deny-npm.yml` also runs in `release` (manual, default branch only, OIDC, no token). It needs the owner's tap whenever the reviewer is set on `release`, and runs unreviewed otherwise (`docs/releasing.md`).

Consumer repos made from `hull/template` also use `splice-bot` (template updates), with
deployment branches limited to `main` (`splice/docs/reference.md`).

## Registries have no token

npm and crates.io trust the workflow (OIDC trusted publishing). Job `publish` runs in
environment `release` with `id-token: write`. `docs/releasing.md` has the setup steps for a
new package. No npm or crates.io token exists to leak or rotate.

## Create and rotate

| Secret | Create | Rotate |
| --- | --- | --- |
| Any Actions secret | `hoist secrets set NAME` (value from `--from-file`, env `NAME` or a hidden prompt; never an argument) | Same command with the new value |
| `site` Cloudflare token | `hoist apply` mints it and seals it | `hoist secrets rotate site-deploy` (mint, verify, seal, revoke old last) |
| `RELEASE_TAG_KEY` | `hoist apply` | Delete the deploy key and the secret, run `hoist apply` |
| `BOSUN_SIGNER_KEY` | `bosun keygen --role signer --id signer-ci --out <pem outside repo> --enroll` | Enroll a new key by PR (owner approves), set the secret, drop the old public key |
| `BOSUN_APP_KEY` | `bosun owner setup` (below) | New key on the App page, `hoist secrets set BOSUN_APP_KEY --from-file key.pem`, delete the PEM and the old key |
| R2 and Anthropic keys | Provider console, then `hoist secrets set` | Same, then revoke the old one |

Exact steps per credential: `SYSTEM.md`, section "Rotation". `hoist system check` flags
undeclared, unused or expired secrets.

## App secrets from your own store (`hoist sync`)

For the secrets of an app at GitHub, Cloudflare (Workers, Pages) and Fly.io, and the R2 buckets,
databases, queues and apps it needs. `sync.toml` lists names and targets; the values stay in your store: an `ee` file, a `.env` file, a sops file, or a password
manager's command. Example: `hoist/examples/sync.toml`, rules: hoist spec §19.

| Step | Command (owner's computer) |
| --- | --- |
| Sign in to Cloudflare, once | `npm install -g cf`, `cf auth login`. What hoist may do there is in `[cloudflare]` of `sync.toml` or in `projects/cloudflare.toml` (spec §19.11) |
| Start from what exists | `hoist sync import --write` |
| See what differs | `hoist sync plan` |
| Write it | `hoist sync apply` (asks first; `--target fly/my-app` for one place) |
| Rotate a value | `hoist sync rotate NAME` (store and every place; then revoke the old one at its provider) |
| All projects in one private repo | `projects/<name>/sync.toml` each, then `hoist sync overview --write` (spec §19.10) |
| A key of several lines (PEM) | `hoist sync rotate NAME --stdin --yes < key.pem` |
| A secret that may be missing | `{ name = "NAME", optional = true }` |
| A secret another tool writes | `{ name = "NAME", managed_by = "hoist apply" }`: only looked at |
| Delete one | Remove its name from `sync.toml`, then `hoist sync apply --prune` |

An agent may write `sync.toml` and run `hoist sync plan`, which then reads no value.
`apply` and `rotate` refuse agents. A private repo on GitHub Free is refused as a target (D-032).

## Keys that approve PRs

`bosun keygen` makes an ed25519 key, mode 0600, and refuses a path inside a git repo. With
`--enroll` it adds the public half to `.bosun/approvers.toml`. The file is read from the default
branch only, so a PR cannot enroll its own key. Changing it needs an owner approval. Keep the
private half only on the signing machine (`~/.bosun/approver.pem`).

## `bosun owner setup`

The owner runs it on their own computer. It creates the gate App and the signer, seals each key
with the environment's public key (`crypto_box` sealed box) and sends only the sealed text. A
key lives in memory only, is wiped on drop and never goes into argv, a child's environment or the
repo. It deletes `--key-file` only with `--delete-key-file`. It makes the environments
`bosun-app` and `bosun-signer` with the branch policy `main` and no reviewers. Source:
`bosun/src/cli/owner/setup.rs`, `bosun/src/github/environments.rs`.

## Secrets repos (sops + age, D-010)

For app secrets that are not the stack's own credentials above. Values live encrypted
(sops, age) in a private secrets repo; consumer repos list what they need and CI decrypts only
in the job that needs it. Commands: `hoist/docs/SECRETS.md`, spec `hoist/docs/superpowers/specs/2026-10-16-hoist-secrets-repos.md`.

| Step | Command (owner's computer, never an agent) |
| --- | --- |
| Make the repo, private, with its ruleset | `hoist secrets repo init OWNER/NAME [--require-check ci-ok]` |
| Give a consumer environment its key | `hoist secrets grant OWNER/REPO --env E` (key goes sealed into the environment secret `SOPS_AGE_KEY`; one key per consumer environment) |
| Edit a file | `hoist secrets edit FILE` (your own age key; then the printed git commands and a PR) |
| Regenerate `.sops.yaml` from `access.toml` | `hoist secrets sync` (`--rotate`: new data keys, then rotate the values) |
| Remove a consumer | `hoist secrets revoke NAME [--delete-secret]` (lists the values to rotate) |
| Routine key rotation | `hoist secrets rotate-key NAME` |
| Check, never decrypts | `hoist secrets check [--remote]` |

Consumer side: hull piece `secrets` renders `secrets.toml` (the needs per environment) and
`docs/agents/secrets.md`. CI runs `hoist secrets exec --env E --keys A,B -- cmd` (action
`keelstackhq/keelstack/hoist/secrets`), which uses `SOPS_AGE_KEY` and refuses agents, pull
requests, forks and non-default branches.

No secrets template exists yet: `hoist secrets repo init` prints the manual steps. Write
`access.toml` and the README by hand (hoist spec §15.1-15.2), then run `hoist secrets sync`.
In detail, on the owner's computer only:

1. `hoist secrets repo init OWNER/NAME`. The repo is private, has a `main` branch, and its
   ruleset wants a PR with one approval (from someone other than the author).
2. Make your own key once: `age-keygen -o <file>`, keep it offline and safe, and point
   `SOPS_AGE_KEY_FILE` at it. The printed `age1...` public key goes into `access.toml`.
3. Clone, make a branch and add:
   - `access.toml`: `version = 1`; one `[[recipient]]` (`name`, `kind = "human"`, `age`,
     `expires` at most 13 months ahead); one `[[rule]]` per environment (`path = "prod/**"`,
     `recipients = [...]`). Every rule needs a human recipient. Fields: spec §15.2.
   - `README.md`: what is here, who may decrypt what, how to rotate.
   - `CODEOWNERS`: `* @<owner>`.
   - `.github/workflows/check.yml`: run `hoist secrets check` on `pull_request` and weekly.
4. `hoist secrets sync` (writes `.sops.yaml`), then `hoist secrets check`.
5. Push the branch, open the PR, have it approved and merged.
6. Add the check to the ruleset: run step 1 again with `--require-check <job name>` on a new
   repo, or add it under Settings, Rules (an existing ruleset is not edited by `repo init`).
7. Add values with `hoist secrets edit <env>/<bundle>.sops.yaml`, and give consumers a key with
   `hoist secrets grant OWNER/REPO --env E`.

## Free private repos (no GitHub Team): no protected environments

On a private repo on the Free plan GitHub enforces no rulesets, no environment protection rules
(branch policies, reviewers) and no auto-merge. See `decisions/decisions/032-free-private-repos.md`
(proposed) and `bosun/docs/free-private.md`.

- An environment secret there is readable by a job on any branch, so the rows above that rely on
  a branch policy (`bosun-app`, `bosun-signer`, `release-tags`, `site`, `hoard-r2`, `review`) do not
  hold. No gate App and no signer are made; `bosun owner setup`, `bosun migrate --to autonomous`
  and `gate-app advance` skip and say why. `keel preflight` says so before anything is made.
- Put no secret in a GitHub environment or repo secret of such a repo. That includes
  `hoist secrets grant` and `hoist secrets exec`: `SOPS_AGE_KEY` in an unprotected environment lets
  any branch's workflow decrypt everything granted to it. Keep values on the owner's computer and
  decrypt only there (`hoist secrets edit`); the secrets repo itself needs a plan that enforces its ruleset.
- What replaces the gates: bosun judges risk, verdict and owner approval itself and the
  orchestrator merges with `bosun merge` (`[ci] enforcement = "local"`). CI still runs on GitHub
  but is advice, not a required check. Registries still need no token (OIDC).

## What an agent may and may not do

May:
- Run `hoist secrets check`, `hoist system check`, `hoist sync plan`, `hoist sync import` and `hoist sync overview`. For an agent they never read a value.
- Write names and targets into `sync.toml`.
- Name a secret in a plan or in `system.toml`. Names and metadata only.
- Hand a human step to the owner with `bosun hold`.

May not:
- Read `.env*` files (`.claude/settings.json` deny list).
- Decrypt secrets, read `/proc/*/environ`, dump the environment or read `$SOPS_AGE_KEY*`.
  The guard hook refuses them (`bosun/src/core/guard.rs`, "decrypt-lock").
- Run `hoist sync apply` or `hoist sync rotate`. hoist and the guard hook refuse them.
- Run `hoist secrets exec`. It refuses agent sessions, pull requests, forks and non-default branches.
- Write secrets, variables or workflow runs with the GitHub tools. The guard refuses it.
- Edit `.github/**` or scripts without owner approval, tag, release or publish (D-006, D-022).
- Put a value in a commit, PR, comment or log.

Cloud sessions: credentials are saved as network secrets of the cloud environment. The session
proxy adds them to requests. The agent sees a dummy such as `proxy-injected`
(`hoist/README.md`, `hoist/src/auth.rs`). hoist cannot read that environment, so it reports a
human step to confirm it (`hoist/src/org/github.rs`).

## Threat model

| Threat | Defense |
| --- | --- |
| Fork PR steals secrets | GitHub gives fork PRs no secrets. Secret-using workflows such as `review.yml` run from the base branch (`pull_request_target`). |
| PR rewrites a secret-using job | Environments allow only the default branch. A PR cannot deploy there. |
| Prompt injection tells an agent to leak | Agents hold no values. The guard and deny list block reads, dumps and decrypts. Outside text is data, not orders. |
| One leaked key does all | Split keys: App key and signer key never share a job. The tag key runs no dependency code. |
| Stolen registry token | None exists. Trusted publishing only, from `release.yml`, environment `release`. |
| Rogue approval | Approver keys come from the default branch only. The signer signs only after green checks and a clean verdict. |
| Old key lingers | Rotate in this order: new first, check it, revoke the old last. |

Not covered: a root user on a runner can read process memory while a step runs
(`hoist/docs/SECRETS.md`). The guard hook is a rail, not a sandbox.
