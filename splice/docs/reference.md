# splice reference

The full reference: install, commands, classes, channels, the update bot and releasing. The
product pitch is the [README](../README.md); the walkthrough is
[`getting-started.md`](getting-started.md).

Start a repo from versioned template pieces and keep it up to date. A Copier alternative in one
static binary: no Python, no Rust toolchain. Part of [keelstackhq](https://github.com/keelstackhq):
tools for bootstrapping projects.

## Install

- **npm:** `pnpm dlx @keelstackhq/splice <command>` (or `npx`). The launcher runs the prebuilt
  binary of your platform; there are no install scripts. `SPLICE_BINARY` runs a specific binary.
- **Release archives:** download `splice-<target>.tar.gz` (`.zip` on Windows) and `SHA256SUMS` from
  the GitHub release, check the sum, put `splice` on your `PATH`. Targets: Linux x86_64 and
  aarch64 (static musl), macOS x86_64 and aarch64, Windows x86_64.
- **From source:** `cargo install --locked --git https://github.com/keelstackhq/keelstack keel-splice`
  (the binary is `splice`).

```bash
pnpm dlx @keelstackhq/splice new gh:keelstackhq/keelstack//hull/template my-app
cd my-app
pnpm dlx @keelstackhq/splice add preact-app --name web
pnpm dlx @keelstackhq/splice update        # 3-way merge to the latest template version
pnpm dlx @keelstackhq/splice check         # exit 1 on drift, conflicts or an available update
```

| Command | What it does |
|---|---|
| `splice new <source> [dest]` | Render the template's base piece and any `--piece` into `dest`; runs `git init` if needed, commits only with `--commit` (else the last message says to commit); refuses (exit 2) a destination a parent `.gitignore` ignores; a late failure (post, lock, commit) exits 3 and `--json` keeps the written `changes` |
| `splice adopt <source>` | Apply the template to an existing repo that has no lock (see Adopt an existing repo) |
| `splice add <piece>` | Add a piece (or another instance of a `multiple` piece); other files merge as on `update`, and a conflict writes nothing |
| `splice update [--to V \| --ref R]` | Move to a newer template version, or to a branch or sha with `--ref`; your edits are merged, never lost; a legacy `gh:keelstackhq/<tool>//<dir>` lock source is first repointed to the monorepo in its own commit (`<tool>/legacy-tags.txt` maps the version, exit 1 if unknown) |
| `splice set [--channel NAME] K=V…` | Change a locked template var and re-render only the owned files it touches; edited owned files are refused (exit 1) unless `--force`, a dirty tree (exit 2) unless `--allow-dirty` |
| `splice check` | Fail on edited owned files, leftover conflict markers, or a newer version |
| `splice diff [--to V \| --ref R]` | Show what `update` would change, as a unified diff; writes nothing; lists the migrations `update` would run (a message, or `migrations` in `--json`) |
| `splice explain <path>` | Which piece owns a file and how splice treats it |
| `splice pieces <source>` | List a template's pieces, which are `multiple`, their default instance names and their variables; read-only, needs no repo (`--json` adds `pieces` and `template` keys) |
| `splice completions <shell>` | Print a `bash`, `elvish`, `fish`, `powershell` or `zsh` completion script (needs no repo), e.g. `source <(splice completions bash)` |
| `splice channel add <source>` | Apply a second template next to the main one, with its own lock (see Channels) |
| `splice channel remove <name>` | Remove a channel: delete its unedited files and blocks, then its lock |
| `splice channel exclude <name> <path>...` | Add paths to a channel's stored `exclude` and drop them from its lock (idempotent; the files on disk are not touched) |

Every command takes `--json` (one JSON object on stdout) and `--yes` (no prompts). Exit codes:
0 ok, 1 drift/conflict/update available, 2 usage error, 3 template error. `add`, `update`, `adopt`
and `new` into a non-empty directory (`--force`) refuse a dirty git tree (exit 2) unless
`--allow-dirty`.

A git source URL must not carry a credential (exit 2): no userinfo on `https://`-style URLs
(`https://TOKEN@host/…`, `https://user:token@host/…`) and no `?token=`-style query. The lock
records the source, so a lock that already has one fails every command: remove it from `source`.
`ssh://git@host/…` and `git@host:o/r` are fine. Use a git credential helper.

Fetching never waits for input or forever: an HTTP transfer under 1 byte/s for 60 s is aborted and
ssh runs with `-o BatchMode=yes` (load your key into an agent). Your own `http.lowSpeedLimit` /
`http.lowSpeedTime` (or `GIT_HTTP_LOW_SPEED_*`) and `core.sshCommand` / `GIT_SSH_COMMAND` /
`GIT_SSH` take precedence.

**Untagged commits.** A repo rendered with `--ref <branch|sha>` records version `0.0.0+g<sha7>`.
`splice update --ref <branch|sha>` moves it to a later commit; the target must be a git
descendant of the locked commit (exit 2 otherwise, `--force` overrides). Without `--ref`, such a
repo moves only to a stable tag that descends from its commit, and `check` reports only those.

## Piece instances

A piece with `multiple = true` can be rendered more than once; each copy is an *instance* with
its own name, vars and files (`apps/{{ name }}/…`). Run `splice pieces <source>` first: it shows
which pieces are `multiple`, the name each gets by default, and the variables to pass with
`--data`.

```bash
splice pieces gh:keelstackhq/keelstack//hull/template          # list pieces; add --json for agents
splice new gh:keelstackhq/keelstack//hull/template my-app --piece app:web --piece app:admin
splice add app --name docs                           # in an existing repo: --name, not ID:NAME
```

- `new`, `adopt` and `channel add` name an instance with `--piece ID:NAME`; `add` uses `--name`.
- A `multiple` piece's name is the first that applies: `:NAME` / `--name`; the piece's `name`
  var (`--data name=…`, the prompt answer, else the var's default; a `name` var with none of these
  is an error, so a name is then required); the piece id, only when the piece declares no `name`
  var. `splice pieces` shows the result without a name as `default_name` (null when the `name` var
  has no default). Names must be portable path segments (exit 2 when typed, exit 3 when the template
  supplies it).
  Two instances of one piece cannot share a name (exit 2), so name the second one.
- A non-`multiple` piece takes no name (`--piece lib:x` is exit 2).
- An unknown piece id exits 2 and suggests close ids and the syntax above.

## How files are treated

| Class | On `update` |
|---|---|
| `owned` | Replaced. Local edits block the update (`--force` overrides; `update --force` on a current lock, main or channel, restores drifted owned files only). |
| `shared` | 3-way merged (JSON, YAML, TOML by key; text by line). JSON and YAML key conflicts keep your value, are named in the messages and are recorded in the lock (`kept = [...]` on the file's entry; `check` and `explain` list them, the next update to a new version, or `update --force`, drops a key once your value matches the template's); text and TOML conflicts get diff3 markers. |
| `seed` | Written once, then yours. |

## Writing templates

A template is a directory with `splice.toml` and pieces. The format (manifests, the Jinja subset,
ownership classes, merges, migrations) is specified in
[`docs/template-format.md`](docs/template-format.md), the one binding contract for splice and
[hull](../hull), the first template (same monorepo).

## Compared with Copier

Copier is the closest tool: it also renders a template and updates it later. splice is one static
binary with no Python, so `pnpm dlx` is enough, and it classifies every file (`owned`, `shared`,
`seed`) so that `update` knows what may be replaced, merged or left alone. Templates use a small
Jinja subset that any implementation can follow, not Python-specific features. splice does not
run arbitrary template code; it runs only the `post` commands and migration steps a template
declares, without secret-like environment variables (`GH_TOKEN`, `NPM_TOKEN`, `DB_PASSWORD`, ...),
so a post or step that needs a token is not supported. It does not read Copier templates.

## Adopt an existing repo

```sh
splice adopt gh:owner/repo//template --dry-run   # report only: nothing is written
splice adopt gh:owner/repo//template             # commit or stash first, or pass --allow-dirty
```

`adopt` is `new` for a repo that already has files and no `.splice/lock.toml`. Always run
`--dry-run` first; it exits 1 when the real run would refuse or conflict. Per class:

| Class | File missing | File present |
|---|---|---|
| `owned` | created | identical: skipped. Different: refused (exit 1, nothing written) |
| `shared` | created | merged with the template (empty base); a conflict gets diff3 markers, the lock is written, exit 1 |
| `seed` | created | kept as it is |

Every refused path gets a message starting with `refuse: `` `path` `` (also in `--dry-run --json`,
where the change is a `conflict`). `--force` replaces the differing owned files instead (messages
start with `replace: `` `path` ``). To keep your version of a file, adopt without the piece that owns it.

After an adopt with shared conflicts the lock is already written, so `splice check` exits 1 until
you resolve every diff3 marker; commit only once `check` is clean. A template can never write
splice's own state: a rendered `.splice/lock.toml` or `.splice/channels/…` is a template error
(exit 3).

## Channels

A channel is a second format-1 template applied next to the main one (or alone), with its own
lock in `.splice/channels/<name>.toml`. Use it for shared agent rules, skills or org decisions
that should update on their own schedule. The main `.splice/lock.toml` is never changed by a
channel. Details: `docs/superpowers/specs/2026-10-17-splice-channels-design.md`.

```bash
splice channel add gh:keelstackhq/keelstack//decisions/channel --track main --piece import-project
splice channel add gh:keelstackhq/keelstack//decisions/channel --track main --piece portable --piece import-claude  # a repo in another org: only decisions scoped `all orgs`
splice channel add <source> --as rig --piece claude --only 'docs/**' --exclude '.claude/hooks/**'
splice add skills --channel rig --name agents --data dir=agents   # another piece instance
splice update --channel rig            # one channel; --only/--exclude replace the stored filters
splice update --all                    # main and every channel; files first, post once, locks last
splice check                           # covers the main lock and every channel
splice diff --channel rig              # what update --channel would change
splice channel remove rig              # delete unedited files, strip its blocks, delete its lock
```

- **Post commands.** Post commands run from the repo root. In a channel with an `only` root
  (`apps/site/**`), package-manager installs (`pnpm`, `npm` or `yarn` with `install`, `i`, `ci` or
  `add`) run in that root instead, and are skipped with a stderr message when it is missing or
  has no `package.json`. A channel whose lock tracks no files runs no post commands. Main and
  channels without `only` fail (exit 3) as before. `update --all` runs a command once per
  (directory, `run`).
- **Filters.** `--only` and `--exclude` (globs) are stored in the channel lock. Dropped paths are
  never written or locked.
- **Tracking.** `--track BRANCH` follows a branch head instead of version tags; `update` then
  reports "up to date" when the channel's subdirectory is unchanged. `--ref` pins a tag, branch
  or sha. `--to` does not apply to a tracked channel.
- **One owner per path.** A path owned by two sources, or a section host that is another
  source's file, is refused (exit 2) with the path and the owner; fix it with `--exclude PATH`.
- **Sections.** A channel can own a block inside a Markdown file nobody owns (for example
  `AGENTS.md`), between `<!-- splice:NAME:begin ... -->` and `<!-- splice:NAME:end -->`. Edit
  the channel source, not the block: `update` refuses an edited block unless `--force`, and
  broken markers are fixed by hand. A report names a block as `HOST#NAME`.
- **Drift reporting.** The `add` family (`add`, `add --channel`, `channel add`) lists drifted
  paths as `conflict`/`owned` changes and writes nothing. The `update` family (`update`,
  `update --channel`, `update --all`) lists drift in `messages` only. `check` reports
  `update`/`owned`. `diff` prints messages and exits 0. `diff --json` alone adds `migrations` (versions `update` would run; omitted when none).
- **New questions.** `update` without a prompt (`--yes`, `--json` or no TTY; main template) takes the default of a var the
  repo has no answer for and reports it: a message, and `new_questions: [{name, prompt,
  status: "defaulted", value}]` in `--json` (omitted when empty; also on drift, conflict and apply failures, and from `update --all` for the main template; `diff` and channels do not report it). A new var with no default and
  no `--data` is pending: exit 2, nothing written. The update bot lists them under "New
  questions" in the PR body; fix a default under `[vars]` in `.splice/lock.toml`.
- **Remove.** `channel remove` keeps edited files and blocks (`--force` keeps them and removes
  the rest instead of refusing), never deletes seeds, and deletes the channel lock last.
  `--allow-dirty` works as for `update`.
- **Lock last.** Every command writes locks after all files, steps and post commands. A failure
  leaves the old locks; the message says how to restore with git.

## Update bot

```yaml
# .github/workflows/splice.yml
on:
  schedule: [{ cron: "17 6 * * 1" }]
  workflow_dispatch:
permissions: { contents: read }   # the Action pushes and opens the PR with `token` only
jobs:
  update:
    runs-on: ubuntu-latest
    environment: splice-bot           # deployment branches: main only; holds the app key
    steps:
      - uses: actions/create-github-app-token@acaece7d8da19e4b5d04e168913c70a76932682e # v3.5.0
        id: app-token
        with:
          client-id: ${{ vars.SPLICE_APP_CLIENT_ID }}
          private-key: ${{ secrets.SPLICE_APP_PRIVATE_KEY }}
          permission-contents: write
          permission-pull-requests: write
          permission-workflows: write
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: keelstackhq/keelstack/splice/action@de2dc02c61693424ac85578907f34a6bc54472c6 # v0.31.0
        with:
          token: ${{ steps.app-token.outputs.token }}
```

Pin every action by full commit SHA with the tag as a comment, as above; Renovate (or Dependabot)
bumps SHA and comment together. `create-github-app-token` v3.3.0 is commit `64ab729…`
(2026-10-12); `keelstackhq/keelstack/splice/action` v0.25.0 is `5816246…`.

It opens or refreshes one pull request (`splice/update`) with a summary of the changes.

Inputs: `version` (a semver, default the splice release this Action was tagged with; `latest`, `next`, or `none` to use the `splice` on `PATH`), `to`
(template version, default latest), `scope` (`main` or `all`; default `all` when
`.splice/channels/` holds a `*.toml`, else `main`; `all` runs `splice update --all` and groups the PR
body by source; `to` needs `scope: main`), `token` (default `github.token`), `branch` (default
`splice/update`), `labels` (default `splice`), `working-directory` (default `.`). Outputs:
`result` and `pr-url`. `result` is one of:

| `result` | Meaning | Bot does |
|---|---|---|
| `updated` | clean update | commits to the branch, opens or edits the PR |
| `conflicts` | merge conflicts | same, PR title starts with `[conflicts]` |
| `current` | nothing to do | closes an open bot PR and deletes its branch |
| `drift` | owned files edited locally | fails with splice's messages, pushes nothing |

**Your commits on the bot branch are safe.** If the branch has a commit that is neither on the
default branch nor authored and committed by `github-actions[bot]`, or gets one during the run, the
bot leaves the branch and its PR as they are, prints a warning and succeeds (`pr-url` is empty). It
resumes once you merge or close the PR and delete the branch. To check, it fetches the full history
of a shallow checkout when the branch exists. `branch` must not be the default branch.

**Token.** Plain `GITHUB_TOKEN` (the default) cannot push changes under `.github/workflows/`, and
the PRs it opens trigger no `pull_request` workflows, so the bot PR gets no CI. Use a GitHub App
token as above: the app needs Contents and Pull requests (read and write), plus Workflows when
updates touch workflow files, and its key lives in an environment limited to `main`. Without a
bot, run the update in a session and open the PR yourself ("session mode"). Both, and a
fine-grained token as a last resort, are spelled out in
[`docs/getting-started.md` section 6](getting-started.md#6-automate-updates).
The push always uses `token`, even if checkout kept its credentials, and it also authenticates the
template fetches of `splice update`: for a private template or channel repo, install the app there
too and give the token step `owner:` and `repositories:` naming this repo and the template repos.
Template `post` commands and migration steps run without secret-like environment variables
(names ending in `_TOKEN`, `_TOKENS`, `_PAT`, `_SECRET`, `_PASSWORD`, `_PASSWD`, `_PASSPHRASE`, `_KEY`, `_KEY_B64`, `_APIKEY`, `_CREDENTIALS`, `_DSN` or `DATABASE_URL`, with a `TOKEN` or `SECRET` part
elsewhere, or `npm_config_*_auth*`); a post or step that needs a token is not supported. This
keeps the bot's token out of tool logs, telemetry and package lifecycle scripts. It does not
contain hostile template code: a process of the same user can still read splice's own environment
(on Linux, `/proc/<pid>/environ`). Use templates you trust, give the bot a token scoped to this
repository, and always use `persist-credentials: false` on `actions/checkout` so the job's `GITHUB_TOKEN` is not
left in `.git/config` either. As defense in depth, template commands also run with every git
credential helper and the `github.com` auth header reset (spec §10.26), but a process of the same
user can still read other files; the checkout setting is the real protection.
Run the bot right after checkout: untracked files left by earlier steps count as an update and get
committed. The job itself needs only `contents: read`; `token` needs Contents and Pull requests
(write), plus Workflows when updates touch workflow files.

### Renovate instead of the Action

Renovate can do the same job with a `customManagers` regex entry on `.splice/lock.toml`
(`version = "..."`, datasource `github-tags`) plus a `postUpgradeTasks` entry that runs
`splice update --to {{newVersion}} --yes`. `postUpgradeTasks` only run on self-hosted Renovate
with `allowedCommands` set. Without them Renovate only bumps the version string, which breaks the
lock. That is why the Action is the default. This setup is documented, not shipped.

## Releasing

Merge a pull request that bumps the version (`Cargo.toml`, `Cargo.lock` and
`npm/splice/package.json` with every platform pin, and the default of the Action's `version` input
in `action/action.yml`; `node scripts/check-version.mjs` checks them).
The push to `main` makes `release.yml` tag `v<version>` and build it; after the owner approves the
`release` environment, it publishes the GitHub release and the npm packages, then moves the
Action's major tag `v1` to the release commit (tag-only push; a stable release that is the newest
of its major only; the job fails if `v1` is not there afterwards). A push whose version
is already tagged releases nothing; "Re-run all jobs" on a failed release run retries it. The
`release` environment must allow branch `main` (Settings → Environments → release → deployment
branches and tags) next to `v*`.

## License

MIT, see [`LICENSE`](../LICENSE).
