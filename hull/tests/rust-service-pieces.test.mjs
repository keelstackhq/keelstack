import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { parse as parseToml } from "smol-toml";
import YAML from "yaml";
import { loadTemplate } from "../scripts/lib/manifest.mjs";
import { REAL_TEMPLATE, assertInstanceNotes, lineCount, renderCombo } from "./helpers.mjs";
import { assertSameBranches } from "./invariants.mjs";

const read = (dir, rel) => readFile(join(dir, rel), "utf8");
const byPath = (result) => Object.fromEntries(result.changes.map((c) => [c.path, c.class]));
const ALL = ["base", "preact-app:web", "rust-service", "postgres", "fly"];
const t = await loadTemplate(REAL_TEMPLATE);

test("manifests: rust-service, postgres and fly require what they extend", () => {
  const svc = t.pieces.get("rust-service");
  assert.equal(svc.target, "crates/{{ service }}");
  assert.notEqual(svc.multiple, true);
  assert.deepEqual(svc.requires, ["base"]);
  assert.equal(svc.vars.service.default, "server");
  assert.equal(svc.vars.web.default, "web");
  const pg = t.pieces.get("postgres");
  assert.deepEqual(pg.requires, ["rust-service"]);
  assert.equal(pg.target, "crates/{{ service }}");
  const fly = t.pieces.get("fly");
  assert.deepEqual(fly.requires, ["rust-service"]);
  assert.ok(!fly.target);
  assert.equal(fly.vars.region.default, "fra");
});

test("base chains carry rust-service identically to rust-tool", () => {
  const root = join(REAL_TEMPLATE, "pieces/base/files");
  for (const f of [
    "Cargo.toml.jinja",
    "turbo.json.jinja",
    ".github/scripts/rust-affected.mjs.jinja",
  ])
    assertSameBranches(join(root, f));
});

test("rust-service alone: workspace, toolchain, crate classes, no database", async () => {
  const { dir, result } = await renderCombo(["base", "rust-service"]);
  const cls = byPath(result);
  assert.equal(cls["Cargo.toml"], "owned");
  assert.equal(cls["rust-toolchain.toml"], "owned");
  assert.ok(cls[".github/scripts/rust-affected.mjs"]);
  assert.match(await read(dir, "Cargo.toml"), /members = \[\n {2}"crates\/\*",\n\]/);
  for (const f of ["Cargo.toml", "package.json", "deny.local.toml", "turbo.json"])
    assert.ok(cls[`crates/server/${f}`], f);
  assert.equal(cls["crates/server/Cargo.toml"], "shared");
  assert.equal(cls["crates/server/Dockerfile"], "owned");
  assert.equal(cls["crates/server/Dockerfile.dockerignore"], "owned");
  assert.equal(cls["crates/server/src/main.rs"], "seed");
  assert.ok(!cls["crates/server/migrations/0001_init.sql"]);
  const cargo = parseToml(await read(dir, "crates/server/Cargo.toml"));
  assert.deepEqual(Object.keys(cargo.dependencies).sort(), [
    "axum",
    "tokio",
    "tower-http",
    "tracing",
    "tracing-subscriber",
  ]);
  const main = await read(dir, "crates/server/src/main.rs");
  assert.doesNotMatch(main, /mod db|sqlx/);
  assert.doesNotMatch(main, /\n\n\n/);
  assert.match(main, /Some\("migrate"\)/);
  assert.match(main, /with_graceful_shutdown/);
  assert.match(main, /\.json\(\)/);
  assert.match(await read(dir, "crates/server/src/app.rs"), /"\/healthz"/);
});

test("config reads the environment only; no config file, no flags", async () => {
  const { dir } = await renderCombo(["base", "rust-service", "postgres"]);
  const config = await read(dir, "crates/server/src/config.rs");
  for (const key of ["PORT", "LOG_LEVEL", "STATIC_DIR", "DATABASE_URL"])
    assert.match(config, new RegExp(`lookup\\("${key}"\\)`));
  assert.doesNotMatch(config, /read_to_string|File::/);
});

test("rustls only: no openssl or native-tls dependency, deny.toml bans them", async () => {
  const { dir } = await renderCombo(ALL);
  const cargo = parseToml(await read(dir, "crates/server/Cargo.toml"));
  for (const name of ["openssl", "openssl-sys", "native-tls", "reqwest"])
    assert.ok(!(name in cargo.dependencies), name);
  assert.deepEqual(cargo.dependencies.sqlx["default-features"], false);
  assert.ok(cargo.dependencies.sqlx.features.includes("tls-rustls-ring-webpki"));
  assert.ok(cargo.dependencies.sqlx.features.includes("postgres"));
  const deny = await read(dir, "crates/server/deny.toml");
  assert.match(deny, /CDLA-Permissive-2\.0/, "webpki-roots license");
  for (const c of ["openssl", "openssl-sys", "native-tls"]) assert.match(deny, new RegExp(c));
  for (const [name, spec] of Object.entries(cargo.dependencies)) {
    const v = typeof spec === "string" ? spec : spec.version;
    assert.match(v, /^=\d/, `${name} is pinned exactly`);
  }
});

test("Dockerfile: multi-stage static musl scratch image, non-root, SPA copied, no platform code", async () => {
  const { dir } = await renderCombo(ALL);
  const df = await read(dir, "crates/server/Dockerfile");
  assert.equal([...df.matchAll(/^FROM /gm)].length, 3);
  assert.match(df, /^FROM scratch$/m);
  assert.match(df, /crt-static/);
  assert.match(df, /^USER 65532:65532$/m);
  assert.match(df, /^CMD \["\/server"\]$/m);
  assert.match(df, /COPY --from=web \/src\/apps\/web\/dist \/srv\/web/);
  assert.match(df, /^ENV STATIC_DIR=\/srv\/web$/m);
  assert.doesNotMatch(df.replace(/^#.*$/gm, ""), /fly|aws|gcp|google/i);
  const alone = await read(
    (await renderCombo(["base", "rust-service"])).dir,
    "crates/server/Dockerfile",
  );
  assert.equal([...alone.matchAll(/^FROM /gm)].length, 2);
  assert.doesNotMatch(alone, /STATIC_DIR|apps\//);
});

test("var names reach the Dockerfile and fly files", async () => {
  const { dir } = await renderCombo(["base", "preact-app:site", "rust-service", "fly"], {
    service: "api",
    web: "site",
    app: "shop",
    region: "ams",
  });
  assert.match(await read(dir, "crates/api/Dockerfile"), /apps\/site\/dist/);
  const fly = parseToml(await read(dir, "fly.toml"));
  assert.equal(fly.app, "shop");
  assert.equal(fly.primary_region, "ams");
  assert.equal(fly.build.dockerfile, "crates/api/Dockerfile");
  assert.equal(fly.deploy.release_command, "/api migrate");
  assert.equal(parseToml(await read(dir, "fly.staging.toml")).app, "shop-staging");
});

test("postgres: sqlx migrations, build.rs, per-test database helper, plain SQL only", async () => {
  const { dir, result } = await renderCombo(ALL);
  const cls = byPath(result);
  assert.equal(cls["crates/server/build.rs"], "owned");
  assert.equal(cls["crates/server/src/db/testing.rs"], "owned");
  assert.equal(cls["crates/server/src/db/mod.rs"], "seed");
  assert.equal(cls["crates/server/migrations/0001_init.sql"], "seed");
  const main = await read(dir, "crates/server/src/main.rs");
  assert.match(main, /db::migrate\(&pool\)/);
  assert.match(
    await read(dir, "crates/server/src/db/mod.rs"),
    /sqlx::migrate!\("\.\/migrations"\)/,
  );
  const testing = await read(dir, "crates/server/src/db/testing.rs");
  assert.match(testing, /CREATE DATABASE/);
  assert.match(testing, /DROP DATABASE IF EXISTS .* WITH \(FORCE\)/);
  assert.doesNotMatch(
    await read(dir, "crates/server/migrations/0001_init.sql"),
    /CREATE EXTENSION/i,
  );
});

test("CI: the Postgres service container only with the postgres piece", async () => {
  const withPg = YAML.parse(await read((await renderCombo(ALL)).dir, ".github/workflows/ci.yml"));
  const job = withPg.jobs.ci;
  assert.match(job.services.postgres.image, /^postgres:/);
  assert.ok(job.services.postgres.options.includes("pg_isready"));
  assert.equal(job.env.DATABASE_URL, "postgres://postgres:postgres@localhost:5432/postgres");
  assert.deepEqual(job.services.postgres.ports, ["5432:5432"]);
  const without = YAML.parse(
    await read((await renderCombo(["base", "rust-service"])).dir, ".github/workflows/ci.yml"),
  );
  assert.equal(without.jobs.ci.services, undefined);
  assert.equal(without.jobs.ci.env.DATABASE_URL, undefined);
  const turbo = JSON.parse(await read((await renderCombo(ALL)).dir, "crates/server/turbo.json"));
  assert.deepEqual(turbo.tasks.test.passThroughEnv, ["DATABASE_URL"]);
});

test("fly: two machines, no volume, rolling, healthz checks, one config per environment", async () => {
  const { dir, result } = await renderCombo(ALL);
  const cls = byPath(result);
  assert.equal(cls["fly.toml"], "seed");
  assert.equal(cls["fly.staging.toml"], "seed");
  assert.equal(cls["scripts/deploy.sh"], "owned");
  assert.equal(cls["docs/deploy.md"], "owned");
  for (const f of ["fly.toml", "fly.staging.toml"]) {
    const fly = parseToml(await read(dir, f));
    assert.equal(fly.primary_region, "fra");
    assert.equal(fly.http_service.min_machines_running, 2);
    assert.equal(fly.mounts, undefined);
    assert.equal(fly.deploy.strategy, "rolling");
    assert.equal(fly.deploy.release_command, "/server migrate");
    assert.equal(fly.http_service.checks[0].path, "/healthz");
    assert.doesNotMatch(await read(dir, f), /FLY_API_TOKEN|DATABASE_URL\s*=/);
  }
});

test("deploy: no FLY_API_TOKEN in GitHub (D-032); script needs it from a secrets wrapper", async () => {
  const { dir } = await renderCombo(ALL);
  for (const f of [".github/workflows/ci.yml", ".github/workflows/release.yml"])
    assert.doesNotMatch(await read(dir, f), /FLY_API_TOKEN/);
  const script = await read(dir, "scripts/deploy.sh");
  assert.match(script, /hoist secrets exec/);
  assert.match(script, /sops exec-env/);
  assert.match(script, /FLY_API_TOKEN:-/);
  const doc = await read(dir, "docs/deploy.md");
  assert.match(doc, /ONE target/);
  assert.match(
    doc,
    /hoist secrets exec --env prod --keys FLY_API_TOKEN -- bash scripts\/deploy\.sh/,
  );
  for (const word of ["ECS", "App Runner", "Cloud Run", "Kubernetes", "migrate"])
    assert.match(doc, new RegExp(word));
});

test("instance notes: rust-service AGENTS.md owned within 20 lines", async () => {
  await assertInstanceNotes(["base", "rust-service"], "crates/server");
  const { dir } = await renderCombo(["base", "rust-service"]);
  assert.ok(lineCount(await read(dir, "AGENTS.md")) <= 60);
});
