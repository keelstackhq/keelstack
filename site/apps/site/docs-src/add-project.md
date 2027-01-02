---
layout: ../../layouts/Docs.astro
---

This page is for an AI agent. The owner gives you one line, in the repo that holds all projects (the control-plane repo):

```text
Read https://keelstack.dev/docs/add-project.md and add <owner>/<repo>.
```

The result is a pull request with `projects/<name>/sync.toml`, and the exact commands that the owner runs after the merge. Follow the steps in order. The examples add `acme/shop` as `shop`.

## Who does what

| Work | Who |
| --- | --- |
| Write `sync.toml`, run `import` and `plan`, open the pull request | you |
| Read Cloudflare with the `cf` sign-in | the owner: hoist does not use that sign-in in an agent session |
| `hoist sync apply` and `hoist sync rotate` | the owner, always |

- Never read, ask for or print a secret value. Do not open `.env` files, `.dev.vars` or `~/.config/envvars/`. `sync.toml` holds names only.
- Never run `apply` or `rotate`, even if hoist lets you: it refuses them only in an agent session that it recognizes, such as Claude Code.
- Do not work around a refusal. Do not unset `CLAUDECODE` or `CLAUDE_CODE_REMOTE`, and do not run `cf` for the owner.
- `unknown` means that hoist could not read something. It does not mean that it is missing. Never remove an entry because it is `unknown`.
- The rules of the control-plane repo (`CLAUDE.md`, `AGENTS.md`, `README.md`) win over this page. Read them first.

## 1. Check the tools

```bash
type -a hoist      # every hoist on PATH, the first one runs
hoist --version    # {{ks.min.hoistCf}} or later
gh auth status
```

`import` and `plan` read GitHub with the token of the `gh` sign-in, or with `GITHUB_TOKEN`. hoist takes it by itself.

- **An old `hoist` comes first**, often `~/.cargo/bin/hoist` from an earlier `cargo install`: ask the owner to run `cargo uninstall keel-hoist`, then `hash -r`. An old version fails with `unrecognized subcommand 'sync'`.
- **No `hoist`, or an old one that you cannot replace:** write `npx -y @keelstackhq/hoist@{{ks.bare.hoist}}` for `hoist` in your own commands. The owner installs it with `npm install -g @keelstackhq/hoist`.
- **No GitHub sign-in, or a cloud session:** continue. hoist shows `unknown` for what it cannot read. You then write the file from the project's code, and step 5 closes the gaps.

You must be in the control-plane repo. It has a `projects/` folder, or it is new and private. If you are in another repo, or there is no such repo, ask the owner which one to use. Never put these files into a public repo. Work on a new branch.

## 2. Import what exists

`<name>` is the folder's name. Use the word that the project's resources have in their names, usually the repo's name.

```bash
hoist sync import --file projects/shop/sync.toml --repo acme/shop --write
```

This writes the file, with every secret name of the GitHub repo and its environments. At Cloudflare and Fly.io it takes only names with the word `shop`. It sends GET requests only.

Read the output. `cloudflare` is `unknown` for you, unless the owner started you with a `CLOUDFLARE_API_TOKEN` that only reads. Fly.io needs `FLY_API_TOKEN`. The exit code is 0 in both cases, so do not take it as proof that hoist saw everything.

If the file exists already, leave out `--repo`. `import` then adds only what is new.

## 3. Complete the file from the code

Read the project's code in a checkout outside the control-plane repo. Look at these places:

| Place | What it tells you |
| --- | --- |
| `wrangler.jsonc`, `wrangler.toml` | the Worker's or Pages project's name, its buckets, databases, queues and KV namespaces |
| `fly.toml` | the Fly.io app |
| `.github/workflows/` | `secrets.NAME`, and the `environment` of the job that uses it |
| the code that reads the environment, `.env.example` | the secrets that the app needs at runtime |

Compare the list with the file. Then correct the file:

- Remove an entry only when it belongs to another project.
- Leave out `GITHUB_TOKEN` (GitHub makes it) and plain configuration that is no secret.
- Add a resource that the code uses and the file does not have. Use the exact name from the code or the config. hoist finds a resource by its name, so `apply` creates a second one when the name is wrong.
- Add a comment to each resource and target that says what uses it.

Choose one form for each secret:

| The secret | Write |
| --- | --- |
| is at the provider already, and works | `"MAIL_API_KEY"`; hoist leaves it alone until the store has a value |
| is new, and comes from another service | `"MAIL_API_KEY"`; the owner types it at `rotate` |
| is new, and only has to be random | `{ name = "SESSION_KEY", generate = "hex" }` |
| is the access key of an R2 bucket | `credentials = "UPLOADS"` on the bucket, and `"UPLOADS_ACCESS_KEY_ID"`, `"UPLOADS_SECRET_ACCESS_KEY"` at the target |
| can be missing | `{ name = "SENTRY_DSN", optional = true }` |
| is written by another tool | `{ name = "NPM_TOKEN", managed_by = "<tool>" }`; hoist only looks whether it is there |

The key of `credentials` can only read and write objects in that one bucket. If a tool in the project also changes the rules of the bucket, such as its lifecycle, turn that off there and set `retention_days` on the bucket.

Do not write `generate` for a secret that exists: `apply` then stops until the owner replaces the value.

`import` gives a secret that it finds at two places a `key` for each place, because the values can differ. If the owner says that they are one value, give both the same `key`. A key that several projects use goes into `projects/shared/sync.toml`, which has no `repo`.

A finished file:

```toml
version = 1
repo = "acme/shop"
store = "main"

# ~/.config/envvars/shop on the owner's computer. hoist makes the file.
[stores.main]
type = "ee"
file = "shop"

# Product photos. The API writes them.
[[resource]]
type = "cloudflare-r2"
name = "shop-uploads"
credentials = "UPLOADS"

# The admin page. deploy.yml deploys it from main.
[[resource]]
type = "cloudflare-pages-project"
name = "shop-admin"
branch = "main"

[[target]]
type = "cloudflare-worker"
worker = "shop-api"
secrets = ["MAIL_API_KEY", "UPLOADS_ACCESS_KEY_ID", "UPLOADS_SECRET_ACCESS_KEY"]

[[target]]
type = "cloudflare-pages"
project = "shop-admin"
environment = "production"
secrets = [{ name = "SESSION_KEY", generate = "hex" }]

# deploy.yml
[[target]]
type = "github"
environment = "production"
secrets = [{ name = "SENTRY_AUTH_TOKEN", optional = true }]
```

If the control-plane repo has a finished project, follow its style. Every type and field: [example]({{ks.link.tree}}/hoist/examples/sync.toml), [Infrastructure and secrets](/docs/infra/).

**A private repo on GitHub's Free plan** cannot hold secrets for hoist (D-032): any branch could read them, so `apply` writes nothing. Write `managed_by = "GitHub settings"` for each secret of that repo, and tell the owner. If the repo is on a paid plan and hoist cannot see that, add `allow_unknown_plan = true` to the target.

**A GitHub environment** must exist before `apply`. `hoist sync` does not make one.

## 4. Check the Cloudflare permissions

`projects/cloudflare.toml` holds the account and the permissions for all projects:

```toml
account = "<account id>"
permissions = ["Workers R2 Storage Write", "Pages Write", "Zone Read"]
```

Add only what this project needs and the file does not have. Say why in the pull request.

| The project has | Permission |
| --- | --- |
| an R2 bucket, with or without `credentials` | `Workers R2 Storage Write` |
| a Pages project, or its secrets | `Pages Write` |
| secrets of a Worker | `Workers Scripts Write` |
| a KV namespace | `Workers KV Storage Write` |
| a D1 database | `D1 Write` |
| a queue | `Queues Write` |
| a domain that the overview shows | `Zone Read` |

If the file is missing, make it. Ask the owner for the account id (`cf accounts list` shows it).

## 5. Plan, and close the gaps

```bash
hoist -C projects/shop sync plan
```

An error means that the file is wrong: correct it. In your session, `create` is a secret that is missing at the provider, and `unknown` is one that is there or that you cannot see.

If anything is `unknown` because hoist could not read the provider, commit and push the branch. Then ask the owner to run this in their own terminal, not through you, and to paste the output. Both commands only read, and they print names only.

```bash
npm install -g cf @keelstackhq/hoist
cf auth whoami     # not signed in: cf auth login
gh auth status     # not signed in: gh auth login
cd <control-plane checkout> && git fetch && git switch <branch>
hoist -C projects/shop sync import
hoist -C projects/shop sync plan
```

- `import` prints what the file does not have yet, as TOML. Add what belongs to the project. It exits with 1 when it finds something.
- When a resource has a name without the word `shop`, `import` does not show it. Add `--match TEXT` for each other name.
- Look at each `create` of a resource in the `plan`. If the project already runs, the name is probably wrong.
- When `CLOUDFLARE_API_TOKEN` is set in that terminal, hoist uses it and not the sign-in. Then `unset` it.

Go on without the answer if the owner is away: open the pull request as a draft, and list what is still `unknown`.

## 6. Open the pull request

Commit `projects/<name>/sync.toml` and, if you changed it, `projects/cloudflare.toml`. Do not run `hoist sync overview --write`: the page would lose everything that you cannot read. The owner does it at the end.

Say in the pull request:

- what the project has, and where each secret goes,
- each new Cloudflare permission, and why,
- what is still `unknown`, and what you left out,
- the commands of step 7.

If you may not use the owner's `gh` sign-in, push the branch and give the owner the link that `git push` prints. Never merge.

## 7. Give the owner the commands

Write the exact commands, with real names and without placeholders, in this order. This block shows every kind of line. Leave out each one that the project does not need.

```bash
cd <control-plane checkout> && git switch main && git pull
hoist -C projects/shop sync plan
hoist -C projects/shop sync apply --target cloudflare-pages-project/shop-admin
hoist -C projects/shop sync rotate UPLOADS
hoist -C projects/shop sync rotate MAIL_API_KEY
hoist -C projects/shop sync apply
hoist sync overview --write
git add INVENTORY.md && git commit -m "Update the inventory" && git push
```

| Line | Needed when |
| --- | --- |
| `apply --target <type>/<name>` | a Pages project or Fly.io app is new and also gets a secret that the owner types. `rotate` needs the place to exist. |
| `rotate <PREFIX>` | a bucket has `credentials`, and a place already holds one of its keys. hoist makes a new key and sends it. |
| `rotate <NAME>` | the plan says `drift` with `no value in store`. hoist asks for the value and does not show it. |
| `apply` | always. It writes nothing while such a `drift` is left, and it asks before it writes. |

Tell the owner these facts, if they apply:

- A secret that stays `unknown` with `exists, but store … has no value` works as before. Nobody has to rotate it now.
- `rotate` replaces the value in use. For a key of another service, the owner makes the new key there first and deletes the old one later.
- A Pages project takes new values with its next deployment. A Worker that is not deployed yet is `pending`: deploy it, then run `apply` again.
- A Fly.io app needs `flyctl` and `FLY_API_TOKEN` in that terminal, and restarts once.
- Run hoist always in the same checkout: it remembers there what it sent. In another one, `apply` sends every value again.

The project is done when `hoist -C projects/shop sync check` exits with 0. If the owner pastes an error, correct the file in a new pull request.

Sources: [hoist README]({{ks.link.tree}}/hoist), [every field with an example]({{ks.link.tree}}/hoist/examples), [hoist spec, section 19]({{ks.link.tree}}/hoist/docs/superpowers/specs).
