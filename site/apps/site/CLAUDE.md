# Astro site

Astro 7 static site (`output: "static"`) with React islands via `@astrojs/react` and cascivo via `@cascivo/astro` (D-030), deployed to the
Cloudflare Pages project `keelstack-landing` with `wrangler pages deploy dist` (Pages ignores `wrangler.jsonc`). cascivo (`@cascivo/react`) renders to static HTML
in `.astro` sections; site CSS is unlayered so it beats cascivo layers.

- `astro.config.mjs` is template-owned but diverges on purpose (adds `@astrojs/react` and, per D-030,
  `@cascivo/astro` after it: `cascivo({ theme: "@cascivo/themes/light.css", themeScript: { defaultTheme: "light" } })`,
  which injects the cascivo `@layer` order, the light theme and the `data-theme="light"` script on every
  page; `Base.astro` must not import a theme again; `src/lib/cascivo-astro.test.ts`); keep it.
- One island only: `PiecePicker` in Get started, `client:visible`. Everything else is static HTML.
- Docs pages are `.md` files in `src/pages/docs/` using `src/layouts/Docs.astro`; page data lives in
  `src/data/docs.ts`. `astro.config.mjs` also sets `markdown.syntaxHighlight: false` on purpose (plain `<pre><code>`)
  and `markdown.processor: satteri(markdownOptions)` from `src/lib/markdown.ts` (dashes off, so `--flag` in
  prose stays two hyphens; `src/lib/markdown-render.test.ts`); keep both when `splice update` ships.
- Docs pages that carry version pins or command blocks are edited in `docs-src/`, then `pnpm --filter @keelstackhq/site gen` renders them into `src/pages/docs/` (`scripts/gen-docs.ts`, `src/lib/render.ts`; `{{ks.NAME}}` tokens come from `src/data/versions.ts`: pins, `src.*` sources and `link.*` monorepo links, all derived from `facts.ts`; never type a version or a GitHub URL in `docs-src/`). The generated `.md` carries a `<!-- generated ... -->` header; never edit it by hand (`src/data/generated.test.ts` fails on drift).
- Fonts are self-hosted via Fontsource (Archivo, JetBrains Mono). Light theme only.
- `public/_headers` allows inline scripts by hash only; when a build changes one, `src/lib/headers.test.ts` fails and shows the new hashes.
- `/llms.txt` is built from the same data files by `src/lib/llms.ts` (`src/pages/llms.txt.ts`).
- Machine-readable docs come from the same `.md` sources (`src/lib/docs-md.ts`): each page as
  Markdown at `/docs/<page>.md` (`src/pages/docs/[slug].md.ts`, overview `/docs/index.md`) and all
  of them in `/llms-full.txt`. `public/_headers` serves the `.md` files as `text/markdown`.
- The docspack package `@keelstackhq/docspack` lives in `packages/docspack` and packs this site's
  `dist/docs/*.md`; bump its version there when the docs change.
- Astro runs through package scripts (`astro dev`, `astro build`); never `vp run`.
- Astro's own `vite` resolves to the Vite+ core through the root override: one vite in the lockfile.
- oxlint does not lint `.astro` templates; only TS/TSX is linted. Review `.astro` files by hand.
- oxfmt `.astro` support is experimental and off, so `format:check` excludes `.astro` files.
- `typecheck` is `tsc --noEmit` (TS/TSX only); `astro check` needs the TypeScript JS API.
- Tests: `vp test run`; component tests opt in to happy-dom with `// @vitest-environment happy-dom`.
- Preview deploy: `pnpm deploy:preview` with `PR_NUMBER` set.
