import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import YAML from "yaml";
import { loadTemplate } from "../scripts/lib/manifest.mjs";
import { REAL_TEMPLATE, assertInstanceNotes, mkTmp, renderCombo } from "./helpers.mjs";

const read = (dir, rel) => readFile(join(dir, rel), "utf8");
const byPath = (result) => Object.fromEntries(result.changes.map((c) => [c.path, c.class]));
const SCRIPT = join(REAL_TEMPLATE, "pieces/expo-app/files/scripts/check-workspace.mjs");
const { checkWorkspace, reactNativeVersions } = await import(SCRIPT);

test("manifest: expo-app sits in apps/<name>, multiple, requires base", async () => {
  const piece = (await loadTemplate(REAL_TEMPLATE)).pieces.get("expo-app");
  assert.equal(piece.target, "apps/{{ name }}");
  assert.equal(piece.multiple, true);
  assert.deepEqual(piece.requires, ["base"]);
  assert.equal(piece.vars.name.default, "mobile");
});

test("render: classes, scripts and the expo catalog", async () => {
  const { dir, result } = await renderCombo(["base", "preact-app:web", "expo-app:mobile"]);
  const cls = byPath(result);
  for (const f of ["tsconfig.json", "jest.config.cjs", "babel.config.cjs", "turbo.json"])
    assert.equal(cls[`apps/mobile/${f}`], "owned", f);
  assert.equal(cls["apps/mobile/scripts/check-workspace.mjs"], "owned");
  assert.equal(cls["apps/mobile/scripts/native-build.sh"], "owned");
  assert.equal(cls["apps/mobile/package.json"], "shared");
  assert.equal(cls["apps/mobile/app.json"], "shared");
  assert.equal(cls["apps/mobile/app/index.tsx"], "seed");
  assert.equal(cls["apps/mobile/src/home.test.tsx"], "seed");
  const pkg = JSON.parse(await read(dir, "apps/mobile/package.json"));
  assert.equal(pkg.name, "@acme/mobile");
  assert.equal(pkg.main, "expo-router/entry");
  for (const k of ["lint", "format:check", "typecheck", "test"]) assert.ok(pkg.scripts[k], k);
  assert.ok(!pkg.scripts.build, "no native build on the PR path");
  assert.match(pkg.scripts.test, /check-workspace\.mjs/);
  const ws = YAML.parse(await read(dir, "pnpm-workspace.yaml"));
  for (const [k, v] of Object.entries(ws.catalogs.expo)) assert.match(v, /^\d+\.\d+\.\d+$/, k);
  for (const dep of [...Object.entries(pkg.dependencies), ...Object.entries(pkg.devDependencies)])
    assert.match(dep[1], /^catalog:/, dep[0]);
  assert.equal(ws.catalogs.expo.expo.split(".")[0], "58");
  assert.match(ws.catalogs.expo["react-native"], /^0\.88\./);
});

test("render: two instances, instance notes", async () => {
  const { result } = await renderCombo(["base", "expo-app:mobile", "expo-app:field"]);
  assert.equal(byPath(result)["apps/field/app/index.tsx"], "seed");
  await assertInstanceNotes(["base", "expo-app:mobile"], "apps/mobile");
});

test("native build script keeps signing material out of the repo and CI", async () => {
  const { dir } = await renderCombo(["base", "expo-app:mobile"]);
  const sh = await read(dir, "apps/mobile/scripts/native-build.sh");
  assert.match(sh, /SIGNING_JSON/);
  assert.match(sh, /trap .rm -f credentials.json. EXIT/);
  assert.match(sh, /eas-cli@\d+\.\d+\.\d+ build --local/);
  const ci = await read(dir, ".github/workflows/ci.yml");
  assert.doesNotMatch(ci, /\bexpo\b|eas-cli|prebuild|gradle/i);
  assert.match(await read(dir, "apps/mobile/.gitignore"), /\*\.jks/);
  assert.match(await read(dir, "apps/mobile/.gitignore"), /^credentials\.json$/m);
});

test("reactNativeVersions reads package keys only", () => {
  const lock = [
    "packages:",
    "  react-native-screens@4.31.0(react@19.3.0):",
    "  react-native@0.88.2(@types/react@19.3.0)(react@19.3.0):",
    "  '@react-native/jest-preset@0.88.2':",
    "snapshots:",
    "  react-native@0.88.2(@types/react@19.3.0)(react@19.3.0):",
  ].join("\n");
  assert.deepEqual(reactNativeVersions(lock), ["0.88.2"]);
  assert.deepEqual(reactNativeVersions(`${lock}\n  react-native@0.87.0(react@19.3.0):`), [
    "0.87.0",
    "0.88.2",
  ]);
});

function workspace(lock, sharedSrc, sharedDeps = {}) {
  const root = mkTmp("hull-mobile-");
  const put = (rel, text) => {
    mkdirSync(join(root, rel, ".."), { recursive: true });
    writeFileSync(join(root, rel), text);
  };
  put("pnpm-lock.yaml", lock);
  put(
    "apps/m/package.json",
    JSON.stringify({ name: "m", dependencies: { "@x/lib": "workspace:*" } }),
  );
  put("packages/lib/package.json", JSON.stringify({ name: "@x/lib", dependencies: sharedDeps }));
  put("packages/lib/src/index.ts", sharedSrc);
  put("packages/ui/package.json", JSON.stringify({ name: "@x/ui" }));
  put("packages/ui/src/a.tsx", 'import { h } from "preact";\n');
  return root;
}
const ONE = "packages:\n  react-native@0.88.2(react@19.3.0):\n";

test("check-workspace: clean workspace passes; unused packages/ui may use preact", () => {
  const root = workspace(ONE, "export const a = 1; // document.title in a comment\n");
  assert.deepEqual(checkWorkspace(root, join(root, "apps/m")), []);
});

test("check-workspace: two react-native versions or no lockfile fail", () => {
  const root = workspace(`${ONE}  react-native@0.87.0(react@19.3.0):\n`, "export {};\n");
  assert.match(
    checkWorkspace(root, join(root, "apps/m"))[0],
    /exactly one react-native.*0\.87\.0, 0\.88\.2/,
  );
  const none = workspace("packages: {}\n", "export {};\n");
  assert.match(checkWorkspace(none, join(none, "apps/m"))[0], /found none/);
});

test("check-workspace: shared code importing react/preact or using the DOM fails", () => {
  for (const src of [
    'import { useState } from "react";\n',
    'export { h } from "preact/compat";\n',
    'const r = require("react-dom/client");\n',
    "export const t = document.title;\n",
    "export const w = window.innerWidth;\n",
  ]) {
    const root = workspace(ONE, src);
    assert.equal(checkWorkspace(root, join(root, "apps/m")).length, 1, src);
  }
  const root = workspace(ONE, "export {};\n", { preact: "11.2.0" });
  assert.match(checkWorkspace(root, join(root, "apps/m"))[0], /depends on preact/);
});
