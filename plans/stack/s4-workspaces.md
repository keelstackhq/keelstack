# S4 workspaces (berth, keel)

Read `berth/CLAUDE.md`, `keel/CLAUDE.md`. berth T1-T2 were reproduced and destroy user work: use opus for them. Run every experiment in a `mktemp -d` repo with `set -e` and a checked `cd`.

- [ ] **T1 (P0) berth never deletes uncommitted work without `--force`.** `ops/up.rs:137-146`: `up` heals a `creating` entry with a dead owner by a forced down. `ops/doctor.rs:142-152`: `--fix` does the same for `creating`/`removing`. Both: refuse on a dirty worktree (untracked files count), exit 1, name the path and the way out. Correct the spec (about line 338). Tests: dirty survives, clean heals.
- [ ] **T2 (P0) berth never drops unreachable commits.** `ops/gc.rs:73-98`, `ops/down.rs:88-109`: keep or refuse when the worktree HEAD is not reachable from any ref, or a rebase, merge or cherry-pick is in progress. Tests: detached commit after a merged branch; mid-rebase.
- [ ] **T3 (P1) berth ownership.** `sys.rs:92`: add optional process start time to the owner (old manifests still load), so a reused pid is not "alive". `ops/down.rs:114-218`: refuse on a live `removing` owner; re-check ownership after relocking.
- [ ] **T4 (P1) berth config.** `[db].project` must contain `{task}` (else `down --volumes` hits a shared project). `hooks.rs:33`: validate `timeout_secs`, use `checked_add`. `copy.rs`: create the temp copy with mode 0600 and `create_new`.
- [ ] **T5 (P1) keel tells the truth.** `steps/token.rs:55-57`: with `--token-stdin` always apply, so an expired PAT can be replaced; `apply` ends with a plain exists check. `tools/gh.rs:196-206`, `tools/fly.rs`: `Result<bool, String>`, only a 404 is false. `steps/merge.rs:21`: use `pr_lookup`. `exec.rs`: default timeout for non-interactive commands. `tools/npm.rs:32-37`: `DirBuilder` mode 0700, non-recursive.
- [ ] **T6 (P2) keel migrate.** `migrate.rs:329`: the stale-channel advice names `splice update --channel NAME --force` and committing `.splice/channels/NAME.toml`. `migrate.rs:275`: a `--base` tag or SHA must not become the PR base; use the default branch.
- [ ] **T7 (P2)** `berth completions <shell>`, `keel completions <shell>`.
