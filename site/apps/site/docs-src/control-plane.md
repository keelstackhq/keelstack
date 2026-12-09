---
layout: ../../layouts/Docs.astro
---

Two things keep an org and its repos current: `hoist org` describes and provisions the org's
services from one file, and `keel migrate` moves a repo to the current release in one command.

## The control plane (D-029)

The control plane is exactly six services and no more: GitHub, Cloudflare, npm, crates.io,
Google Search Console and Fly.io. `org.toml` (separate from `hoist.toml`; a ready-to-fill copy is
`hoist/examples/org.toml`) says what each should look like.

```bash
hoist org plan    # GET only, shows the difference, exits 0
hoist org check   # GET only, exits 1 on drift, 2 when a human step is pending
hoist org apply   # writes what hoist may write; `--area` limits it to one service
```

`--area` takes `github`, `cloudflare`, `npm`, `crates`, `search_console` or `fly`.

| Service | What `org.toml` covers |
| --- | --- |
| GitHub | the org, apps, repos and environments |
| Cloudflare | DNS records and Pages domains |
| npm | the scope, packages and trusted publishers |
| crates.io | crate owners and trusted publishers |
| Google Search Console | property, verification and sitemaps, plus the bridge Worker (`[search_console.worker]`) that hoist deploys |
| Fly.io | apps, regions and certificates (`[fly]`); secrets are checked by name only |

`apply` writes Cloudflare, the Search Console bridge Worker and Fly apps and certificates from a local run too; the GitHub items stay planned locally and are written only inside GitHub Actions with the provisioner app token. What hoist cannot do is a listed human step: create the Fly org and token, the Google
service account, the npm org. Secret values never go through argv.

Sources: [hoist README]({{ks.link.tree}}/hoist), [hoist spec, section 16]({{ks.link.tree}}/hoist/docs/superpowers/specs), [D-029]({{ks.link.tree}}/decisions/decisions).

## keel migrate

Run it in the repo you want to move, as a human or as an agent:

```bash
npx -y @keelstackhq/keel@{{ks.bare.hoist}} migrate --pr
```

keel works in its own temporary git worktree made from the remote default branch, so your checkout
is never touched. It skips every piece the repo does not use and runs these steps in order,
on the branch `keel/migrate-vX.Y.Z`:

1. tools: splice, bosun and hoist at the target version, checksum verified,
2. splice: `splice update` for the decisions channel, then for the hull template and every other channel,
3. bosun-pin,
4. hoist: refreshes an unedited release workflow,
5. setup-snippet: compares the cloud-environment bootstrap of the old and the new bosun,
6. verify (read only): `splice check`, `bosun doctor`, `hoist check`.

Each writing step is its own commit; verify and setup-snippet write none.

`--pr` pushes the branch and opens one PR. keel never merges it. `--dry-run` shows the plan,
`--to X.Y.Z` picks another target and `--json` gives an agent one object to read. Exit 0 is done or nothing to do, 1 a step failed (rolled back) or, with `--dry-run`, work remains, 2 usage, 3 environment (for example no fetch of the default branch) and 5 a human step is pending, usually approving the PR.

Sources: [docs/migrate.md]({{ks.link.tree}}/docs/migrate.md), [keel README]({{ks.link.tree}}/keel).
