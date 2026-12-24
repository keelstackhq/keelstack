import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { loadTemplate } from "../scripts/lib/manifest.mjs";
import { REAL_TEMPLATE, renderCombo } from "./helpers.mjs";

const SCRIPT = join(REAL_TEMPLATE, "pieces/coordination/files/scripts/coordination.mjs");
const { planLabels, parseRemote, validateLabels } = await import(SCRIPT);

const run = (dir, ...args) =>
  spawnSync("node", ["scripts/coordination.mjs", ...args], { cwd: dir, encoding: "utf8" });
const render = () => renderCombo(["base", "coordination"], { owner: "ada" });
const edit = (dir, rel, fn) => {
  const p = join(dir, rel);
  writeFileSync(p, fn(readFileSync(p, "utf8")));
};

test("manifest: coordination is root-level and requires base", async () => {
  const piece = (await loadTemplate(REAL_TEMPLATE)).pieces.get("coordination");
  assert.equal(piece.target, undefined);
  assert.deepEqual(piece.requires, ["base"]);
});

test("render: files, owner var, ownership classes", async () => {
  const { dir, result } = await render();
  const cls = Object.fromEntries(result.changes.map((c) => [c.path, c.class]));
  for (const p of [
    "COORDINATION.md",
    ".github/ISSUE_TEMPLATE/work-package.yml",
    ".github/ISSUE_TEMPLATE/follow-up.yml",
    ".github/ISSUE_TEMPLATE/config.yml",
    "docs/agents/coordination.md",
    "scripts/coordination.mjs",
    "scripts/claims.mjs",
  ])
    assert.equal(cls[p], "owned", p);
  assert.equal(cls[".github/labels.json"], "seed");
  assert.equal(cls["docs/coordination/project.md"], "seed");
  assert.equal(cls["docs/coordination/areas.json"], "seed");
  const labels = readFileSync(join(dir, ".github/labels.json"), "utf8");
  assert.match(labels, /"needs:ada"/);
  assert.match(readFileSync(join(dir, "COORDINATION.md"), "utf8"), /needs:ada/);
  for (const f of ["COORDINATION.md", ".github/labels.json"])
    assert.ok(!readFileSync(join(dir, f), "utf8").includes("{{"), f);
  assert.match(readFileSync(join(dir, "AGENTS.md"), "utf8"), /COORDINATION\.md \(coordination\)/);
});

test("check: a rendered tree passes", async () => {
  const { dir } = await render();
  const r = run(dir, "check");
  assert.equal(r.status, 0, r.stderr);
});

test("check: missing marker, section, heading, label, bad color, duplicate fail", async () => {
  const { dir } = await render();
  const cases = [
    ["COORDINATION.md", (t) => t.replace("coordination: 1", "x"), /coordination: 1/],
    ["COORDINATION.md", (t) => t.replace(/^## 3\..*$/m, "## three"), /section ## 3\./],
    ["COORDINATION.md", (t) => t.replace(/^## 9\..*$/m, "## nine"), /section ## 9\./],
    ["docs/coordination/areas.json", () => "{", /areas\.json: not valid JSON/],
    ["docs/coordination/areas.json", () => "null", /areas\.json: must be an object/],
    ["docs/coordination/areas.json", () => '{"integration":"dev"}', /`integration` must be/],
    ["docs/coordination/areas.json", () => '{"areas":[{"paths":["a"]}]}', /needs an agent/],
    ["docs/coordination/areas.json", () => '{"areas":[{"agent":"x"}]}', /'x' needs paths/],
    [
      "docs/coordination/areas.json",
      () => '{"areas":[{"agent":"x","paths":["ops/*.sh"]}]}',
      /'x': .*ops\/\*\.sh/,
    ],
    ["docs/coordination/project.md", (t) => t.replace("## Gates", "## Other"), /heading.*Gates/],
    [
      ".github/labels.json",
      (t) => t.replace(/\{[^{}]*"review:codex"[^{}]*\},?/, ""),
      /review:codex/,
    ],
    [".github/labels.json", (t) => t.replace('"bfdadc"', '"zzz"'), /color/],
    [".github/labels.json", (t) => t.replace('"status:done"', '"status:ready"'), /duplicate/],
    [
      ".github/labels.json",
      (t) => t.replace('"verdict:approve"', '"verdict:ok"'),
      /verdict:approve/,
    ],
  ];
  for (const [file, fn, re] of cases) {
    const copy = (await render()).dir;
    edit(copy, file, fn);
    const r = run(copy, "check");
    assert.equal(r.status, 1, `${file} ${re}`);
    assert.match(r.stderr, re);
  }
  assert.equal(run(dir, "check", "--root", dir).status, 0);
});

test("labels --dry-run --offline plans a create for every label", async () => {
  const { dir } = await render();
  const total = JSON.parse(readFileSync(join(dir, ".github/labels.json"), "utf8")).labels.length;
  const r = run(dir, "labels", "--dry-run", "--offline", "--repo", "a/b");
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout.split("\n").filter((l) => l.startsWith("create ")).length, total);
  assert.ok(!existsSync(join(dir, "a")));
});

test("planLabels: same -> nothing, changed color -> patch, missing -> create, never delete", () => {
  const want = [
    { name: "a", color: "ffffff", description: "d" },
    { name: "b", color: "000000", description: "d" },
    { name: "c", color: "111111", description: "d" },
  ];
  const have = [
    { name: "a", color: "FFFFFF", description: "d" },
    { name: "b", color: "ffffff", description: "d" },
    { name: "extra", color: "ffffff", description: "" },
  ];
  const plan = planLabels(want, have);
  assert.deepEqual(
    plan.map((p) => [p.action, p.label.name]),
    [
      ["patch", "b"],
      ["create", "c"],
    ],
  );
});

test("parseRemote: https and ssh github remotes", () => {
  assert.equal(parseRemote("https://github.com/o/r.git"), "o/r");
  assert.equal(parseRemote("git@github.com:o/r.git"), "o/r");
  assert.equal(parseRemote("ssh://git@github.com/o/r"), "o/r");
  assert.equal(parseRemote("https://example.com/o/r"), null);
});

test("validateLabels: reports every problem", () => {
  const errs = validateLabels({ labels: [{ name: "type:wp", color: "nope" }] });
  assert.ok(errs.some((e) => /color/.test(e)));
  assert.ok(errs.some((e) => /status:triage/.test(e)));
});
