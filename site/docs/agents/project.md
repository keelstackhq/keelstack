# Project notes

Read `site/AGENTS.md` first (facts rule, commands, CI and deploy). `CLAUDE.md` imports this file.
History of the old repo and of each content change is in git.

- What this is: the landing page and docs of keelstack (keelstack.dev), `site/` in
  keelstackhq/keelstack since D-024: one static Astro site in `apps/site`, its docs as the package
  `packages/docspack`, and `packages/deploy` (only wrangler, for the deploy job).
- CI is the job `ci-site` in `.github/workflows/ci.yml`. Deploy is
  `.github/workflows/deploy-site.yml` (pushes to `main`, or by hand on `main`) to the Cloudflare
  Pages project `keelstack-landing`, from the environment `site`. No PR previews. Never deploy by
  hand.
- Toolchain: Node 24 (`.node-version`), pnpm as pinned in `package.json`.
- `@keelstackhq/docspack` has no release workflow in this repo (not ported).
- Page copy comes from the tool READMEs and specs. Never invent features, numbers or release
  dates; mark gaps `TODO(copy)`. The domain is `keelstack.dev` (`apps/site/src/lib/site.ts`).
- Use the `keelstackhq` names (D-001).
- Static first: one React island, `PiecePicker` (`client:visible`). Fonts are self-hosted
  (Fontsource), no third-party requests. Light only. Budget: HTML + CSS + fonts for `/` under
  150 KiB (153,600 B) transferred (`src/lib/budget.test.ts`; almost none is free).
- cascivo comes in through `@astrojs/react` and `@cascivo/astro` (D-030).
- Design spec: `docs/superpowers/specs/2026-10-16-landing-redesign-design.md`.
- This folder has no update bot. The pin the docs show for one is
  `keelstackhq/splice/action@8dcdf9a9faf35cd5b504c326c9107f8da689264e # v0.5.1`
  (`docRefs.spliceAction`, never `@v1`).
- Cross-repo decisions: `../decisions/DECISIONS.md` (change one with a PR to `decisions/`).
