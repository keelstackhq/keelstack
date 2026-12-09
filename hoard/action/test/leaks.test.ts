import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "vitest";

// The helper-using suites that create temp dirs must remove them all.
const suites = ["release-complete", "verify-build-shas", "vp", "write-checksums", "exit"];

test("test suites leave no temp dir behind", () => {
  const tmp = mkdtempSync(join(tmpdir(), "hoard-leakcheck-"));
  try {
    const env: NodeJS.ProcessEnv = { ...process.env, TMPDIR: tmp };
    env.NODE_DISABLE_COMPILE_CACHE = "1"; // node writes its own cache under TMPDIR
    delete env.VITEST;
    delete env.VITEST_WORKER_ID;
    delete env.VITEST_POOL_ID;
    const r = spawnSync(
      "pnpm",
      ["exec", "vitest", "run", ...suites.map((s) => `test/${s}.test.ts`)],
      {
        cwd: join(import.meta.dirname, ".."),
        env,
        encoding: "utf8",
      },
    );
    expect(r.status, r.stdout + r.stderr).toBe(0);
    expect(readdirSync(tmp)).toEqual([]);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}, 120_000);
