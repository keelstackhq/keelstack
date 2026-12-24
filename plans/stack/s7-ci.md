# S7 ci (workflows, scripts, root docs)

`review.yml` belongs to S1. Assertions on root workflows in `bosun/tests/workflows*.rs` may change with the action strings; nothing else there. Budget: D-007.

- [ ] **T1 (P1) Main went red (#178, #179, lessons #75).** Read run 50377322317, name the root cause, add the tightest gate that catches it (local or `ci-ok`). Put the answers for #179 in the report; do not close issues.
- [ ] **T2 (P1) npm audit in CI.** `ci.yml:123`: `pnpm audit --prod` for hull, hoard/action and site in the existing deny step, affected folders only, no new job. Coordinate through the report: S6 fixes the findings.
- [ ] **T3 (P1) hoard/action dependencies.** vite >= 8.3.8 by override, undici 6.29.2, semver 7.8.6, vitest 5.1.2, biome 2.6.11, typescript 7.1.2; rebuild `dist` (<= 204800 bytes). pnpm 10.28.0 -> 10.34.10 here, in `release.yml` and `hoard-self-test.yml`.
- [ ] **T4 (P1) Action pins.** checkout v7.0.1, setup-node v7.2.0, upload-artifact v7.0.2, download-artifact v8.0.2, cache v6.1.0, setup-go v7.1.0, pnpm/action-setup v6.1.1, create-github-app-token v3.5.0, rust-cache v2.9.3. Read each major's breaking notes first; resolve full SHAs with `git ls-remote`. Also npm 12.2.3, zig 0.17.1, Go 1.27.5 (age stays at 1.3.2, see README). Same pins in `berth/.github` and `hoard/.github`.
- [ ] **T5 (P1) Release robustness.** `release.yml:195`: only a "not found" answer means unreleased. `:635-642`: check every lockstep crate and npm package before deleting a draft; curl `--max-time 30 --retry 3`. `cargo-deny-npm.yml:60-70`: expected sha256 values as required inputs. `system-check.yml:121`: `cell` also neutralises `< > [ ]`. `scripts/bump-version.sh:268-271`: guard the empty array.
- [ ] **T6 (P2) Update bot.** Root `.github/dependabot.yml`: cargo, npm (hull, site, hoard/action), github-actions; monthly, grouped, cooldown 3 days, no automerge.
- [ ] **T7 (P2) After a release** `release.yml` opens the `bosun pin --to X.Y.Z` PR itself. Only with a token the workflow already has; else report.
- [ ] **T8 (P2) Docs.** `docs/secrets.md:95` (no `hull/template-secrets`: the manual steps), README and `docs/` lines that no longer match the CLIs, `completions` in the README.
