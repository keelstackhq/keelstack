#!/usr/bin/env node
// Cheap, deterministic guards for a workspace that holds an Expo app (no network, no install):
// 1. pnpm-lock.yaml resolves exactly one react-native version (two copies break the native build).
// 2. Shared packages this app depends on (workspace:*) use no react/preact/DOM APIs. The web apps
//    alias react to preact/compat, the mobile app runs real React, so shared code stays framework-free.
// Usage: node scripts/check-workspace.mjs   (cwd anywhere; the app is this script's parent dir)
import { readFileSync, readdirSync, existsSync, statSync, realpathSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SOURCE = /\.(?:[cm]?[jt]s|[jt]sx)$/;
const TEST = /\.(?:test|spec)\./;
const FORBIDDEN_MODULE =
  /^(?:react|react-dom|preact|react-native-web|@preact\/[^/]+|@cascivo\/react)(?:\/.*)?$/;
const DOM_API =
  /\b(?:document|window|localStorage|sessionStorage|navigator)\s*\.|\b(?:HTMLElement|HTMLInputElement|customElements)\b/;
const SPECIFIER = /(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*)["']([^"']+)["']/g;

/** Distinct react-native versions in the lockfile text (package keys `react-native@<v>`). */
export function reactNativeVersions(lockText) {
  const found = new Set();
  for (const line of lockText.split("\n")) {
    const m = /^ {2}'?react-native@(\d[^('\s:]*)/.exec(line);
    if (m) found.add(m[1]);
  }
  return [...found].toSorted();
}

function walk(dir, out = []) {
  for (const name of readdirSync(dir).toSorted()) {
    if (name === "node_modules" || name === "dist" || name.startsWith(".")) continue;
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (SOURCE.test(name) && !TEST.test(name)) out.push(p);
  }
  return out;
}

const stripComments = (s) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:])\/\/.*$/gm, "$1");

const readJson = (p) => JSON.parse(readFileSync(p, "utf8"));

/** Workspace packages (name -> dir) under packages/*. */
function sharedPackages(root) {
  const base = join(root, "packages");
  const map = new Map();
  if (!existsSync(base)) return map;
  for (const d of readdirSync(base).toSorted()) {
    const pj = join(base, d, "package.json");
    if (existsSync(pj)) map.set(readJson(pj).name, join(base, d));
  }
  return map;
}

/** Problems found for the app at `appDir` in the workspace at `root` (empty = ok). */
export function checkWorkspace(root, appDir) {
  const problems = [];
  const lock = join(root, "pnpm-lock.yaml");
  if (!existsSync(lock)) problems.push("pnpm-lock.yaml missing: run `pnpm install`");
  else {
    const versions = reactNativeVersions(readFileSync(lock, "utf8"));
    if (versions.length !== 1)
      problems.push(
        `expected exactly one react-native version, found ${versions.length ? versions.join(", ") : "none"}`,
      );
  }
  const shared = sharedPackages(root);
  const seen = new Set();
  const queue = [readJson(join(appDir, "package.json"))];
  while (queue.length) {
    const pkg = queue.shift();
    const deps = { ...pkg.dependencies, ...pkg.devDependencies };
    for (const [name, range] of Object.entries(deps)) {
      if (!String(range).startsWith("workspace:") || seen.has(name)) continue;
      seen.add(name);
      const dir = shared.get(name);
      if (!dir) continue;
      const sub = readJson(join(dir, "package.json"));
      for (const dep of Object.keys({ ...sub.dependencies, ...sub.peerDependencies }))
        if (FORBIDDEN_MODULE.test(dep)) problems.push(`${name}: package.json depends on ${dep}`);
      for (const file of walk(dir)) {
        const text = stripComments(readFileSync(file, "utf8"));
        const rel = file.slice(root.length + 1);
        for (const m of text.matchAll(SPECIFIER))
          if (FORBIDDEN_MODULE.test(m[1])) problems.push(`${rel}: imports ${m[1]}`);
        if (DOM_API.test(text)) problems.push(`${rel}: uses a DOM API`);
      }
      queue.push(sub);
    }
  }
  return problems;
}

const entry = process.argv[1];
if (entry && realpathSync(entry) === realpathSync(fileURLToPath(import.meta.url))) {
  const appDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const problems = checkWorkspace(resolve(appDir, "../.."), appDir);
  for (const p of problems) console.error(`check-workspace: ${p}`);
  process.exit(problems.length ? 1 : 0);
}
