---
layout: ../../layouts/Docs.astro
---

`hoist sync` keeps a project's infrastructure and secrets in one file, `sync.toml`. The file says
which resources must exist at Cloudflare and Fly.io, which secrets belong where, and which store
holds the values. It holds names, never a value. You plan, read the difference, then apply.

## Start

```bash
npm install -g @keelstackhq/hoist
hoist sync import --write   # write down what already exists
hoist sync plan             # show what differs, writes nothing
hoist sync apply            # create and send, asks first
```

## Sign in

You need only the services your file names, and no Cloudflare or GitHub token made by hand:

```bash
npm install -g cf && cf auth login   # Cloudflare, one approval in the browser
gh auth login                        # GitHub
```

The file says what hoist may do at Cloudflare:

```toml
[cloudflare]
account = "<account id>"
permissions = ["Workers R2 Storage Write", "Pages Write", "Zone Read"]
```

For each run, Cloudflare's CLI `cf` makes a token with exactly these permissions, and only the reading
half for `plan`. hoist deletes it after the run. The names come from
`cf user tokens permission-groups list`.

In CI, set `GITHUB_TOKEN` and `CLOUDFLARE_API_TOKEN`; hoist then uses those. Fly.io takes
`FLY_API_TOKEN`.

## The commands

| Command | What it does |
| --- | --- |
| `hoist sync plan` | shows what `apply` would do; sends GET requests only, exits 0 |
| `hoist sync check` | the same, but exits 1 when something differs |
| `hoist sync apply` | creates resources and writes secrets, after you confirm |
| `hoist sync rotate NAME` | gives a secret a new value in the store and in every place that uses it |
| `hoist sync import` | lists what exists and is not in the file; `--write` adds it |
| `hoist sync overview` | compares all projects of one repo with the providers; `--write` makes `INVENTORY.md` |

`apply` and `rotate` are for a person. In an agent session hoist refuses them, and `plan` compares
names only. An agent can still write the file, run `plan` and read the overview.

`overview` exits with 1 when there is something to do, also with `--write`. `import` exits with 1 when it found
something new, and with 0 after `import --write`.

## sync.toml

```toml
version = 1
repo = "acme/shop"
store = "local"

[stores.local]
type = "dotenv"
file = ".env.production"   # git must ignore it

[[resource]]
type = "cloudflare-r2"
name = "shop-uploads"
credentials = "UPLOADS"    # an access key, kept in the store

[[target]]
type = "github"
secrets = ["SENTRY_AUTH_TOKEN"]

[[target]]
type = "fly"
app = "shop-api"
secrets = [
  "DATABASE_URL",
  "UPLOADS_ACCESS_KEY_ID",
  "UPLOADS_SECRET_ACCESS_KEY",
  { name = "SESSION_KEY", generate = "hex" }, # made by hoist
  { name = "SENTRY_DSN", optional = true },   # may be missing
]
```

`credentials = "UPLOADS"` keeps five values in the store: `UPLOADS_ACCESS_KEY_ID`,
`UPLOADS_SECRET_ACCESS_KEY`, `UPLOADS_ACCOUNT_ID`, `UPLOADS_BUCKET` and `UPLOADS_ENDPOINT`.

When another tool writes a secret, add `{ name = "NPM_TOKEN", managed_by = "<tool>" }`. hoist then only looks
whether it is there. `import` does this for the credentials of hoist's other commands.

| Table | Values of `type` |
| --- | --- |
| Resource | `cloudflare-r2`, `cloudflare-kv`, `cloudflare-d1`, `cloudflare-queue`, `cloudflare-pages-project`, `fly-app`, or `wrangler` for the buckets, databases and queues a wrangler config binds |
| Target | `github` (a repo or one environment), `cloudflare-worker`, `cloudflare-pages`, `fly` |
| Store | `ee`, `dotenv`, `sops`, `env`, or `command` for any tool that prints a value, such as a password manager |

## What to know before the first apply

- hoist creates resources and corrects their settings. It never deletes a resource.
- When the store has a value, `apply` replaces the one at the provider. Read the plan first.
- No provider gives a secret back. hoist keeps a keyed hash of what it sent on your computer, so
  it sends only what changed. Without that file it sends every secret again.
- An imported secret stays as it is until its store has a value or you rotate it.
- A new secret restarts a Fly.io app once. That needs `flyctl` on your PATH (or `HOIST_FLY`); without it hoist
  writes nothing. `deploy = false` leaves the restart to the next deploy. Pages
  takes new values with its next deployment.
- `apply --prune` deletes secrets that hoist sent and the file no longer lists, and no others.
- hoist refuses to write secrets to a private repo on GitHub's Free plan (D-032).

## Many projects

Keep the files of all projects in one private repo, as `projects/<name>/sync.toml`. A public project
repo then shows nothing of its infrastructure. A key that several projects use goes into
`projects/shared/sync.toml`, so one `rotate` reaches every place.

To let an agent add a project, start it in that repo with this line. The [guide](/docs/add-project/) takes it
to a pull request and gives you the commands to run:

```text
Read https://keelstack.dev/docs/add-project.md and add acme/shop.
```

By hand:

```bash
hoist sync import --file projects/shop/sync.toml --repo acme/shop --write
hoist -C projects/shop sync plan
hoist sync overview --write
```

`import` takes every secret of the GitHub repo. At Cloudflare and Fly.io it takes the names that have the
folder's name as a whole word; `--match TEXT` takes others. The Cloudflare account and permissions of all
projects go into `projects/cloudflare.toml`, without the `[cloudflare]` line.

`INVENTORY.md` lists each project with its resources, domains and secret names, what is missing, and
what belongs to no project.

## Which file does what

| File | Describes | Command |
| --- | --- | --- |
| `sync.toml` | the resources and secrets of one project | `hoist sync` |
| `system.toml` | every external system and credential, with purpose, expiry and rotation | [`hoist system`](/docs/system/) |
| `org.toml` | the services of the whole org | [`hoist org`](/docs/control-plane/) |

Sources: [hoist README]({{ks.link.tree}}/hoist), [every field with an example]({{ks.link.tree}}/hoist/examples), [hoist spec, section 19]({{ks.link.tree}}/hoist/docs/superpowers/specs).
