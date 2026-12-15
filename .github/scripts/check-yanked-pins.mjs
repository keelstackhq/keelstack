#!/usr/bin/env node
// Exits 1 when an exact `=x.y.z` pin in hull/template*/pieces/**/Cargo.toml(.jinja) is yanked on
// crates.io: the templates would not build (`cargo` refuses a yanked pin without a lockfile) and
// `cargo deny` fails with no commit on main. main-health's weekly run calls it. One GET per
// distinct pin, sequential (crates.io crawler policy: <= 1 request per second).
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

// Lives in .github/scripts (trust root): main-health's privileged nightly job runs it.
const HULL = fileURLToPath(new URL("../../hull/", import.meta.url));

const isMain = (url) => {
  try {
    return (
      realpathSync(fileURLToPath(url)) === realpathSync(process.argv[1] ?? "")
    );
  } catch {
    return false;
  }
};

/**
 * @param {string} text Cargo.toml(.jinja)
 * @returns {Array<[string, string]>} [crate, version] of every `=x.y.z` requirement
 */
export function exactPins(text) {
  const out = [];
  let table = "";
  for (const line of text.split("\n")) {
    const t = line.match(/^\s*\[dependencies\.([\w-]+)\]/);
    if (t) table = t[1];
    else if (/^\s*\[/.test(line)) table = "";
    const v = table && line.match(/^\s*version\s*=\s*"=(\d+\.\d+\.\d+)"/);
    if (v) {
      out.push([table, v[1]]);
      continue;
    }
    const inline = line.match(
      /(?:^|\})\s*([A-Za-z0-9_-]+)\s*=\s*(?:"=(\d+\.\d+\.\d+)"|\{[^}]*\bversion\s*=\s*"=(\d+\.\d+\.\d+)")/,
    );
    if (inline) out.push([inline[1], inline[2] ?? inline[3]]);
  }
  return out;
}

/** @returns {Promise<Map<string, [string, string]>>} distinct pins of every template Cargo.toml */
export async function templatePins() {
  const found = new Map();
  const walk = async (dir) => {
    for (const e of await readdir(dir, { withFileTypes: true })) {
      const p = join(dir, e.name);
      if (e.isDirectory()) await walk(p);
      else if (/^Cargo\.toml(\.jinja)?$/.test(e.name))
        for (const [n, v] of exactPins(await readFile(p, "utf8")))
          found.set(`${n} =${v}`, [n, v]);
    }
  };
  for (const t of ["template", "template-rust"])
    await walk(join(HULL, t, "pieces"));
  return found;
}

/**
 * @param {Array<[string, string]>} pins
 * @param {(name: string, version: string) => Promise<any>} get crates.io `/api/v1/crates/<n>/<v>`
 * @returns {Promise<string[]>} the yanked pins; throws when the registry answer is unreadable
 */
export async function findYanked(pins, get) {
  const yanked = [];
  for (const [name, version] of pins) {
    const body = await get(name, version);
    if (typeof body?.version?.yanked !== "boolean")
      throw new Error(`crates.io gave no yanked flag for ${name} ${version}`);
    if (body.version.yanked) yanked.push(`${name} =${version}`);
  }
  return yanked;
}

/** Transient registry failure: 429, 5xx or a network error; worth a retry. */
export class Transient extends Error {}

/**
 * Retry `attempt` on a Transient error with growing waits; any other error is final.
 * @template T
 * @param {() => Promise<T>} attempt
 * @param {number} [tries]
 * @param {number} [delayMs]
 * @returns {Promise<T>}
 */
export async function withRetry(attempt, tries = 3, delayMs = 2000) {
  for (let i = 1; ; i++) {
    try {
      return await attempt();
    } catch (e) {
      if (!(e instanceof Transient) || i >= tries) throw e;
      await new Promise((r) => setTimeout(r, delayMs * i));
    }
  }
}

async function crates(name, version) {
  const body = await withRetry(async () => {
    let res;
    try {
      res = await fetch(`https://crates.io/api/v1/crates/${name}/${version}`, {
        headers: {
          "user-agent":
            "keelstack-hull-pin-check (github.com/keelstackhq/keelstack)",
        },
      });
    } catch (e) {
      throw new Transient(`crates.io unreachable for ${name} ${version}: ${e}`);
    }
    const msg = `crates.io answered ${res.status} for ${name} ${version}`;
    if (res.status === 429 || res.status >= 500) throw new Transient(msg);
    if (!res.ok) throw new Error(msg);
    return res.json();
  });
  await new Promise((r) => setTimeout(r, 1100));
  return body;
}

if (isMain(import.meta.url)) {
  const pins = [...(await templatePins()).values()];
  const yanked = await findYanked(pins, crates);
  for (const y of yanked)
    console.error(`::error::yanked pin in a hull template: ${y}`);
  console.log(`${pins.length} exact pins checked, ${yanked.length} yanked`);
  process.exit(yanked.length > 0 ? 1 : 0);
}
