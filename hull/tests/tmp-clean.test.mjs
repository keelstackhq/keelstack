import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const FIXTURE = fileURLToPath(new URL("./fixtures/tmp-clean-child.mjs", import.meta.url));

test("a test file that uses the temp helpers leaves TMPDIR empty", () => {
  // This test owns its scratch dir directly; it cannot use the helper it checks.
  const tmp = mkdtempSync(join(tmpdir(), "hull-tmp-clean-"));
  try {
    const env = { ...process.env, TMPDIR: tmp };
    delete env.NODE_TEST_CONTEXT; // else the child is not a fresh test runner
    const r = spawnSync(process.execPath, ["--test", FIXTURE], {
      env,
      encoding: "utf8",
    });
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.deepEqual(readdirSync(tmp), []);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
});
