#!/usr/bin/env node
// Coordination helper (hull piece `coordination`, D-035). Dependency-free.
//   labels [--dry-run] [--offline] [--repo owner/name]   sync .github/labels.json to GitHub, never deletes
//   check [--root dir]                                   COORDINATION.md, docs/coordination/{project.md,areas.json}, labels.json
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { pathsArg } from "./claims.mjs";

const PROJECT_HEADINGS = [
  "Integration branch",
  "Plan and specs",
  "Gates",
  "Shared files",
  "Migration ranges",
  "Quality bar",
  "Review pairs",
  "Maturity gate",
];
const STATUSES = ["triage", "ready", "in-progress", "review", "blocked", "done"];

/** Owner/name from a github https or ssh remote URL, else null. */
export function parseRemote(url) {
  const m =
    /^(?:https?:\/\/(?:[^@/]+@)?|ssh:\/\/git@|git@)github\.com[/:]([^/\s]+)\/([^/\s]+?)(?:\.git)?\/?$/.exec(
      String(url).trim(),
    );
  return m ? `${m[1]}/${m[2]}` : null;
}

const same = (a, b) =>
  String(a.color).toLowerCase() === String(b.color).toLowerCase() &&
  (a.description ?? "") === (b.description ?? "");

/** What to do so that `have` contains `want`: create missing, patch changed; nothing is deleted. */
export function planLabels(want, have) {
  const byName = new Map(have.map((l) => [l.name.toLowerCase(), l]));
  const plan = [];
  for (const label of want) {
    const existing = byName.get(label.name.toLowerCase());
    if (!existing) plan.push({ action: "create", label });
    else if (!same(label, existing)) plan.push({ action: "patch", label, from: existing.name });
  }
  return plan;
}

/** Every problem of a parsed labels.json, as messages. */
export function validateLabels(data) {
  const errs = [];
  const list = data && Array.isArray(data.labels) ? data.labels : null;
  if (!list) return ["labels.json: `labels` must be an array"];
  const seen = new Set();
  for (const l of list) {
    if (!l || typeof l.name !== "string" || !l.name) {
      errs.push("labels.json: every label needs a name");
      continue;
    }
    if (seen.has(l.name.toLowerCase())) errs.push(`labels.json: duplicate label '${l.name}'`);
    seen.add(l.name.toLowerCase());
    if (typeof l.color !== "string" || !/^[0-9a-fA-F]{6}$/.test(l.color))
      errs.push(`labels.json: label '${l.name}' has a bad color (need 6 hex digits)`);
  }
  const need = (name) => {
    if (!seen.has(name)) errs.push(`labels.json: missing required label '${name}'`);
  };
  need("type:wp");
  for (const s of STATUSES) need(`status:${s}`);
  for (const n of ["verdict:approve", "verdict:changes", "agent:orchestrator"]) need(n);
  const names = [...seen];
  if (!names.some((n) => n.startsWith("needs:")))
    errs.push("labels.json: missing a needs:<owner> label");
  for (const n of names) if (n.startsWith("agent:")) need(`review:${n.slice(6)}`);
  return errs;
}

/** Every problem of a parsed areas.json, as messages. claims.mjs cannot work with a broken one. */
export function validateAreas(data) {
  if (!data || typeof data !== "object" || Array.isArray(data))
    return ["areas.json: must be an object"];
  const errs = [];
  const { areas = [], integration = [] } = data;
  const texts = (list) => Array.isArray(list) && list.every((x) => typeof x === "string" && x);
  if (!texts(integration)) errs.push("areas.json: `integration` must be an array of branch names");
  if (!Array.isArray(areas)) return [...errs, "areas.json: `areas` must be an array"];
  for (const a of areas) {
    if (typeof a?.agent !== "string" || !a.agent)
      errs.push("areas.json: every area needs an agent");
    else if (!texts(a.paths) || !a.paths.length)
      errs.push(`areas.json: area of '${a.agent}' needs paths`);
    else
      try {
        a.paths.forEach((p) => pathsArg(p));
      } catch (e) {
        errs.push(`areas.json: area of '${a.agent}': ${e.message}`);
      }
  }
  return errs;
}

function checkTree(root) {
  const errs = [];
  const read = (rel) => {
    const p = join(root, rel);
    if (existsSync(p)) return readFileSync(p, "utf8");
    errs.push(`${rel}: file is missing`);
    return null;
  };
  const coord = read("COORDINATION.md");
  if (coord !== null) {
    if (!/coordination:\s*1\b/.test(coord))
      errs.push("COORDINATION.md: marker `coordination: 1` is missing");
    for (let n = 1; n <= 9; n++)
      if (!new RegExp(`^## ${n}\\.`, "m").test(coord))
        errs.push(`COORDINATION.md: section ## ${n}. is missing`);
  }
  const project = read("docs/coordination/project.md");
  if (project !== null) {
    const heads = project
      .split("\n")
      .filter((l) => /^#{1,6}\s/.test(l))
      .map((l) => l.replace(/^#+\s*/, "").trim());
    for (const h of PROJECT_HEADINGS)
      if (!heads.includes(h)) errs.push(`docs/coordination/project.md: heading '${h}' is missing`);
  }
  for (const [rel, validate] of [
    [".github/labels.json", validateLabels],
    ["docs/coordination/areas.json", validateAreas],
  ]) {
    const text = read(rel);
    if (text === null) continue;
    try {
      errs.push(...validate(JSON.parse(text)));
    } catch (e) {
      errs.push(`${rel}: not valid JSON (${e.message})`);
    }
  }
  return errs;
}

function gh(args, input) {
  const r = spawnSync("gh", args, { encoding: "utf8", input });
  if (r.error) throw new Error(`gh is not available: ${r.error.message}`);
  if (r.status !== 0)
    throw new Error(`gh ${args.slice(0, 3).join(" ")} failed: ${r.stderr.trim()}`);
  return r.stdout;
}

function listLabels(repo) {
  const all = [];
  for (let page = 1; ; page++) {
    const rows = JSON.parse(gh(["api", `repos/${repo}/labels?per_page=100&page=${page}`]));
    all.push(...rows);
    if (rows.length < 100) return all;
  }
}

function repoFromGit() {
  const r = spawnSync("git", ["remote", "get-url", "origin"], { encoding: "utf8" });
  return r.status === 0 ? parseRemote(r.stdout) : null;
}

function flags(argv) {
  const out = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--repo" || a === "--root") out[a.slice(2)] = argv[++i];
    else if (a.startsWith("--")) out[a.slice(2)] = true;
    else out._.push(a);
  }
  return out;
}

function syncLabels(f) {
  const root = resolve(f.root ?? ".");
  const data = JSON.parse(readFileSync(join(root, ".github/labels.json"), "utf8"));
  const errs = validateLabels(data);
  if (errs.length) throw new Error(errs.join("\n"));
  const repo = f.repo ?? repoFromGit();
  if (!repo) throw new Error("cannot tell the repository; pass --repo owner/name");
  const have = f.offline && f["dry-run"] ? [] : listLabels(repo);
  const plan = planLabels(data.labels, have);
  for (const { action, label, from } of plan) {
    const fields = [
      "-f",
      `name=${label.name}`,
      "-f",
      `color=${label.color}`,
      "-f",
      `description=${label.description ?? ""}`,
    ];
    console.log(`${action} ${label.name}`);
    if (f["dry-run"]) continue;
    if (action === "create") gh(["api", "-X", "POST", `repos/${repo}/labels`, ...fields]);
    else gh(["api", "-X", "PATCH", `repos/${repo}/labels/${encodeURIComponent(from)}`, ...fields]);
  }
  if (!plan.length) console.log("labels are up to date");
}

function main(argv) {
  const f = flags(argv);
  const [cmd] = f._;
  try {
    if (cmd === "check") {
      const errs = checkTree(resolve(f.root ?? "."));
      for (const e of errs) console.error(e);
      if (errs.length) return 1;
      console.log("coordination: ok");
      return 0;
    }
    if (cmd === "labels") {
      syncLabels(f);
      return 0;
    }
    console.error(
      "usage: coordination.mjs labels [--dry-run] [--offline] [--repo owner/name] | check [--root dir]",
    );
    return 2;
  } catch (e) {
    console.error(e.message);
    return 1;
  }
}

const isMain = () => {
  const entry = process.argv[1];
  if (!entry) return false;
  try {
    return realpathSync(entry) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
};
if (isMain()) process.exitCode = main(process.argv.slice(2));
