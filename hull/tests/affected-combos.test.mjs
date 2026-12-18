import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { test } from "node:test";
import { affectedCombos } from "../scripts/affected-combos.mjs";
import { loadCombos } from "../scripts/lib/combos.mjs";
import { mkTmp } from "./helpers.mjs";

const combos = [
  { name: "base", pieces: ["base"] },
  { name: "web", pieces: ["base", "preact-app:web"] },
];

test("piece change selects combos with that piece", () =>
  assert.deepEqual(affectedCombos(["template/pieces/preact-app/files/x"], combos), ["web"]));

test("base change selects all", () =>
  assert.deepEqual(affectedCombos(["template/pieces/base/files/a"], combos), ["base", "web"]));

test("rust-cli, npm-cli and ts-lib changes select the cli and lib combos", () => {
  const real = loadCombos().combos;
  assert.deepEqual(affectedCombos(["template/pieces/rust-cli/files/x"], real), ["cli"]);
  assert.deepEqual(affectedCombos(["template/pieces/npm-cli/files/x"], real), ["cli"]);
  assert.deepEqual(affectedCombos(["template/pieces/ts-lib/files/x"], real), ["lib"]);
  assert.deepEqual(
    affectedCombos(["template/pieces/base/files/.github/workflows/release.yml"], real),
    [
      "base",
      "cli",
      "docs",
      "lib",
      "mobile",
      "service",
      "site",
      "site-web",
      "web",
      "web-circleci",
      "web-circleci-only",
      "web-secrets",
    ],
  );
});

test("renderer, manifest, workflow and root package changes select all", () => {
  for (const f of [
    "scripts/render.mjs",
    "scripts/lib/plan.mjs",
    "scripts/dogfood.mjs",
    "scripts/combos/web.json",
    "scripts/combos/_vars.json",
    "template/splice.toml",
    "package.json",
    "pnpm-lock.yaml",
    ".github/workflows/ci.yml",
    ".github/workflows/other.yml",
    "scripts/affected-combos.mjs",
    ".node-version",
  ]) {
    assert.deepEqual(affectedCombos([f], combos), ["base", "web"], f);
  }
});

test("docs and tests select none", () =>
  assert.deepEqual(affectedCombos(["docs/a.md", "tests/x.test.mjs", "README.md"], combos), []));

test("other template/ files select all", () =>
  assert.deepEqual(affectedCombos(["template/README.md"], combos), ["base", "web"]));

const cli = fileURLToPath(new URL("../scripts/affected-combos.mjs", import.meta.url));
const names = loadCombos()
  .combos.filter((c) => !c.scheduled)
  .map((c) => c.name);

test("CLI --all prints every non-scheduled combo", () => {
  const out = execFileSync("node", [cli, "--all"], { encoding: "utf8" });
  assert.deepEqual(JSON.parse(out), names);
});

test("CLI with an unknown base warns and prints every combo", () => {
  const r = spawnSync("node", [cli, "--base", "deadbeef-not-a-ref"], {
    encoding: "utf8",
  });
  assert.equal(r.status, 0);
  assert.deepEqual(JSON.parse(r.stdout), names);
  assert.match(r.stderr, /warning/);
});

test("CLI run from the monorepo root diffs hull-relative paths", () => {
  // A throwaway monorepo: <root>/hull/scripts is a copy of hull's scripts.
  const root = mkTmp("affected-");
  cpSync(fileURLToPath(new URL("../scripts/", import.meta.url)), join(root, "hull/scripts"), {
    recursive: true,
  });
  const git = (...args) =>
    execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", ...args], {
      cwd: root,
      encoding: "utf8",
    });
  git("init", "-q", "-b", "main");
  git("add", "-A");
  git("commit", "-qm", "base");
  mkdirSync(join(root, "hull/template/pieces/astro-site/files"), {
    recursive: true,
  });
  writeFileSync(join(root, "hull/template/pieces/astro-site/files/x"), "x\n");
  writeFileSync(join(root, "README.md"), "outside hull\n");
  git("add", "-A");
  git("commit", "-qm", "change");
  const r = spawnSync(
    "node",
    [join(root, "hull/scripts/affected-combos.mjs"), "--base", "HEAD~1"],
    {
      cwd: root,
      encoding: "utf8",
    },
  );
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stderr, "");
  assert.deepEqual(JSON.parse(r.stdout), ["site", "site-web"]);
});

test("CLI: a file moved between two pieces selects the combos of both (--no-renames)", () => {
  const root = mkTmp("affected-mv-");
  cpSync(fileURLToPath(new URL("../scripts/", import.meta.url)), join(root, "hull/scripts"), {
    recursive: true,
  });
  const git = (...args) =>
    execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", ...args], {
      cwd: root,
      encoding: "utf8",
    });
  git("init", "-q", "-b", "main");
  mkdirSync(join(root, "hull/template/pieces/astro-site/files"), {
    recursive: true,
  });
  writeFileSync(join(root, "hull/template/pieces/astro-site/files/moved.txt"), "a\nb\nc\nd\n");
  git("add", "-A");
  git("commit", "-qm", "base");
  mkdirSync(join(root, "hull/template/pieces/secrets/files"), {
    recursive: true,
  });
  git(
    "mv",
    "hull/template/pieces/astro-site/files/moved.txt",
    "hull/template/pieces/secrets/files/moved.txt",
  );
  git("commit", "-qm", "move");
  // git's own rename detection would list only the new path.
  assert.equal(
    git("diff", "--name-only", "-M", "HEAD~1...HEAD").trim(),
    "hull/template/pieces/secrets/files/moved.txt",
  );
  const r = spawnSync(
    "node",
    [join(root, "hull/scripts/affected-combos.mjs"), "--base", "HEAD~1"],
    {
      cwd: root,
      encoding: "utf8",
    },
  );
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(JSON.parse(r.stdout), ["site", "site-web", "web-secrets"]);
});

test("scheduled combos are never selected, even for base or all-changing files", () => {
  const withScheduled = [
    ...combos,
    { name: "heavy", pieces: ["base", "tauri-app"], scheduled: true },
  ];
  assert.deepEqual(affectedCombos(["template/pieces/tauri-app/files/x"], withScheduled), []);
  assert.deepEqual(affectedCombos(["template/pieces/base/files/x"], withScheduled), [
    "base",
    "web",
  ]);
  assert.deepEqual(affectedCombos(["scripts/render.mjs"], withScheduled), ["base", "web"]);
});

test("real combos: hono-worker selects web, astro-site selects site and site-web", () => {
  const real = loadCombos().combos;
  assert.deepEqual(affectedCombos(["template/pieces/hono-worker/files/x"], real), [
    "web",
    "web-circleci",
    "web-circleci-only",
    "web-secrets",
  ]);
  assert.deepEqual(affectedCombos(["template/pieces/astro-site/files/x"], real), [
    "site",
    "site-web",
  ]);
  assert.deepEqual(affectedCombos(["template/pieces/secrets/files/x"], real), ["web-secrets"]);
  assert.deepEqual(affectedCombos(["template/pieces/rust-service/files/x"], real), [
    "mobile",
    "service",
  ]);
  for (const piece of ["postgres", "fly"])
    assert.deepEqual(affectedCombos([`template/pieces/${piece}/files/x`], real), ["service"]);
  assert.deepEqual(affectedCombos(["template/pieces/expo-app/files/x"], real), ["mobile"]);
  assert.deepEqual(affectedCombos(["template/pieces/preact-app/files/x"], real), [
    "mobile",
    "service",
    "site-web",
    "web",
    "web-circleci",
    "web-circleci-only",
    "web-secrets",
  ]);
  assert.deepEqual(affectedCombos(["template/pieces/ui-storybook/files/x"], real), [
    "site-web",
    "web",
  ]);
  assert.deepEqual(
    affectedCombos(["template/pieces/base/files/x"], real),
    real.filter((c) => !c.scheduled && !c.template).map((c) => c.name),
  );
  assert.deepEqual(
    affectedCombos(["scripts/check-single-vite.mjs"], real),
    real.filter((c) => !c.scheduled).map((c) => c.name),
  );
});

const mixed = [
  { name: "base", pieces: ["base"] },
  { name: "cli", pieces: ["base", "rust-cli:cli"] },
  {
    name: "rust",
    template: "template-rust",
    pieces: ["base", "rust-cli:cli"],
    vars: {},
  },
  { name: "rust-lib", template: "template-rust", pieces: ["base"], vars: {} },
];

test("template-rust pieces select only template-rust combos with that piece", () => {
  assert.deepEqual(affectedCombos(["template-rust/pieces/rust-cli/files/src/x.rs"], mixed), [
    "rust",
  ]);
  assert.deepEqual(affectedCombos(["template/pieces/rust-cli/files/src/x.rs"], mixed), ["cli"]);
});

test("template-rust base, manifest and other files select every template-rust combo only", () => {
  for (const f of [
    "template-rust/pieces/base/files/Cargo.toml.jinja",
    "template-rust/splice.toml",
    "template-rust/migrations/0.3.0.toml",
  ]) {
    assert.deepEqual(affectedCombos([f], mixed), ["rust", "rust-lib"], f);
  }
  assert.deepEqual(affectedCombos(["template/splice.toml"], mixed), ["base", "cli"]);
  assert.deepEqual(affectedCombos(["scripts/lib/ci-tasks.mjs"], mixed), [
    "base",
    "cli",
    "rust",
    "rust-lib",
  ]);
});

test("real combos: the template-rust circleci pieces select the rust circleci combos only", () => {
  const real = loadCombos().combos;
  assert.deepEqual(affectedCombos(["template-rust/pieces/circleci/files/x"], real), [
    "rust-circleci",
    "rust-circleci-only",
  ]);
  assert.deepEqual(affectedCombos(["template-rust/pieces/circleci-only/files/x"], real), [
    "rust-circleci-only",
  ]);
  assert.deepEqual(affectedCombos(["template-rust/pieces/rust-cli/files/x"], real), [
    "rust",
    "rust-circleci",
    "rust-circleci-only",
  ]);
});
