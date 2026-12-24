// Release, workflow, header and image hardening of both templates.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import YAML from "yaml";
import { mkTmp } from "./helpers.mjs";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const read = (p) => readFileSync(join(ROOT, p), "utf8");
const walk = (dir) =>
  readdirSync(join(ROOT, dir)).flatMap((e) => {
    const p = `${dir}/${e}`;
    return statSync(join(ROOT, p)).isDirectory() ? walk(p) : [p];
  });
/** Every file both templates ship, except the coordination piece (tested on its own). */
const FILES = ["template/pieces", "template-rust/pieces"]
  .flatMap(walk)
  .filter((f) => !f.startsWith("template/pieces/coordination/"));

const RELEASE = "template/pieces/base/files/.github/workflows/release.yml";
const RUST_RELEASE = "template-rust/pieces/base/files/.github/workflows/release.yml";
const WF = YAML.parse(read(RELEASE));
const script = (job) => job.steps.map((s) => s.run ?? "").join("\n");

test("release.yml: the npm publish job has id-token and only publishes packed tarballs", () => {
  const { npm, pack } = WF.jobs;
  assert.equal(npm.permissions["id-token"], "write");
  assert.ok(npm.needs.includes("pack"));
  assert.ok(!npm.steps.some((s) => /checkout|pnpm\/action-setup/.test(s.uses ?? "")));
  assert.doesNotMatch(script(npm), /pnpm|turbo|stage\.mjs|npm (install|ci|run|pack)\b/);
  assert.match(script(npm), /npm publish "\$tgz" .*--ignore-scripts/);
  assert.equal(pack.permissions?.["id-token"], undefined);
  assert.equal(pack.environment, undefined);
  assert.match(script(pack), /pnpm turbo run build test/);
  assert.match(script(pack), /stage\.mjs/);
  assert.match(script(pack), /npm pack /);
});

test("release.yml: plan refuses a tag whose commit is not on the default branch", async () => {
  const tmp = await mkTmp("release-tag-branch-");
  const guard = WF.jobs.plan.steps.find((s) => s.run?.includes("merge-base --is-ancestor"));
  assert.ok(guard, "plan has the ancestor check");
  const names = WF.jobs.plan.steps.map((s) => s.run ?? s.uses);
  assert.ok(names.indexOf(guard.run) < names.findIndex((r) => r?.includes("release-plan.mjs")));
  assert.equal(guard.env.DEFAULT_BRANCH, "${{ github.event.repository.default_branch }}");
  const git = (...a) =>
    execFileSync(
      "git",
      ["-C", tmp, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...a],
      { encoding: "utf8" },
    ).trim();
  git("init", "-q", "-b", "main");
  git("commit", "-q", "--allow-empty", "-m", "a");
  const onMain = git("rev-parse", "HEAD");
  git("update-ref", "refs/remotes/origin/main", onMain);
  git("commit", "-q", "--allow-empty", "-m", "b");
  const offMain = git("rev-parse", "HEAD");
  const run = (sha) =>
    spawnSync("bash", ["-e", "-c", guard.run], {
      cwd: tmp,
      env: { ...process.env, GITHUB_SHA: sha, DEFAULT_BRANCH: "main" },
    }).status;
  assert.equal(run(onMain), 0);
  assert.notEqual(run(offMain), 0);
});

test("template-rust release.yml: publish has 45 minutes", () => {
  assert.equal(YAML.parse(read(RUST_RELEASE)).jobs.publish["timeout-minutes"], 45);
});

test("keelstack actions are the monorepo's v0.30.0, pinned by SHA", () => {
  const sha = "d4f998363f07415ec61b8ab5c3c0f67c0072e6e4";
  const seen = new Set();
  for (const f of [...FILES, "scripts/lib/ci-tasks.mjs"]) {
    for (const [, ref, at] of read(f).matchAll(
      /uses: (keelstackhq\/\S+?)@(\S+ # \S+?)(?=\s|"|$)/g,
    )) {
      assert.match(ref, /^keelstackhq\/keelstack\/(hoard|hoist\/secrets|splice\/action)$/, f);
      assert.equal(at, `${sha} # v0.30.0`, f);
      seen.add(ref);
    }
  }
  assert.equal(seen.size, 3);
  const pins = read("template-rust/pieces/base/files/pins.toml");
  for (const tool of ["splice", "bosun", "hoist"])
    assert.match(pins, new RegExp(`^${tool} = "0\\.30\\.0"$`, "m"));
});

test("checkouts do not leave the token in .git/config (release prepare pushes, so it does)", () => {
  const workflows = FILES.filter((f) => /\.github\/workflows\/[^/]+$/.test(f));
  let n = 0;
  for (const f of workflows) {
    const lines = read(f).split("\n");
    for (let i = 0; i < lines.length; i++) {
      if (!lines[i].includes("uses: actions/checkout@")) continue;
      const block = lines
        .slice(i, i + 8)
        .join("\n")
        .split(/\n\s*- /)[0];
      if (/token: \$\{\{ steps\.app\.outputs\.token/.test(block)) continue;
      assert.match(block, /persist-credentials: false/, `${f}:${i + 1}`);
      n++;
    }
  }
  assert.ok(n > 10, `${n} checkouts`);
});

test("renovate preset never automerges github-actions updates", () => {
  const rules = JSON.parse(read("renovate/default.json")).packageRules;
  const last = rules.findLastIndex((r) => r.automerge === true);
  const off = rules.findLastIndex(
    (r) => r.automerge === false && r.matchManagers?.includes("github-actions"),
  );
  assert.ok(off > last, "a later rule turns automerge off");
});

test("hono-worker sends secure headers", () => {
  const dir = "template/pieces/hono-worker/files/src";
  assert.match(read(`${dir}/index.ts`), /app\.use\(secureHeaders\(\)\)/);
  assert.match(read(`${dir}/index.test.ts`), /x-content-type-options/);
});

test("preact-app and astro-site seed public/_headers with a starter CSP", () => {
  for (const piece of ["preact-app", "astro-site"]) {
    const text = read(`template/pieces/${piece}/files/public/_headers`);
    assert.match(text, /^\/\*$/m);
    assert.match(text, /X-Content-Type-Options: nosniff/);
    assert.match(text, /Referrer-Policy: strict-origin-when-cross-origin/);
    assert.match(
      text,
      /Content-Security-Policy-Report-Only: .*default-src 'self'.*frame-ancestors 'none'/,
    );
    assert.match(read(`template/pieces/${piece}/piece.toml`), /^seed = \[.*"public\/\*\*"/m);
  }
});

test("Dockerfiles pin base images by digest, one digest per tag", () => {
  const digests = new Map();
  let n = 0;
  for (const f of FILES.filter((x) => /\/Dockerfile(\.jinja)?$/.test(x))) {
    for (const [, image] of read(f).matchAll(/^FROM (\S+)/gm)) {
      if (image === "scratch") continue;
      const m = /^([a-z]+:[\w.-]+)@(sha256:[0-9a-f]{64})$/.exec(image);
      assert.ok(m, `${f}: ${image}`);
      assert.equal(digests.get(m[1]) ?? m[2], m[2], `${f}: ${m[1]}`);
      digests.set(m[1], m[2]);
      n++;
    }
  }
  assert.equal(n, 3);
});

test("rust-service has a request timeout with an env override", () => {
  for (const t of ["template", "template-rust"]) {
    const dir = `${t}/pieces/rust-service/files`;
    assert.match(read(`${dir}/Cargo.toml.jinja`), /tower-http = .*"timeout"/, t);
    assert.match(read(`${dir}/src/app.rs`), /TimeoutLayer::with_status_code/, t);
    const config = readdirSync(join(ROOT, dir, "src")).find((f) => f.startsWith("config.rs"));
    assert.match(read(`${dir}/src/${config}`), /REQUEST_TIMEOUT_SECS/, t);
    assert.match(read(`${dir}/AGENTS.md`), /REQUEST_TIMEOUT_SECS/, t);
  }
});

test("the generated README has a Develop section", () => {
  for (const f of [
    "template/pieces/base/files/README.md.jinja",
    "template-rust/pieces/base/files/README.md",
  ])
    assert.match(read(f), /^## Develop$/m, f);
});
