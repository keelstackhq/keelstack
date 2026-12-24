import { defineConfig } from "vite-plus";

// Shared lint and fmt options. `vp lint` and `vp fmt` read this root config from every package
// (nested configs are not applied), so packages keep only their own build/test options.
export default defineConfig({
  lint: {
    categories: { correctness: "error", suspicious: "error" },
    ignorePatterns: ["**/dist/**", "**/.astro/**", "**/storybook-static/**", "**/target/**"],
  },
  fmt: {
    // The workspace dependency "@<scope>/ui" has a scope-dependent sort position; keep the
    // template's key order instead of oxfmt's alphabetical one.
    sortPackageJson: false,
    // oxfmt 0.83 also rewrites fenced blocks in Markdown (toml comment spacing), which breaks the
    // exact command blocks the docs share with src/data.
    embeddedLanguageFormatting: "off",
    ignorePatterns: [
      "**/dist/**",
      "**/.astro/**",
      "**/*.astro",
      // Templates with `{{ks.NAME}}` tokens: oxfmt formats a fenced YAML block and splits a token
      // into a flow mapping (`{ { ks.x } }`). gen-docs.ts formats the rendered pages instead.
      "**/docs-src/**",
      "**/storybook-static/**",
      "**/target/**",
      "pnpm-lock.yaml",
    ],
  },
});
