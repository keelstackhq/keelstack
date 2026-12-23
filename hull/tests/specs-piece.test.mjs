import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { loadTemplate } from "../scripts/lib/manifest.mjs";
import { REAL_TEMPLATE, mkTmp, renderCombo } from "./helpers.mjs";

const SCRIPT = join(REAL_TEMPLATE, "pieces/specs/files/scripts/spec-parity.mjs");
const { parseToml, parseFrontmatter, readJunit } = await import(SCRIPT);

const put = (dir, rel, text) => {
  mkdirSync(dirname(join(dir, rel)), { recursive: true });
  writeFileSync(join(dir, rel), text);
};
const run = (dir, ...args) =>
  spawnSync("node", [SCRIPT, ...args, "--root", dir], { encoding: "utf8" });

const spec = (id, status, extra = "") =>
  `---\nspec: 1\nid: ${id}\ntitle: T ${id}\nstatus:\n${Object.entries(status)
    .map(([p, s]) => `  ${p}: ${s}`)
    .join("\n")}\n${extra}---\n\n### ${id}.AC1 first\n\n### ${id}.AC2 second\n`;
const junit = (cases) =>
  `<testsuites><testsuite>${cases
    .map(([name, bad]) =>
      bad
        ? `<testcase name="${name}"><failure message="x"/></testcase>`
        : `<testcase name="${name}"/>`,
    )
    .join("")}</testsuite></testsuites>`;

/** A repo with platforms web and mobile, one feature `billing`. */
function repo({ status = { web: "done", mobile: "planned" }, web = null, extra = "", toml } = {}) {
  const dir = mkTmp("hull-specs-");
  put(
    dir,
    "specs/parity.toml",
    toml ??
      `spec = 1\n[platforms.web]\nreports = ["r/web.xml"]\n[platforms.mobile]\nreports = ["r/mobile.xml"]\n`,
  );
  put(dir, "specs/features/billing.md", spec("billing", status, extra));
  if (web) put(dir, "r/web.xml", web);
  return dir;
}
const both = junit([["[billing.AC1] a"], ["[billing.AC2] b"]]);

test("manifest: specs piece is root-level, requires base, owns the script", async () => {
  const piece = (await loadTemplate(REAL_TEMPLATE)).pieces.get("specs");
  assert.equal(piece.target, undefined);
  assert.deepEqual(piece.requires, ["base"]);
});

test("check: done with a passing tagged test per AC passes", () => {
  const r = run(repo({ web: both }), "check");
  assert.equal(r.status, 0, r.stderr);
});

test("check: done without a test for an AC fails", () => {
  const r = run(repo({ web: junit([["[billing.AC1] a"]]) }), "check");
  assert.equal(r.status, 1);
  assert.match(r.stderr, /billing.AC2 has no passing test/);
});

test("check: a failing or skipped tagged test is not evidence", () => {
  const failing = run(
    repo({ web: junit([["[billing.AC1] a"], ["[billing.AC2] b", true]]) }),
    "check",
  );
  assert.equal(failing.status, 1);
  assert.match(failing.stderr, /billing.AC2 has no passing test|fails/);
  const skipped = run(
    repo({
      web: `<testsuite><testcase name="[billing.AC1] a"/><testcase name="[billing.AC2] b"><skipped/></testcase></testsuite>`,
    }),
    "check",
  );
  assert.equal(skipped.status, 1);
});

test("check: a passing and a failing test for one AC fails", () => {
  const r = run(
    repo({ web: junit([["[billing.AC1] a"], ["[billing.AC1] a2", true], ["[billing.AC2] b"]]) }),
    "check",
  );
  assert.equal(r.status, 1);
  assert.match(r.stderr, /a test for billing.AC1 fails/);
});

test("check: n/a needs a reason, a reason needs n/a", () => {
  const noReason = run(repo({ status: { web: "planned", mobile: "n/a" } }), "check");
  assert.equal(noReason.status, 1);
  assert.match(noReason.stderr, /n\/a needs a reason/);
  const ok = run(
    repo({ status: { web: "planned", mobile: "n/a" }, extra: "reasons:\n  mobile: no screen\n" }),
    "check",
  );
  assert.equal(ok.status, 0, ok.stderr);
  const stray = run(repo({ extra: "reasons:\n  mobile: x\n", web: both }), "check");
  assert.equal(stray.status, 1);
});

test("check: a missing platform status, an unknown platform and bad keys fail", () => {
  assert.match(
    run(repo({ status: { web: "planned" } }), "check").stderr,
    /missing status for platform 'mobile'/,
  );
  assert.match(
    run(repo({ status: { web: "planned", mobile: "planned", tv: "planned" } }), "check").stderr,
    /unknown platform 'tv'/,
  );
  assert.match(run(repo({ extra: "owner: me\n" }), "check").stderr, /unknown key 'owner'/);
  assert.match(
    run(repo({ status: { web: "finished", mobile: "planned" } }), "check").stderr,
    /status 'finished'/,
  );
});

test("check: duplicate feature and AC ids, foreign AC, unknown test tag", () => {
  const dir = repo({ web: junit([["[billing.AC1] a"], ["[ghost.AC1] z"]]) });
  put(dir, "specs/features/dup.md", spec("billing", { web: "planned", mobile: "planned" }));
  const r = run(dir, "check");
  assert.equal(r.status, 1);
  assert.match(r.stderr, /duplicate id 'billing'/);
  assert.match(r.stderr, /duplicate AC id billing.AC1/);
  assert.match(r.stderr, /file name must be billing.md/);
  assert.match(r.stderr, /\[ghost.AC1\] points to an unknown AC/);
  const dir2 = repo();
  put(
    dir2,
    "specs/features/billing.md",
    spec("billing", { web: "planned", mobile: "planned" }).replace("billing.AC2", "other.AC2"),
  );
  assert.match(run(dir2, "check").stderr, /other.AC2 does not belong/);
});

test("check: missing report fails, unless --allow-missing-reports (then a warning)", () => {
  const dir = repo();
  assert.equal(run(dir, "check").status, 1);
  assert.match(run(dir, "check").stderr, /JUnit report is missing/);
  const lenient = run(dir, "check", "--allow-missing-reports");
  assert.equal(lenient.status, 0, lenient.stderr);
  assert.match(lenient.stderr, /warning: .*evidence not checked/);
  // present reports are still enforced
  put(dir, "r/web.xml", junit([["[billing.AC1] a"]]));
  assert.equal(run(dir, "check", "--allow-missing-reports").status, 1);
});

test("check: a platform with no reports configured cannot be done", () => {
  const dir = repo({ toml: `spec = 1\n[platforms.web]\n[platforms.mobile]\n` });
  const r = run(dir, "check", "--allow-missing-reports");
  assert.equal(r.status, 1);
  assert.match(r.stderr, /no reports configured/);
});

test("check: config errors exit 3, usage errors exit 2", () => {
  const dir = mkTmp("hull-specs-");
  assert.equal(run(dir, "check").status, 3);
  put(dir, "specs/parity.toml", "spec = 1\nbogus = 1\n");
  assert.equal(run(dir, "check").status, 3);
  assert.equal(run(dir, "nope").status, 2);
});

test("check --json is machine readable", () => {
  const r = run(repo({ web: junit([]) }), "check", "--json");
  const out = JSON.parse(r.stdout);
  assert.equal(out.ok, false);
  assert.ok(out.errors.length >= 2);
});

test("matrix: markdown and json with evidence counts", () => {
  const dir = repo({ web: junit([["[billing.AC1] a"]]) });
  const md = run(dir, "matrix");
  assert.equal(md.status, 0, md.stderr);
  assert.match(md.stdout, /\| feature \| web \| mobile \|/);
  assert.match(md.stdout, /\| billing: T billing \| done 1\/2 \| planned \|/);
  const js = JSON.parse(run(dir, "matrix", "--json").stdout);
  assert.deepEqual(js.platforms, ["web", "mobile"]);
  assert.equal(js.features[0].status.web.passing, 1);
});

test("drift: generated contract matching the committed one passes, a stale one fails", () => {
  const dir = repo({
    toml: `spec = 1\n[platforms.web]\n[contract]\ngenerate = "printf 'v1' > contracts/openapi.yaml"\nfiles = ["contracts/openapi.yaml"]\n`,
  });
  put(dir, "contracts/openapi.yaml", "v1");
  const ok = run(dir, "drift");
  assert.equal(ok.status, 0, ok.stderr);
  put(dir, "contracts/openapi.yaml", "stale");
  const bad = run(dir, "drift");
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /differs from generated output/);
  assert.equal(readFileSync(join(dir, "contracts/openapi.yaml"), "utf8"), "v1");
});

test("drift: generate may create the contract (never requires a hand-written one) but it must be committed", () => {
  const toml = `spec = 1\n[contract]\ngenerate = "mkdir -p c && printf x > c/a.yaml"\nfiles = ["c/a.yaml"]\n`;
  const r = run(repo({ toml }), "drift");
  assert.equal(r.status, 1);
  assert.match(r.stderr, /was not committed/);
});

test("drift: failing generate, missing file and no [contract]", () => {
  const failing = run(
    repo({ toml: `spec = 1\n[contract]\ngenerate = "exit 7"\nfiles = ["a"]\n` }),
    "drift",
  );
  assert.equal(failing.status, 1);
  assert.match(failing.stderr, /generate failed/);
  const missing = run(repo({ toml: `spec = 1\n[contract]\nfiles = ["nope.yaml"]\n` }), "drift");
  assert.equal(missing.status, 1);
  assert.equal(run(repo({ toml: `spec = 1\n` }), "drift").status, 0);
});

test("parsers: toml subset, frontmatter, junit entities and self-closing cases", () => {
  assert.deepEqual(parseToml('a = 1\n[t.u]\nk = ["x", "y"] # c\ns = "v"\n'), {
    a: 1,
    t: { u: { k: ["x", "y"], s: "v" } },
  });
  assert.throws(() => parseToml("a = 1\na = 2\n"), /duplicate key/);
  const fm = parseFrontmatter("---\nspec: 1\nstatus:\n  web: n/a\n---\nbody\n");
  assert.deepEqual(fm.data, { spec: "1", status: { web: "n/a" } });
  const tags = readJunit(
    `<testcase classname="[a.AC1] x" name="n &amp; &gt; m"/><testcase name="[a.AC2] p > q"><error/></testcase>`,
  );
  assert.deepEqual(
    [...tags],
    [
      ["a.AC1", { passed: 1, failed: 0 }],
      ["a.AC2", { passed: 0, failed: 1 }],
    ],
  );
});

test("render: piece files, seed spec passes check and shows the matrix", async () => {
  const { dir, result } = await renderCombo(["base", "preact-app:web", "expo-app:mobile", "specs"]);
  const cls = Object.fromEntries(result.changes.map((c) => [c.path, c.class]));
  assert.equal(cls["scripts/spec-parity.mjs"], "owned");
  assert.equal(cls["docs/specs.md"], "owned");
  assert.equal(cls["docs/agents/specs.md"], "owned");
  assert.equal(cls["specs/parity.toml"], "seed");
  assert.equal(cls["specs/features/example.md"], "seed");
  const check = spawnSync("node", ["scripts/spec-parity.mjs", "check"], {
    cwd: dir,
    encoding: "utf8",
  });
  assert.equal(check.status, 0, check.stderr);
  const m = spawnSync("node", ["scripts/spec-parity.mjs", "matrix"], {
    cwd: dir,
    encoding: "utf8",
  });
  assert.match(m.stdout, /\| feature \| web \| mobile \|/);
  assert.match(m.stdout, /example: .*\| planned \| planned \|/);
  const agents = readFileSync(join(dir, "AGENTS.md"), "utf8");
  assert.match(agents, /\(specs\): one spec per feature/);
  const ci = readFileSync(join(dir, ".github/workflows/ci.yml"), "utf8");
  assert.match(ci, /node scripts\/spec-parity\.mjs check --allow-missing-reports/);
  assert.match(ci, /hashFiles\('scripts\/spec-parity\.mjs'\)/);
});

test("render: without any platform piece the checker still runs", async () => {
  const { dir } = await renderCombo(["base", "specs"]);
  const r = spawnSync("node", ["scripts/spec-parity.mjs", "check"], { cwd: dir, encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stderr, /no platforms configured/);
});
