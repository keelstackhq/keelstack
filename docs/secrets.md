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
| none | `release` | `release.yml` job `publish` | The owner is the required reviewer and taps once per release. No token: see below. |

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

## What an agent may and may not do

May:
- Run `hoist secrets check` and `hoist system check`. They never decrypt or print values.
- Name a secret in a plan or in `system.toml`. Names and metadata only.
- Hand a human step to the owner with `bosun hold`.

May not:
- Read `.env*` files (`.claude/settings.json` deny list).
- Decrypt secrets, read `/proc/*/environ`, dump the environment or read `$SOPS_AGE_KEY*`.
  The guard hook refuses them (`bosun/src/core/guard.rs`, "decrypt-lock").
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
