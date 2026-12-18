// Pure logic of scripts/check-pins.mjs: find every version pin in the two templates, decide which
// ones are stale. No network here (the registries are injected), so node:test covers it offline.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import YAML from "yaml";

/** pnpm `minimumReleaseAge` of the templates: a version younger than this is not "latest" yet. */
export const MIN_AGE_DAYS = 3;
/** Pins that are keelstack's own lockstep tools (renovate/the release PR move them, not this check). */
const OWN = /^keelstackhq\//;

const STABLE = /^\d+(\.\d+)*$/;
/** @returns {number[]} numeric parts of a stable version (`1.2.3`, `2026.10`), else NaN parts. */
export const parts = (v) => String(v).split(".").map(Number);
/** @returns {number} <0, 0, >0 like a numeric version sort. */
export function cmp(a, b) {
  const x = parts(a);
  const y = parts(b);
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d) return d;
  }
  return 0;
}
export const isStable = (v) => STABLE.test(v);
export const maxVersion = (vs) => vs.filter(isStable).sort(cmp).at(-1);

/** Same "line" as `cur`: same major (same minor too while major is 0). */
export const sameLine = (cur, v) => {
  const a = parts(cur);
  const b = parts(v);
  return a[0] === b[0] && (a[0] !== 0 || a[1] === b[1]);
};

/** @returns {string[]} every file below dir, skipping node_modules. */
export function walkFiles(dir) {
  const out = [];
  for (const e of readdirSync(dir)) {
    if (e === "node_modules") continue;
    const p = join(dir, e);
    if (statSync(p).isDirectory()) out.push(...walkFiles(p));
    else out.push(p);
  }
  return out;
}

const base = (f) => f.split("/").at(-1);

/**
 * @typedef {{ id: string, kind: string, name: string, current: string, file: string, line: number,
 *   sha?: string, track?: string, line_of?: string }} Pin
 */

/** Pins in one file's text. `file` is the path relative to the hull root (decides the parsers). */
export function parseFile(file, text) {
  /** @type {Pin[]} */
  const out = [];
  const add = (kind, name, current, line, extra = {}) =>
    out.push({ id: `${kind}:${name}`, kind, name, current, file, line, ...extra });
  const lines = text.split("\n");
  const b = base(file);

  if (b === "pnpm-workspace.yaml") {
    const doc = YAML.parse(text) ?? {};
    const at = (name) => lines.findIndex((l) => l.replace(/["']/g, "").includes(name)) + 1;
    for (const [n, v] of Object.entries(doc.catalog ?? {})) add("npm", n, String(v), at(`${n}:`));
    for (const [cat, entries] of Object.entries(doc.catalogs ?? {}))
      for (const [n, v] of Object.entries(entries))
        add("npm", `${cat}/${n}`, String(v), at(`${n}:`), { track: cat, pkg: n });
    for (const [n, v] of Object.entries(doc.overrides ?? {})) {
      const m = /^npm:(.+)@(\d[^@]*)$/.exec(String(v));
      if (m) add("npm", m[1], m[2], at(`${n}:`));
    }
    return out;
  }
  if (b === "pins.toml") {
    let table = "";
    lines.forEach((raw, i) => {
      const l = raw.trim();
      if (l.startsWith("[")) table = l.slice(1, -1);
      const m = /^([a-z_][a-z0-9_-]*)\s*=\s*"(\d[^"]*)"/.exec(l);
      if (!m) return;
      if (table === "crates") add("crate", m[1], m[2], i + 1);
      else if (m[1] === "rust") add("rust", "rust", m[2], i + 1);
      else if (m[1] === "nextest") add("tool", "cargo-nextest", m[2], i + 1);
      else if (m[1] === "cargo_deny") add("tool", "cargo-deny", m[2], i + 1);
    });
    return out;
  }
  if (/^Cargo\.toml(\.jinja)?$/.test(b)) {
    let section = "";
    lines.forEach((raw, i) => {
      const l = raw.replace(/^\{%.*?%\}/, "").trim();
      const s = /^\[([^\]]+)\]/.exec(l);
      if (s) section = s[1];
      if (/^(workspace\.)?(dependencies|dev-dependencies|build-dependencies)$/.test(section)) {
        const m =
          /^([a-z][a-z0-9_-]*)\s*=\s*(?:"=?(\d[^"]*)"|\{[^}]*?version\s*=\s*"=?(\d[^"]*)")/.exec(l);
        if (m) add("crate", m[1], m[2] ?? m[3], i + 1);
      }
      const r = /^rust-version\s*=\s*"(\d+\.\d+\.\d+)"/.exec(l);
      if (r) add("rust", "rust", r[1], i + 1);
    });
    return out;
  }
  if (/^rust-toolchain\.toml(\.jinja)?$/.test(b)) {
    lines.forEach((l, i) => {
      const m = /^\s*channel\s*=\s*"(\d+\.\d+\.\d+)"/.exec(l);
      if (m) add("rust", "rust", m[1], i + 1);
    });
    return out;
  }

  lines.forEach((l, i) => {
    const n = i + 1;
    let m;
    if (
      (m = /(?<![A-Za-z])uses:\s*([\w.-]+\/[\w.-]+)(?:\/\S*?)?@([0-9a-f]{40})\s*#\s*(.*?)\s*$/.exec(
        l,
      ))
    ) {
      const tag = /^v(\d+\.\d+\.\d+)$/.exec(m[3]);
      if (tag) add("action", m[1], tag[1], n, { sha: m[2] });
      else if (m[3].startsWith("stable branch"))
        add("action", `${m[1]}#stable`, m[2], n, { sha: m[2] });
    }
    if ((m = /"packageManager":\s*"pnpm@(\d[^"]*)"/.exec(l))) add("npm", "pnpm", m[1], n);
    if ((m = /\bTURBO_VERSION:\s*(\d[\w.]*)/.exec(l))) add("npm", "turbo", m[1], n);
    if ((m = /\beas-cli@(\d[\w.]*)/.exec(l))) add("npm", "eas-cli", m[1], n);
    if ((m = /\bYAML_VERSION\s*=\s*"(\d[^"]*)"/.exec(l))) add("npm", "yaml", m[1], n);
    if ((m = /\bCIRCLECI_CLI_VERSION:\s*(\d[\w.]*)/.exec(l))) add("tool", "circleci-cli", m[1], n);
    if ((m = /tool:\s*cargo-nextest@(\d[\w.]*)/.exec(l))) add("tool", "cargo-nextest", m[1], n);
    if ((m = /cargo-deny@(\d[\w.]*)/.exec(l))) add("tool", "cargo-deny", m[1], n);
    if ((m = /releases\/download\/cargo-nextest-(\d[\w.]*)\//.exec(l)))
      add("tool", "cargo-nextest", m[1], n);
    if ((m = /releases\/download\/(\d[\w.]*)\/cargo-deny-/.exec(l)))
      add("tool", "cargo-deny", m[1], n);
    if ((m = /rustup\/archive\/(\d[\w.]*)\//.exec(l))) add("tool", "rustup", m[1], n);
    if ((m = /\bFROM rust:(\d+\.\d+\.\d+)-alpine/.exec(l))) add("rust", "rust", m[1], n);
    if ((m = /\bRUSTUP_TOOLCHAIN=(\d+\.\d+\.\d+)/.exec(l))) add("rust", "rust", m[1], n);
    if ((m = /\bFROM node:(\d+)-alpine/.exec(l))) add("docker", "node", m[1], n);
    if ((m = /\bimage:\s*postgres:(\d+)-alpine/.exec(l))) add("docker", "postgres", m[1], n);
    if ((m = /\bimage:\s*cimg\/(node|base):(\d[\w.]*)@(sha256:[0-9a-f]{64})/.exec(l)))
      add("docker", `cimg/${m[1]}`, m[2], n, { sha: m[3] });
  });
  return out;
}

/** Every pin of both templates under `root` (the hull directory), sorted by id then file. */
export function collectPins(root) {
  /** @type {Pin[]} */
  const pins = [];
  for (const t of ["template", "template-rust"]) {
    const dir = join(root, t);
    for (const f of walkFiles(dir)) {
      const rel = relative(root, f);
      if (/\.(png|jpg|ico|lock|tgz|gz|woff2?)$/.test(f) || base(f) === "Cargo.lock") continue;
      let text;
      try {
        text = readFileSync(f, "utf8");
      } catch {
        continue;
      }
      pins.push(...parseFile(rel, text));
    }
  }
  return pins.sort((a, b) => a.id.localeCompare(b.id) || a.file.localeCompare(b.file));
}

/**
 * Newest stable version a registry may serve today. npm: not younger than MIN_AGE_DAYS and not
 * deprecated. `within` restricts it to the pin's own line.
 * @param {{ versions: Record<string, { deprecated?: string }>, time?: Record<string, string> }} doc
 */
export function newestEligible(doc, now, within) {
  const cutoff = now - MIN_AGE_DAYS * 86400e3;
  const ok = Object.keys(doc.versions).filter((v) => {
    if (!isStable(v) || doc.versions[v]?.deprecated) return false;
    const t = doc.time?.[v] ? Date.parse(doc.time[v]) : 0;
    return t <= cutoff && (!within || within(v));
  });
  return maxVersion(ok);
}

/**
 * @typedef {{ npm(name: string): Promise<object>, bundled(expo: string): Promise<Record<string,string>>,
 *   crate(name: string): Promise<string>, tags(repo: string): Promise<Record<string,string>>,
 *   rustStable(): Promise<string>, docker(repo: string): Promise<string[]> }} Registries
 */

/** @returns {Promise<{ latest?: string, sha?: string, note?: string }>} what the pin should be. */
export async function latestFor(pin, io, now, catalogs = {}, within) {
  switch (pin.kind) {
    case "npm": {
      if (pin.track) {
        // A named catalog (Expo SDK): the SDK's own bundledNativeModules wins, then its own line.
        if (pin.pkg === "expo") {
          const doc = await io.npm("expo");
          return { latest: newestEligible(doc, now, (v) => sameLine(pin.current, v)) };
        }
        const bundled = await io.bundled(catalogs[pin.track]?.expo ?? "");
        const b = bundled[pin.pkg]?.replace(/^[~^]/, "");
        if (b) return { latest: b, note: "bundledNativeModules" };
        const doc = await io.npm(pin.pkg);
        return { latest: newestEligible(doc, now, (v) => sameLine(pin.current, v)) };
      }
      if (pin.name === "@voidzero-dev/vite-plus-core") {
        // The override must be the core build the newest eligible vite-plus itself depends on
        // (its `vite` dependency): since vite-plus 1.7 core versions are 8.x, not vite-plus's own.
        const vp = await io.npm("vite-plus");
        const v = newestEligible(vp, now);
        const dep = vp.versions[v]?.dependencies?.vite ?? "";
        return {
          latest: /^npm:@voidzero-dev\/vite-plus-core@(\d[^@]*)$/.exec(dep)?.[1],
          note: `vite-plus ${v}`,
        };
      }
      return { latest: newestEligible(await io.npm(pin.name), now, within) };
    }
    case "crate":
      return { latest: await io.crate(pin.name) };
    case "rust":
      return { latest: await io.rustStable() };
    case "tool": {
      const repo = TOOL_REPOS[pin.name];
      const tags = await io.tags(repo.repo);
      return {
        latest: maxVersion(
          Object.keys(tags)
            .map((t) => repo.version(t))
            .filter(Boolean),
        ),
      };
    }
    case "action": {
      if (OWN.test(pin.name)) return { latest: pin.current, note: "own tool" };
      if (pin.name.endsWith("#stable")) {
        const tags = await io.tags(pin.name.replace("#stable", ""));
        return { latest: tags["refs/heads/stable"], sha: tags["refs/heads/stable"] };
      }
      const tags = await io.tags(pin.name);
      const v = maxVersion(
        Object.keys(tags)
          .map((t) => /^v(\d+\.\d+\.\d+)$/.exec(t)?.[1])
          .filter(Boolean),
      );
      return { latest: v, sha: tags[`v${v}`], currentSha: tags[`v${pin.current}`] };
    }
    case "docker": {
      const tags = await io.docker(pin.name);
      if (pin.name === "node" || pin.name === "postgres") {
        const majors = tags.map((t) => /^(\d+)-alpine$/.exec(t)?.[1]).filter(Boolean);
        return { latest: maxVersion(majors) };
      }
      // cimg/base is `YYYY.MM`; cimg/node is `X.Y.Z` within the pinned major.
      const shape = pin.name === "cimg/base" ? /^\d{4}\.\d{2}$/ : /^\d+\.\d+\.\d+$/;
      const line = pin.name === "cimg/base" ? () => true : (v) => sameLine(pin.current, v);
      return { latest: maxVersion(tags.filter((t) => shape.test(t) && line(t))) };
    }
    default:
      return {};
  }
}

/** Where a `tool:` pin's releases live and how to read a version out of a tag. */
export const TOOL_REPOS = {
  "cargo-nextest": {
    repo: "nextest-rs/nextest",
    version: (t) => /^cargo-nextest-(\d+\.\d+\.\d+)$/.exec(t)?.[1],
  },
  "cargo-deny": {
    repo: "EmbarkStudios/cargo-deny",
    version: (t) => /^(\d+\.\d+\.\d+)$/.exec(t)?.[1],
  },
  "circleci-cli": {
    repo: "CircleCI-Public/circleci-cli",
    version: (t) => /^v(\d+\.\d+\.\d+)$/.exec(t)?.[1],
  },
  rustup: { repo: "rust-lang/rustup", version: (t) => /^(\d+\.\d+\.\d+)$/.exec(t)?.[1] },
};

/**
 * Applies the allowlist. An entry `{ id, hold, until, reason }` silences `id` while the pin is
 * exactly at `hold` and today is not after `until`; an expired or unused entry is a problem too.
 * @returns {{ stale: object[], held: object[], problems: string[] }}
 */
export function evaluate(results, allow, today) {
  const stale = [];
  const held = [];
  const problems = [];
  const used = new Set();
  const entries = allow.allow ?? [];
  for (const e of entries) {
    if (!e.id || !(e.hold || e.line) || !e.until || !e.reason)
      problems.push(
        `allowlist entry needs id, hold (or line), until and reason: ${JSON.stringify(e)}`,
      );
    else if (!/^\d{4}-\d{2}-\d{2}$/.test(e.until))
      problems.push(`allowlist ${e.id}: until must be YYYY-MM-DD`);
    else if (e.until < today) problems.push(`allowlist ${e.id}: expired ${e.until} (${e.reason})`);
  }
  for (const r of results) {
    const behind = r.latest !== undefined && isBehind(r);
    if (!behind) continue;
    const e = entries.find(
      (x) => x.id === r.pin.id && x.hold === r.pin.current && x.until >= today,
    );
    if (e) {
      used.add(e);
      held.push({ ...r, reason: e.reason, until: e.until });
    } else stale.push(r);
  }
  for (const e of entries)
    if (e.id && e.hold && !used.has(e) && e.until >= today)
      problems.push(
        `allowlist ${e.id}: not needed (pin is not at ${e.hold} or not behind); remove it`,
      );
  return { stale, held, problems };
}

/** Whether the live version is newer than the pin (or the action SHA does not match its tag). */
export function isBehind(r) {
  const { pin, latest } = r;
  if (pin.kind === "action" && pin.name.endsWith("#stable")) return latest !== pin.sha;
  if (pin.kind === "docker" && (pin.name === "node" || pin.name === "postgres"))
    return cmp(latest, pin.current) > 0;
  if (cmp(latest, pin.current) > 0) return true;
  // Same tag but the pinned commit is not that tag's commit (retagged or mistyped).
  return Boolean(pin.kind === "action" && r.currentSha && pin.sha !== r.currentSha);
}
