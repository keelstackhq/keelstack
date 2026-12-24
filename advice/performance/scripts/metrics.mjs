#!/usr/bin/env node
// Measures performance numbers without any service; writes flat JSON {"<metric>": <number>}.
import { spawnSync } from "node:child_process";
import { readFileSync, readdirSync, statSync, writeFileSync, existsSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const KINDS = ["gzip", "bytes", "time"];

export function parseArgs(argv) {
  const opts = { out: undefined, runs: 10, measures: [] };
  const names = new Set();
  for (let i = 0; i < argv.length; i += 2) {
    const flag = argv[i];
    const kind = flag.slice(2);
    if (!flag.startsWith("--") || ![...KINDS, "out", "runs"].includes(kind)) {
      throw new Error(`unknown flag: ${flag}`);
    }
    const value = argv[i + 1];
    if (!value) throw new Error(`${flag} needs a value`);
    if (kind === "out") opts.out = value;
    else if (kind === "runs") {
      opts.runs = Number(value);
      if (!Number.isInteger(opts.runs) || opts.runs < 1) throw new Error(`bad --runs: ${value}`);
    } else {
      const eq = value.indexOf("=");
      const name = value.slice(0, eq);
      const target = value.slice(eq + 1);
      if (eq < 0 || !target.trim()) throw new Error(`expected NAME=VALUE: ${value}`);
      if (!/^[a-z][a-z0-9_]*$/.test(name)) throw new Error(`bad metric name: ${name}`);
      if (names.has(name)) throw new Error(`duplicate metric name: ${name}`);
      names.add(name);
      opts.measures.push({ kind, name, value: target });
    }
  }
  if (!opts.measures.length) throw new Error("no measurement given");
  return opts;
}

function files(path) {
  if (!statSync(path).isDirectory()) return [path];
  return readdirSync(path, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => join(e.parentPath, e.name));
}

export function gzipSize(path) {
  const dir = statSync(path).isDirectory();
  return files(path)
    .filter((f) => !dir || /\.(js|mjs|css)$/.test(f))
    .reduce((sum, f) => sum + gzipSync(readFileSync(f), { level: 9 }).length, 0);
}

export function byteSize(path) {
  return files(path).reduce((sum, f) => sum + statSync(f).size, 0);
}

export function median(values) {
  const s = [...values].sort((a, b) => a - b);
  const mid = s.length >> 1;
  return s.length % 2 ? s[mid] : (s[mid - 1] + s[mid]) / 2;
}

function timeMs(command, runs) {
  const [cmd, ...args] = command.trim().split(/\s+/);
  const times = [];
  for (let i = 0; i <= runs; i++) {
    const start = performance.now();
    const r = spawnSync(cmd, args, { stdio: "ignore" });
    const ms = performance.now() - start;
    if (r.error) throw r.error;
    if (r.status !== 0) throw new Error(`command failed (${r.status ?? r.signal}): ${command}`);
    if (i > 0) times.push(ms); // run 0 is the warm-up
  }
  return Math.round(median(times) * 10) / 10;
}

function main(argv) {
  const { out, runs, measures } = parseArgs(argv);
  const result = out && existsSync(out) ? JSON.parse(readFileSync(out, "utf8")) : {};
  if (result === null || typeof result !== "object" || Array.isArray(result)) {
    throw new Error(`not a JSON object: ${out}`);
  }
  for (const { kind, name, value } of measures) {
    if (kind === "gzip") result[name] = gzipSize(value);
    else if (kind === "bytes") result[name] = byteSize(value);
    else result[name] = timeMs(value, runs);
  }
  const sorted = Object.fromEntries(Object.keys(result).sort().map((k) => [k, result[k]]));
  const json = JSON.stringify(sorted, null, 2) + "\n";
  if (out) writeFileSync(out, json);
  else process.stdout.write(json);
}

if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    process.stderr.write(`metrics: ${e.message}\n`);
    process.exitCode = 2;
  }
}
