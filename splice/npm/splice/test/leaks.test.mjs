import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

test("launcher tests leave no temp dir behind", () => {
  const tmp = mkdtempSync(join(tmpdir(), "splice-leakcheck-"));
  try {
    const target = fileURLToPath(new URL("./launcher.test.mjs", import.meta.url));
    const env = { ...process.env, TMPDIR: tmp };
    delete env.NODE_TEST_CONTEXT; // else the child runner skips the run
    const r = spawnSync(process.execPath, ["--test", target], {
      env,
      encoding: "utf8",
    });
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.deepEqual(readdirSync(tmp), []);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
});
