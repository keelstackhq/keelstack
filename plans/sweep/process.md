# Issue sweep: process (branch claude/issues-sweep-process)

| issue / item | status | evidence or change | note |
| --- | --- | --- | --- |
| #162, #163 main red | FIX | root Cargo.toml + Cargo.lock: serde_json =1.0.157 (RUSTSEC-2026-0649, nightly main-health `cargo deny check`, run 47832827849) | commit 57632c3; cargo-deny not available locally, CI proves it. The #163 gate-missed items are for the owner to fill: tightest loop = deny on PR when Cargo.lock changes or a scheduled advisory run opening a mainfix |
| #159, #152 main red (ci runs 46608692757, 46301700013) | DONE | main ci green on f72426c (run 46669656550); both runs predate it | current 5b353d8 ci run was still in progress at start |
| #75 lesson main-red | DEFER | curator triage (spec §6) is the orchestrator's | no code change |
| #155 drift metadata bosun-app-key created_at | DEFER | no creation/rotation date in git log, docs/secrets.md, PROGRESS; first system.toml commit e1bcbe5 (2026-11-27) is not the key date | owner: `hoist system stamp` with real date from GitHub App key page |
| #155 drift metadata bosun-signer-key created_at | DEFER | same, no date recorded | owner: date of `bosun keygen --enroll` (.bosun/approvers.toml history may help, not checked as proof) |
| #155 drift metadata release-tag-key created_at | DEFER | same | owner: deploy key added date in repo settings |
| #155 drift metadata site-deploy created_at, expires_at | DEFER | same; max_ttl 1y but mint date unknown | owner: Cloudflare token page |
| #155 drift metadata hoard-r2 created_at, expires_at | DEFER | same | owner: R2 dashboard |
| #155 drift metadata anthropic-api-key created_at, expires_at | DEFER | same | owner: Anthropic console |
| #155 unknown live (bosun-app-key, release-tag-key, signer, anthropic, cloudflare rows) | DEFER | needs live creds / no probe for bosun, anthropic | n/a |
| #155 unknown live_storage x7 | DEFER | needs GITHUB_TOKEN Secrets: read | n/a |
| #149 Secrets section hoist system/rotate ungated (content.ts:270) | DONE (n/a) | no Secrets section/hoist system commands in site/apps/site/src/data/content.ts on main | PR #148 branch only |
| #149 content.test.ts:203 pins unreleased cmds | DONE (n/a) | same |  |
| #149 Feature.astro item titles h3 | DONE (n/a) | no Feature.astro on main (components/ has Tools.astro, ToolCard.astro) | |
| #87 site setup-script.json pins PR-branch commit | DONE | site/apps/site/src/data/bosun/setup-script.json ref 890adc0 = "chore: pin 0.25.0" on main | |
| #87 pin.rs:240 'HTTP 404' text match | DONE | bosun/src/cli/pin.rs:23 Fetch{not_found}, :103 status==404 typed | |
| #146 template-rust HOIST_VERSION from pins.toml | DONE | hull/template-rust/.../system-check.yml:52 steps.pins.outputs.hoist; hull/tests/pins.test.mjs:104 regex /HOIST_VERSION:\s*"?\d/ covers quotes | template (non-rust) literal is by design (system-description.test.mjs:273) |
| #146 system-check.yml issues:write split | DONE | hull/template/.../system-check.yml jobs check (contents:read) / report (issues:write, no checkout) | |
| #146 system-issue.mjs cell() neutralizing, url validation | DONE | script replaced by inline jq in system-check.yml (cell: strips | newline backtick, @ -> @ZWSP; link: https regex) | no system-issue.mjs on main |
| #78 ci_input_changed package.json/turbo/build.rs limits | DEFER | documented design limit | owner decision |
| #78 ci_verdict 3000-file cap | DONE | bosun/src/gates/ci_ok.rs:29,348 PULL_FILES_CAP | |
| #78 looks_like_version tighten | FIX | ci_ok.rs: "" and bare git/http removed; git+, git://, git@, http://, https:// | test bosun/tests/ci_ok_version_values.rs |
| #78 package.json in_scripts brace depth | DEFER | needs a JSON-aware scanner, larger parser change | spec 08 residual |
| #78 followups @ neutralising breaks dedupe | FIX (dedupe part) | core/followups.rs append compares without U+200B | test bosun/tests/core_followups_dedupe_at.rs |
| #78 followups retry pass under-reports `added` | DEFER | needs a race test on the fake server | left open |
| #78 bosun verdict delta coverage on merge-from-main | DEFER | too large (verdict coverage logic) | |
| #78 bosun pin unpublished exit family vs downgrade | DEFER | exit-code policy, owner decision; splice error text is splice/ | |
| #78 bosun pin module doc mentions --to | FIX | pin.rs module doc now names --latest and --to | |
| #78 bosun pin monorepo setup script | FIX | pin.rs script_rel(): docs/setup-script.sh else bosun/docs/setup-script.sh (read, write, update_check) | test bosun/tests/cli_pin_monorepo.rs; -C bosun not handled (root is the git toplevel); channel TEMPLATE path unchanged |
| #78 hull test ci-hull nextest env-independent | FIX | hull/tests/hull-workflows.test.mjs passes RUNNER_TEMP to the pins step | passes |
| #78 cli_setup_snippet::without_a_repo_script env-independent | FIX | tests/cli_setup_snippet.rs tools(): system dirs first, so a PATH `rm` wrapper does not leak in | 18/18 pass |
| #78 release automation of post-release pin | DEFER | needs a workflow job (.github, owner approval) | |
| #91 per-source splice update, commit between sources | DONE | keel/src/migrate.rs:665 commit_all before next source | |
| #91 refusal_paths broken-marker lines | DONE | migrate.rs:342-358 returns None on any other line (test migrate.rs:2203) | |
| #91 --force advice for up-to-date source | DONE | migrate.rs:329 "rewrites a block only when the channel has a newer version" | |
| #87 blocker: switching branch overwrites ignored file | DONE | migrate.rs:1828,1897 all writes in a temp worktree; user checkout never switched | |
| #87 base picked before best-effort fetch | DONE | migrate.rs:1773-1782 fetch must succeed, else exit 3 (test a_failed_fetch_is_exit_3...) | |
| #146 hoist.rs TooOld substring | DONE | keel/src/tools/hoist.rs:348 lacks_system exact clap match, tests :492 | |
| #146 migrate does not reuse lacks_system | DONE | migrate.rs:1135 | |
| #78 keel tty_settings '=' | DONE | keel/src/lib.rs:75-80 valid_tty_settings allows '=' | |
| #78 child killed within 10 ms poll skips drain grace | DONE | exec.rs:190,406 stopped_by_interrupt; test exec.rs:626 | |
| #78 exec.rs race after post-loop interrupted() | DONE | exec.rs:406-414 wait_eof re-polls interrupted() | residual window is inherent |
| #78 migrate npm view vs npm pack dir/registry | DEFER | touches tools/npm.rs + migrate install flow | other sessions in keel/ |
| #78 migrate e2e registry integrity mismatch | DEFER | needs stub registry harness in cli_migrate | larger test |
| #78 migrate commit guard misses deleted .gitignore | DEFER | migrate.rs structure (commit_all) | |
| #78 migrate lock file in git dir | DEFER | new concurrency design in migrate.rs | |
| #78 migrate worktree prune repo-wide | DEFER | migrate.rs worktree setup rework | |
| #78 migrate --base as PR base | DEFER | migrate.rs PR flow; owner decision on semantics | |
| #78 migrate splice-drift advice (stale channel/exclude/CLAUDE.md note) | DEFER | migrate.rs:329-336 advice rework, text spans 3 places | |
| #78 #161 up.rs:402 failed gh lookup => stale branch | FIX | gh::pr_lookup (Result) in tools/gh.rs; up.rs reuses branch on Err; test pr_lookup_tells_a_failed_call_from_no_pr | |
| #78 #161 up.rs:201 every non-zero finish reported as "not yet" | FIX | up.rs finish_failure: names exit code + first message line unless exit 1; test in up.rs tests | |
| #78 #161 up.rs:185 worktree "up-vfinish" | FIX | worktree_path names it up-finish; same test | concurrent-run sharing remains (harmless, --force remove) |
| #85 bridge secrets validated before cloudflare writes | DONE | hoist/src/org/mod.rs:317-318 (bridge::resolve before cloudflare::apply) | |
| #85 fly cert_ready no status | DONE | hoist/src/org/fly.rs:139-141 (status absent -> not ready, is_some_and) | |
| #85 fly org valid_app | DONE | hoist/src/org/fly.rs:41-52 (own lower-case/digit/- check; app names reject . _) | |
| #85 PROGRESS owner step/length | DONE | hoist/docs/PROGRESS.md:39 (read -rs, not argv); file is 40 lines | |
| #85 decisions 029 wrapped code span | DONE | decisions/decisions/029-control-plane-fly.md:20-22 no split span | |
| #81 release.yml:614 draft reuse (blocker) | DONE | .github/workflows/release.yml:620-650 (target must equal SHA, author github-actions[bot], else exit 1; asset set compared) | no manifest content check; assets verified by SHA256SUMS later (:696,:917) |
| #81 waits_for_crate only with --only | DONE | hoist/src/ops/release/publish/execute.rs:48-50 | |
| #81 crates.io error -> Pending | DONE | execute.rs:57-62 CrateWait::Failed | |
| #81 npm --ignore-scripts | DONE | hoist/src/ops/release/publish/registries.rs:241-243 | |
| #81 SUMS_SHA && / --strict | DONE | release.yml:783,917 (explicit guard, sha256sum -c --strict) | |
| #81 check.rs registry ahead | DONE | hoist/src/ops/release/check.rs:92-107 | |
| #81 github_write failed old-key DELETE | DONE | hoist/src/github_write.rs:556-585 errors name what is left | |
| #81 releasing.md:7 apply before bump | DONE | docs/releasing.md:3-9 | |
| #81 spec one release job | DONE | hoist spec line 1052 describes draft/publish/release | |
| #81 hull env set pinned | DONE | hull/tests/hull-workflows.test.mjs:176-183 | |
| #81 npm restore Drop guard | DEFER | registries.rs:251-262 explicit restore; panic path only | registries.rs hot with other sessions; also #78 item |
| #146 template-rust HOIST_VERSION | DONE | hull/template-rust/.../system-check.yml:50-52 uses pins step output | outside my scope, verified only |
| #146 token_for unlisted env names | DONE | hoist/src/system/live.rs:93-96,125,137 owned_names | |
| #146 fly env allowlist | DONE | hoist/src/fly.rs:26-52 env_clear + passes() | |
| #146 stamp clears pending_ref / dedupe | DONE | hoist/src/system/rotate.rs:545-556; tests cli_system_rotate.rs:1344,1369 | |
| #146 fly pending / stamp --file tests | DONE | cli_system_rotate.rs:1254,1287,1313,1404 | |
| #146 decisions 031 expiring exit 2 | DONE | decisions/decisions/031-system-description.md:25-27 | |
| #146 README rotation order/stamp | DONE | hoist/README.md:311-312 | |
| #146 init/explain atomic write | DONE | hoist/src/system/init.rs:581 create_atomic; explain.rs:251 write_atomic | |
| #146 GH_PAT/FLY_ACCESS_TOKEN scrub | DONE | hoist/tests/common/mod.rs:24,32 | |
| #146 CHANGELOG/PROGRESS outdated | DONE | hoist/CHANGELOG.md Unreleased/0.26.0 entries | |
| #146 root vs template system-check.yml drift | DEFER | comments differ only; .github/** + hull test owns equality | hull test tests/system-description.test.mjs keeps them equal |
| #78 hoist dup identical dns_record | DONE | hoist/src/dns.rs:173-178 dedupes targets | |
| #78 list end guessed w/o total_pages | DONE | hoist/src/http.rs:460-461,536 (documented page walk to 404/empty/short) | |
| #78 release check exit when all reads fail; ahead as pending | DEFER | needs exit-code policy (owner decision on unknown->3) | |
| #78 re-key failed old delete / leftover secret drift | DEFER | github_write.rs error now names leftovers; drift for leftover secret needs new live read | too large for sweep |
| #78 npm provenance .ok() / restore test / Drop guard | DEFER | registries.rs publish fn | avoid concurrent edit conflict |
| #78 waits_on ignores build-dependencies | DEFER | hoist/src/release/mod.rs:380-384 deps exclude Build; changes planner order/cycles | needs planner design |
| #78 re-key tests 404/403 | DEFER | new tests need fake server work; not started | |
| #78 publish --dry-run text omits flags | DEFER | wording + README + tests across files | |
| #78 spec 9.6.1 drift / bootstrap hint | DONE/DEFER | spec 9.6.1 no longer lists drift; bootstrap re-dispatch hint DEFER | |
| #78 tags_key_environment w/ tags_bypass=actions | DEFER | config semantics decision | |
| #78 release.yml RELEASE_TAG_KEY pre-publish check | DEFER | .github/** edit, not tiny (check at :948 runs in tag job after publish) | |
| #78 release.yml reviewer pre-check | DEFER | needs API call with token in workflow; .github/** | |
| #78 hoist apply reviewers on release env | DONE | hoist/src/diff_release.rs:116-161 (missing reviewer = drift) + github_write.rs:111 | |
| #78 publish API error exit 1 vs 3 / dry-run --only | DEFER | exit-code policy change | |
| #78 --npm-dir model-package dedup | DEFER | needs repro | |
| #78 release.yml backport dist-tag validation | DEFER | .github/** | |
| #78 docs/releasing.md bump-before-apply failure | DONE | docs/releasing.md:3-9 | |
| #78 org bridge redeploy on worker change | DEFER | needs live Worker version read; too large | |
| #78 org fly Bearer FlyV1 / region semantics | DEFER | needs live creds | |
