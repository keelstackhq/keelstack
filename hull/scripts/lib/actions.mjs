// Finds `uses:` references in workflow sources (raw text, jinja included) for the SHA-pin test and
// the docs/actions.md generator.
import { mkdtempSync, rmSync } from "node:fs";
import { mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import YAML from "yaml";
import { loadCombos, comboTemplate, comboVars } from "./combos.mjs";
import { renderNew } from "../render.mjs";

export const ROOT = new URL("../../", import.meta.url).pathname;

// `uses: owner/repo[/path]@ref [# comment]`, also inside quoted JS strings and after `{% raw %}`.
const USES = /(?<![A-Za-z])uses:\s*(\S+?)(?:\s+(#[^"\n]*?))?\s*"?,?\s*$/;

/** @param {string} text @returns {{ line: number, ref: string, comment: string }[]} */
export function findUses(text) {
  const out = [];
  text.split("\n").forEach((l, i) => {
    const m = USES.exec(l);
    if (m) out.push({ line: i + 1, ref: m[1], comment: m[2] ?? "" });
  });
  return out;
}

/** @param {string} dir @returns {Promise<string[]>} absolute file paths under dir (recursive). */
export async function walk(dir) {
  const out = [];
  for (const e of await readdir(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) {
      if (e.name !== "node_modules") out.push(...(await walk(p)));
    } else out.push(p);
  }
  return out;
}

export const WORKFLOW = /(^|\/)\.github\/workflows\/[^/]+\.ya?ml(\.jinja)?$/;
export const ACTION = /(^|\/)action\.ya?ml(\.jinja)?$/;
const isUsesFile = (f) => WORKFLOW.test(f) || ACTION.test(f);

/**
 * Parse YAML and return every `uses` value (job-level reusable workflows, steps, composite action
 * steps, flow maps alike) with its line and the `# comment` after it on that line.
 * @param {string} text
 * @returns {{ line: number, ref: string, comment: string }[]}
 */
export function scanYaml(text) {
  const lc = new YAML.LineCounter();
  const doc = YAML.parseDocument(text, { lineCounter: lc });
  if (doc.errors.length) throw new Error(`invalid YAML: ${doc.errors[0].message}`);
  const out = [];
  YAML.visit(doc, {
    Pair(_, pair, path) {
      if (!YAML.isScalar(pair.key) || pair.key.value !== "uses") return;
      if (path.some((p) => YAML.isPair(p) && ["with", "env", "run"].includes(p.key?.value))) return;
      const v = pair.value;
      if (!YAML.isScalar(v)) return void out.push({ line: 0, ref: "", comment: "" });
      const end = v.range[1];
      const eol = text.indexOf("\n", end);
      const rest = text.slice(end, eol < 0 ? undefined : eol);
      out.push({
        line: lc.linePos(v.range[0]).line,
        ref: String(v.value),
        comment: /^\s+(#.*?)\s*$/.exec(rest)?.[1] ?? "",
      });
    },
  });
  return out;
}

/**
 * Workflow and action files in the source trees (plain and `.jinja`): the templates, rigging,
 * hull's inert `.github` copy and the monorepo's root `.github` (the live workflows, `../.github/`).
 */
export async function sourceFiles() {
  const files = [];
  for (const d of ["template", "template-rust", "rigging", ".github", "../.github"])
    for (const f of await walk(join(ROOT, d))) if (isUsesFile(f)) files.push(f);
  return files.sort();
}

/** Temp roots made by renderedFiles(); one exit listener removes them all. */
const ownRoots = [];

/**
 * Render every combo; returns [{ label, dir, files }] with the rendered workflow/action files.
 * With `root` the combos render under it and the caller removes it; without, a temp root is made
 * and removed when the process exits.
 * @param {import("./combos.mjs").Combo[]} [combos]
 * @param {string} [root]
 */
export async function renderedFiles(combos = loadCombos().combos, root) {
  const { vars } = loadCombos();
  const out = [];
  if (root === undefined) {
    const own = mkdtempSync(join(tmpdir(), "hull-pins-"));
    ownRoots.push(own);
    if (ownRoots.length === 1)
      process.on("exit", () => {
        for (const d of ownRoots) rmSync(d, { recursive: true, force: true });
      });
    root = own;
  }
  for (const c of combos) {
    const dir = join(await mkdtemp(join(root, "c-")), "out");
    await renderNew({
      template: join(ROOT, comboTemplate(c)),
      out: dir,
      pieces: c.pieces,
      vars: comboVars(c, vars),
    });
    const files = (await walk(dir)).filter(isUsesFile);
    out.push({ label: c.name, dir, files, combo: c });
  }
  return out;
}

/** @returns {Promise<{ file: string, line: number, ref: string, comment: string }[]>} */
export async function allUses() {
  const out = [];
  for (const f of await sourceFiles()) {
    if (f.endsWith(".jinja")) continue; // covered by the rendered combos below
    for (const u of scanYaml(await readFile(f, "utf8")))
      out.push({ file: relative(ROOT, f), ...u });
  }
  // generated ci.yml.jinja pins come from this file's YAML strings
  const tasks = join(ROOT, "scripts/lib/ci-tasks.mjs");
  for (const u of findUses(await readFile(tasks, "utf8")))
    out.push({ file: relative(ROOT, tasks), ...u });
  const root = await mkdtemp(join(tmpdir(), "hull-pins-"));
  try {
    for (const r of await renderedFiles(undefined, root))
      for (const f of r.files)
        for (const u of scanYaml(await readFile(f, "utf8")))
          out.push({ file: `rendered:${r.label}/${relative(r.dir, f)}`, ...u });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
  return out;
}

export const HOIST_EXEMPT = /^keelstackhq\/(keelstack\/)?hoist\/secrets@0{40}$/;

/**
 * Workflow/action sources (relative to the repo root) that no combo in `combos` renders from its
 * own template and piece. File-level: a source counts as covered when a combo of the same template
 * includes its piece and the rendered tree has the file (minus `.jinja`), not per jinja branch.
 * @param {import("./combos.mjs").Combo[]} combos
 * @returns {Promise<string[]>}
 */
export async function uncoveredSources(combos) {
  const root = await mkdtemp(join(tmpdir(), "hull-pins-"));
  try {
    return await uncovered(combos, root);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

async function uncovered(combos, root) {
  const rendered = await renderedFiles(combos, root);
  const covered = new Set();
  for (const f of await sourceFiles()) {
    const src = relative(ROOT, f);
    if (src.startsWith(".github/") || src.startsWith("../")) continue;
    const m = /^([^/]+)\/pieces\/([^/]+)\/files\/(.+?)(\.jinja)?$/.exec(src);
    if (!m) continue; // not a rendered piece file: reported below
    const [, tpl, piece, rel] = m;
    const hit = rendered.some(
      (r) =>
        comboTemplate(r.combo) === tpl &&
        r.combo.pieces.some((p) => p.split(":")[0] === piece) &&
        r.files.some((x) => relative(r.dir, x) === rel || relative(r.dir, x).endsWith(`/${rel}`)),
    );
    if (hit) covered.add(src);
  }
  const all = (await sourceFiles())
    .map((f) => relative(ROOT, f))
    .filter((f) => !f.startsWith(".github/") && !f.startsWith("../"));
  return all.filter((f) => !covered.has(f));
}
