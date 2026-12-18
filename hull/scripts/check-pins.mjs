// Fails (exit 1) when a pin in template/ or template-rust/ is behind the newest stable version.
// Needs network (npm, crates.io, git tags, static.rust-lang.org, Docker Hub), so it is not on the
// PR path (D-007): the weekly workflow .github/workflows/hull-pins.yml runs it.
//   node scripts/check-pins.mjs [--list]     --list prints the pins without the network
// Held-back pins live in scripts/pins-allow.json (id, hold, until, reason); see lib/pins-check.mjs.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { collectPins, evaluate, latestFor } from "./lib/pins-check.mjs";
import { isMain } from "./lib/is-main.mjs";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const UA = { "user-agent": "hull-check-pins" };

const getJson = async (url) => {
  for (let i = 0; i < 3; i++) {
    const r = await fetch(url, { headers: UA });
    if (r.ok) return r.json();
    if (r.status !== 429 && r.status < 500) throw new Error(`${url}: HTTP ${r.status}`);
    await new Promise((ok) => setTimeout(ok, 1000 * (i + 1)));
  }
  throw new Error(`${url}: failed`);
};
const memo = (fn) => {
  const m = new Map();
  return (k) => (m.has(k) ? m.get(k) : m.set(k, fn(k)).get(k));
};

/** Live registries. Every call is memoised: one query per package however many files pin it. */
export const live = {
  npm: memo((n) => getJson(`https://registry.npmjs.org/${n.replace("/", "%2F")}`)),
  bundled: memo((v) => getJson(`https://cdn.jsdelivr.net/npm/expo@${v}/bundledNativeModules.json`)),
  crate: memo(
    async (n) => (await getJson(`https://crates.io/api/v1/crates/${n}`)).crate.max_stable_version,
  ),
  rustStable: memo(async () => {
    const t = await (
      await fetch("https://static.rust-lang.org/dist/channel-rust-stable.toml", { headers: UA })
    ).text();
    return /\[pkg\.rust\]\s*version = "(\d+\.\d+\.\d+)/.exec(t)[1];
  }),
  /** tag (or `refs/heads/stable`) -> commit sha, peeled for annotated tags. */
  tags: memo(async (repo) => {
    const out = execFileSync(
      "git",
      ["ls-remote", "--tags", "--heads", `https://github.com/${repo}`],
      {
        encoding: "utf8",
        maxBuffer: 1 << 28,
      },
    );
    const tags = {};
    for (const l of out.split("\n")) {
      const [sha, ref] = l.split("\t");
      if (!ref) continue;
      if (ref === "refs/heads/stable") tags[ref] = sha;
      const m = /^refs\/tags\/(.+?)(\^\{\})?$/.exec(ref);
      if (m && (m[2] || !tags[m[1]])) tags[m[1]] = sha;
    }
    return tags;
  }),
  docker: memo(async (repo) => {
    const path = repo.includes("/") ? repo : `library/${repo}`;
    const names = [];
    let url = `https://hub.docker.com/v2/repositories/${path}/tags?page_size=100&ordering=last_updated`;
    for (let p = 0; p < 8 && url; p++) {
      const j = await getJson(url);
      names.push(...j.results.map((x) => x.name));
      url = j.next;
    }
    return names;
  }),
};

export async function run({ io = live, root = ROOT, now = Date.now() } = {}) {
  const pins = collectPins(root);
  const allow = JSON.parse(readFileSync(`${root}scripts/pins-allow.json`, "utf8"));
  const catalogs = {};
  for (const p of pins)
    if (p.track && p.pkg === "expo") (catalogs[p.track] ??= {}).expo = p.current;
  const today = new Date(now).toISOString().slice(0, 10);
  // `{ id, line: "24", until, reason }` tracks the newest version inside that major line.
  const lineOf = (id) => allow.allow?.find((e) => e.id === id && e.line && e.until >= today)?.line;
  const seen = new Map();
  const results = [];
  for (const pin of pins) {
    const key = `${pin.id}@${pin.current}@${pin.sha ?? ""}`;
    if (!seen.has(key))
      seen.set(
        key,
        latestFor(
          pin,
          io,
          now,
          catalogs,
          lineOf(pin.id) && ((v) => v.startsWith(`${lineOf(pin.id)}.`)),
        ).catch((e) => ({ error: String(e.message ?? e) })),
      );
    results.push({ pin, ...(await seen.get(key)) });
  }
  const errors = results.filter((r) => r.error);
  const { stale, held, problems } = evaluate(
    results.filter((r) => !r.error),
    allow,
    today,
  );
  return { pins, stale, held, problems, errors };
}

if (isMain(import.meta.url)) {
  const args = process.argv.slice(2);
  if (args.includes("--list")) {
    for (const p of collectPins(ROOT)) console.log(`${p.id}\t${p.current}\t${p.file}:${p.line}`);
    process.exit(0);
  }
  const { pins, stale, held, problems, errors } = await run({});
  for (const h of held)
    console.log(
      `held   ${h.pin.id} ${h.pin.current} (latest ${h.latest}) until ${h.until}: ${h.reason}`,
    );
  for (const s of stale)
    console.log(`STALE  ${s.pin.id} ${s.pin.current} -> ${s.latest}  ${s.pin.file}:${s.pin.line}`);
  for (const p of problems) console.log(`PROBLEM ${p}`);
  for (const e of errors) console.log(`ERROR  ${e.pin.id}: ${e.error}`);
  console.log(
    `${pins.length} pins, ${stale.length} stale, ${held.length} held, ${errors.length} lookup errors`,
  );
  process.exit(stale.length || problems.length || errors.length ? 1 : 0);
}
