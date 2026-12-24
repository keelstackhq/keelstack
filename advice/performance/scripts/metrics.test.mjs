import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync, mkdirSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { parseArgs, gzipSize, byteSize, median } from "./metrics.mjs";

const cli = fileURLToPath(new URL("./metrics.mjs", import.meta.url));
const run = (...a) => spawnSync(process.execPath, [cli, ...a], { encoding: "utf8" });
const gz = (s) => gzipSync(s, { level: 9 }).length;

function fixture(t) {
  const d = mkdtempSync(join(tmpdir(), "metrics-"));
  t.after(() => rmSync(d, { recursive: true, force: true }));
  mkdirSync(join(d, "a", "sub"), { recursive: true });
  writeFileSync(join(d, "a", "x.js"), "x".repeat(100));
  writeFileSync(join(d, "a", "sub", "y.mjs"), "y".repeat(50));
  writeFileSync(join(d, "a", "sub", "z.css"), "z{}");
  writeFileSync(join(d, "a", "n.txt"), "ignored");
  return d;
}

test("gzipSize and byteSize", (t) => {
  const d = fixture(t);
  assert.equal(gzipSize(join(d, "a", "x.js")), gz("x".repeat(100)));
  assert.equal(gzipSize(join(d, "a")), gz("x".repeat(100)) + gz("y".repeat(50)) + gz("z{}"));
  assert.equal(byteSize(join(d, "a", "x.js")), 100);
  assert.equal(byteSize(join(d, "a")), 160);
});

test("median and parseArgs", () => {
  assert.equal(median([3, 1, 2]), 2);
  assert.equal(median([4, 1, 2, 3]), 2.5);
  const o = parseArgs(["--gzip", "a=p=q", "--time", "b=node -v", "--runs", "3", "--out", "o"]);
  assert.deepEqual(o, {
    out: "o",
    runs: 3,
    measures: [
      { kind: "gzip", name: "a", value: "p=q" },
      { kind: "time", name: "b", value: "node -v" },
    ],
  });
  assert.equal(parseArgs(["--bytes", "a=p"]).runs, 10);
});

test("cli writes sorted json to stdout, times a command", (t) => {
  const d = fixture(t);
  const r = run("--time", `t_ms=${process.execPath} -e 0`, "--bytes", `b=${d}/a`, "--runs", "2");
  assert.equal(r.status, 0, r.stderr);
  const j = JSON.parse(r.stdout);
  assert.deepEqual(Object.keys(j), ["b", "t_ms"]);
  assert.ok(j.t_ms > 0);
  assert.equal(j.t_ms, Math.round(j.t_ms * 10) / 10);
});

test("cli merges into --out, new keys win", (t) => {
  const d = fixture(t);
  const out = join(d, "m.json");
  writeFileSync(out, '{"z":1,"b":2}');
  const r = run("--out", out, "--bytes", `b=${d}/a`);
  assert.equal(r.status, 0, r.stderr);
  assert.equal(readFileSync(out, "utf8"), JSON.stringify({ b: 160, z: 1 }, null, 2) + "\n");
});

test("errors exit 2 and write nothing", (t) => {
  const d = fixture(t);
  const out = join(d, "m.json");
  const ok = `b=${d}/a`;
  const cases = [
    [],
    ["--bytes", ok, "--bytes", `c=${d}/missing`],
    ["--gzip", `c=${d}/missing`],
    ["--bytes", "noequals"],
    ["--bytes", "c="],
    ["--bytes", `Bad=${d}/a`],
    ["--bytes", ok, "--gzip", ok],
    ["--nope", "x"],
    ["--bytes"],
    ["--bytes", ok, "--runs", "0"],
    ["--time", `c=${process.execPath} -e process.exit(1)`],
    ["--time", `c=${d}/missing`],
    ["--time", "c=   "],
  ];
  for (const c of cases) {
    const r = run("--out", out, ...c);
    assert.equal(r.status, 2, `${c.join(" ")}: ${r.stderr}`);
    assert.ok(r.stderr.length > 0);
    assert.equal(existsSync(out), false);
  }
  writeFileSync(out, "not json");
  assert.equal(run("--out", out, "--bytes", ok).status, 2);
  assert.equal(readFileSync(out, "utf8"), "not json");
});
