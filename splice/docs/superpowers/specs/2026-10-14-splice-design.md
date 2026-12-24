# splice — Design Spec

Date: 2026-10-14 · Status: draft for implementation · Contract: `docs/template-format.md` (format 1)

Names: GitHub org `keelstackhq` (tools for bootstrapping projects), repo `keelstackhq/splice`, binary
`splice`, Cargo package `keel-splice` (lib name `splice`; the crate `splice` is taken), npm launcher
`@keelstackhq/splice` with platform packages `@keelstackhq/splice-{linux-x64,linux-arm64,darwin-x64,darwin-arm64,win32-x64}`,
update bot `uses: keelstackhq/splice/action@v1`.

## 1. Goal

Bootstrap a repo from versioned template **pieces** (`splice new`, `splice add`) and keep it
current (`splice update`, `splice check`, `splice diff`), with a single static binary that runs
anywhere `git` runs. `pnpm dlx @keelstackhq/splice new gh:keelstackhq/hull//template` must work with no
Python and no Rust toolchain.

Why: no Rust tool does Copier-style 3-way update (cargo-generate and kickstart have no update;
baker is 2-way only; ffizer is unclear). Copier (9.19.1) is mature but needs Python and replays
old template versions under a new Copier, which breaks when the template language moves. splice
fixes that with a frozen, tiny rendering subset and a `min_splice` pin.

First consumer: `keelstackhq/hull` (opinionated monorepo template, built in parallel against the
same contract; it uses a Nunjucks dev renderer until splice ships).

### Non-goals (v1)

- Any template syntax beyond contract §4. No hooks beyond `[[post]]` and migration `[[step]]`.
- Element-wise array merges, comment-preserving JSON/YAML merges on real conflicts.
- A registry or hosted service. Templates are git repos or local directories.
- Built-in HTTP/TLS. All network access goes through the user's `git` CLI.

## 2. The contract is binding

`docs/template-format.md` defines layout, manifests, rendering subset, ownership classes, lock
file, migrations, JSON output and exit codes. This spec only adds what the contract leaves open
(§10 lists those decisions). If they conflict, the contract wins; change it only in both repos
(splice and hull) with a `format` bump.

## 3. CLI

Global flags on every command: `--json` (contract §8), `--yes` (no prompts, use defaults),
`-C <dir>` (repo root, default `.`). Prompts also never appear when stdin is not a TTY or with
`--json`. Template commands (`[[post]]`, migration steps) always run with stdin closed, so a command that reads it ends at once instead of hanging a caller. A missing value with no default is a usage error (exit 2) naming the variable and the
`--data` flag to pass; update paths that do not accept `--data` for it (piece vars, `--channel`,
`--all`, and `diff`) name the default or interactive route instead.

| Command | Purpose |
|---|---|
| `splice new <source> [dest] [--ref R] [--pre] [--piece ID[:NAME]]… [--data K=V]… [--no-post] [--force] [--allow-dirty | --commit]` | Render `base` + the listed pieces into `dest` (default `.`), write the lock. |
| `splice adopt <source> [--ref R] [--pre] [--piece ID[:NAME]]… [--data K=V]… [--dry-run] [--force] [--allow-dirty] [--no-post]` | Apply the main template to an existing repo that has no lock (§8.1a). |
| `splice add <piece-id> [--name N] [--data K=V]… [--allow-dirty] [--no-post] [--force]` | Add a piece instance at the lock's template commit. |
| `splice update [--to VERSION \| --ref R] [--data K=V]… [--allow-dirty] [--force] [--no-post] [--channel NAME [--only GLOB]… [--exclude GLOB]…] [--all]` | Move to a newer template version (default: latest stable tag), or with `--ref` to a descendant git ref (§4). `--channel` updates one channel, `--all` the main template and every channel. |
| `splice set [--channel NAME] [--allow-dirty] [--force] K=V…` | Change locked template vars and re-render the owned files they touch (§8.3a). |
| `splice check [--offline] [--channel NAME]` | Exit 1 on owned drift, leftover conflict markers, or an available update. |
| `splice diff [--to VERSION \| --ref R] [--channel NAME]` | Show what `update` would change, without writing. |
| `splice explain <path>` | Print class, owning piece instance and matching glob of a path. |
| `splice pieces <source> [--ref R] [--pre]` | List the pieces and variables of a template, read-only (§8.10). |
| `splice completions <shell>` | Print a completion script for `bash`, `elvish`, `fish`, `powershell` or `zsh` to stdout; needs no repo, config or environment. An unknown shell is exit 2. With `--json` the script is in `messages`, one line each. |
| `splice channel add <source> [--as NAME] [--ref R \| --track BRANCH] [--pre] [--piece ID[:NAME]]… [--data K=V]… [--only GLOB]… [--exclude GLOB]… [--allow-dirty] [--force] [--no-post]` | Render a template source into the repo as a named channel (channels spec §3). |
| `splice channel remove <name> [--allow-dirty] [--force]` | Delete the channel's unedited files, strip its sections, then delete its lock last (channels spec §8). |

`add` also takes `--channel NAME`. `--only`/`--exclude` need `--channel`; `--all` excludes
`--channel`, `--to`, `--ref`, `--data`, `--only` and `--exclude`; `--ref` excludes `--track` (on `channel add`)
and `--to` (on `update` and `diff`). `--to` keeps
working without `--channel` (main template). All channel commands are implemented.

`--data K=V` sets a template var (`K`) or, for `new --piece`/`add`, a piece var. A key that
names no variable of the template or the selected pieces is a usage error (exit 2). On `update`,
`--data` sets only template vars new in the target: a var already in the lock or a piece var is
exit 2 (§8.3 step 4).

`--piece ID:NAME` names an instance of a `multiple` piece: the name is the instance's identity
in the lock and feeds `target` (for example `apps/{{ name }}`), so `--piece app:web --piece
app:admin` makes two apps. The name is the first that applies: `:NAME` / `--name`; a `--data name=…`
value or the prompt answer for the piece's `name` var; that var's `default`; the piece id
(contract §9.28; `instance_name` in `src/vars.rs`). `add` takes the name as
`--name` (`splice add app --name admin`), not as `ID:NAME`. An unknown id is exit 2 with up to
three close ids ("did you mean"), the template's ids, and, when a piece is `multiple`, an
example of this syntax; `splice pieces <source>` lists what a template offers.

Human output is terse: one line per change (`create  apps/web/package.json  shared`), then one
summary line. Everything else goes to stderr. With `--json`, stdout holds exactly the one JSON
object; post-command and git output go to stderr.

### Exit codes (contract §8, applied per command)

| Code | When |
|---|---|
| 0 | success; `check` found nothing |
| 1 | `check`: drift, markers or update available · `update`/`add`: conflicts written, or refused because of owned drift |
| 2 | usage: bad flags, missing var value or a value failing its `pattern`, dirty tree, non-empty destination or existing lock (`new`), unmet `requires`, downgrade, non-`multiple` piece added twice, duplicate instance name, no lock where one is needed |
| 3 | template or environment error: bad manifest, unknown `format`, `min_splice` too new, render error, unsafe path, git failure, failed migration step or post command |

clap parse errors still exit 2; when `--json` is in argv they are also reported as the JSON object
(`command` = the subcommand if known, else `""`).

## 4. Template sources and fetching

Source spec grammar: `gh:<owner>/<repo>[//<subdir>]` → `https://github.com/<owner>/<repo>.git`;
any `https://`, `ssh://`, `git@…` or `file://` URL with optional `//<subdir>` after the repo part;
or a local path (`./x`, `/x`, `../x`, `C:\x`) with optional `//<subdir>`. The lock stores the
spec as given (`gh:keelstackhq/hull//template`), except that a local path is stored as an absolute
path (`splice new tpl out` locks `/abs/tpl`), so later commands work from any directory and with
`-C`. A relative local source typed on the command line is resolved against the current
directory, not against `-C`; a relative one found in a lock resolves against the repo root and is written back as it was (§10 item 18).

All git work shells out to the `git` CLI (present wherever repos live), so the user's credentials,
proxies and SSH config just work. Every call sets `-c core.autocrlf=false -c core.eol=lf` and
`GIT_TERMINAL_PROMPT=0`.

- **Tags:** `git ls-remote --tags <url>`; keep `refs/tags/v<semver>` (peeled `^{}` sha wins);
  default = highest stable version; `--pre` allows pre-releases.
- **`--ref R`:** a tag, branch or sha. A non-`v<semver>` ref records version `0.0.0+g<sha7>`
  (used by hull before its first tag), an **untagged version**. `update --ref R` (and `diff
  --ref R`) resolves R the same way and moves the main template or a `--channel` to it.
- **Untagged versions are never ordered by semver** (semver orders build metadata as text, so
  `0.0.0+ga7ebb3f` < `0.0.0+gd25ab5e` says nothing about the commits). Whenever the lock version
  or the target is untagged, and for every `--ref`, "newer" means a git descendant:
  `git merge-base --is-ancestor <lock commit> <target commit>` (§10 item 21). A target that is
  not the lock commit or a descendant is exit 2 (`… is not a descendant of the locked commit
  <sha7>; splice does not downgrade (pass --force to update anyway)`); `--force` proceeds.
  Without `--to`/`--ref`, an untagged lock moves to the highest stable tag whose commit is a
  descendant of the lock commit (not the lock commit itself); none → up to date (exit 0, "up to
  date (no stable tag descends from the locked commit <sha7>; use --ref <branch|sha> for an
  untagged commit)"). `--to` with build metadata (`--to 0.0.0+ga7ebb3f`) is exit 2 and names
  `--ref`. Two tagged versions compare by semver as before, also from `--to`.
- **Cache:** `$SPLICE_CACHE_DIR` or `dirs::cache_dir()/splice`. One bare mirror per URL at
  `git/<sha256(url)[..16]>.git` (`git clone --mirror`, later `git fetch --tags --prune`), and one
  immutable extracted tree per commit at `trees/<sha256(url)[..16]>/<commit>/`, created with
  `git --git-dir <mirror> --work-tree <tmp> checkout <commit> -- .` using a temporary
  `GIT_INDEX_FILE`, then renamed into place. A present tree is reused with no network access.
  A new mirror is cloned into a temporary sibling and renamed into place; a process that loses
  that race uses the winner's mirror, so a partial clone is never read.
- **No hanging on the network:** splice's `ls-remote`, `clone` and `fetch` abort an HTTP transfer
  slower than 1 byte/s for 60 s (`http.lowSpeedLimit`, `http.lowSpeedTime`) and run ssh with
  `-o BatchMode=yes`. Each applies only when unset: the two `http.*` keys in git config or
  `GIT_HTTP_LOW_SPEED_LIMIT`/`_TIME`; `core.sshCommand`, `GIT_SSH_COMMAND` or `GIT_SSH`.
- **Tracked channels** (`channel add --track BRANCH`, channels spec §3): `update --channel`
  resolves the branch head (tags ignored) and records `0.0.0+g<sha7>`. Tracked versions are never
  compared (semver orders build metadata as text): no downgrade check, and no migrations
  (`[[remove]]`, steps) run; files the head no longer renders go by the "B only" rule. `--to` on
  a tracked channel exits 2 (`channel N tracks BRANCH; re-add it with --ref to pin a version`),
  and so does `--ref`.
- **Subtree compare** (channels only): a target commit whose tree at the source's `//subdir`
  (`git rev-parse <commit>:<subdir>`, the commit's root tree without one) equals the lock
  commit's is up to date (exit 0, nothing written), for tagged and tracked channels. The mirror
  is fetched only when it lacks the commit.
- **Local paths** must be git repos (tests create them) and are used directly as the "mirror".
- A missing commit (force-pushed template) is a template error (exit 3) that names the commit.

## 5. Manifests and validation (contract §2, §3)

Loaded with `toml` + serde (`deny_unknown_fields` off: unknown keys warn, so newer templates stay
readable). Validation errors exit 3 and name the file and key.

- `format` must be `1`. `min_splice` must be ≤ the running version, else exit 3 with
  "template needs splice ≥ X; run `pnpm dlx @keelstackhq/splice@latest …`".
- `base` must name an existing piece with `multiple = false`.
- Piece `id` equals its directory name. `requires` ids must exist. No cycles needed (requires is
  a presence check, not an order).
- Var names match `^[a-z_][a-z0-9_]*$` and may not be `loop`, `self`, `range` or `namespace`
  (hull renderer rule; contract §9 does not list them yet, so they are decided here). A piece var
  may not reuse a template var name or the reserved names `pieces`, `piece`, `template`. `pattern` compiles with the `regex` crate (keep
  patterns to the JS/Rust common subset: no look-around, no backrefs). Defaults are literal (not
  rendered) and must match `pattern`.
- `[merge]` values are `json|yaml|toml|text`; a `[merge]` key must also match a `shared` glob.
- `[[post]].when` is required (a missing `when` is a validation error) and its values are
  `new|add|update`.
- `[sections]` (a splice-only piece key, see the channels spec §6) maps a host path, relative to
  the piece's `target`, to a fragment file below `files/`. The host ends in `.md`, the fragment in
  `.md` or `.md.jinja`; the fragment must exist and is not rendered as a file. `new`, `add` and
  `update` of the main template refuse a piece that declares `[sections]` (exit 3): only
  `splice channel add` applies them.
- Migration file names are `<semver>.toml`.

## 6. Rendering (contract §4)

**Subset gate.** Before MiniJinja sees a file, `subset::validate` scans every `{{ }}`, `{% %}` and
`{# #}` tag and rejects anything outside this grammar (exit 3, with file and line):

```
expr     := path ( "|" ("lower"|"upper") )?          path := ident ("." ident)*
output   := "{{" ws expr ws "}}"
if       := "{%" ws ("if"|"elif") ws cond ws "%}"    cond := path | string ws "in" ws "pieces"
else     := "{%" ws ("else"|"endif"|"endfor") ws "%}"
for      := "{%" ws "for" ws ident ws "in" ws "pieces" ws "%}"
raw      := "{%" ws "raw" ws "%}" any "{%" ws "endraw" ws "%}"
comment  := "{#" any "#}"
string   := '"' [a-z0-9-]+ '"'
```

Gate decisions (mirrored by hull's gate): `ident` is `[a-z_][a-z0-9_]*` and may not be one of
`true false none not and or in is loop self range namespace`; bare `pieces`, `piece` and `template`
are rejected as variables (use `"id" in pieces`, `for x in pieces`, or dotted access); a dotted
`path` may only be `piece.id`, `piece.name`, `template.name` or `template.version`; `else` is
allowed only once, inside `if` (never in `for`), and `elif` not after `else`.

No whitespace-control dashes (`{%-`), no `set`, `macro`, `include`, operators or literals
other than the piece-id string. `raw` outputs its body verbatim (§10 item 16); a stray `#}` is
rejected (item 17). Path names (`{{ var }}` in a path segment) allow only `output`.

**Engine.** `minijinja::Environment::empty()` with exactly two filters (`lower`, `upper`),
`UndefinedBehavior::Strict`, auto-escape off, `keep_trailing_newline(true)` (Nunjucks keeps the
final newline; MiniJinja drops it by default). Default `trim_blocks`/`lstrip_blocks` (off) match
Nunjucks defaults.

**Context** per piece instance: template vars, the instance's vars, `pieces` (unique piece ids
present after the operation, in lock order), `piece` (`{id, name}`), `template` (`{name, version}`).
All var values are strings.

**Paths.** For each file under `pieces/<id>/files/` (walkdir, sorted): render each path segment,
strip a trailing `.jinja`, prefix the rendered `target`. The result must be relative, use `/`, and
contain no empty, `.` or `..` segment; `.splice/lock.toml` and everything under `.splice/channels/` are reserved (other `.splice/` paths, e.g. `.splice/migrations/*`, stay renderable). Violations exit 3. Two
sources producing the same path (within or across instances) exit 3.

**Contents.** `.jinja` files render as UTF-8 with `\n` endings (input `\r\n` is normalised).
Other files copy byte for byte. A rendered file that is empty or only whitespace is not written.

**Conformance corpus.** `tests/fixtures/subset/` holds `<case>.jinja` + `<case>.ctx.json` +
`<case>.out` triples covering every construct. hull runs the same corpus against Nunjucks; any
difference is a contract bug.

## 7. Ownership (contract §5)

Classification takes the file's path **relative to `files/`, after rendering and without
`.jinja`, before the `target` prefix**, and matches `owned`, then `shared`, then `seed` globs
(the contract's "first match wins" applied in that order); no match → `owned`. Globs use `globset`
with `literal_separator(true)` (`*` stays in one segment, `**` crosses them). `[merge]` keys
match the same path. A non-UTF-8 file matched as `shared` is a template error (binary files must
be `owned` or `seed`).

Per-file record: `RenderedFile { path, bytes, class, strategy, piece_id, piece_name, glob }`.

## 8. Operations

### 8.1 `new`

1. Resolve source + ref, fetch tree, load + validate manifests, check `min_splice`.
2. `dest` must be empty apart from `.git` unless `--force` (then existing owned/shared files are
   overwritten and seeds kept). A lock already present is exit 2.
3. Instances: `base` (name = `base`) then each `--piece` in order. Check `requires` against the
   final set, `multiple`, unique names.
4. Resolve vars (flags → prompt → default), validate `pattern`.
5. Render, write every file (seeds only when absent), `git init` if `dest` is not inside a git
   work tree, run `[[post]]` with `when` ∋ `new` (all instantiated pieces, identical commands once; a channel's in its `only` root, skipped when missing, §10 item 33),
   then write the lock (§8.6) as the very last step. A failed post command (exit 3) therefore
   leaves the files but no lock; `new --force` redoes it. Any failure after the first write
   (post, lock write, `--commit`) is exit 3 and `--json` still lists the files written in `changes`.
   Before writing, if the enclosing git repo's ignore rules hide the lock or any rendered file,
   `new` refuses (exit 2): such files would never be committed.
6. `new` never commits by default: its last message says to commit before `add`/`update` (both refuse
   a dirty tree). `--commit` (exclusive with `--allow-dirty`; needs an empty `dest` inside no dirty work tree, else
   exit 2 before writing) runs `git add -A -- .` and commits `chore: apply template <name>` after the lock; a failed commit is exit 3 with files
   and lock already written (listed in `changes`).

When `dest` already has entries besides `.git` (the `--force` path) and is inside a git work tree
with uncommitted changes, `new` refuses (exit 2) unless `--allow-dirty`; an empty `dest`, even
inside a dirty repo, is fine. The non-empty rule of step 2 is unchanged.

Template commands (`[[post]]` and migration `[[step]]`) run without secret-like environment variables: any variable whose name, ASCII-uppercased and split on `_`, ends in a segment `TOKEN`, `PAT`, `SECRET`, `PASSWORD`, `PASSWD`, `PASSPHRASE`, `KEY`, `APIKEY`, `CREDENTIALS` or `DSN`, ends in `_TOKENS`, `KEY_B64` or `DATABASE_URL`, has a `TOKEN` or `SECRET` segment before the last, or starts with `NPM_CONFIG_` and contains `_AUTH` (`GH_TOKEN`, `NPM_TOKEN`, `MY_PAT`, `DB_PASSWORD`, `SOPS_AGE_KEY`, `ACTIONS_ID_TOKEN_REQUEST_URL`, `npm_config_//registry.npmjs.org/:_authToken`, ...) is removed from the child's environment; a post or step that needs a token is not supported. splice's own git calls keep the token. This is defence in depth against accidental leaks (tool logs, telemetry, lifecycle scripts), not a sandbox: a same-user process can still read splice's own environment (`/proc/<pid>/environ` on Linux), so templates stay trusted code.

Instance names: a `multiple` piece takes its name from `--piece ID:NAME`, else from its `name`
var if it declares one, else the piece id; a non-`multiple` piece's name is its id.

`--data` keys are bare var names: `new` accepts template vars and the vars of the selected pieces,
and a piece var applies to every selected piece and instance that declares it; any other key,
including a dotted `piece.var`, is exit 2. `:NAME` / `add --name` beat `--data name=…`, which names
every un-named instance of a `multiple` piece that declares `name`, so two such instances of one
piece collide (exit 2). See contract §9.28; pinned by `tests/cli_data_keys.rs`.

### 8.1a `adopt`

Applies the main template to a repo that already has files and no `.splice/lock.toml` (a lock
present is exit 2). Like `add`/`update` it refuses a dirty tree or a directory outside a git work
tree (exit 2) unless `--allow-dirty`. It resolves, renders and asks for vars exactly as `new`, then
plans with an empty base and no locked files (the planner of §8.4, as `channel add`), per path:

- **owned**: absent → `create`; present and identical → `skip`; present and different → drift:
  refused unless `--force` (then `update`).
- **shared**: absent → `create`; present → `merge3` against an empty base (`merge`, or `conflict`
  with diff3 markers).
- **seed**: absent → `create`; present → kept byte for byte (`skip`).

Drift without `--force` writes nothing (no files, no lock, no post), exits 1, and gives each path a
message starting with the stable prefix `refuse: ` followed by the path in backticks. With
`--force` the replaced paths get `replace: `PATH` …` messages instead (`… would be replaced` in a dry run). Otherwise files are written,
`[[post]]` (`when` ∋ `new`, unless `--no-post`) runs, and the lock is written last, atomically,
recording the template, version, pieces, vars and the template's file hashes as `new` does.
Shared conflicts leave markers, the lock is still written, exit 1 (as `update`).

`--dry-run` computes the same plan and writes nothing (no files, lock, post or git). The report
uses only the §9 actions: owned drift is a `conflict` change (class `owned`, as in the real
refusal and `add`) with the `refuse: ` message, or with `--force` an `update` with the `replace: `
message; kept seeds and identical files are `skip`, and the messages end with
`dry run: nothing written`. The exit code is the one the real run would give (1 on a refusal or a
conflict, else 0). Write targets are checked as in a real run, so an unsafe path is exit 3 too.
A failed post command leaves the files and no lock (exit 3); with `--allow-dirty` the error does not
suggest `git checkout -- . && git clean -fd`, which would also discard the user's own changes.

### 8.2 `add`

Uses the lock's template source and commit (no version change). `--data` accepts only the added piece's vars (§9.28).
Refuses a dirty tree or a directory outside a git work tree (exit 2) unless `--allow-dirty`, as
`update` (§8.3 step 1).
Validates `multiple`, unique name, `requires`. Because `pieces` changes, every instance is
re-rendered: base = render of the lock state, theirs = render with the new instance. A file that
now renders empty is removed as in §8.4 (§9.27). The result goes through the same planner as `update` (§8.4, no `[[remove]]` and no migration steps), so other
pieces' `{% if "x" in pieces %}` blocks update with full merge rules (an edited shared file is
merged). Unlike `update`, `add` never writes conflict markers: on owned drift or any conflict
(without `--force`) it writes nothing, not even the lock, and exits 1 listing the files as
`conflict` changes. With `--force`, owned drift is replaced and a conflicting file is kept as it
is (`skip`, "kept, merge by hand; the lock records the template's version"). Post commands
(`when` ∋ `add`, of every piece present after the add) run before the lock is written: a failing
one leaves the written files without a lock update (exit 3, with the restore hint), and re-running
the same `add` is safe because a file that already equals the new render is skipped.

### 8.3 `update`

0. Before step 1's lock is used: a legacy lock source `gh:keelstackhq/<tool>//<dir>` (main or channel) is rewritten to `gh:keelstackhq/keelstack//<tool>/<dir>` with the commit mapped through `<tool>/legacy-tags.txt` of the latest monorepo release; one commit `chore(splice): repoint <source> to the monorepo` per lock; an unlisted version is exit 1, nothing written. Steps 1-8 then run as usual.
1. Read the lock. Refuse a dirty tree (`git status --porcelain` not empty) with exit 2 unless
   `--allow-dirty`; refuse outside a git work tree unless `--allow-dirty`. The clean tree is the
   recovery story: every failure can be undone with `git checkout -- . && git clean -fd`, and
   every error message after files were written says so.
2. Target = `--to`, `--ref` or latest stable tag. `--to` < lock version → exit 2; with an
   untagged lock or target, or with `--ref`, the check is git ancestry instead (§4, §10 item 21). No `--to` and no stable
   tag newer than the lock (e.g. a prerelease lock, or a template with prerelease tags only) → exit 0, "up to date (no newer stable than
   X; use --to <tag> for a prerelease)", nothing written. Target = lock version → nothing to do
   (exit 0) unless the lock's commit differs (moved tag: message, then proceed).
3. Fetch both trees. Load the target manifest; check `format` and `min_splice` (exit 3).
4. Vars: keep lock values; prompt for vars new in the target; drop vars it no longer declares.
   Non-interactively, a new var with a default takes it and is reported as a new question
   (§10 item 31); one without a default is pending: exit 2, naming the var, nothing written.
   `--data K=V` may set only template vars new in the target; `K` already in the lock → exit 2
   ("`K` is locked at `V`; update keeps lock values"), a piece var → exit 2 (piece vars come
   from `add` / `new --piece`), both before any write.
   A piece instance whose id no longer exists, or whose `requires` fails → exit 3 before writing.
5. **base** = render(lock commit, lock vars, lock pieces). **theirs** = render(target, new vars,
   same pieces). Both into memory (`RenderedTree`, a `BTreeMap<String, RenderedFile>`).
6. **Plan** (pure, in memory, §8.4). If any owned file drifted and `--force` is absent: write
   nothing, exit 1, list the drifted files.
7. **Apply:** write files, delete removals, run migration `[[step]]`s for versions A < v ≤ B in
   semver order (an untagged side selects by ancestry, §10 item 21; env `SPLICE_FROM_VERSION`, `SPLICE_TO_VERSION`), run `[[post]]` with
   `when` ∋ `update` (a channel's in its `only` root, skipped when the dir or package.json is missing, §10 item 33), then write the lock atomically (§8.6) as the last step (as in §8.1 and §8.6).
   Steps and post commands run without secret-like environment variables (§8.1).
   A failing step or post command exits 3 **before** the lock is written: the files are updated
   but the lock still records the old state, and re-running `update` is safe (after restoring,
   or at once with `--allow-dirty`: the re-run converges on the same result). The restore hint
   appears only once something was written (a refused target before the first write has none);
   a failed lock write says the lock still records the old version.
8. Conflicts: files carry diff3 markers, the lock still records the target, exit 1.

Channels (channels spec §5, §8): with channel locks in `.splice/channels/`, plain `update` also
runs the one-owner claim check, with the main target's owned/shared files checked last against
every channel's lock: a path a channel already holds exits 2 (`path X is owned by channel NAME;
…`) before anything is written. Without channel locks it behaves exactly as above. In a repo
with channel locks but no `.splice/lock.toml`, plain `update` exits 2 with `no .splice/lock.toml;
use --channel NAME or --all`. `update --channel NAME` runs steps 1–8 on that channel's lock (its
own vars and pieces only; `--to` allowed, `--data` exit 2, §10 item 15; a downgrade message
names the channel lock), with base filtered by the stored
`--only`/`--exclude` and theirs by the new ones (either flag replaces both stored lists; a filter
change alone also updates at the same version), the claim check, the section planner (section
drift and broken markers refuse like owned drift, broken markers even with `--force`), and only
that channel's lock written last; `.splice/lock.toml` is never touched. Tracked channels and
the subtree compare: §4.

`update --all` (G12, channels spec §8) runs step 1 once, then plans the main template (if
locked; latest target) and every channel (by name) in memory; each later plan sees the earlier
sources' planned writes, so a section host another source seeds in the same run is planned
against that seed (`created = false`) and two channels' blocks in one host both survive. Then,
in order: the claim check on all planned results (exit 2); drift or broken markers in any source
→ nothing written, exit 1, each line prefixed `main: ` / `channel NAME: `; every changed source's
files, sections, removals and steps (main first); the `[[post]]` commands (`when` ∋ `update`) of
all changed sources once, deduplicated by (root, exact `run`) (first occurrence), skipped on conflicts
or `--no-post`; every changed lock last, each atomically (§8.6). A failure before the locks
writes none: the message names the source (`main: `, `channel NAME: `) or the post command,
says "no lock was written, every lock still records its old version" and gives the
`git checkout -- . && git clean -fd` recovery. A failed lock write names
the locks written, the one not confirmed and those not written; a re-run converges. An
up-to-date main lock is not rewritten. The report has a `source=…` message per changed source,
`NAME: up to date …` per unchanged one. The conservative claim check and the steps-after-planning
rule: channels spec §8 (`update --all` rulings).

### 8.3a `set`

`splice set [--channel NAME] K=V…` changes template variables of the main lock (or the named
channel's) without moving the template. Each `K` must be a `[vars]` key of the template at the
locked commit and `V` must match its `pattern` (else exit 2, nothing written). The tree is
rendered at the locked commit with the old and the new vars; only owned files whose render
differs are rewritten (a new path is created, a vanished one deleted when unedited). Shared and
seed files are never touched. Dirty tree: exit 2 unless `--allow-dirty`. An edited owned file
among them: exit 1, nothing written, unless `--force`. Files first, then the lock (vars and the
hashes of the written files) atomically last; no post commands run. Setting the values already
locked is a no-op (exit 0). Channel `[sections]` are not re-rendered.

### 8.4 Planner rules

Inputs per path: base file B (render at lock), theirs T (target render), ours O (disk), lock entry
L. `sha(O) == L.sha256` means "unedited".

| Case | owned | shared | seed |
|---|---|---|---|
| B, T, O present | O unedited → replace with T (or skip if T = B); edited → drift (refuse, or replace with `--force`) | O = B → write T · T = B → keep O · else merge(strategy) → `merge` or `conflict` | skip |
| T only (new in target), O absent | create | create | create |
| T only, O present (user made it) | drift unless O = T | merge with base = empty | skip |
| B, T, O absent (user deleted) | drift (recreated with `--force`) | skip; keep deleted, lock records T | skip |
| B only (gone from target) or `[[remove]]` | delete if unedited, else keep + message | delete if O = B, else keep + message | never deleted |

"skip" for seeds means no change entry at all (nothing is reported for an existing seed).

Empty re-render (contract §9.27; templates relying on it set `min_splice` ≥ 0.3.0): a path whose target render is empty (§6) is "gone
from target", so `add` and `update` apply the "B only" row: delete if unedited (`delete`), else keep
with the message "no longer shipped by the template but was edited locally; kept". Either way the
entry leaves the lock; a kept file is not drift and does not by itself fail the run.

`[[remove]]` paths are rendered with each instance of `piece` (template vars only when `piece` is
absent), and in both cases with `template` (name, and the version updated FROM, contract §9.22)
and `pieces`, as files are; they
are repo-root relative. A `[[remove]]` path that the target still renders is ignored
with a warning. Renames are a removal plus an addition; a migration step may move user content
between them (it runs after both).

### 8.5 Merges (contract §5)

`merge3(strategy, base, ours, theirs) -> Merged { text, conflicts: Vec<String> }`.

- **text:** `diffy::MergeOptions` with `ConflictStyle::Diff3`; diffy labels the markers
  `||||||| original` and `>>>>>>> theirs`, so splice relabels them, only on marker lines inside
  conflict hunks, to the contract's `||||||| base` and `>>>>>>> template`. CRLF in ours is
  normalised to LF for the merge and restored after.
- **json:** `serde_json` with `preserve_order`. **yaml:** `yaml_serde` (maintained fork of the
  archived `serde_yaml`, by the YAML organisation); multi-document files fall back to text.
  **toml:** `toml_edit::DocumentMut`, edited in place so comments and layout survive.
- Key-path rules exactly as contract §5: arrays are values, ours' key order kept, new keys
  appended to their parent, a key deleted on one side and changed on the other is a conflict.
- Fast paths before parsing: O = B → T verbatim; T = B or T = O → O verbatim.
- **json and yaml are text-first:** run the line-based text merge; if it is clean and its result
  still parses as the format, use it verbatim (layout, indentation and YAML comments survive).
  Only otherwise run the structured merge. On the structured path JSON is re-serialised with
  ours' indent (tabs or N spaces) and final newline; YAML is re-serialised by yaml_serde (two
  spaces), sequences re-indented to ours' style, and **comments may be lost** there. Block scalar
  bodies (`|`, `>`) are content: the re-indent neither reads them as structure nor edits their text
  (they only move with the sequence that holds them).
- An empty or whitespace-only base counts as `{}` (json) or an empty mapping (yaml).
- YAML mapping keys must be strings: `1: a` is not coerced to `"1"`; such a file, like a
  multi-document one, is a parse error and falls back to text.
- A parse error in any side falls back to text.
- **TOML conflict → markers:** run the text merge; if it yields markers, use them; if it
  merges cleanly anyway, wrap the whole file in one diff3 block (ours / base / theirs), with the
  text merge's CRLF rule. `check` finds those markers.
- **JSON and YAML conflict → key-level merge (§10.23):** every non-conflicting change is applied,
  ours stays on each conflicting key, no markers; `Merged.details` holds one line per key.
- **Text fallback guards:** a clean JSON text merge that introduces a duplicate key ours did not
  have, and a clean TOML text merge (a side did not parse) that no longer parses while ours does
  (e.g. a merge-introduced duplicate key), become one whole-file conflict block.

### 8.6 Lock writing (contract §6)

Built from the theirs tree: `[files]` lists every owned and shared path with the sha256 of the
**rendered** bytes; seeds are not listed. Written with `toml_edit` (stable order: files sorted)
to an exclusively created temp file in `.splice/` (never `lock.toml.tmp`), fsynced, then renamed over the lock and the directory fsynced. Always the
last step of `new`, `add` and `update`, after any post commands. `[[pieces]]` keeps instance order; `vars` is an inline
table. A shared entry gets `kept = [...]` only when it has kept keys (§10 item 30).

### 8.7 `check`

Exit 1 if any of: an owned file in the lock whose disk sha differs (or is missing); a lock-listed
file containing a line that starts with `<<<<<<< ours`, `||||||| base`, `=======` inside such a
block, or `>>>>>>> template`; a newer stable tag than the lock version (for an untagged lock: a stable tag whose commit
descends from the lock commit, §4; skipped with `--offline`,
and a fetch failure is a message, not an error). Each kept key recorded in the lock (§10 item 30)
is one message (`` `PATH` key `KEY` keeps your value over the template's ``), never a change and
never exit 1. Changes: drift → `update/owned`, markers →
`conflict/<the file's lock class>`. An owned file whose render is empty has no lock entry (§8.6),
so it is never reported as missing. Every lock path is checked like a write target (relative, no
`..`, no symlink on the way) before any is read; an unsafe one is exit 3. Messages: `update available: 1.2.0 → 1.3.0`.

With channels (channels spec): without `--channel`, `check` covers the main lock (if there is
one; a channel-only repo is fine) and then every channel lock by name; `--channel NAME` checks
only that channel (unknown name: exit 2; a corrupt channel lock: exit 3). Main changes and
messages are exactly as above, with no prefix. Per channel: owned drift and conflict markers as
for the main lock (messages prefixed `channel NAME: `, plus one summary line); section drift
(a locked block edited, deleted, missing its host or with broken markers, or a non-UTF-8 host)
as the change `HOST#NAME`, `update`, `owned` (broken markers also give a message that says how
to fix them). Section paths are always `HOST#NAME`. Drift follows each command family: `check` reports it as
the change `update`/`owned` (the gate fails); the `add` family (`add`, `add --channel`, `channel
add`) refuses with the change `conflict`/`owned` plus a message, nothing written; the `update`
family (`update`, `update --channel`, `update --all`) refuses with messages only and no changes,
as M2 `update`; `diff` names it in a message and exits 0. Update available (skipped with `--offline`; a lookup failure is a
message): a newer stable tag, or for a tracked channel a branch head, whose template subtree
differs from the locked commit; message `channel NAME: update available 1.0.0 → 2.0.0 (tag)` (an untagged channel lock: the
highest descendant stable tag, §4), or
`… <old7> → <new7> (BRANCH)` with short shas. Read-only, one JSON object.

### 8.8 `diff`

Runs steps 2–6 of `update` without writing (no dirty-tree check, no `--data`), and prints a
unified diff (`diffy::create_patch`, labels `a/<path>` and `b/<path>`, `/dev/null` for a new
file) from the disk to the planned bytes per written file (a conflict shows its markers), plus
`delete <path>` per removal and `Binary file <path> differs` for non-UTF-8 content. Notes and
owned drift go to stderr as messages. `--json` returns the planned `changes` (equal to
`update --json`'s on the same repo when `update` would not refuse) and the messages. Drift and conflicts are reported, not
failures: exit 0; a downgrade `--to` or a non-descendant `--ref` is exit 2 as on `update` (`diff`
has no `--force`).

`diff --channel NAME` runs the same on that channel's lock: file patches plus one patch per
section host (labels `a/HOST`, `b/HOST`; `delete HOST` when the host goes), nothing written. Its
`--json` changes (files, and `HOST#NAME` per section) equal those of `update --channel NAME
--json` when `update` would not refuse. Drift, section drift and broken markers are messages.

### 8.9 `explain`

Re-renders the lock state from the cached tree (offline after the first fetch) and prints
`<path>  <class>  <piece-id>/<instance-name>  glob=<glob|default>  merge=<strategy>` on stdout
(nothing on stderr); `--json`: one change `{path, action: "skip", class}` and messages
`piece=…`, `glob=…`, `merge=…`. An
unmanaged path → ok, no changes, message `unmanaged`. `merge=` is the `[merge]` strategy for
shared files and `none` for owned and seed files. A shared file with kept keys in its lock entry
(§10 item 30) gets one message `kept=KEY` per key with `--json` and a trailing `kept=KEY,KEY`
column on the human line. Paths are normalised first (`./` prefix, `\`
separators); absolute paths and `..` are a usage error.

With channels, `explain` searches the main lock, then every channel by name (the first hit owns
the path; one owner per path) and adds the message `source=main` or `source=channel:NAME` (the
human line gains a trailing `source=` column; `source=` and `section=` appear as messages only
with `--json`, like `piece=`). A path that is a section host in a channel's `[sections]` also
gets `section=NAME` per channel (a human line `PATH  section=NAME`); if no source owns the file
it is `unmanaged` plus those lines. A channel-only repo works (no main lock needed).

### 8.10 `pieces`

`splice pieces <source> [--ref R] [--pre]` resolves the source like `new` (latest stable tag, or
`--ref`), loads and validates the template, prints it and exits. It needs no repo, lock or clean
tree, writes nothing and runs no commands. Exit 0 ok, 2 usage (bad source), 3 template or
environment error (including `min_splice`).

Human stdout: a line `template NAME VERSION` and the template's vars, then one block per piece
in id order: `ID  [base]  multiple (default name: N)  requires: A, B  - DESCRIPTION`, followed by
`  var NAME  "PROMPT" [default: V]` per piece var. With `--json` the object is a Report with
`command: "pieces"`, `changes: []`, `messages` (template warnings) and two additive keys
(§10 item 32): `pieces`, an array of `{id, description, base, multiple, default_name, requires,
vars: [{name, prompt, default}]}` in id order (`default_name` is what `new --yes --piece ID` names the instance: null when
not `multiple`; the id when the piece has no `name` var; the `name` var's default otherwise,
null if that var has none, because `new --yes` then exits 2 and a name must be given; a var's
`default` is null when it has none), and `template: {name, version, vars: [{name, prompt, default}]}`.

## 9. JSON output (contract §8)

`Report { ok, command, changes: [Change { path, action, class }], messages }`, serialised with
exactly those keys. `ok` is false for exit codes ≠ 0. Changes are sorted by path; unchanged files
are omitted. An exit 3 after files were written (a failed write, migration step, post command or
lock write in `update` or `add`) still lists the changes applied so far; the last message is the
error with the restore hint.

## 10. Decisions on gaps in the contract

These are splice's reading of points the contract leaves open. Items 1–9 are contract §9.1–§9.9.
Contract §9 now also holds items 10 (§9.16–§9.18), 15 (only the `[sections]` key and its
`min_splice` rule, §9.26), 16 (raw, §9.23), 17
(stray `#}`, §9.24) and 19 (POSIX sh, §9.25), and the rules of item 20 (§9.15, §9.19–§9.22).
Items 11–14 and 18 stay splice's own decisions.

1. Globs and `[merge]` keys match the rendered path relative to `files/`, minus `.jinja`, before
   `target`; `*` does not cross `/`.
2. Dotted access (`piece.name`, `template.version`, loop var) counts as `{{ var }}`.
3. `if` conditions are only `var` or `"id" in pieces`; no `not`, no comparisons. All vars are
   strings (no boolean type); `{% if pieces %}` is rejected (JS treats `[]` as truthy).
4. No whitespace control and no auto-escaping; final newline kept.
5. `pieces` is the unique id list. A non-`multiple` instance's name is its id.
6. `[[remove]].path` is repo-root relative. Removed `shared` files follow the owned rule (deleted
   only when unedited).
7. `update` writes a seed file that is new in the target and absent on disk; it never modifies one.
8. Exit 1 also covers `update`/`add` conflicts and owned-drift refusal; failed steps/post exit 3.
9. The lock has no owning piece per file, so `explain` re-renders; JSON has no extra fields, so
   `diff --json` carries no patch text.
10. Subset gate (task 5 review): keyword literals (`true false none not and or in is`) and
    `loop self range namespace` are never variables; bare `pieces`/`piece`/`template` are rejected;
    dotted access is limited to `piece.id|name`, `template.name|version`; `else` only inside `if`.
    Now contract §9.16–§9.18 (also: a comment may not start or end with `-` or `+`).

11. Merge formatting (task 3 review): json/yaml merge text-first (§8.5) so the common case of
    disjoint edits never rewrites the user's file; hull's `pnpm-workspace.yaml` is the reference
    case (`tests/fixtures/merge/`).

12. Class changes between base and target (plan 02 task 4): owned or shared → seed leaves the
    file untouched and drops it from the lock (`skip` + message); seed → owned or shared creates
    the file when absent, keeps it when it equals the target, else is a `conflict` with the
    whole file in one diff3 block (never drift, also with `--force`); owned ↔ shared follows the
    target class's rules with the lock hash and base render as they are. A file no longer
    rendered, or in `[[remove]]`, is deleted when its hash matches the lock or it equals the base
    render; a `[[remove]]` path not in the lock is kept with a message. These go to hull and the
    contract at the next `format` bump.
13. `update` inputs (plan 02 task 6 review): `--data` on `update` sets only template vars new in
    the target; a locked var or a piece var is exit 2, so `--data` never silently loses to the
    lock. Without `--to`, a latest stable tag older than the lock (prerelease lock) is "up to
    date" (exit 0), not a downgrade; an explicit older `--to` stays exit 2. Errors carry the
    `git checkout -- . && git clean -fd` hint only after a write.

14. `add` on the full planner (plan 02 task 9): the same dirty-tree refusal (exit 2) and
    `--allow-dirty` as `update`; owned drift or a conflict writes nothing (exit 1, never markers);
    `--force` replaces owned drift and keeps conflicting files as they are. A file no longer
    rendered after the add follows §8.4 (deleted when unedited, else kept with a message that
    does not mention the lock, which no longer lists it). `diff` exits 0 on drift and conflicts.

15. `[sections]` (channels plan 04 task 5): splice < 0.2.0 ignores the key (unknown keys warn) and
    would render the fragment as an owned file, so a template that uses `[sections]` sets
    `min_splice = "0.2.0"` (the crate version moves to 0.2.0 in plan 04 task 21). Fragments may not
    be symlinks or sit below a symlinked directory. `add` checks the locked pieces and the asked
    piece for `[sections]` (exit 3) before it reports an unknown piece (exit 2). `update --channel`
    takes no `--data` (exit 2): a channel's vars are set at `channel add`; vars new in a later
    channel version take their defaults or prompts. Only the `[sections]` key and its `min_splice`
    rule are contract §9.26 (an older `min_splice` is exit 3 at load); G1–G17 below stay
    splice-only.

    Channel rulings (G1–G17; the channels spec has the detail, `docs/superpowers/specs/
    2026-10-17-splice-channels-design.md`). Splice-only; offered to hull at the next `format`
    bump, not required (G1; this item, not "item 10", records it).
    - G1: the channel decision is recorded here as item 15.
    - G2: every source reserves `.splice/lock.toml` and `.splice/channels/**`; other `.splice/` paths stay renderable.
    - G3: `--track` follows the branch head, ignores tags, skips version comparisons and migrations; `--to` on a tracked channel is exit 2.
    - G4: `update --channel` is "up to date" when the target subtree id equals the lock commit's.
    - G5: a `[sections]` key is a host path (`.md`) relative to the piece `target`; the value is a fragment under `files/`, excluded from the tree.
    - G6: section changes are reported as `HOST#CHANNEL`, class `owned`, in every command.
    - G7: a block body is the fragment without leading and trailing blank lines, with one trailing newline, in the host's line ending; splice writes `begin`, a blank line, the body, a blank line, `end` (Markdown formatters add those blank lines). Reading (drift, adopt, update, check) takes the text between the markers, drops leading and trailing blank (whitespace-only) lines and ends it in one newline, so the earlier layout without blank lines and formatter-touched blocks compare equal; the lock hash is over that LF body. Known edge: a fragment that itself starts or ends with blank lines, locked before this rule, reads as drift in `check` (and is kept, not removed, when its section goes) until the next `update` relocks it; no shipped fragment does this.
    - G8: an unchanged fragment is skipped even if the block was edited; an existing block equal to the fragment is adopted, else drift.
    - G9: `--force` never fixes duplicate or unbalanced markers.
    - G10: a seed path another source locks is dropped from this source's plan.
    - G11: `channel add` follows `update` on shared conflicts (markers, lock written, exit 1); `add --channel` follows `add` (writes nothing).
    - G12: `update --all` writes all sources' files, runs deduplicated post commands once, then writes every lock last.
    - G13: a corrupt channel lock or a stray file in `.splice/channels/` is exit 3 naming the file; names starting with `.` are ignored.
    - G14: only `--only`/`--exclude` need `--channel`; `--to` works alone; `--all` excludes `--channel`, `--to`, `--data`, `--only`, `--exclude`.
    - G15: every template using `[sections]` (or raw) sets `min_splice = "0.2.0"` or later, fixtures included; an older `min_splice` is exit 3 at load (contract §9.23, §9.26). The crate is 0.2.0.
    - G16: `--only`/`--exclude` on `update --channel` replace both stored lists.
    - G17: in `update --all`, a section host's disk view includes an earlier source's planned seed write.
    - Drift reporting follows each command family (`add` family: `conflict`/`owned` changes; `update` family: messages; `check`: `update`/`owned`; `diff`: messages, exit 0).

16. `{% raw %}` ... `{% endraw %}` (now contract §9.23). The body is output
    verbatim (after §6 CRLF normalisation) and may be anything except the text of an `endraw`
    tag; `{{`, `{%` and `{#` inside are neither parsed nor validated, and the body's lines still
    count for error line numbers. No whitespace control (`-`, `+`) on either tag; `ws` inside the
    braces is space, tab, CR or LF. An unterminated raw is exit 3 naming the line where it
    opened; a stray `endraw` is exit 3. `raw` is allowed anywhere text is (also inside `if`/`for`
    bodies) and does not affect their balancing; it is not allowed in a path segment. MiniJinja
    ends a raw at the first `endraw` while Nunjucks nests raw blocks, and the two read dashes and
    exotic whitespace (vertical tab, NBSP) in the `endraw` tag differently, so the gate also
    rejects, inside a raw body, an inner `raw` tag (any spelling) and any `endraw` spelling other
    than the strict one. A template using raw sets `min_splice` to a splice with raw support
    (0.2.0 and later; a `.jinja` file with a raw block under an older `min_splice` is exit 3 at
    load); there is no `format` bump. Corpus cases: `raw-braces`,
    `raw-final-newline`, `raw-line-edges`, `raw-tags`.
17. A `#}` in plain text (outside a comment and outside a raw body) is exit 3 naming file:line
    (now contract §9.24): Nunjucks' lexer throws "unexpected end of comment" on it
    while MiniJinja prints it, so the gate rejects it. Inside a raw body it stays allowed. It also
    applies to path segments. **Behaviour change:** splice <= 0.2.0-pre accepted a literal `#}` in
    plain template text (for example the shell `${#}`); from this release it is exit 3. Write it
    inside `{% raw %}...{% endraw %}` (item 16).
18. Local sources (ported from PR #1, adapted). `new`, `add` and `channel add` already lock an
    absolute path (§4), so a relative `../tpl` given on the command line never reaches a lock. A
    relative local source found in a lock anyway (hand-written, or from another splice that stores
    it relative to the repo) resolves against the repo root (the `-C` dir), never the process cwd,
    and becomes absolute before any git call; this holds for the main lock and every channel
    lock. `update` and `add` (and `channel update`) write such a lock back with the relative spec
    it had; only `new` and `channel add` store an absolute path. A local path is canonicalised leniently
    (made absolute, `.` and `..` collapsed, symlinks followed before `..` for the longest existing ancestor, a Windows `\\?\` prefix removed), for
    the stored absolute path and for the cache key, so the key and the stored path do not change
    when the source folder is later deleted or renamed, nor with Windows short names. The cache
    key of an existing source is unchanged on Unix; on Windows the key used to hash a `\\?\C:\...`
    path, so the first fetch of a local source there after this change is a one-time refetch.
19. Template commands run with POSIX `sh -c` on every OS (ported from PR #1, adapted): the `run`
    strings of `[[post]]` and `[[step]]` are shell text written by template authors (hull writes
    POSIX), so `cmd /C` on Windows would break them. On Windows splice uses the first `sh.exe` or
    `sh` on `PATH`, else Git for Windows' `sh.exe`, found by walking up from `git --exec-path`
    to the first `bin\sh.exe` or `usr\bin\sh.exe`. No sh found is exit 3 and the message names
    the missing `sh`. Now contract §9.25.
20. Rules added with contract §9.15–§9.26 (splice 0.2.0). §9.15: a piece's `description` defaults
    to `""`, a var's `prompt` to the var name. §9.19: whitespace inside tags is only space, tab,
    CR and LF (NBSP, form feed, vertical tab are exit 3). §9.20: a symlinked `splice.toml`,
    `piece.toml`, `pieces/`, `pieces/<id>`, `migrations/` or migration file is exit 3 (a symlinked
    piece dir is never skipped). §9.21: every rendered segment, piece id and instance name is
    checked as hull's `segmentProblem` does (no `:` or control characters, no trailing `.` or
    space, no Windows reserved name with or without an extension, not `.git` in any case); two
    rendered paths of one source equal ignoring case, also as directory prefixes, are exit 3
    naming both (paths of different sources are not compared). An invalid instance name is exit 2
    when the user chose it (`--piece id:name`, `add --name`, `--data name=`) and exit 3 when it is
    the piece's own default. §9.22: `[[remove]]` paths render with `template.version` = the
    version updated from. The from-version template is only the merge base of `update` (and
    `channel update`): it loads and renders without the §9.15–§9.26 gates an older template may
    break (the raw/`[sections]` `min_splice` floor, keyword var names, piece-id and path segment
    rules, case collisions); symlinks stay rejected and the target stays strict. A locked
    instance name the target rejects is exit 3 naming the lock. Duplicates and case collisions
    count a `.jinja` that renders empty (as hull's buildPlan does).
21. Untagged versions and `update --ref` (canary finding F1: a repo rendered from hull at an
    untagged commit could not be updated). The contract defines versions as `v<semver>` tags
    only; `0.0.0+g<sha7>` is splice's own record of an untagged commit (§4), so ordering it is
    splice's decision, not a contract change. Rules, applied to the main lock and every channel
    lock alike:
    - Untagged = a version with build metadata. splice never compares an untagged version with
      `<`/`>`; it asks git (`merge-base --is-ancestor`) whether the target commit is the lock
      commit or a descendant of it. `--ref` always uses ancestry, also to a tag; `--to` between
      two tagged versions keeps the semver check (no `--force` override, item 13).
    - Not a descendant → exit 2 before any write; `update --force` proceeds with a message (the
      same flag that replaces owned drift; both are "I know, overwrite"). Same commit → up to date.
    - No `--to`/`--ref` from an untagged lock: the highest stable tag that descends from the lock
      commit, else up to date; `check` reports an update only for such a tag. So the update bot
      never proposes a tag older than the commit the repo was rendered from (F1: v0.2.2 from a
      lock at a later untagged commit).
    - `--to` with build metadata is exit 2 and names `--ref <sha7>`; `--ref` with `--to`, `--all`
      or a tracked channel is exit 2.
    - Migrations (contract: A < v ≤ B in semver order) when either side is untagged: migration
      `v` runs when tag `v<v>` exists, its commit is an ancestor of (or is) the target commit and
      is not an ancestor of (nor is) the lock commit; selected migrations still run in semver
      order. A migration without its tag does not run then. Tracked channels still run none (B5).
      Two tagged sides select by semver exactly as the contract says.
    - The lock shape is unchanged: `version = "0.0.0+g<sha7>"` and the full `commit`.
22. Secret-like variables are not passed to template commands (security: the update Action runs `splice update` with `GH_TOKEN`, and a post such as `pnpm install` loads repo code). Rule: any variable whose name, ASCII-uppercased and split on `_`, ends in a segment `TOKEN`, `PAT`, `SECRET`, `PASSWORD`, `PASSWD`, `PASSPHRASE`, `KEY`, `APIKEY`, `CREDENTIALS` or `DSN`, ends in `_TOKENS`, `KEY_B64` or `DATABASE_URL`, has a `TOKEN` or `SECRET` segment before the last, or starts with `NPM_CONFIG_` and contains `_AUTH` (`AWS_ACCESS_KEY_ID` and `SSH_AUTH_SOCK` are kept; `TOKENIZER_PATH`, `KEYBOARD`, `SECRETS_DIR` are not matches); non-UTF-8 names are compared lossily. Applies to `run_shell`, so to both post commands and steps; git calls made by splice keep the token. Not a sandbox: splice cannot scrub its own environment (no `unsafe`), which a same-user child can read.
23. JSON and YAML key conflicts (review finding F3). One key changed on both sides must not turn
    the whole file into diff3 markers: that is invalid JSON/YAML and hides the changes that did
    not conflict. The merge applies every non-conflicting change and keeps ours on each
    conflicting key (a key ours deleted stays deleted). When only conflicting keys differ from ours
    the file is returned byte for byte (YAML comments and flow style survive). The change is `conflict`, exit 1, the lock
    is written; one message per key names the file, both values (`(deleted)` for an absent key)
    and what was kept. There are no markers, so `check` does not flag a key conflict later; the
    lock records the kept keys (item 30, contract §9.29). The contract (§5) says only that such a
    key "is a conflict". YAML still loses comments and layout on a real merge (spec §8.5).
    TOML and text keep diff3 markers. The last conflict message also says the lock is already at
    the target and how to abort (`git checkout -- . && git checkout HEAD -- <lock path>`; when the
    lock is new, as after `adopt` or `channel add`, it is untracked, so the hint is
    `git checkout -- . && git clean -fd`). `adopt --dry-run` prints the same per-key and marker
    notes as the real run.
24. `update --force` on a current lock (review finding F1). Step 2's "up to date" return skipped the
    drift check, so a deleted or edited owned file had no fix path. With `--force` the current
    version is rendered (base = theirs) and planned as usual: drifted or deleted owned files are
    rewritten, nothing else changes (shared files keep ours, seeds stay), and the lock is written
    atomically (unchanged unless the render differs). Nothing drifted: still "up to date". Restoring
    runs no `[[post]]`. Applies to a channel lock too (`update --channel NAME --force`; a drifted
    section block is restored the same way). Without `--force`, still "up to date".
25. `check` owned-drift messages (F2). Each drifted owned file gets a message naming the file, the
    cause (`was edited locally` or `was deleted`) and the fix (`splice update --force` restores
    it, or revert the change). The change shape is unchanged (`update`/`owned`).
26. Template commands see no git credentials (F5). Besides the secret-like variables of item 22,
    `[[post]]` and `[[step]]` children get `GIT_CONFIG_COUNT`/`KEY`/`VALUE` entries (appended to
    any set) that reset `credential.helper` and `http.https://github.com/.extraheader`, so a
    post command cannot reuse the credentials `gh auth setup-git` or `actions/checkout` left for
    splice's own git calls (template fetches keep them). Every inherited `GIT_CONFIG_COUNT`,
    `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_KEY_*` and `GIT_CONFIG_VALUE_*` is dropped first. This
    is defense in depth, not a sandbox: the real protection is `persist-credentials: false` on
    checkout (README of the Action, reference).
27. `check` without `--offline` after a failed fetch (F9). A remote source that already has a
    cached mirror is read from it: the message says it fell back to the cached tags, and an
    available update is still reported from them. No cache: the old "could not look for updates"
    message. Main and channel locks alike.
28. `new` from a local path (F10) adds a message that the lock records the path as given and is
    not portable to another machine. `add`, `channel add` and `update` do not.
29. A git source URL that carries a credential is refused (exit 2, `new`, `channel add` and any
    command reading a lock): any userinfo on a non-ssh scheme (`https://TOKEN@host/…`,
    `https://user:token@host/…`, encoded `%3A` included), a `:` password on an ssh scheme, or a
    secret-looking query parameter (`token`, `access_token`, `password`, `key`, `pat`, `auth`, …).
    The check runs first, and the message shows the URL masked (`***@`, `token=***`), never the
    raw text, so neither the lock nor an error holds the secret. `ssh://git@host/…` and scp-like
    `git@host:o/r` stay allowed. Use a credential helper.
30. Kept keys in the lock (contract §9.29). Item 23 left the messages as the only record of a
    JSON/YAML key conflict, so `check` could not report it and the next update forgot it. Rule: a
    `shared` lock entry gets `kept = ["a.b", …]` (dotted key paths as in the messages, sorted,
    no duplicates; `(root)` for the whole document) for each key where the key-level merge kept
    ours. The paths are not escaped, as in the item 23 messages: a key that contains `.` is
    ambiguous (`{"a.b": 1}` and `{"a": {"b": 1}}` both give `a.b`), so a record may be kept a
    little longer than needed (over-recorded), never misread as another file's. `add --force`
    leaves a conflicting file as ours, so its record is checked against ours. Every plan (`update`, `add`, `adopt`, `channel add`, `update --channel`, `--force`
    restores) recomputes it per shared json/yaml file: the keys of this merge's conflicts plus
    the previously recorded keys, kept only where the file as written (or as on disk when not
    written) still differs from the new render at that key (a key missing on one side differs).
    A recorded key the template did not change again is not a new conflict (no change, exit
    unaffected). It is dropped once the values agree, when the file no longer parses, is not
    `shared` or leaves the lock. TOML and text conflicts keep markers and record nothing.
    Additive, `format` stays 1: the key is written only when non-empty, so a lock without kept
    keys is byte for byte as before; a lock without it reads as none; a `kept` that is not an
    array of strings is exit 3. Every released splice reads lock file entries without denying
    unknown keys, so an older splice ignores `kept` and drops it the next time it writes the
    lock (the record is then lost, never misread). `check` reports each recorded key as a
    message only (a kept value is the user's allowed edit of a shared file, contract §5);
    `explain` lists them (§8.9); `update` and `diff` messages are otherwise unchanged. A plain
    `update` on a current lock does not plan, so a key the user has fixed stays recorded until the
    next update to a new version or `update --force`; a `--force` run on a current lock that only
    changes the record rewrites the lock and says so (`` `PATH`: kept keys updated in the lock ``,
    `channel NAME: ` prefix for a channel) instead of "up to date". The `--json` shape is
    unchanged.
31. New questions on `update` (hull H3). A template update may add vars the repo has no answer
    for; the update PR must ask the owner instead of a later command failing. Rule, main
    `update` only, no prompt (`--yes`, `--json` or no TTY): a new var answered by `--data` is
    answered; one with a `default` takes it and is reported as a **new question**; one with no
    default is **pending**, which stays exit 2 (`missing value for var …`, nothing written; the
    owner passes `--data NAME=…`). Prompting (a TTY) answers every new var, so none is
    reported. Report: each defaulted var is one message (`new question `X` (PROMPT) took its
    default `V`; …`) and one element of the additive `--json` field `new_questions`
    (`[{"name","prompt","status":"defaulted","value"}]`, omitted when empty, only on `update`).
    The Action adds a "New questions" section to the PR body from that field, so the owner can
    correct a default in the PR. Channel updates are unchanged (their new vars take defaults
    silently). `new_questions` is outside the contract's §8 object but additive: consumers that
    ignore unknown keys are unaffected.
32. `pieces` and `template` in `--json` (`splice pieces`). Like `new_questions`, they are
    additive keys outside the contract's §8 object: written only by `pieces` (skipped when empty
    or absent), so no other command's JSON changes, and the §8 keys `ok`, `command`, `changes`
    and `messages` keep their meaning. Instance-name aliases (for example letting `--piece cli`
    stand for `rust-cli:cli`) are not added: they would need a new manifest key, which is a
    contract change; a better "unknown piece" message and
    `splice pieces` cover the discovery problem without one.
33. Channel post commands run in the `only` root (UC-S2-1). The root is the common literal
    directory prefix of the channel's `only` globs (`apps/site/**` -> `apps/site`); a glob with a
    `..` segment, or no common directory, gives no root. With a root, a command runs there, and
    is skipped with a stderr message (never an error) when the directory is missing or, for a
    command naming `pnpm`, `npm`, `npx` or `yarn`, when `package.json` is missing there. Main and
    channels without a root run from the repo root and fail as before (exit 3). Dedupe in
    `update --all` is keyed by (root, `run`).

## 11. Testing

- Unit tests next to each module; `cargo nextest run`.
- `tests/fixtures/template/v1`, `v2`, `v3` are template trees; `tests/common::template_repo(&[..])`
  turns them into a temp git repo with tags `v1.0.0`, `v2.0.0`, `v3.0.0` (v3 has
  `min_splice = "99.0.0"`). The fixture exercises every contract feature (§ table in plan 01).
- CLI tests with `assert_cmd`, `predicates`, `insta` snapshots of JSON reports and of rendered
  trees (path + sha + text). Tests set `SPLICE_CACHE_DIR` to a temp dir, `GIT_CONFIG_GLOBAL` to
  an empty file and author/committer env vars.
- Golden update test: `new` at v1, user edits on every class, `update` to v2, snapshot tree and
  report; plus one test per planner table cell.
- Conformance corpus (§6).

## 12. Distribution

- Release targets: `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` (static),
  `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`. No TLS or network
  crates at all (git does the fetching), so no OpenSSL anywhere.
- GitHub release per tag `v<semver>` (workflow filter `v[0-9]+.[0-9]+.[0-9]+*`, so the Action's
  major tag `v1` never releases): archives `splice-<target>.tar.gz` (`.zip` for Windows), each
  with `splice[.exe]`, `LICENSE` and `README.md`, and `SHA256SUMS`. The tag, `Cargo.toml` and
  `npm/splice/package.json` (version and every platform pin) must agree, or the release stops
  before building. A version with `-` is a GitHub prerelease. Release notes are generated from
  the previous `v<semver>` release (`--notes-start-tag`; a stable release skips prereleases), never
  from the Action's `v1` tag.
- Releasing is merging a version bump: `release.yml` also runs on every push to `main` (only in
  `keelstackhq/splice`, never in a fork). Its `tag` job reads the version
  (`scripts/check-version.mjs`) and asks the remote for `v<version>` (`scripts/release-tag.mjs`);
  when the tag is missing it creates the annotated tag on the pushed commit with `GITHUB_TOKEN` and
  the same run checks, builds and publishes it (a `GITHUB_TOKEN` tag push starts no workflow).
  When the tag exists the run does nothing (a tag a person pushed has its own tag-push run),
  except on a re-run (`GITHUB_RUN_ATTEMPT` > 1, "Re-run all jobs" after a failed publish) of
  the run whose commit the tag is on: that releases it again without re-tagging, and
  the publish steps are idempotent (`gh release upload --clobber`, published npm versions are
  skipped). The `release` environment must allow branch `main` as well as tags `v*`, because
  deployment rules check the run's ref, which is `refs/heads/main` here. Pushing a tag by hand
  still releases as before; `workflow_dispatch` is a dry run (check and build, no publish). The
  `release` and `npm` jobs keep `environment: release`, so the owner's approval is the gate. The
  tag is computed once in `check` and used by every later job; one release per tag, never
  cancelled.
- The Action's major tag moves with each release: after `npm` succeeds, the `major` job
  (`environment: release`, `contents: write`, serialised in one concurrency group) runs
  `scripts/release-major.mjs --tag <tag>`. Splice 0.x and 1.x share the major `v1`; from 2.0.0 the
  major is `v<major>`. A stable release with no newer stable release of the same major on the
  remote moves the lightweight tag to its commit with a tag-only push
  (`--force-with-lease` on the old value as the remote lists it: the tag object of an annotated
  major tag, never its peeled commit; if the tag moved since it was read, the push is refused and
  the job fails); a prerelease or an older re-release leaves it. "Newer" counts every stable
  `v<semver>` tag of the same major on the remote, released or not, so a stray newer tag keeps the
  major tag where it is (conservative: it never moves past a newer tag). Then the
  completeness check reads the remote: the major tag must exist, on the release commit when it
  was moved or already there, or the job (and the run) fails. A re-run is a no-op.
- Builds run in unprivileged jobs; only the tag job (`contents: write`, main pushes, runs only
  `scripts/release-tag.mjs` and `git tag`/`push`), the release job (`contents: write`), the
  npm job (`id-token: write`, environment `release`) and the major job (`contents: write`,
  environment `release`, runs only `scripts/release-major.mjs`) hold privileges, and none of them
  builds.
- npm: `@keelstackhq/splice` = a tiny JS launcher (`bin/splice.js`) with the five platform
  packages as exact-version `optionalDependencies`; each platform package declares `os`/`cpu`
  and ships the binary in `bin/`. No install scripts (pnpm blocks them by default). Not
  cargo-dist's npm installer. Every package carries `repository` (the GitHub repo) and
  `license`. Published with npm trusted publishing (OIDC) and provenance, no npm token; a
  version with `-` publishes under the dist-tag `next`, else `latest`; an already published
  version is skipped.
- Launcher: resolves `@keelstackhq/splice-<platform>-<arch>/package.json` (or uses
  `SPLICE_BINARY` when set), spawns the binary without a shell with inherited stdio, and forwards
  the exit code unchanged. A signal death is re-raised on the launcher. No prebuilt binary for the
  platform, or a binary that cannot start, is **exit 3** (environment error): the message names
  the `<platform>-<arch>` pair, the supported pairs, the release page and
  `cargo install --locked --git https://github.com/keelstackhq/splice keel-splice`.

## 13. Update bot

Composite action `action/action.yml` (`uses: keelstackhq/splice/action@v1`). Inputs: `version`
(splice npm version: `latest` (default), `next`, a semver, or `none` = use the `splice` already on
`PATH`), `to` (template version, default latest), `scope` (`main` | `all`; default `all` when
`.splice/channels/` holds a `*.toml`, else `main`), `token` (default `github.token`), `branch`
(default `splice/update`), `labels` (default `splice`), `working-directory` (default `.`).
Outputs: `result` and `pr-url`. Inputs reach the scripts only through environment variables and
are validated (`version`, `to` as semver, `branch` with `git check-ref-format`); `to` with
`scope: all` is an input error (`--all` excludes `--to`, §3).

Steps: install via `npm i -g @keelstackhq/splice@<version>` (unless `none`), run
`splice update --json --yes` (`scope: all`: `splice update --all --json --yes`), then decide the
`result` from the exit code and `git status`:

| Exit | Tree | `result` | Bot does |
|---|---|---|---|
| 0 | clean | `current` | close an open bot PR with a comment and delete its branch |
| 0 | changed | `updated` | commit to `branch`, push, open or edit the single PR |
| 1 | changed | `conflicts` | same, title prefixed `[conflicts]`, body lists the conflicted paths |
| 1 | clean | `drift` | fail with splice's messages (owned or section drift); no push |
| 2, 3 | — | — | fail with splice's messages |

`action/pr.sh` does the push and the close, and never drops a commit the bot did not make. If the
remote bot branch exists (`git ls-remote --exit-code`; any error but "absent" fails the job), it
fetches that branch and the default branch, with full history when the checkout is shallow, and
looks at every commit on the bot branch that is not on the default branch (for a push, nor below
the checked-out `HEAD`, which the push keeps). A commit is the bot's only when author and committer
email are both `41898282+github-actions[bot]@users.noreply.github.com`. Any other commit: a
`::warning::` that says how to resume, branch and PR untouched, exit 0, empty `pr-url`. Push and
delete carry `--force-with-lease=refs/heads/<branch>:<inspected sha>` (empty sha when absent); a
refused lease is the same warning, any other push error fails. `branch` = default branch is an
error. The push always authenticates with `token` (`gh auth setup-git`; the push resets `http.https://github.com/.extraheader`, so credentials left by checkout are ignored). `token` is also passed as `GH_TOKEN` to the update step, so it authenticates the template fetches of `splice update` (private `gh:` templates) too. The PR body
is a summary table from the JSON. For `scope: all` it has one table per source under a heading
(`main`, then each channel): rows carry no source, so a `HOST#NAME` section row belongs to channel
`NAME` and any other path to the source whose lock (current or at `HEAD`) lists it, else `main`.
The title is `chore: splice update to <version>`, without the version when there is no main lock.
`scope: main` in a channel-only repo is left to splice (exit 2, the job fails with its message).
Labels are added after the PR exists; a label failure is a warning.
The job needs `permissions: contents: write, pull-requests: write`. `action-selftest.yml`
(`workflow_dispatch`) runs the Action three times against a local bare origin with a stub `gh`
and `version: none`: `updated`, `updated` again (the bot branch is rewritten), then `drift`.

`gh` over `peter-evans/create-pull-request`: `gh` is preinstalled on GitHub runners, adds no
third-party action to pin and audit, and finding/editing one PR by head branch is two commands.

Docs note: PRs and pushes made with `GITHUB_TOKEN` do not trigger `pull_request` workflows; pass a
GitHub App or fine-grained token as `token` to get CI on the bot PR, and check out with
`persist-credentials: false`.

Renovate alternative (documented, not shipped): a `customManagers` regex entry on
`.splice/lock.toml` (`version = "…"`, datasource `github-tags`) plus `postUpgradeTasks`
running `splice update --to {{newVersion}} --yes`. `postUpgradeTasks` only run on self-hosted
Renovate with `allowedCommands`; without them Renovate would only bump the version string,
which breaks the lock, so the Action is the default.

## 14. Agent use

`--json` everywhere, terse human output, `splice explain <path>` as cheap context and
`splice pieces <source> --json` to learn a template's pieces, instance names and vars. The repo ships
`skills/splice/SKILL.md` (Claude Code skill), triggered by `.splice/lock.toml` or files in
`.splice/channels/` (channel-only repos have no main lock): always pass `--json`, read
`changes`, resolve conflicts by editing marker blocks then `splice check --json`, never hand-edit
`.splice/lock.toml` or a channel lock, use `explain` before editing a generated file (owned →
change the template instead; `source=channel:NAME` → change that channel), never edit inside a
channel's section block.

## 15. Milestones

1. **Render + new** — sources, fetching, manifests, subset, render, classify, `new`, `add`
   (reduced planner), lock, `--json`, `explain`, fixture template.
2. **Update + check** — planner, merges, migrations, post, atomic apply, `update`, `check`,
   `diff`, `add` on the full planner, golden v1→v2 tests.
3. **Release + action** (done) — CI, release workflow, npm launcher, update-bot Action, skill file,
   product README. The first release itself is Blocked on human steps (docs/PROGRESS.md).
4. **Channels** — extra templates next to the main one with their own locks, `[sections]`
   blocks in shared Markdown files, filters, `--track`, `--channel`/`--all` on `update`, `add`,
   `check`, `diff`, `explain`, `channel add|remove`, version 0.2.0 (channels spec; plan 04).
   The npm release waits on the Blocked first-release steps of milestone 3 (docs/PROGRESS.md).
34. `migrations` in `splice diff --json`: the versions (semver order, strings) of the migrations
    `update` would run for the same move. Like `new_questions` it is an additive key outside
    the contract's §8 object, written only by `diff` (the main template; omitted when empty, so
    `update` and `diff --channel` JSON are unchanged). Without `--json`, `diff` prints one
    message (stderr) `update runs migrations: 2.0.0` (versions joined by `, `), absent from
    `--json`. A migration's `[[remove]]` paths appear in `changes` as `delete`.
