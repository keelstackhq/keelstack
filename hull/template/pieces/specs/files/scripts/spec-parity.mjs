#!/usr/bin/env node
// Spec-driven feature parity (docs/specs.md, spec format 1). Dependency-free, no network.
//   node scripts/spec-parity.mjs check  [--allow-missing-reports] [--json] [--root <dir>]
//   node scripts/spec-parity.mjs matrix [--json] [--root <dir>]
//   node scripts/spec-parity.mjs drift  [--json] [--root <dir>]
// Exit codes (D-020): 0 ok, 1 check failed, 2 usage, 3 config or I/O error.
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export const SPEC_VERSION = 1;
const STATUSES = ["planned", "done", "n/a"];
const FRONTMATTER_KEYS = ["spec", "id", "title", "status", "reasons"];
const ID_RE = /^[a-z][a-z0-9-]*$/;
const TAG_RE = /\[([a-z][a-z0-9-]*\.AC\d+)\]/g;
const AC_HEADING_RE = /^#{2,4}\s+([a-z][a-z0-9-]*\.AC\d+)\b/gm;

export class ConfigError extends Error {}

const unquote = (s) => {
  const t = s.trim();
  return /^(".*"|'.*')$/.test(t) ? t.slice(1, -1) : t;
};

/** Minimal TOML: [a.b] tables, `key = "str" | ["a", "b"] | int | bool`, # comments. */
export function parseToml(text) {
  const root = {};
  let cur = root;
  text.split("\n").forEach((raw, i) => {
    const line = raw.replace(/^\s+|\s+$/g, "");
    if (!line || line.startsWith("#")) return;
    const fail = (m) => {
      throw new ConfigError(`parity.toml:${i + 1}: ${m}`);
    };
    const table = /^\[([A-Za-z0-9_.-]+)\]$/.exec(line);
    if (table) {
      cur = root;
      for (const k of table[1].split(".")) {
        if (typeof cur[k] !== "undefined" && (typeof cur[k] !== "object" || Array.isArray(cur[k])))
          fail(`'${k}' is not a table`);
        cur = cur[k] ??= {};
      }
      return;
    }
    const kv = /^([A-Za-z0-9_-]+)\s*=\s*(.+)$/.exec(line);
    if (!kv) fail(`cannot parse '${line}'`);
    const [, key, rawVal] = kv;
    const val = rawVal.replace(/\s+#[^"']*$/, "").trim();
    if (key in cur) fail(`duplicate key '${key}'`);
    if (/^-?\d+$/.test(val)) cur[key] = Number(val);
    else if (val === "true" || val === "false") cur[key] = val === "true";
    else if (/^".*"$/.test(val)) cur[key] = val.slice(1, -1);
    else if (/^\[.*\]$/.test(val)) {
      const inner = val.slice(1, -1).trim();
      const items = inner === "" ? [] : inner.split(/"\s*,\s*"/);
      cur[key] = items.map((s) => s.replace(/^\s*"|"\s*$/g, ""));
      if (inner !== "" && !/^".*"$/.test(inner)) fail("arrays hold double-quoted strings");
    } else fail(`unsupported value '${val}'`);
  });
  return root;
}

const only = (obj, allowed, where) => {
  for (const k of Object.keys(obj))
    if (!allowed.includes(k)) throw new ConfigError(`${where}: unknown key '${k}'`);
};
const list = (v) => (v === undefined ? [] : Array.isArray(v) ? v : [v]);

/** Read and validate specs/parity.toml. */
export function loadConfig(root) {
  const file = join(root, "specs", "parity.toml");
  if (!existsSync(file)) throw new ConfigError("specs/parity.toml not found");
  const toml = parseToml(readFileSync(file, "utf8"));
  only(toml, ["spec", "platforms", "contract"], "parity.toml");
  if (toml.spec !== SPEC_VERSION)
    throw new ConfigError(`parity.toml: spec must be ${SPEC_VERSION}, got ${toml.spec}`);
  const platforms = {};
  for (const [name, p] of Object.entries(toml.platforms ?? {})) {
    if (!ID_RE.test(name)) throw new ConfigError(`parity.toml: bad platform name '${name}'`);
    only(p, ["reports"], `platforms.${name}`);
    platforms[name] = { reports: list(p.reports) };
  }
  let contract = null;
  if (toml.contract) {
    only(toml.contract, ["generate", "files"], "contract");
    contract = { generate: toml.contract.generate ?? null, files: list(toml.contract.files) };
    if (contract.files.length === 0) throw new ConfigError("contract.files must list paths");
  }
  return { platforms, contract };
}

/** Parse `---` frontmatter: scalars, and one level of `key:` followed by indented `k: v` lines. */
export function parseFrontmatter(text) {
  const m = /^---\n([\s\S]*?)\n---\n?([\s\S]*)$/.exec(text.replace(/\r\n/g, "\n"));
  if (!m) throw new Error("missing --- frontmatter");
  const data = {};
  let map = null;
  for (const raw of m[1].split("\n")) {
    if (!raw.trim() || raw.trim().startsWith("#")) continue;
    const nested = /^\s+([A-Za-z0-9_-]+)\s*:\s*(.*)$/.exec(raw);
    if (nested && map) {
      if (nested[1] in map) throw new Error(`duplicate key '${nested[1]}'`);
      map[nested[1]] = unquote(nested[2]);
      continue;
    }
    const top = /^([A-Za-z0-9_-]+)\s*:\s*(.*)$/.exec(raw);
    if (!top) throw new Error(`cannot parse '${raw.trim()}'`);
    if (top[1] in data) throw new Error(`duplicate key '${top[1]}'`);
    if (top[2].trim() === "") data[top[1]] = map = {};
    else {
      data[top[1]] = unquote(top[2]);
      map = null;
    }
  }
  return { data, body: m[2] };
}

const decode = (s) =>
  s
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, "&");

/**
 * Per AC tag found in JUnit XML testcase names: `{ passed, failed }` counts. A testcase passes when
 * it has no failure, error or skipped child. Tags are `[<feature>.AC<n>]` in name or classname.
 */
export function readJunit(xml) {
  const tags = new Map();
  const open = /<testcase\b((?:[^>"']|"[^"]*"|'[^']*')*?)(\/?)>/g;
  let m;
  while ((m = open.exec(xml))) {
    const attrs = m[1];
    const name = /\bname\s*=\s*(?:"([^"]*)"|'([^']*)')/.exec(attrs);
    const cls = /\bclassname\s*=\s*(?:"([^"]*)"|'([^']*)')/.exec(attrs);
    const label = decode(`${name?.[1] ?? name?.[2] ?? ""} ${cls?.[1] ?? cls?.[2] ?? ""}`);
    let inner = "";
    if (m[2] !== "/") {
      const end = xml.indexOf("</testcase>", open.lastIndex);
      inner = end < 0 ? "" : xml.slice(open.lastIndex, end);
    }
    const bad = /<(failure|error)\b/.test(inner);
    const skipped = /<skipped\b/.test(inner);
    for (const t of new Set([...label.matchAll(TAG_RE)].map((x) => x[1]))) {
      const c = tags.get(t) ?? { passed: 0, failed: 0 };
      if (bad) c.failed++;
      else if (!skipped) c.passed++;
      tags.set(t, c);
    }
  }
  return tags;
}

/** All features under specs/features with their structural errors. */
export function loadFeatures(root, platformNames) {
  const dir = join(root, "specs", "features");
  const errors = [];
  const features = [];
  const ids = new Map();
  const acIds = new Map();
  const files = existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".md")) : [];
  for (const f of files.sort()) {
    const at = `specs/features/${f}`;
    const err = (msg) => errors.push(`${at}: ${msg}`);
    let parsed;
    try {
      parsed = parseFrontmatter(readFileSync(join(dir, f), "utf8"));
    } catch (e) {
      err(e.message);
      continue;
    }
    const { data, body } = parsed;
    for (const k of Object.keys(data)) if (!FRONTMATTER_KEYS.includes(k)) err(`unknown key '${k}'`);
    if (data.spec !== String(SPEC_VERSION)) err(`spec must be ${SPEC_VERSION}`);
    const id = data.id;
    if (!id || !ID_RE.test(id)) err(`id must match ${ID_RE}`);
    else {
      if (f !== `${id}.md`) err(`file name must be ${id}.md`);
      if (ids.has(id)) err(`duplicate id '${id}' (also ${ids.get(id)})`);
      ids.set(id, at);
    }
    if (!data.title) err("title is required");
    const status = typeof data.status === "object" ? data.status : {};
    const reasons = typeof data.reasons === "object" ? data.reasons : {};
    if (typeof data.status !== "object") err("status must be a map of platform to status");
    for (const [p, s] of Object.entries(status)) {
      if (!platformNames.includes(p)) err(`status for unknown platform '${p}'`);
      else if (!STATUSES.includes(s))
        err(`${p}: status '${s}' is not one of ${STATUSES.join(", ")}`);
      else if (s === "n/a" && !reasons[p]) err(`${p}: n/a needs a reason in reasons.${p}`);
      else if (s !== "n/a" && reasons[p]) err(`${p}: reasons only apply to n/a`);
    }
    for (const p of platformNames) if (!(p in status)) err(`missing status for platform '${p}'`);
    for (const p of Object.keys(reasons))
      if (!(p in status)) err(`reason for unknown platform '${p}'`);
    const acs = [...body.matchAll(AC_HEADING_RE)].map((x) => x[1]);
    if (acs.length === 0)
      err(`no acceptance criteria (headings like '### ${id ?? "id"}.AC1 title')`);
    for (const ac of acs) {
      if (id && !ac.startsWith(`${id}.AC`)) err(`${ac} does not belong to feature '${id}'`);
      if (acIds.has(ac)) err(`duplicate AC id ${ac} (also ${acIds.get(ac)})`);
      acIds.set(ac, at);
    }
    features.push({ id: id ?? f, title: data.title ?? "", status, reasons, acs, file: at });
  }
  return { features, errors, acIds };
}

function readReports(root, config, errors) {
  const byPlatform = {};
  for (const [p, { reports }] of Object.entries(config.platforms)) {
    const found = reports.filter((r) => existsSync(join(root, r)));
    if (found.length === 0) {
      byPlatform[p] = { found: false, configured: reports.length > 0, tags: new Map() };
      continue;
    }
    const tags = new Map();
    for (const r of found)
      for (const [t, c] of readJunit(readFileSync(join(root, r), "utf8"))) {
        const old = tags.get(t) ?? { passed: 0, failed: 0 };
        tags.set(t, { passed: old.passed + c.passed, failed: old.failed + c.failed });
      }
    byPlatform[p] = { found: true, configured: true, tags };
  }
  return byPlatform;
}

/** Structural and evidence checks. Returns `{ ok, errors, warnings, features, evidence }`. */
export function check(root, { allowMissingReports = false } = {}) {
  const config = loadConfig(root);
  const names = Object.keys(config.platforms);
  const { features, errors, acIds } = loadFeatures(root, names);
  const warnings = [];
  if (names.length === 0) warnings.push("no platforms configured in specs/parity.toml");
  const evidence = readReports(root, config, errors);
  for (const [p, ev] of Object.entries(evidence))
    for (const tag of ev.tags.keys())
      if (!acIds.has(tag)) errors.push(`${p}: test tagged [${tag}] points to an unknown AC`);
  for (const f of features)
    for (const [p, s] of Object.entries(f.status)) {
      if (s !== "done" || !evidence[p]) continue;
      const ev = evidence[p];
      if (!ev.found) {
        const msg = `${f.id}: done on ${p} but ${ev.configured ? "its JUnit report is missing (run the tests first)" : "no reports configured"}`;
        if (allowMissingReports && ev.configured) warnings.push(`${msg}; evidence not checked`);
        else errors.push(msg);
        continue;
      }
      for (const ac of f.acs) {
        const c = ev.tags.get(ac);
        if (!c || c.passed === 0)
          errors.push(`${f.id}: done on ${p} but ${ac} has no passing test`);
        else if (c.failed > 0) errors.push(`${f.id}: done on ${p} but a test for ${ac} fails`);
      }
    }
  return { ok: errors.length === 0, errors, warnings, features, evidence, platforms: names };
}

/** Features x platforms as JSON data and a Markdown table. */
export function matrix(root) {
  const config = loadConfig(root);
  const names = Object.keys(config.platforms);
  const { features, errors } = loadFeatures(root, names);
  const evidence = readReports(root, config, []);
  const rows = features.map((f) => ({
    id: f.id,
    title: f.title,
    status: Object.fromEntries(
      names.map((p) => {
        const s = f.status[p] ?? "missing";
        const ev = evidence[p];
        const cell = { status: s };
        if (s === "n/a") cell.reason = f.reasons[p];
        if (s === "done" && ev?.found)
          cell.passing = f.acs.filter((a) => (ev.tags.get(a)?.passed ?? 0) > 0).length;
        if (s === "done") cell.acs = f.acs.length;
        return [p, cell];
      }),
    ),
  }));
  const cellText = (c) =>
    c.status === "done" && c.passing !== undefined
      ? `done ${c.passing}/${c.acs}`
      : c.status === "n/a"
        ? `n/a (${c.reason})`
        : c.status;
  const md = [
    `| feature | ${names.join(" | ")} |`,
    `| --- | ${names.map(() => "---").join(" | ")} |`,
    ...rows.map(
      (r) => `| ${r.id}: ${r.title} | ${names.map((p) => cellText(r.status[p])).join(" | ")} |`,
    ),
  ].join("\n");
  return { platforms: names, rows, markdown: md, errors };
}

/** Run `contract.generate` and fail when it changes any listed file (or one is missing after). */
export function drift(root, run = spawnSync) {
  const { contract } = loadConfig(root);
  if (!contract) return { ok: true, errors: [], note: "no [contract] in parity.toml; skipped" };
  const read = (f) => (existsSync(join(root, f)) ? readFileSync(join(root, f), "utf8") : null);
  const before = new Map(contract.files.map((f) => [f, read(f)]));
  if (contract.generate) {
    const r = run("sh", ["-c", contract.generate], { cwd: root, encoding: "utf8" });
    if (r.error || r.status !== 0)
      return {
        ok: false,
        errors: [
          `generate failed (${contract.generate}): ${r.error?.message ?? `exit ${r.status}`}\n${r.stderr ?? ""}`.trim(),
        ],
      };
  }
  const errors = [];
  for (const [f, was] of before) {
    const now = read(f);
    if (now === null) errors.push(`${f}: missing${contract.generate ? " after generate" : ""}`);
    else if (was === null) errors.push(`${f}: was not committed; commit the generated file`);
    else if (was !== now)
      errors.push(`${f}: differs from generated output; commit the regenerated file`);
  }
  return { ok: errors.length === 0, errors };
}

function main(argv) {
  const args = argv.slice(2);
  const cmd = args.shift();
  const flags = new Set();
  let root = process.cwd();
  while (args.length) {
    const a = args.shift();
    if (a === "--root") root = args.shift() ?? "";
    else if (["--json", "--allow-missing-reports"].includes(a)) flags.add(a);
    else {
      console.error(`unknown argument ${a}`);
      return 2;
    }
  }
  if (!["check", "matrix", "drift"].includes(cmd) || !root) {
    console.error(
      "usage: spec-parity.mjs <check|matrix|drift> [--json] [--allow-missing-reports] [--root dir]",
    );
    return 2;
  }
  const json = flags.has("--json");
  try {
    if (cmd === "matrix") {
      const m = matrix(root);
      console.log(
        json ? JSON.stringify({ platforms: m.platforms, features: m.rows }, null, 2) : m.markdown,
      );
      return 0;
    }
    const r =
      cmd === "check"
        ? check(root, { allowMissingReports: flags.has("--allow-missing-reports") })
        : drift(root);
    if (json)
      console.log(
        JSON.stringify({ ok: r.ok, errors: r.errors, warnings: r.warnings ?? [] }, null, 2),
      );
    else {
      for (const w of r.warnings ?? []) console.error(`warning: ${w}`);
      for (const e of r.errors) console.error(`error: ${e}`);
      if (r.note) console.log(r.note);
      if (r.ok) console.log(`spec-parity ${cmd}: ok`);
    }
    return r.ok ? 0 : 1;
  } catch (e) {
    if (!(e instanceof ConfigError)) throw e;
    console.error(`error: ${e.message}`);
    return 3;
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
if (isMain()) process.exitCode = main(process.argv);
