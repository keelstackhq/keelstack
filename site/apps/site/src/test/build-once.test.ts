import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, it } from "vite-plus/test";

const dist = fileURLToPath(new URL("../../dist/", import.meta.url));

// deploy-site.yml uploads the dist left by `pnpm run ci`, so the build the tests make must be the
// production one: the test runner's NODE_ENV=test would ship React's development bundle.
it("leaves a production build behind", () => {
  const scripts = globSync("_astro/*.js", { cwd: dist });
  expect(scripts.length).toBeGreaterThan(0);
  const dev = scripts.filter((f) =>
    readFileSync(dist + f, "utf8").includes("A tree hydrated but some attributes"),
  );
  expect(dev).toEqual([]);
});
