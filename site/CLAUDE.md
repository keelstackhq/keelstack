# site

The keelstack landing page: its own pnpm workspace (`apps/*`, `packages/*`), Astro, TypeScript,
Vite+. Read `AGENTS.md` first; repo notes are in `docs/agents/project.md`, per-directory notes in
`<dir>/CLAUDE.md`.

## Commands

```bash
pnpm install        # install
pnpm run ci         # build, lint, format:check, typecheck, tests (CI job ci-site)
pnpm format         # vp fmt
```

Packages call `vp build/test/lint/fmt/pack` directly; never wrap tasks in `vp run`. Run from `site/` (`pnpm --dir site ...` at the repo root). Facts on the page come from `apps/site/src/data/facts.ts` (see `AGENTS.md`).

## Rules

- Test first: write the failing test, watch it fail, implement, watch it pass.
- Verify with real output before saying a task is done or fixed.
- Keep files small and focused; one task per change; no drive-by refactors.
- Versions live in the catalog in `pnpm-workspace.yaml` as exact pins; use `catalog:` in packages.
- Never print or commit secrets; never read `.env*`.
- Subagents: the root `.claude/agents/`.

## Project

@docs/agents/project.md
