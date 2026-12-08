# keel issue sweep (#107-#119, #137-#140)

Checked on branch claude/issues-sweep-keel (= main 5b353d8). `cargo fmt`, `clippy -D warnings` and
`cargo test -p keelstack-cli --locked` are green. No code changed, so no changelog fragment.

| Issue | Verdict | Evidence | Note |
| --- | --- | --- | --- |
| #107 K1 | DONE | children below | UC-K1-1 superseded by D-032 (free-private path proceeds with a warning) |
| #108 K1/P | DONE | plans/one-shot.md tracked | plan file is on the default branch |
| #109 K1/T1 | DONE | keel/src/steps/preflight.rs:283-300, keel/tests/preflight.rs | severity/fix/device present; free-private is warn by D-032 |
| #110 K1/T2 | DONE | keel/src/migrate.rs:412, tools/npm.rs:47, tests/dry_run_tools.rs:193,250,271 | UC-K1-2 passes |
| #111 K2 | DONE | children below | |
| #112 K2/P | DONE | plans/one-shot.md | |
| #113 K2/T1 | DONE | keel/src/migrate.rs:2046, tests/migrate_legacy.rs:106 | logic lives in migrate.rs, not steps/splice.rs |
| #114 K3 | DONE | children below | non-Markdown owned files not seeded, see #116 |
| #115 K3/P | DONE | plans/one-shot.md | |
| #116 K3/T1 | DONE | keel/src/steps/drift.rs:16, splice/src/ops/exclude.rs, tests/drift_seed.rs:275,323 | seed moves only Markdown (`seedable`, drift.rs:51); other owned files are left to the owner. Possible follow-up, not a blocker |
| #117 K4 | DONE | child below | |
| #118 K4/P | DONE | plans/one-shot.md | |
| #119 K4/T1 | DONE | keel/src/tools/git.rs:108, tests/branch_reuse.rs:84 | plain push, no force |
| #137 K5 | DONE | children below | UC-K5-2 superseded by D-032 |
| #138 K5/P | DONE | plans/one-shot.md | |
| #139 K5/T1 | DONE | keel/src/steps/up.rs:551, tests/up_e2e.rs:286 | UC-K5-1 passes; UC-K5-2 test (up_e2e.rs:376) asserts the free-private path |
| #140 K5/T2 | DONE | docs/migrate.md:1 (appendix :39), keel/README.md:23 | |

DEFER: none. FIX: none.
