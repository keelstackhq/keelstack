# Sweep: splice, hull, hoist issues

Branch `claude/issues-sweep-tools` (= main 5b353d84). No code change was needed.

| Issue | Verdict | Evidence | Note |
| --- | --- | --- | --- |
| #94 S1 epic | DONE | `splice/src/ops/update.rs` (`legacy_commit`, `repoint_legacy`), `splice/src/source.rs` (`LegacyMap`); tests `splice/tests/legacy_repoint.rs` (UC-S1-1, UC-S1-2) | UC-S1-2 tested as an unlisted legacy version (0.99.0): exit 1, names `hull/legacy-tags.txt`, writes nothing |
| #95 S1/P | DONE | `plans/one-shot.md` on main | plan file is committed |
| #96 S1/T1 | DONE | commits ef76742, 638095a, 3cfeeca | main and channel locks both repoint |
| #97 S1/T2 | DONE | `bosun/legacy-tags.txt` (25 tags, 0.21.0 = f8941aa1), `bosun/tests/legacy_tags.rs` | commit-existence check skips on a shallow clone |
| #98 S2 epic | DONE | `splice/src/post.rs` (`only_root`, `run_post_groups`); `splice/tests/post_cwd.rs` (UC-S2-1) | missing manifest is skipped with a message, exit 0 |
| #99 S2/P | DONE | `plans/one-shot.md` on main | plan file is committed |
| #100 S2/T1 | DONE | commits 17498fc, c09feff, 97df9ce | install commands run in the only root, others at the repo root |
| #101 S3 epic | DONE | `splice/src/cli.rs`, `splice/src/ops/set.rs`; `splice/tests/set_var.rs` (UC-S3-1) | drifted files refused unless `--force` |
| #102 S3/P | DONE | `plans/one-shot.md` on main | plan file is committed |
| #103 S3/T1 | DONE | commit 673f5a7 | `splice set` re-renders only the files that use the var |
| #104 S4 epic | DONE | `hull/template-rust/pieces/base/piece.toml` (`pins.toml` is owned); `hull/tests/seed_sections.test.mjs` (UC-S4-1) | solved differently from the issue text: no section blocks |
| #105 S4/P | DONE | `plans/one-shot.md` on main | plan file is committed |
| #106 S4/T1 | DONE | commit 691890a | the AGENTS.md seed now names no template version (the lock is the only version source), and `pins.toml` is owned. `hull/template` has no `pins.toml`. |
| #134 H1 epic | DONE | `hoist/src/github.rs` (`read_gate_app`, lenient resolve), `hoist/src/verify.rs`; `hoist/tests/pin_by_id.rs` (UC-H1-1) | refused reads become `unknown`, exit 0 |
| #135 H1/P | DONE | `plans/one-shot.md` on main | plan file is committed |
| #136 H1/T1 | DONE | commit 0936a94 | pins by `app_id` or `integration_id` |
| #65 hoist org feedback | DONE (code); owner steps remain | `hoist/src/org/` (github, cloudflare, npm, crates, search_console, bridge, fly), `hoist/tests/cli_org*.rs`; PR #84, D-029 | live use needs the owner steps in `hoist/docs/PROGRESS.md` line 34 onward |

## Checks run (no code changed)

- `cargo test` is green for splice (`legacy_repoint`, `post_cwd`, `set_var`), bosun (`legacy_tags`) and hoist (`pin_by_id`, `cli_org`).
- `pnpm --dir hull test`: 2658 pass, 9 fail. The failures are in tests not touched here (`ready.mjs`, answers parsing, a root `ci.yml` pins check). They fail on unmodified main, so they are pre-existing. Not fixed: outside these issues.
