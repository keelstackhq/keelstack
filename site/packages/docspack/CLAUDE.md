# docspack package

`@keelstackhq/docspack`: the site's docs as a docspack package. `build` (`scripts/build.ts`) copies
`apps/site/dist/docs/*.md` to `dist/pages/`, runs `docspack build` (name, version and `docspack.from`
come from `package.json`) and fails when a page is the source of no chunk. turbo builds
`@keelstackhq/site` first (`^build`). `.llms/` and `llms.txt` are build output, not committed. The site is a workspace dev dependency, so
`pnpm run ci` (`--affected`) rebuilds the pack when the docs change.

- Bump `version` here when the docs change. The npm release workflow was not ported to this repo.
- Never push tags or publish yourself.
