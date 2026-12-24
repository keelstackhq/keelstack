# site

The keelstack landing page and docs (keelstack.dev). One static Astro site in `apps/site`, its
docs packed by `packages/docspack`; facts are generated from the monorepo (D-024).

```sh
pnpm --dir site install --frozen-lockfile
pnpm --dir site run ci
```

Rules, CI and deploy: `AGENTS.md`. Notes: `docs/agents/project.md`.
