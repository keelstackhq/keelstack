# keel — design

Status: draft 1 (2026-11-20). Source of truth for keel's behaviour. Update it in the same commit
when behaviour changes.

## 1. Why

The keelstackhq tools (splice, bosun, hoist, berth, hull templates) work well one by one. Nothing
sets them up together, so the owner becomes the glue. A recent bootstrap of a client repo took 4
owner round-trips, 10+ commands from 3 CLIs and a hand-written `gh` script.

keel configures an existing repo. The org provisioner app (`keelstackhq/provision`, D-014) creates
repos and org settings; keel never creates a repo or touches org settings.

keel is a thin orchestrator. `keel up` reads one manifest, runs each tool as a subprocess, reads
its JSON, and stops at the first step only a human can do. keel never reimplements a tool.

## 2. Principles

- **Idempotent.** Each step checks first and skips what is done. A re-run resumes.
- **One answer.** `--json` prints exactly one object: done, the single human step left (with the
  exact link or command), a failed step, or an error.
- **Subprocesses only.** keel calls `gh`, `git`, `npm`, `node`, `cargo`, `splice`, `bosun`,
  `hoist`, `fly` and `curl`. It has no HTTP client of its own (so no TLS stack: the "rustls only" family rule holds
  trivially). GitHub reads and writes go through `gh api` / `gh secret` / `gh pr`.
- **Adapters.** Each tool has one small module (`src/tools/<tool>.rs`) that builds argv and
  parses output. When a tool lacks a feature keel needs (old version), the adapter degrades to a
  clear human step or a warning, never a crash.
- **Secrets.** The PAT is read from stdin (hidden prompt on a TTY) and written to `gh secret set`
  on its stdin. It never appears in argv, files, logs, stdout, stderr or JSON, and it is zeroized
  after use.
- `#![forbid(unsafe_code)]`. Tests never reach a real API or a real tool: they use a fake runner
  (unit) or stub scripts on `PATH` (integration).

## 3. CLI

```
keel [-C DIR] [--json] [-v] up     [--repo OWNER/NAME] [--template rust|ts|SOURCE] [--pieces ID[:NAME],...]
                                   [--plan FILE] [--wait SECS] [--token-stdin] [--confirm STEP]...
keel [-C DIR] [--json] [-v] plan   (same flags as up; writes nothing)
keel [-C DIR] [--json] [-v] doctor
keel [-C DIR] [--json] [-v] preflight
keel [--json] completions bash|zsh|fish|elvish|powershell
```

- `completions SHELL`: print the shell completion script to stdout, exit 0; reads and writes nothing
  else. With `--json`: `{version, command:"completions", ok, exit_code, text}`.
- `-C DIR`: the repo checkout (default `.`).
- `--repo`, `--template`, `--pieces`, `--plan`: written to `keel.toml` on the first run. Later runs
  read `keel.toml`; a flag that disagrees with it is a usage error (exit 2, names the key).
- `--repo` must be `OWNER/NAME` (`^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$`, no `..`); anything else is a
  usage error (exit 2) before `keel.toml` is written.
- `--template-ref REF`: the template's git ref (tag, branch or sha), passed to `splice new --ref`.
  Default for `rust`/`ts`: the `hull` pin (§6), written to `keel.toml` as `template_ref` on the
  first write (a repo `pins.toml` `hull` key overrides the embedded pin). A custom source has no
  default: without `template_ref` (flag or `keel.toml`) the render step fails and asks for one.
- `--pieces` takes a comma list; each entry is a splice piece `ID` or `ID:NAME` (the instance name,
  e.g. `rust-cli:my-cli`).
- `--template` (required, flag or `keel.toml`; missing is a usage error, exit 2, with a fix): `rust` = `gh:keelstackhq/hull//template-rust`, `ts` = `gh:keelstackhq/hull//template`;
  anything else is passed to `splice new` as the source.
- `--wait SECS` (default 300): how long a GitHub-App gate polls before it returns exit 5. `0` = check
  once. Poll interval: `KEEL_POLL_SECS` (default 10).
- Tool timeout: every `hoist` call and `scripts/fly-setup.sh` and `scripts/smoke.sh` are killed after `KEEL_TOOL_TIMEOUT_SECS` (default 600; a value that is not a positive integer is ignored). Every other subprocess call keel makes is non-interactive and is killed after `KEEL_TOOL_TIMEOUT_SECS` when set, else 600 s, or 3600 s for `git push`, `git commit` (user hooks) and `npm install` (only the child, which stays in keel's group; `keel owner` and the token prompt are not bounded). A timed-out call fails with "timed out after N s" (exit 124 internally). Only the `hoist`, `fly-setup.sh` and `smoke.sh` calls run in their own process group so a timeout also stops their grandchildren (Unix); untimed calls stay in keel's group; keel registers SIGINT/SIGTERM handlers once per process and never removes them. While a child runs the signal is forwarded to the child (to its process group when timed), keel waits for it (killed after 5 s if it ignores the signal), then reads its output for at most 2 s more, one deadline for both pipes (a grandchild holding the pipes open is abandoned; what was read is kept) and stops. After a normal exit the same single deadline is 10 s (`PIPE_GRACE`; after a timeout kill, 1 s), so a background grandchild of an untimed call cannot hold keel; a SIGINT/SIGTERM during that wait ends it at once (after a forwarded signal the child's trailing output still gets its 2 s). With no child running (the `--wait` poll sleeps, the `--token-stdin` read) the flag is checked in short slices. Either way keel returns through the normal error path (error text on stderr, the `--json` error object, token zeroized) with exit code 128 + the signal number (130 for SIGINT, 143 for SIGTERM); it never calls `process::exit` from a handler. On a real tty keel saves the settings of /dev/tty (the terminal rpassword reads; `stty -g` with stdin from /dev/tty) before the hidden token prompt and restores them (`stty <saved>`, same terminal) when an interrupt stops the prompt, so echo comes back on; an interrupt that arrived before the prompt shows no prompt at all, and when a prompt that outlived an interrupt finally ends, the settings are restored again.
- `--token-stdin`: read the PAT for step 6 from stdin (one line, trailing newline trimmed). It is stored
  even when the secret already exists, so an expired PAT is replaced.
- `--confirm ID`: only ids hoist cannot read back are recorded in `[confirmed] steps = ["ID", ...]`: `npm-trust:<pkg>` and `crates-trust:<crate>`. Any other id (`secret:X`, an empty id, whitespace) is a usage error (exit 2) naming the allowed forms. Confirmations filter only hoist's trust steps from the checklist, never other hoist steps and never keel's own step ids (`human_step` is always `checklist[0]`). `agent-env|dns|backup` keep their meaning: record that the cloud environment setup script is attached
  (step 7), that the DNS records were added by hand (step 9) or that the backup bucket was created
  by hand (step 10); stored in `keel.toml` `[confirmed]`. A confirmed step is done. `agent_env` is a boolean; `dns` and `backup` store what was confirmed, `dns = "<host>"` and `backup = "<fly app>"` (`--confirm dns|backup` needs `[deploy.fly]`, `backup` also `[backup]`). The confirmation is void (the step runs as if unconfirmed) when the value differs from the manifest's current `[deploy.fly] host` or `app`; an old `dns = true` or `backup = true` is void too, and is dropped the next time keel writes `keel.toml`.
- Example: `npx @keelstackhq/keel up --repo owner/name --template rust --pieces rust-cli:my-cli`.

### 3.1 Exit codes

0 done · 1 a step failed or (for `plan`/`doctor`) work or drift remains · 2 usage error (clap
errors too) · 3 manifest, environment or API error (message says how to fix) · 5 a human step is
pending (D-020; 5 matches bosun's needs-human) · 130/143 interrupted by SIGINT/SIGTERM (128 + signal, the shell convention; D-020 leaves 4+ tool-specific). Help and version exit 0. With `--json`,
`--help` and `--version` print one object (`{"version":1,"command":"help","ok":true,
"exit_code":0,"help":"<text>"}`; `command:"version"` carries `text`) and exit 0.

### 3.2 JSON

```json
{"version":1,"command":"up","ok":false,"exit_code":2,"status":"human",
 "steps":[{"id":"preflight","action":"ok","detail":"node 24.1.0, gh as octo, git 2.47"},
          {"id":"apps","action":"pending","detail":"Renovate app not installed on owner/name"}],
 "human_step":{"id":"apps","title":"Install the Renovate GitHub App on owner/name",
               "url":"https://github.com/apps/renovate/installations/new","command":"keel up"}}
```

- `status`: `done` | `human` | `failed` | `planned` | `error`.
- `steps[].action`: `ok` (already done, skipped) · `done` (keel did it now) · `would-run` (`plan`)
  · `pending` (human gate) · `failed` · `not-reached`.
- `verify`: present only when the manifest has `[deploy.fly]`:
  `{"url":"https://HOST","healthz":"ok"|"failed"|"not-run","http_status":200|null,"smoke":"passed"|"failed"|"none"|"not-run"}`.
  `not-run` until the `verify` step has reached that check. Text output adds a `verify:` line.
- `human_step`: null, or `{id, title, url, command}` (`url`/`command` may be `""`). At most one; it is `checklist[0]`.
- `items`: hoist items read by the steps, `[{step, area, kind, key, action, reason}]` (`step` = the keel step id; `[]` for modes that read none).
- `checklist`: every pending human step of every step, deduped by id, minus the ids in `[confirmed] steps`: `[{id, title, url, command, device, verify}]`. `device` is `phone` for ids `npm-trust:*`, `crates-trust:*` and app installs, else `computer`; computer entries first, stable order. `verify`: trust ids say "hoist cannot read it: run keel up --confirm <id> once done", others "keel plan re-checks it". `command` for a secret is hoist's `hoist secrets set NAME` (the value comes from env NAME or a hidden prompt; keel never handles values). In the other modes the checklist is the one human step. With the text output: a `checklist:` block, one numbered line per entry (`[computer]`/`[phone]`, title, url, command).
- On exit 2 or 3: same envelope, `status:"error"`, `steps:[]`, `human_step:null`, plus
  `error:{message, fix}`.
- Without `--json`: one line per step, then the human step or `done`. Logs go to stderr.

## 4. Manifest: `keel.toml`

```toml
repo = "owner/name"
template = "rust"                 # or a splice source
template_ref = "v0.13.0"          # git ref of the template; set from the hull pin for rust/ts
pieces = ["rust-cli:my-cli"]
plan = "docs/plan.md"             # optional: bosun plan import
branch = "keel/bootstrap"         # optional; default below

[token]                           # optional; defaults shown
secret = "SPLICE_BOT_TOKEN"
environment = "splice-bot"

[confirmed]                       # written by --confirm
steps = ["npm-trust:@o/pkg"]       # any checklist id done by hand that hoist cannot read
agent_env = true
dns = "app.example.com"            # DNS records added by hand, for this host
backup = "my-app"                   # backup bucket created by hand, for this app

[deploy.fly]                      # optional; written by hand
app = "my-app"                    # fly app name
region = "fra"
host = "app.example.com"          # public hostname, no scheme
dns = "cloudflare"                # "cloudflare" | "none" (default "none")
zone = "example.com"              # optional Cloudflare zone; HOST or a parent domain of it
                                  # (default: the last two labels of HOST; set it for example.co.uk)
no_mail = false                   # true: hoist also adds SPF and DMARC records for HOST

[backup]                          # optional; needs [deploy.fly]
provider = "r2"                   # "r2" | "s3"
retention_days = 30               # >= 1; default 30
account_id = "..."                # optional Cloudflare account id for r2; written to hoist.toml [cloudflare]; env CLOUDFLARE_ACCOUNT_ID wins (hoist reads it)
```

`template = "none"` is an existing repo (D-023, the monorepo itself): `template_ref` and `plan` are not needed, `pieces` must be empty (else a manifest error, exit 3), and the steps are the two below (§5.4).

The pieces may include `sqlite` and `fly` (hull: `rust-service` needs `base`; `sqlite` and `fly` need `rust-service`; each has the var `service`, default `server`); splice validates them. With `[deploy.fly]` and a `fly` or `fly:NAME` piece, keel passes `--data app=<app>` to `splice new`. A bad enum value, an empty
`app`/`region`/`host`, a `host` or `zone` that is not a DNS name (lowercase labels of a-z, 0-9 and `-`, 1-63 characters, no leading or trailing `-`, single dots, at least two labels, at most 253 characters: no scheme, path, port, `@`, `?`, `#`, whitespace or uppercase), an `app` outside `^[a-z0-9-]{1,63}$`, a `[backup] account_id` outside `^[0-9a-f]{32}$` (the env `CLOUDFLARE_ACCOUNT_ID` has the same rule: the backup step fails naming the variable), a `zone` that is neither `host` nor a parent domain of it at a label boundary, `retention_days = 0`, `[backup]` without `[deploy.fly]` or, with `provider = "r2"`, an `app` whose
lowercased `<app>-backup` is not 3-63 characters of `a-z0-9-` (an R2 bucket name) is a manifest error
(exit 3, names the key).

Unknown keys are an error (exit 3, names the key). keel writes the file atomically (a temp file in the same directory, then a rename) on the first run (before
any other write) and commits it with the render.

## 5. Steps of `keel up`

Each step is `check` (read-only) then, when needed, `apply`, then `check` again. `up` stops at the
first step that is pending (human) or failed; the remaining steps are `not-reached`. `plan` runs
every `check` only and marks work `would-run`; it stops after the first human gate.

| # | id | check (read-only) | apply |
|---|----|-------------------|-------|
| 1 | `preflight` | `node --version` ≥ 24, `gh auth status`, `gh api user` (login), `git --version`; repo exists (`gh repo view`; if not, a human step: request the repo from the provisioner, never `gh repo create`); `-C` is a git checkout whose `origin` is the repo; each tool's `--version` equals its pin | install each tool not at its pin (§6) |
| 2 | `apps` | Claude and Renovate apps installed on the repo (`gh api user/installations`, then the installation's repositories when `repository_selection` is `selected`) | none: human gate; prints the install link and polls up to `--wait` |
| 3 | `render` | `.splice/lock.toml` exists, no `.keel/render-files` is left (an uncommitted render), and `Cargo.lock` exists when `Cargo.toml` does | branch (§5.1, switched before any commit); commit `keel.toml` alone (splice refuses a dirty tree); `splice --json pieces <source> --ref <template_ref>` validates piece names (unknown id, or a `multiple` piece with no `default_name` given without `:NAME`, fails before any write; an old splice without the command only warns; malformed or missing JSON, exit 1 or 3 fail); for a hull source (`splice::is_hull_source`: `gh:keelstackhq/hull`, `https://github.com/keelstackhq/hull` and `git@github.com:keelstackhq/hull`, each with or without `.git`, any `//subdir`; `keel plan` runs this read-only check too and shows a moved tag as `render` `failed`) `git ls-remote https://github.com/keelstackhq/hull refs/tags/<ref> refs/tags/<ref>^{}` must give (peeled, else plain) the sha pinned in `[refs.hull]` (§6), else failed ("hull tag <ref> moved: expected …, got …"; an unpinned ref or a failing ls-remote also fail); `splice --json --yes new <source> . --ref <template_ref> --force --piece …` (rust: `--data no_placeholder=true`); `cargo generate-lockfile` when needed; ensure `.keel/` is in `.gitignore`; commit only the render's files (`changes[].path` of the `splice new --json` output whose action is not `skip`, plus `.splice/lock.toml`) and what keel itself wrote (`.gitignore`, `Cargo.lock`); a lockfile-only re-run commits just `Cargo.lock`. A resume (below) also commits `Cargo.lock` (when `Cargo.toml` exists) and `.gitignore`, but only when keel changed them in this run or they are untracked (`git ls-files --error-unmatch` fails): a tracked file with the user's own uncommitted edits is left alone. Right after `splice new` the file list is saved to `.keel/render-files`; if the lock exists but the render was never committed (crash in between), the next run commits that list (re-filtered) plus `.splice/lock.toml` via explicit paths and removes the list; with no list it commits only the lock and fails telling the user to commit the files `git status` shows |
| 4 | `governance` | `.bosun/version` exists; with `plan` (or, when `plan` is unset and `plans/*.md` exist, bosun's default with no FILE), `bosun plan import [FILE] --dry-run` has no `data.epics[]`/`data.tasks[]` item with `action: "would-create"` | `bosun init --owner <gh login> --branch <work branch> --no-pr` (+ `--stack rust` for the rust template); labels: exactly `data.labels_todo` when bosun reports it, else the fallback (§10); then `bosun plan import [FILE] --fix` (retried without `--fix` on exit 2 mentioning it; `data.prereqs_fixed` goes to the step detail, as do `data.branch_reused` and `data.owner` of init) |
| 5 | `settings` | `hoist --json check --area github --area npm --area crates --area release` exits 0 (everything but `cloudflare`, which steps 9 and 10 own; hoist has no sub-areas. A hoist that rejects `--area`, exit 2 without hoist JSON, gets the plain command) | `hoist --json apply --yes` with the same `--area` flags (same fallback); hoist human steps become keel's human step |
| 6 | `token` | `gh api repos/R/environments/ENV/secrets/NAME` succeeds (only HTTP 404 means absent; any other failure is failed). With `--token-stdin`: not looked up, always to store | with `--token-stdin`: read stdin, `gh secret set NAME --env ENV --repo R` (value on stdin), then the same lookup. Without: human gate with the PAT link (§7) |
| 7 | `agent-env` | `keel.toml` `[confirmed] agent_env = true` | write `.keel/cloud-setup.sh` (§8); human gate: attach it, then `keel up --confirm agent-env` |
| 8 | `deploy` | no `[deploy.fly]`: done. Else `scripts/fly-setup.sh` exists (no: failed, "add the `fly` piece"); `fly auth whoami --json` exits 0 (no: human "Log in to Fly.io"); `fly status --app APP --json` exits 0 and `fly certs list --app APP --json` names `HOST` (not asked while the app is missing: both count as missing); `gh api repos/R/environments/production/secrets/FLY_API_TOKEN` succeeds. Absent means HTTP 404 for `gh`, a "not found" or "status: 404" message from `fly status`; any other failure (network, auth, a failed or unreadable `certs list`) is failed, not absent | `scripts/fly-setup.sh --app APP --region R --host H` (app, volume, secrets, IPs, certificate), then the same call plus `--set-gh-secret production` (the script pipes the deploy token into `gh secret set`; keel never sees it). Never `--deploy`: the first merge deploys. Both calls get an empty stdin (the script takes secrets as `KEY=VALUE` lines there; keel has none). Script exit 2 (old script) is a human step: upgrade the hull fly piece; exit 3 (missing tool or auth) is the human step "Log in to Fly.io and install flyctl/gh"; exit 4 (a fly/gh step failed) is failed |
| 9 | `dns` | no `[deploy.fly]`: done. `dns = "none"` (or no token, to print the records): `fly ips list --app APP --json` gives the `v4`/`v6` addresses (the A target is a dedicated `v4` when present, else the `shared_v4`, Fly's default); records `A HOST v4`, `AAAA HOST v6`. `dns = "none"`: always done, never failed; the detail lists the records to add by hand, or, when the IPs cannot be read (no app yet, no v4), says to run `fly ips list --app APP` and add A/AAAA for HOST. `dns = "cloudflare"` without `CLOUDFLARE_API_TOKEN` (presence only): human "Set CLOUDFLARE_API_TOKEN or add these DNS records" (command mentions `keel up --confirm dns`; `[confirmed] dns = "HOST"` equal to the current host makes the step done, checked first). With it (no `fly ips` call; the token needs Zone Read + DNS Write): `hoist.toml` has `[cloudflare.dns]` and `hoist --json check --area cloudflare` is read for items of kind `dns_record`: exit 0 or 1 is done only when at least one `dns_record` item exists and every one has `action` "ok" (`action` is create|update|ok|drift|pending|unknown; any other value, or no `dns_record` item at all, is drift); exit 2 (check or apply) is never done: `human_steps[0]` ({id,title,url}) becomes the human step (id `dns`, command `keel up`, whatever hoist's step id) | append `[cloudflare.dns]` (`zone` = `[deploy.fly] zone`, default the last two labels of HOST; `host`; `targets = "fly"`; `fly_app = "APP"`; `proxied = false`; `no_mail = true` when `[deploy.fly] no_mail = true`) to `hoist.toml` when absent; `hoist --json apply --yes --area cloudflare --secrets-to fly:APP` (the sink is always passed: the area also mints the R2 key when `[cloudflare.r2]` exists, and minting without a sink exits 3). after apply keel re-checks: when hoist reports no DNS record at all (no `dns_record` item) that is a human step (id `dns`, "hoist reports no DNS record for HOST after apply: check [cloudflare.dns] in hoist.toml (zone, host), that CLOUDFLARE_API_TOKEN can edit the zone, and the fly app's IPs", command `hoist --json check --area cloudflare   # then keel up`). keel never passes `--prune` itself: a `dns_record` still in drift after apply (a stray A/AAAA record) is a human step "Remove the old A/AAAA records for HOST in Cloudflare, or rerun with `hoist apply --prune`" (url `https://dash.cloudflare.com/`, command `hoist --json apply --yes --area cloudflare --prune --secrets-to fly:APP   # then keel up`). A hoist that rejects `--area` is a human step: `npm install -g @keelstackhq/hoist@latest` |
| 10 | `backup` | no `[backup]`: done. `s3`: done with a warning (not automated: create the bucket and set the secrets on the fly app by hand). `[confirmed] backup = "APP"` equal to the current app (`keel up --confirm backup`, for a bucket made by hand): done. `r2`: needs `CLOUDFLARE_API_TOKEN` (else human, command mentions `keel up --confirm backup`); an account id: env `CLOUDFLARE_ACCOUNT_ID` (hoist reads it itself), else `[backup] account_id`, else `[cloudflare] account_id` already in `hoist.toml` (else human "Set [backup] account_id (Cloudflare account id) in keel.toml", command `keel up`); `hoist.toml` has `[cloudflare.r2]`; `hoist --json check --area cloudflare` read as for dns, for items of kind `r2_bucket`, `r2_lifecycle`, `r2_token`; exit 2 is `human_steps[0]` as human step id `backup` | when env `CLOUDFLARE_ACCOUNT_ID` is unset and `[backup] account_id` is set, ensure top-level `[cloudflare] account_id = "ID"` in `hoist.toml` (no `[cloudflare]` header: append the table; header without the key: insert the line right after the header; key present: leave it; text edits only; every value keel writes into `hoist.toml` is a TOML string made by the `toml` crate, never spliced in by hand; `account_id` is not a key of `[cloudflare.r2]`); append `[cloudflare.r2]` (`bucket = "<lowercased APP>-backup"`, `retention_days = N`); `hoist --json apply --yes --area cloudflare --secrets-to fly:APP` (exit 3 is a failed step; exit 1 with `human_steps[0]` in the JSON, as when key delivery failed and the revoke failed too (`cloudflare:revoke`), is that human step instead of a failure). hoist mints the key (fixed scope) and delivers `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`, `R2_BUCKET`, `R2_ENDPOINT` to the fly app; keel does no name mapping and the key never passes through keel. hull's service will read those names |
| 11 | `doctor` | `bosun doctor --remote` (`--all` tried first, §10; `data.tools` entries with `ok: false` are summarised as a missing item) has no `missing` item (any missing item is a failed step, never a push or PR); a PR from the work branch exists. Offline doctor (exit 5, `data.offline`) is a human step: `export GH_TOKEN=$(gh auth token)`, then `keel up` | commit keel's own files only (`keel.toml`, `hoist.toml`, `.gitignore`, `Cargo.lock`; nothing keel-owned changed means no commit); `hoist.toml` goes in only when it is untracked, or when `git diff --unified=0 HEAD -- hoist.toml` removes no line and adds only blank lines and lines keel's section generators write for the current manifest (else it stays out and the detail says so), `git push -u origin <branch>` (never force), `bosun --json pr --single --ready` (exit 2, an old bosun: `gh pr create`) |
| 12 | `merge` | the PR is merged (`gh api repos/R/pulls?head=OWNER:BRANCH&state=all`; a failed call or an unreadable answer is failed, not "no PR") | none: human gate "approve head SHA `<sha>` and merge PR #N" |
| 13 | `verify` | no `[deploy.fly]`: done. After the merge: the `deploy.yml` run of the merged commit is `completed`: keel reads the merge commit (`gh pr view WORKBRANCH --repo R --json mergeCommit`, `mergeCommit.oid`; unreadable is failed), lists `gh run list --repo R --workflow deploy.yml --branch B --limit 20 --json status,conclusion,url,headSha` and takes the run whose `headSha` equals it (runs of other commits are ignored), polled every `KEEL_POLL_SECS` up to `--wait`; a run still not `completed` after `--wait` is failed (with the run URL, "rerun `keel up` later"); a `cancelled` run with a newer run on the branch is failed naming the newer run's URL (then rerun `keel up`); any other conclusion other than `success` is failed (with the run URL); no run of that commit yet (after `--wait`) is a human step "wait for the first deploy". Then `curl -fsS -o /dev/null -w %{http_code} --max-time 10 https://HOST/healthz` gives 200 (polled the same way; else failed). Then `scripts/smoke.sh` with `SMOKE_URL=https://HOST` (the base URL; `SMOKE_TIMEOUT_SECS` is left at the script default, 60) when it exists (`keel plan` never runs it: `smoke` is `not-run`). The outcome is the report's `verify` key | none: read-only |

### 5.4 Existing repo (`template = "none"`)

Only two steps run; apps, render, governance, token, agent-env, deploy, dns, backup, doctor, merge and verify are not in the list.

| id | check (read-only) | apply |
|----|-------------------|-------|
| `preflight` | `gh auth status`, `gh api user`, `gh api repos/R --jq .permissions.admin` is `true` (else human "needs admin on R"), git checkout whose `origin` is R, `hoist --version` runs (no pin install here; missing is a human step: `cargo build -p keel-hoist --locked` and put `target/debug` on PATH, or `npm install -g @keelstackhq/hoist`) | none |
| `settings` | `CLOUDFLARE_API_TOKEN` set (presence only): `hoist --json check`, no `--area` (all areas). Unset: `hoist --json explain`; when it lists an item with area `cloudflare`, `hoist --json check --area github --area npm --area crates --area release` and the checklist gets `cloudflare-token` ("export CLOUDFLARE_API_TOKEN (Pages Write + Account API Tokens Write) and CLOUDFLARE_ACCOUNT_ID, then keel up"; names the cloudflare items' keys, e.g. the Pages project) | `hoist --json apply --yes` with the same areas |

The adapter reads every `items[]` and every `human_steps[]` (id, title, url), not only the first; all go to the batched checklist (§3.2). hoist exit 0 or 1 with a non-empty checklist, or exit 2, is status `human` (exit 5), because trust steps do not make hoist exit 2; drift without a checklist is `planned` for `plan` (exit 1); no checklist and no drift is exit 0. Exit 2 from `check` with every human step confirmed is done; exit 2 from `apply` with every human step confirmed is done only after a re-run of `check` that is itself done (drift behind the human steps is a todo). `Manifest::parse` rejects any `[confirmed] steps` id that is not `npm-trust:<pkg>` or `crates-trust:<crate>`. A trust confirmation is by id only: keel does not record the workflow or environment it was made for (they are in hoist.toml and the hoist step title, not in keel.toml), so changing either needs `[confirmed] steps` edited by hand; recording them is a follow-up. When hoist check exits 1 (a `todo`) or apply exits 1 (a failed step), the detail lists hoist's drift reasons from the JSON items (`kind/key: reason`, the first three not `ok`/`unknown`), not a generic message. `keel plan` runs hoist `check` and `explain` only, never `apply`, and no `gh` write.

### 5.1 Branch

Steps 3–8 work on one branch, resolved by `steps::work_branch`: the current branch when it is not
the default branch and HEAD is not detached, else `keel.toml` `branch` (default `keel/bootstrap`).
Render, governance and doctor call `git::ensure_branch` before they commit or push: it checks the
branch out when it exists locally, else fetches `origin/<branch>` (best effort) and tracks it when
the remote has it (a re-run from a fresh clone resumes), else creates it. It fails, so nothing is
committed or pushed, when the target is the default branch. Doctor and merge only resolve the
name (no switching): after the merge, on the default branch, they look up the PR of the manifest
branch. Commits never include `.keel/` (`git add -A -- . ':(exclude).keel'`). keel never merges,
tags, releases, publishes or force-pushes.

### 5.2 Tool exit codes

- splice: 0 ok, 1 conflict/drift → step failed, 2 usage (old splice: feature missing), 3 error. For `pieces`, only exit 2 without a `command:"pieces"` JSON object (or a missing binary) means the command is absent; anything else that is not a valid piece list is a failure.
- bosun: 0 ok, 1 error, 2 usage (feature missing), 3 conflict, 4 halted, 5 needs-human → human
  step from `error.fix` / `next`, 6 limit. JSON `{version, command, ok, exit_code, data, error, next}`.
- hoist: 0 ok, 1 drift/failed, 2 human steps (`human_steps[0]` becomes keel's), 3 error.
  JSON `{version, command, ok, exit_code, items, human_steps}`.
A non-JSON or missing output is a failed step whose detail names the command (never its stdin).

### 5.5 `keel preflight`

Read-only; nothing is written and no tool is installed. It runs first in `up`, `plan` and `migrate`
(a gate: silent unless it blocks) and as its own command (always reports). Checks: token scopes
(`repo` blocks, `workflow` warns), admin rights (`no-admin`: blocks `preflight` and `up`, warns in
`plan` and `migrate`), plan and visibility (`plan-free-private` warns and selects the free-private path, D-032: a private repo on a Free plan
gets no required checks or rulesets, environment branch policies or auto-merge from GitHub; the finding says so and names
what replaces them: bosun local gates, the orchestrator guard `bosun merge`, the owner's approval; the plan read is the
repo owner's, `gh api orgs/<owner>` or `gh api users/<owner>`, never the logged-in user's), legacy sources (`gh:keelstackhq/<tool>` in `keel.toml`, `.splice/lock.toml`,
`.splice/channels/*.toml` instead of `gh:keelstackhq/keelstack//<dir>`: warn), cloud-session limits
(`CLAUDE_CODE_REMOTE=true`: warn). `keel preflight` also checks gh login, tools against the pins
(`Preflight::behind`) and drift (`splice --json check`), as warnings. A field GitHub does not
return is unchecked, never a finding. A finding is `{id, severity: "block"|"warn", message, fix,
device}`. Any block: exit 5. `--json` prints one object: `{version, command, ok, exit_code, status:
"ok"|"warn"|"block", findings, choices}`; the gate prints it with the command's own name.
Tokens never appear in it.

### 5.3 `keel doctor`

Runs step 1's checks (no installs) and step 8's checks alone. Exit 0 healthy, 1 drift, 3 error, 5 a human step is pending
(for example `gh` not logged in, or offline doctor): the JSON `status` is `human` with `human_step`
set (drift without a human step is `planned`, exit 1).

Between them it runs the `system` check (D-031; hoist spec §17.4), only in `keel doctor`, never in `keel up`.
No `system.toml`: the step is `would-run` ("run `hoist system init`") and `items[]` gets a warning item
(`step: system`, `key: system.toml`, `reason` ending `fix: hoist system init`); hoist is not called. With the
file: `hoist --json system check`; exit 0 is `ok`; exit 1 (drift) or 2 (rotation due) is `would-run`, each non-ok item
is listed in `items[]` with `action: warning` and its hoist `kind`, and the human steps (`rotate:<id>`) go to the
checklist; exit 3 or non-JSON fails the step. hoist not on PATH: the check is skipped (preflight reports
the missing tool).

## 6. Pins and installs

Versions follow hull's `pins.toml` (hull#132): a generated repo has `pins.toml` at its root with
one `[pins]` table of exact string versions (`rust`, `nextest`, `cargo_deny`, `splice`, `bosun`,
`hoist`; keys `[a-z_][a-z0-9_]*`). keel embeds a default (`src/pins.toml`, compiled in) with the
same `[pins]` table for `splice`, `bosun`, `hoist`, `berth` and `hull` (the template tag, `v0.13.0` =
commit `3f4a65fda568cdd20c76168ed156d25a28ba5630`, which has `template-rust/` and `template/`), plus `[sha512.<tool>]` tables
(`version`, `launcher`, `linux_x64`, `linux_arm64`, …: npm `dist.integrity`, base64).
`[refs.hull] tag, sha, repo` records the commit that tag must peel to and the GitHub repo (`owner/name`) whose tag it is (`repo` is optional: an entry without it means `keelstackhq/hull`, the old repo, where hull tags up to v0.21.0 live); keel checks it with `git ls-remote` before rendering a hull source (a tag with no pinned sha, e.g. a repo `pins.toml` moving `hull`, fails with a fix naming `KEEL_PINS` or updating keel; a tag pinned for another repo than the source's, e.g. a monorepo source `gh:keelstackhq/keelstack//hull/...` with a pin of the old repo, fails naming both repos, with no `ls-remote`). `KEEL_PINS=FILE` replaces the embedded file. The repo's `pins.toml` `[pins]` versions override the
embedded ones (other tables and keys are ignored). A version with no recorded sha512 (repo pins a
version keel has no sha512s for) is a failed step: update keel or point `KEEL_PINS` at a file
with that version's sha512s. keel never installs an unverified tool.

Install of a tool not at its pin: in a temp dir `npm pack @keelstackhq/<tool>@<v>` and
`npm pack @keelstackhq/<tool>-<os>-<arch>@<v>`; the base64 sha512 of each tarball must equal its
pin (mismatch: step failed, nothing installed); then
`npm install -g --ignore-scripts --omit=optional <launcher.tgz> <platform.tgz>`. A platform with
no sha512 pin (e.g. macOS, Windows) is a human step (id `preflight`) naming the manual
`npm install -g @keelstackhq/<tool>@<version>` and saying keel could not verify it.

## 7. The PAT gate

Link (fine-grained PAT, prefilled):
`https://github.com/settings/personal-access-tokens/new?name=keel%20OWNER%2FNAME&description=…&target_name=OWNER&expires_in=90&contents=write&pull_requests=write&workflows=write`
(Contents, Pull requests, Workflows: read and write; repository access: only the repo).
Command: `keel up --token-stdin` (paste, then Enter). keel stores it with
`gh secret set NAME --env ENV --repo R` reading the value on stdin. D-010 covers repo secrets
through hoist; this one environment secret is the exception, set by `gh secret set` (stdin) because
the PAT must never reach hoist's argv, files or logs.

The owner decided to keep this PAT step as a D-014 exception and the one human gate for
credentials, until the splice bot uses the provisioner app's token; then this step goes away.

## 8. Agent environment

`.keel/cloud-setup.sh` = a proxy-CA prelude + the `data.script` of `bosun setup-snippet`. The
prelude starts with `KEEL_REPO_DIR='<name>'` (the repo name of `owner/name`); the setup script starts in the parent of the checkouts, so the prelude `cd`s into that directory (cwd if absent), runs only `./scripts/proxy-ca.sh install` there (hull#132's hook; no other checkout is searched) and restores the cwd; it never exits non-zero. Only when the hook is absent (not when it failed) and
`$PROXY_CA_BUNDLE` or `/root/.ccr/ca-bundle.crt` exists (nothing else is trusted, not
`SSL_CERT_FILE`), it writes
`/etc/profile.d/keel-proxy-ca.sh` exporting `NODE_EXTRA_CA_CERTS`, `SSL_CERT_FILE`,
`REQUESTS_CA_BUNDLE`, `CARGO_HTTP_CAINFO`, `GIT_SSL_CAINFO` and sets `npm config set cafile`, so
tools behind the agent proxy verify TLS. The human step says where to paste it (claude.ai → Code →
environment settings → Setup script) and to run `keel up --confirm agent-env` afterwards. The file
is not committed (`.keel/` is in `.gitignore`).

## 9. npm launcher

`@keelstackhq/keel` with `optionalDependencies` on `@keelstackhq/keel-{linux-x64,linux-arm64,
darwin-x64,darwin-arm64,win32-x64}`, same launcher as hoist (`npm/keel/bin/keel.js`). Publishing
is human-only (Blocked in `docs/PROGRESS.md`). Launcher environment errors (unsupported platform, platform package missing, binary cannot
start) exit 3, like keel's own environment errors. With `--json` in the arguments (before `--`) the
launcher prints exactly one JSON object on stdout for its own errors: `{version:1, command, ok:false,
exit_code:3, status:"error", steps:[], human_step:null, error:{message, fix}}`.

## 10. Open questions (for the orchestrator)

Answered: pins (§6, hull#132 `pins.toml`), PAT secret `SPLICE_BOT_TOKEN` in `splice-bot`, proxy-CA
hook (§8, `scripts/proxy-ca.sh install`), labels: `bosun init` creates labels and owners from the
gh user; keel prefers the labels bosun reports (`data.labels_created`, or `data.labels`) and creates the
others from a hard-coded fallback list with `gh label create … --force` (with `--no-pr` bosun
reports none). bosun 0.21.0 has no `labels` command; a unit test pins the list to
`registry::LABEL`, `bosun:halt` and `State::ALL`, and an ignored test (`KEEL_BOSUN_SRC=<bosun
checkout> cargo test -- --ignored bosun_source`) checks it against bosun's source. The
rust template gets `--data no_placeholder=true` (skips `crates/common`). Answered from the sources:

- `bosun plan import --dry-run` JSON (was Q3): `data.epics[]` and `data.tasks[]`, each with an
  `action`; keel counts `would-create`.
- `bosun doctor` has `--full`, not `--all`. keel still tries `--all` first (the upstream bosun
  change adds `doctor --all`) and retries without it only on exit 2 whose output mentions `--all`.
- `bosun doctor` runs offline (exit 5, `data.offline: true`, missing 0) without `GH_TOKEN` or
  `GITHUB_TOKEN`: keel shows a human step.
- The pinned splice 0.6.0 has no `pieces` subcommand (its commands: new, adopt, add, update,
  check, diff, explain, channel). Piece names are not validated up front at this pin: keel warns
  and relies on `splice new` rejecting a bad name. Validation starts working with a splice that
  has `pieces`.

Answered (hull `fly` piece, relayed): `scripts/fly-setup.sh --app A --region R --host H [--dry-run]
[--deploy] [--set-gh-secret ENV]`, secrets on stdin as `KEY=VALUE`; exit 0 ok, 2 usage, 3 missing tool
or auth, 4 a fly/gh step failed. `scripts/smoke.sh` reads `SMOKE_URL` and `SMOKE_TIMEOUT_SECS`
(default 60). The deploy workflow is `.github/workflows/deploy.yml` and uses `FLY_API_TOKEN` in the
`production` environment.

Answered (upstream bosun, flags assumed until relayed; each argv is built in one adapter fn in
`src/tools/bosun.rs`):

- `bosun init --branch B` reuses the current branch (`data.branch_reused`), reports `data.owner`,
  `data.pr` (null with `--no-pr`) and `data.labels_todo` (labels it could not create; keel creates
  exactly those). `doctor --remote --all` adds `data.tools` (`[{name, version, ok}]`).
  `plan import --fix` reports `data.prereqs_fixed`; `plan import` with no FILE reads `plans/*.md`.
  `bosun pr --single --ready` opens the PR (`data.pr`). An old bosun (exit 2) falls back as above.
- For a bosun without branch reuse, keel keeps `--branch <work branch>` and maps the exit 3
  (branch exists) to a human step: "bosun <version> cannot init on
  an existing branch; upgrade bosun to a release where init reuses the current branch", command
  `npm install -g @keelstackhq/bosun@latest`. keel's pin moves once that release exists.

Still assumed, behind adapters:

1. `splice pieces --json` shape (splice#54, not merged yet): `{ok, command:"pieces", changes, messages, pieces:[{id, description, base, multiple, default_name, requires, vars}], template}`; exit 0 ok, 2 bad source or usage, 3 template/env error. keel tells an old splice (exit 2 without a `pieces` object) from a bad source (exit 2 with one)
   (not available at pin 0.6.0, see above).

Answered (hoist, relayed; each argv is built in one adapter fn in `src/tools/hoist.rs`): hoist has no
`--only`/`--skip`. `--area <github|cloudflare|npm|crates|release>` (repeatable) is on `plan`,
`check`, `apply` and `import`; there are no sub-areas, so `--area cloudflare` covers pages, workers,
the deploy token, dns and r2. `[cloudflare.dns]`: `zone`, `host`, `targets = ["ip", ...] | "fly"`,
`fly_app` (only with "fly"), `proxied = false` (true exits 3), `no_mail = true` adds SPF and DMARC.
`[cloudflare.r2]`: `bucket`, `retention_days`, optional `prefix`; unknown keys exit 3. The account id is top-level `[cloudflare] account_id = "ID"`, or env `CLOUDFLARE_ACCOUNT_ID`, which hoist reads itself. The secret sink
is an apply flag (`--secrets-to fly:APP`); minting an r2 key without it exits 3. JSON items (area
`cloudflare`): `dns_record` key `<name> <TYPE> <content>`, `r2_bucket` and `r2_lifecycle` key
`<bucket>`, `r2_token` key `hoist:<owner>/<repo>:r2:<bucket>`; human step ids `dns:<name> <TYPE>`
(check and apply exit 2) and `dns-cname:<host>`. Each item has `action` in
create|update|ok|drift|pending|unknown; only "ok" is done (no per-item `ok`, no "noop"). Exit 2
(check or apply) means `human_steps[]` are pending, never done; keel surfaces `human_steps[0]`.

## 11. `keel migrate`

One command moves an existing repo to a keelstack release, so nobody runs `splice update`, `bosun pin`,
`hoist check` and the setup-snippet by hand and nobody adds the repo to an orchestrator session. Run it
in the repo by a human or an agent: `npx -y @keelstackhq/keel@<version> migrate --pr` (`-y`: no interactive prompt).

```
keel [-C DIR] [--json] [-v] migrate [--to X.Y.Z] [--dry-run] [--pr] [--base REF] [--branch NAME] [--mode MODE] [--drift seed|take|keep]
```

`--dry-run` fetches a missing tool into a temp cache (sha512 checked, removed afterwards). `--branch NAME` commits and pushes to NAME with a plain push (never force); a NAME whose PR merged (ancestor of the base, same tree, or gone from the remote) restarts from the base.

- `--to X.Y.Z` (default: keel's own version; anything but three numbers is exit 2). The release is
  lockstep (D-023): every tool is installed at that version.
- `--dry-run`: writes nothing, installs nothing, creates no branch, pushes nothing; reports `would-run` per step
  (`splice --json check`, `bosun pin --to X.Y.Z --check`, `hoist init --dry-run`, read-only verification). Exit 1 when work remains
  (status `planned`), as `keel plan`. It adds and removes a temporary detached worktree and fetches the base; the checkout is untouched.
- `--pr`: push the branch (never forced) and open ONE PR with `gh pr create`; an open PR for the branch is reused. keel never merges.
- `--drift seed|take|keep` (default `seed`): settles the baseline drift (non-section paths edited or deleted on the base) inside the `splice` step, before the updates, one commit each. `seed`: channel files are added to the channel's `exclude` by `splice channel exclude NAME PATH...` (idempotent; the lock stops tracking them, the disk is untouched; commit `chore: exclude drifted channel files from their channels`); owned main-template files are restored (only when every drifted main file is `.md`; otherwise they are left to the owner like `keep`) with `splice update --force --to <locked version>` (the text they were rendered from), then every local line they lack (a line diff of the trimmed non-blank lines, so an added copy of a template line counts) and the seed file lacks is appended to the seed file `<dir>/CLAUDE.md` under `## Local notes moved from <path>`, so no local line is lost; the normal updates follow on a clean tree and `splice-drift` is not raised. `take`: every update runs with `--force` (template side). `keep`: channel files are excluded (local side kept); owned main-template files stay drifted and keep the `splice-drift` entry (the main template has no `exclude`). The JSON has `drift: [{path, action, moved_lines, seed?}]` (`action`: `moved`, `restored`, `excluded`, `taken`) and the PR body a "Drift settled" list.
- `--mode MODE`: `bosun migrate --to MODE --dry-run` is run and the real move is listed in the checklist for after the merge
  (it opens its own gated PR from the default branch, so it cannot share this one).
- Exit codes: 0 done (or nothing to do) · 1 a step failed (rolled back) or, with `--dry-run`, work remains · 2 usage (bad `--to`) ·
  3 environment (not a git checkout, the base cannot be fetched or found, you are on the migration branch, a branch that is neither spent nor resumable, no pieces on the base, `gh` missing with `--pr`) · 5 a human step is pending.

**Detection** (on disk; absent pieces are `skipped`, never errors): splice = `.splice/lock.toml` or `.splice/channels/*.toml`;
bosun = `.bosun/`; hoist = `hoist.toml`. None of them is exit 3 ("nothing to migrate").

**The worktree model.** keel never reads or writes the user's working tree, index, stash or current branch. It needs a git work tree with an `origin` remote and `gh auth status` with `--pr`; a dirty tree, untracked or ignored files and unpushed commits are all irrelevant (the JSON `excluded_commits` counts local commits not on the base). The base is `origin/<default>`: the default branch from `git ls-remote --symref origin HEAD` (else the local `origin/HEAD`), after `git fetch origin <default>` that must succeed (else exit 3 with a fix; never a stale base), or `--base REF` (must exist locally, no fetch). Then a worktree is added at `<git-common-dir>/keel/migrate-vX.Y.Z`: a new branch `keel/migrate-vX.Y.Z` from the base (`--dry-run`: a detached one); an existing branch that is spent (merged into the base, the base's tree, or PR merged on GitHub with the branch at the PR head; commits beyond the PR head are exit 3) is deleted and recreated; any other existing branch is checked out there to resume (exit 3 when the base is not an ancestor of it). Being on `keel/migrate-vX.Y.Z` in the user's checkout is exit 3. The pieces are detected on the base tree (none: exit 3 "nothing to migrate"). Every tool runs with its working directory in the worktree; commits and the push are made there. At the end, success or failure, `git worktree remove --force` and `git worktree prune` run, and a branch keel created that ended without commits (or in an error) is deleted.

**Steps, in order, one commit each.**

| id | does |
|----|------|
| `tools` | for each tool in use, `<tool> --version` must equal the target, else install it: keel's embedded sha512 when it has them for exactly that version, else the `dist.integrity` the registry serves (`npm view`, run in the repo; the registry vouching for itself, so not an independent check); `npm pack` both tarballs, compare, then `npm install -g --ignore-scripts` (an unpublished version fails here) |
| `repoint` | before `splice`: a lock source (main or channel) still on an archived `gh:keelstackhq/<tool>//<dir>` repo is repointed to the monorepo by `splice update` itself (one commit `chore(splice): repoint <source> to the monorepo` each; splice has no repoint-only call). keel finds the legacy sources on disk, then fills the step from the `repointed <old> to <new> at <commit> (<tag>)` messages of the first `splice update`: `done` with those messages, `skipped` when no source is legacy, `would-run` in `--dry-run` |
| `splice` | (the **baseline** `splice --json check` runs first, with the target splice, still on the base: its drifted `(path, cause)` pairs are the pre-existing drift; if it errors, `notes[]` in the JSON says so and drift is unknown, so any later drift fails) with a `decisions` channel: `splice update --channel decisions`, committed alone as `chore: sync org decisions` (the org rule); then `splice update --all` (template, every channel; exit 1 = conflicts, a failure with the manual command). Real splice refuses owned drift (exit 1, nothing written, messages `` `P` is owned by X but was edited locally ``) when a source has a newer version: if every path named was drifted on the base, keel marks it not an error: it updates each source separately (`splice update`, `splice update --channel NAME`; one commit after each, because splice refuses a dirty tree and keel never passes `--allow-dirty`), marks the refused sources **not updated**, and the step is `pending`; the run continues and `splice-drift` says "these sources were NOT updated: resolve, then rerun `keel migrate`". Any other refusal fails and rolls back. A drift path `HOST#NAME` (section block) belongs to channel `NAME`: advice is to revert the edit between the markers; when the channel has a newer version, to take it with `splice update --channel NAME --force` and commit it with `.splice/channels/NAME.toml` (on a current channel `--force` rewrites no block); or to change the channel's source (`--exclude` is refused for it); a refusal with any line other than the drifted-path lines (for example broken markers) fails |
| `bosun-pin` | `bosun pin --to X.Y.Z` (the exact target, any published release, not only npm latest; refuses an unpublished or deprecated one; verifies every tarball against npm; skipped with the bosun channel, which `splice update` already moved, or without `docs/setup-script.sh`); `.bosun/version` must end equal to the target, else failed. An old bosun without `pin --to` exits 2: in `--dry-run` that is `would-run` (the real run installs the target bosun first) |
| `hoist` | only when `.github/workflows/release.yml` exists: `hoist init` (rewrites only an unedited hoist file; hoist's own `release-workflow*` human steps are dropped, others go to the checklist; exit 3 with the stable `error.kind` `nothing-to-publish` is `skipped: nothing to publish` and no entry; any other exit 3, e.g. offline, is `skipped` plus a `hoist-init` checklist entry that shows hoist's own `error.message` and `error.fix` and suggests no command, because rerunning `hoist init` would fail the same way) |
| `system` | D-031, only with `hoist.toml`: when `system.toml` is absent, `hoist --json system init` drafts it (names and metadata, never values) and keel commits it (`chore: add system.toml (hoist system init)`). Present: `skipped`. `--dry-run`: `would-run`, hoist is not called. A failing `hoist system init` is `skipped` plus a `system-init` checklist entry (command `hoist system init`), never a rollback |
| `setup-snippet` | `bosun setup-snippet` `data.script` is compared with the one the previously installed bosun printed (kept in `<git-common-dir>/keel/migrate-snippet-before` across a failed run). Unchanged: nothing to do. Changed or unknown: `<git-common-dir>/keel/cloud-setup.sh` and `cloud-setup.previous.sh` (never the checkout) are written and a `setup-snippet` checklist entry names them; the JSON `setup_snippet` has `status`, `path`, `sha256` and a line-count `summary`. The snippet holds no secret |
| `verify` | read-only: `splice check` must pass (else failed, rolled back) except for **pre-existing drift**: before any step keel runs `splice --json check` on the base and keeps its drifted paths (`changes[]`, source and cause from `messages[]`); after the steps, drift on those paths only is not a failure: the step is `pending` and one `splice-drift` checklist entry (computer) lists each path with source (main template or `channel NAME`), class, cause and the choice: keep local = `splice update --channel NAME --exclude PATH` (channel; replaces its stored filters) or, for the main template, move local notes into the seed file the template provides then `splice update --force`; take the template's = `splice update --channel NAME --force` / `splice update --force`. Drift on a path or cause not in the baseline, or a failure with no drifted path, fails and rolls back as before; `bosun doctor` (exit 5 offline = skipped) and `hoist check` findings are remote state, so they become checklist entries (`bosun-doctor`, `hoist-apply` = `hoist apply --area github`, hoist's human steps) and never a rollback |
| `mode` | `--mode` only; a failing `bosun migrate --dry-run` is a `pending` step with a checklist entry, never a rollback |
| `pr` | `--pr` only, and only when the migration branch has commits the base lacks (`base..HEAD` in the worktree: this run's and a resumed branch's); the user's own branch never counts. `gh pr create --base <branch>`: the base's branch when it is a branch of `origin`, else (a `--base` tag or SHA) the default branch; a failed `git ls-remote` fails the step |

**Nothing to merge.** When the branch ends with no commits (everything current or every source refused) but the checklist is not empty (`splice-drift`, `setup-snippet`, hoist or bosun entries), no PR is opened and no `approve-pr`/`open-pr` entry is added: `status:"human"`, exit 5, `changed:false`, `pr:null`, `branch:null`.

**Idempotent.** A repo already at the target changes nothing: no branch is left, no commit, exit 0, `changed:false`. A repo whose migration commits exist from an
earlier run (the unmerged branch) is resumed in the worktree: the steps are no-ops and `--pr` pushes it and opens the PR.

**Ignored files in the worktree.** Each commit runs `git add -A`, but first lists the untracked files the ignore rules of HEAD (with any `.gitignore` a step modified or added put back as at HEAD) would ignore; a staged path among them (a step wrote `.env` and rewrote `.gitignore`) is unstaged with `git reset -q -- PATH`, the step fails naming the paths ("the update would un-ignore ...") and the run rolls back.

**Failure.** A failed step before `pr` resets the worktree's branch to where the steps started (`git reset --hard <start>`), removes the worktree and deletes the branch when this run created it. The user's checkout is not involved at all. JSON: `status:"failed"`, the failed step, later steps `not-reached`, and `recovery`. Globally installed tools stay installed. A failure in `pr` keeps the commits.

**Report.** `{version, ok, command:"migrate", status, exit_code, target, dry_run, from_branch, branch, pieces, steps[{id,action,detail}], changed, pr:{action,url}|null,
setup_snippet, checklist[], human_step, recovery}`. Actions: `ok` `done` `would-run` `skipped` `pending` `failed` `not-reached`. The checklist is keel's (D-009: `computer` first,
`phone` last): `approve-pr` (phone) with `--pr`, else `open-pr`; plus the entries above. Only a non-empty checklist makes exit 5.

## 12. `keel up` on an existing repo (K5)

One command for both cases. `keel up` takes the **upgrade** path when `.splice/lock.toml` exists (unless
`keel.toml` names a `template`, or `--template`/`--pieces` is given: the repo is mid-bootstrap and the bootstrap
continues), else the **bootstrap** path (sections 3 to 8, unchanged). `--new` forces the bootstrap, `--existing` the
upgrade (exit 2 without a lock file); they conflict (exit 2). `--to`, `--mode`, `--branch`, `--dry-run` are
upgrade-only (exit 2 on the bootstrap path). The JSON report of `up` carries `data: {path: "bootstrap"|"upgrade",
reason}`; on the upgrade path also `target`, `mode`, `dry_run`, `branch`, `pr` and the whole `migrate` report.

Upgrade pipeline, after preflight (section 5, which gates both paths and stops before any write): `migrate::run`
(`--pr`, `--drift seed`; with `--branch` a plain push and no PR; the PR body ends with the pipeline steps and the owner
line), step `mode-preset`: `bosun --json migrate --to MODE` (default `autonomous`), step `gate-app` (autonomous
only): `bosun --json gate-app advance` (exit 2 or not found: `pending`; its `data.step` and `data.pr.number`
are shown, `data.step` of `pr-b` or `done` means the owner's run is finished), step `owner` (autonomous only): the checklist entry
`owner` with the command `npx -y @keelstackhq/keel@X owner` until the owner is done. Exit 5 while the checklist is
not empty (`owner` computer first, then `approve-pr` phone). A rerun after the owner finishes makes PR B.

`[ci]` in keel.toml: `provider = "github"` (default) or `"none"` (no CI at all; the free-private warning then says so too).
Unknown keys are errors.

**Free-private path (D-032).** When preflight finds a private repo on a Free plan, `keel up` (both paths) runs
`bosun enforcement --set local` (upgrade path: in a temporary worktree of the migration branch; keel commits what it and
the mode preset write and pushes it to the same PR before the next step, so `gate-app` never meets a dirty tree; bootstrap: step `enforcement` after `governance`, committed on the work branch) and skips the
gate App, the CI signer, the owner run, environments and environment secrets, each reported as a step with the reason
(never an error): upgrade `gate-app` and `owner` are `ok` with "skipped on a free private repo"; bootstrap `token` and
`deploy` say "skipped ... sops (D-010)". No secret goes in a GitHub environment there (unprotected): sops repos or local.
`bosun migrate --to` skips what it cannot do and reports `data.skipped`; keel prints it in the `mode-preset` detail.

`--enforcement local|github` (up, plan) fixes the path and skips the owner-plan read (cloud sessions cannot read it); without
it a repo whose `.bosun/bosun.toml` has `[ci] enforcement = "local"` takes the free-private path, and a `plan-unknown`
finding names `--enforcement local` as the fix for a private repo on GitHub Free. bosun's `enforcement --set local` writes a
one-line comment above the key pointing to D-032.

**Cloud sessions without GraphQL.** gh calls are REST (`gh api`): auth falls back from `gh auth status` to `gh api user`;
the default branch is `gh api repos/R`; a PR is read with `gh api repos/R/pulls?head=OWNER:BRANCH&state=all` and opened with
`gh api -X POST repos/R/pulls -f head= -f base= -f title= -F body=@-` (body on stdin). No `gh pr`, `gh repo view` or GraphQL.

**`keel owner`** runs the pinned bosun: a `bosun` on PATH counts only at the pin, else keel installs the pin (verified,
`npm install -g`, global bin first on PATH) and runs that. While PR B waits, `gate-app` is `pending` with an
`approve-pr-b` checklist item (phone), not `done`.
