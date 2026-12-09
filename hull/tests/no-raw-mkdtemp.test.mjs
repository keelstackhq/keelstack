import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const HULL = fileURLToPath(new URL("..", import.meta.url));

// Files that may call mkdtemp directly, each with the reason it cleans up after itself.
const ALLOWED = new Map([
  ["tests/helpers.mjs", "the helper itself"],
  ["tests/no-raw-mkdtemp.test.mjs", "names mkdtemp in this check"],
  ["tests/tmp-clean.test.mjs", "owns the scratch dir that checks the helpers"],
  ["scripts/lib/actions.mjs", "removes its dirs in finally / on exit"],
  ["scripts/render.mjs", "stage dir is renamed into place or removed on error"],
  ["scripts/circleci-check.mjs", "CLI script, not a test; output dirs are the tool's product"],
]);

function walk(dir) {
  const out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    if (e.name === "node_modules") continue;
    const p = join(dir, e.name);
    if (e.isDirectory()) out.push(...walk(p));
    else if (e.name.endsWith(".mjs")) out.push(p);
  }
  return out;
}

test("no mkdtemp outside helpers.mjs", () => {
  const offenders = [];
  for (const root of ["tests", "scripts"]) {
    for (const f of walk(join(HULL, root))) {
      const rel = relative(HULL, f);
      if (ALLOWED.has(rel)) continue;
      const n = readFileSync(f, "utf8")
        .split("\n")
        .filter((l) => l.includes("mkdtemp")).length;
      if (n) offenders.push(`${rel} (${n} lines)`);
    }
  }
  assert.deepEqual(offenders, [], `use mkTmp from tests/helpers.mjs:\n${offenders.join("\n")}`);
});
