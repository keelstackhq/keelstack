import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { run } from "../scripts/check-pins.mjs";
import {
  cmp,
  collectPins,
  evaluate,
  latestFor,
  newestEligible,
  parseFile,
  sameLine,
} from "../scripts/lib/pins-check.mjs";
import { mkTmp } from "./helpers.mjs";

const NOW = Date.parse("2026-12-18T00:00:00Z");
const sha = "a".repeat(40);
const ids = (pins) => pins.map((p) => `${p.id}=${p.current}`);

test("cmp compares numerically, not as strings", () => {
  assert.ok(cmp("1.10.0", "1.9.9") > 0);
  assert.ok(cmp("2026.11", "2026.10") > 0);
  assert.equal(cmp("1.2", "1.2.0"), 0);
  assert.ok(sameLine("0.88.2", "0.88.9") && !sameLine("0.88.2", "0.89.0"));
  assert.ok(sameLine("58.1.4", "58.9.0") && !sameLine("58.1.4", "59.0.0"));
});

test("parseFile reads the pnpm catalogs and the vite override", () => {
  const yaml =
    'catalog:\n  "@cascivo/react": 1.14.0\n  turbo: 2.11.14\ncatalogs:\n  expo:\n    expo: 58.1.4\noverrides:\n  vite: npm:@voidzero-dev/vite-plus-core@8.4.2000\n  other: ^1\n';
  assert.deepEqual(ids(parseFile("x/pnpm-workspace.yaml", yaml)), [
    "npm:@cascivo/react=1.14.0",
    "npm:turbo=2.11.14",
    "npm:expo/expo=58.1.4",
    "npm:@voidzero-dev/vite-plus-core=8.4.2000",
  ]);
});

test("parseFile reads SHA-pinned actions, tool and image pins, Cargo and pins.toml", () => {
  const wf = [
    `      - uses: actions/checkout@${sha} # v7.0.1`,
    `      - uses: actions/cache/restore@${sha} # v4.2.0`,
    `      - uses: dtolnay/rust-toolchain@${sha} # stable branch, 2026-12-18`,
    `      - uses: actions/checkout@v4`,
    "          tool: cargo-nextest@0.9.154,cargo-deny@0.22.3",
    "        image: postgres:19-alpine",
    "          TURBO_VERSION: 2.11.14",
  ].join("\n");
  assert.deepEqual(ids(parseFile("t/.github/workflows/ci.yml", wf)), [
    "action:actions/checkout=7.0.1",
    "action:actions/cache=4.2.0",
    `action:dtolnay/rust-toolchain#stable=${sha}`,
    "tool:cargo-nextest=0.9.154",
    "tool:cargo-deny=0.22.3",
    "docker:postgres=19",
    "npm:turbo=2.11.14",
  ]);
  const cargo =
    '[package]\nname = "a"\nrust-version = "1.100.1"\nversion = "0.0.0"\n[dependencies]\nclap = { version = "=4.6.10", features = ["x"] }\n{% if "a" in pieces %}sqlx = { version = "=0.9.1" }\n{% endif %}tower = "=0.5.3"\n[lints]\nfoo = "1.2.3"\n';
  assert.deepEqual(ids(parseFile("t/Cargo.toml.jinja", cargo)), [
    "rust:rust=1.100.1",
    "crate:clap=4.6.10",
    "crate:sqlx=0.9.1",
    "crate:tower=0.5.3",
  ]);
  const pins =
    '[pins]\nrust = "1.100.1"\nnextest = "0.9.154"\nsplice = "0.28.0"\n[crates]\ntokio = "1.54.2"\n';
  assert.deepEqual(ids(parseFile("pins.toml", pins)), [
    "rust:rust=1.100.1",
    "tool:cargo-nextest=0.9.154",
    "crate:tokio=1.54.2",
  ]);
  const df = "FROM rust:1.100.1-alpine AS b\nENV RUSTUP_TOOLCHAIN=1.100.1\nFROM node:24-alpine\n";
  assert.deepEqual(ids(parseFile("Dockerfile.jinja", df)), [
    "rust:rust=1.100.1",
    "rust:rust=1.100.1",
    "docker:node=24",
  ]);
  const cc = `  - image: cimg/node:24.24.0@sha256:${"b".repeat(64)}\n`;
  assert.deepEqual(ids(parseFile("e.yml", cc)), ["docker:cimg/node=24.24.0"]);
});

test("newestEligible skips prereleases, deprecated and too-young versions", () => {
  const doc = {
    versions: {
      "1.0.0": {},
      "1.1.0": {},
      "1.2.0": {},
      "1.3.0-rc.1": {},
      "1.4.0": { deprecated: "x" },
    },
    time: {
      "1.0.0": "2026-10-01T00:00:00Z",
      "1.1.0": "2026-12-10T00:00:00Z",
      "1.2.0": "2026-12-16T00:00:00Z",
      "1.3.0-rc.1": "2026-11-01T00:00:00Z",
      "1.4.0": "2026-11-01T00:00:00Z",
    },
  };
  assert.equal(newestEligible(doc, NOW), "1.1.0");
  assert.equal(
    newestEligible(doc, NOW, (v) => v.startsWith("1.0")),
    "1.0.0",
  );
});

const io = {
  npm: async (n) =>
    n === "vite-plus"
      ? {
          versions: {
            "1.9.0": { dependencies: { vite: "npm:@voidzero-dev/vite-plus-core@8.4.1000" } },
          },
          time: { "1.9.0": "2026-11-01T00:00:00Z" },
        }
      : {
          versions: { "2.0.0": {}, "1.5.0": {} },
          time: { "2.0.0": "2026-11-01T00:00:00Z", "1.5.0": "2026-10-01T00:00:00Z" },
        },
  bundled: async () => ({ "react-native": "0.88.2", "expo-router": "~58.1.1" }),
  crate: async () => "0.3.4",
  rustStable: async () => "1.100.1",
  tags: async () => ({ "v2.0.0": "s2", "v1.0.0": "s1", "v2.1.0-rc": "x", main: "y" }),
  docker: async () => ["24-alpine", "26-alpine", "latest"],
};
const pin = (o) => ({ id: "x", file: "f", line: 1, ...o });

test("latestFor resolves each registry kind", async () => {
  const lf = (o, w) => latestFor(pin(o), io, NOW, { expo: { expo: "58.1.4" } }, w);
  assert.equal((await lf({ kind: "npm", name: "foo", current: "1.0.0" })).latest, "2.0.0");
  assert.equal(
    (await lf({ kind: "npm", name: "foo", current: "1.0.0" }, (v) => v.startsWith("1."))).latest,
    "1.5.0",
  );
  assert.equal(
    (
      await lf({
        kind: "npm",
        name: "expo/react-native",
        track: "expo",
        pkg: "react-native",
        current: "0.88.0",
      })
    ).latest,
    "0.88.2",
  );
  assert.equal(
    (await lf({ kind: "npm", name: "expo/expo", track: "expo", pkg: "expo", current: "1.0.0" }))
      .latest,
    "1.5.0",
  );
  assert.equal(
    (await lf({ kind: "npm", name: "@voidzero-dev/vite-plus-core", current: "1.5.1" })).latest,
    "8.4.1000",
  );
  assert.equal(
    (await lf({ kind: "crate", name: "clap_mangen", current: "0.3.3" })).latest,
    "0.3.4",
  );
  assert.equal((await lf({ kind: "rust", name: "rust", current: "1.99.1" })).latest, "1.100.1");
  assert.equal(
    (await lf({ kind: "action", name: "a/b", current: "1.0.0", sha: "s1" })).latest,
    "2.0.0",
  );
  assert.equal(
    (await lf({ kind: "action", name: "keelstackhq/hoard", current: "0.6.1", sha })).note,
    "own tool",
  );
  assert.equal((await lf({ kind: "docker", name: "node", current: "24" })).latest, "26");
});

test("evaluate: stale, held back (dated), expired and unused allowlist entries", () => {
  const r = (id, current, latest, extra = {}) => ({
    pin: pin({ id, current, kind: "npm", name: id, ...extra }),
    latest,
  });
  const results = [
    r("npm:a", "1.0.0", "1.0.0"),
    r("npm:b", "1.0.0", "1.1.0"),
    r("npm:c", "24", "26"),
    r("npm:d", "1", "2"),
  ];
  const allow = {
    allow: [
      { id: "npm:c", hold: "24", until: "2027-04-30", reason: "LTS" },
      { id: "npm:d", hold: "1", until: "2026-01-01", reason: "old" },
      { id: "npm:e", hold: "1", until: "2027-01-01", reason: "gone" },
      { id: "npm:f", until: "2027-01-01", reason: "no hold" },
    ],
  };
  const out = evaluate(results, allow, "2026-12-18");
  assert.deepEqual(
    out.stale.map((s) => s.pin.id),
    ["npm:b", "npm:d"],
  );
  assert.deepEqual(
    out.held.map((s) => s.pin.id),
    ["npm:c"],
  );
  assert.equal(out.problems.length, 3);
  assert.match(out.problems.join("\n"), /npm:d: expired/);
  assert.match(out.problems.join("\n"), /npm:e: not needed/);
  assert.match(out.problems.join("\n"), /needs id, hold/);
});

test("evaluate: a pin held at another version is stale again; action SHA drift counts", () => {
  const stale = (id, current, latest) => ({
    pin: pin({ id, current, kind: "npm", name: id }),
    latest,
  });
  const allow = { allow: [{ id: "npm:c", hold: "24", until: "2027-04-30", reason: "LTS" }] };
  assert.equal(evaluate([stale("npm:c", "25", "26")], allow, "2026-12-18").stale.length, 1);
  const act = {
    pin: pin({ id: "action:a/b", kind: "action", name: "a/b", current: "1.0.0", sha: "x" }),
    latest: "1.0.0",
    currentSha: "y",
  };
  assert.equal(evaluate([act], {}, "2026-12-18").stale.length, 1);
});

test("collectPins + run on a fixture tree: exit-worthy stale list, offline", async () => {
  const root = mkTmp("pins-check-");
  const d = join(root, "template/pieces/base/files");
  await mkdir(d, { recursive: true });
  await mkdir(join(root, "template-rust"), { recursive: true });
  await mkdir(join(root, "scripts"), { recursive: true });
  await writeFile(join(d, "pnpm-workspace.yaml"), "catalog:\n  foo: 1.0.0\n");
  await writeFile(join(root, "scripts/pins-allow.json"), '{"allow":[]}');
  assert.deepEqual(ids(collectPins(root)), ["npm:foo=1.0.0"]);
  const res = await run({ io, root: `${root}/`, now: NOW });
  assert.deepEqual(
    res.stale.map((s) => `${s.pin.id} -> ${s.latest}`),
    ["npm:foo -> 2.0.0"],
  );
});
