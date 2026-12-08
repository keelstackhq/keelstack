# Sweep: area bosun (main 5b353d8)

| Issue | Verdict | Evidence / change | Note |
| --- | --- | --- | --- |
| #120 B1 | DONE | `bosun/src/cli/migrate.rs:502-509` (`apply_autonomous_preset`, `--flow gatekeeper`, `--cloud-env`); `bosun/tests/migrate_preset.rs` | |
| #121 B1/P | DONE | `plans/one-shot.md` is on main | plan issue, close as completed |
| #122 B1/T1 | DONE | same as #120 | |
| #123 B2/P | DONE | `plans/one-shot.md` on main | plan issue |
| #124 B2/T1 | DONE | `bosun/src/cli/owner/app_manifest.rs` (127.0.0.1 loopback); `bosun/tests/owner_manifest.rs` | |
| #125 B2/T2 | DONE | `bosun/src/cli/owner/setup.rs`, `bosun/src/github/environments.rs`; `bosun/tests/owner_setup.rs` | |
| #126 B3 | DONE | #128 and #129 landed | |
| #127 B3/P | DONE | `plans/one-shot.md` on main | plan issue |
| #128 B3/T1 | DONE | `bosun/src/cli/gate_app.rs:98` `advance`; `bosun/tests/gate_app_advance.rs` | |
| #129 B3/T2 | DONE | `bosun/src/cli/owner/setup.rs:767-796` poll 30 min then `hoist apply --area github --yes`; `bosun/tests/owner_apply.rs` | |
| #131 BT | DONE | #133 landed | |
| #132 BT/P | DONE | `plans/one-shot.md` on main | plan issue |
| #133 BT/T1 | DONE | `bosun/channel/pieces/core/files/docs/setup-script.sh.jinja:35-45` pins from `.bosun/pins.toml`, checksummed binaries; `bosun/tests/setup_script_tools.rs` | |
| #141 BA | DONE | #143 landed | |
| #142 BA/P | DONE | `plans/one-shot.md` on main | plan issue |
| #143 BA/T1 | DONE | `bosun/src/core/intake_trust.rs`, `bosun/src/app.rs:299-397` (commit 51be998, fail closed); `bosun/tests/intake_trust.rs` | |
| #30 B2W/T4 | DONE | `.bosun/bosun.toml:68` `mode = "checks"`, `signer = true`; `.github/workflows/verdict.yml:85` `permission-pull-requests: write`; `bosun/tests/workflows_checks_mode.rs` | |
| #35 B2W | DONE | T1-T4 landed (`hoist.toml` pins; `bosun/tests/workflows.rs` UC-B2W-1..4); T5 optional | |
| #37 B2 | DONE | check-run client `bosun/src/github/gate.rs`, tests `cli_checks_*`, `github_check_runs.rs`, `config_checks.rs` (UC-B2-1..8) | |
| #38 Owner checklist | DEFER | H1-H7 are owner-only steps (App, environment, key, ruleset, release) | tick by owner; agents cannot |
| #40 M8/T3 | DEFER | needs 20 recorded mode-b reviews; `docs/PROGRESS.md:81-86`: owner chose no API key, UC-M8-3 blocked, not planned | `bosun/tests/review_agreement.rs` has the harness and synthetic fixtures |
| #41 M8 | DEFER | T1/T2 landed (`bosun/src/cli/review_ci.rs` delta, `bosun/tests/uc_m8.rs`, `cli_review_delta.rs`); T3 blocked as #40 | |

Counts: DONE 20, FIX 0, DEFER 3 (#38, #40, #41). No code changed, so no checks run, no changelog fragment.
