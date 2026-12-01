# Free private repos (`[ci] enforcement = "local"`)

A private repo on GitHub Free has no enforced rulesets, no branch protection, no environment
protection rules and no auto-merge. bosun still works there: it judges risk, verdict and owner
approval itself and the orchestrator merges with `bosun merge <pr>` (D-019). CI still runs on
GitHub (main-health and ci-minutes stay on, unlike `[ci] provider = "none"`). Spec: §9.

## Set it (for keel and other tools)

```sh
bosun -C <repo> enforcement --set local     # {"enforcement":"local","changed":true,"file":".bosun/bosun.toml"}
bosun -C <repo> enforcement                 # read only
bosun -C <repo> enforcement --set github    # back to the default
```

Offline and idempotent. It edits only `[ci] enforcement` of `.bosun/bosun.toml` in the working
tree (every other byte kept; nothing is written if the result would not parse) and never commits:
the caller commits the file. A config write works too: `[ci]` `enforcement = "local"`.

## What is skipped, and where it shows

`bosun migrate --to autonomous`, `bosun owner setup` and `bosun gate-app advance` exit 0 with
`data.skipped = [{step, reason}]` for: `auto-merge`, `gate-app`, `ci-signer`,
`environment-secrets`, `rulesets`. `owner setup` creates no environment, variable or secret: an
unprotected environment would hand its secrets to any branch's workflow. No gate App and no CI
signer exist in this mode; the owner approves with `bosun approve`, the orchestrator merges.

## Merging with CI

With a CI provider other than `none`, `bosun merge <pr>` refuses (exit 1) unless every required
check CI posts (`ci-ok` plus the `hoist.toml` additions) is `success` on the PR's exact head: red,
pending or missing blocks. bosun's own gates (risk, verdict, main-open) are judged locally.
