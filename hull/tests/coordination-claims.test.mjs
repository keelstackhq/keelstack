// Work claims between agents (COORDINATION.md section 9, piece `coordination`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { mkTmp } from "./helpers.mjs";
import {
  TTL_MS,
  closedBy,
  conflicts,
  formatMessage,
  liveClaims,
  lost,
  parseMessage,
  parsePaths,
  pathsOverlap,
} from "../template/pieces/coordination/files/scripts/claims.mjs";

const SCRIPT = join(
  dirname(fileURLToPath(import.meta.url)),
  "../template/pieces/coordination/files/scripts/claims.mjs",
);
const claim = (branch, issues, at, extra = {}) => ({
  sha: `${branch}-${at}`,
  at,
  message: formatMessage({ agent: "codex", branch, issues, paths: ["apps/web/src/dm"], ...extra }),
});
const live = (over) => liveClaims({ commits: [], tips: new Map(), prs: [], now: 1000, ...over });

const other = (at, branch = "wp/z") => [{ at, branch }];
const take = (agent) => ["take", "--agent", agent, "--issues", "7", "--paths", "apps/web"];

test("a claim survives the trip through a commit message", () => {
  const m = parseMessage(
    formatMessage({ agent: "codex", branch: "wp/a", issues: [1, 22], paths: ["a/b", "c"] }),
  );
  assert.deepEqual(m, {
    branch: "wp/a",
    agent: "codex",
    issues: [1, 22],
    paths: ["a/b", "c"],
    release: null,
  });
  assert.equal(parseMessage("fix: mentions #12\n"), null);
});

test("paths overlap by folder, not by prefix", () => {
  assert.ok(pathsOverlap("apps/web/src", "apps/web/src/dm"));
  assert.ok(!pathsOverlap("apps/web/src/dm", "apps/web/src/dms"));
  assert.deepEqual(parsePaths("./a/, b ,a"), ["a", "b"]);
});

test("closing words count, plain mentions do not", () => {
  assert.deepEqual(closedBy("Closes #1\nfixes #2, see #3. Resolved: #4"), [1, 2, 4]);
  assert.deepEqual(closedBy(null), []);
});

test("a claim ends after the time limit, unless its branch has an open PR", () => {
  const commits = [claim("wp/a", [1], 0)];
  const tips = new Map([["wp/a", 0]]);
  const now = TTL_MS + 1;
  assert.equal(live({ commits, tips, now: TTL_MS }).length, 1);
  assert.equal(live({ commits, tips, now }).length, 0);
  assert.equal(live({ commits, tips: new Map([["wp/a", 5]]), now }).length, 1);
  const prs = [{ number: 9, branch: "wp/a", at: 1, body: "Closes #1" }];
  assert.equal(live({ commits, tips, prs, now }).length, 1);
  assert.equal(live({ commits, tips: new Map(), now: 1 }).length, 0, "deleted branch");
});

test("an open PR counts although its author never claimed", () => {
  const prs = [{ number: 1902, branch: "wp/x", at: 5, body: "Closes #1239" }];
  const [found] = conflicts(
    { agent: "orchestrator", branch: "mine", issues: [1239], paths: ["apps/web"] },
    live({ prs }),
  );
  assert.deepEqual([found.agent, found.issues], ["PR #1902", [1239]]);
});

test("a stacked branch does not claim again what it carries", () => {
  const c = claim("wp/a", [1], 1);
  const tips = new Map([
    ["wp/a", 1],
    ["wp/a-r2", 2],
  ]);
  assert.deepEqual(
    live({ commits: [c, { ...c }], tips }).map((x) => x.branch),
    ["wp/a"],
  );
});

test("release gives back some issues or everything", () => {
  const tips = new Map([["wp/a", 3]]);
  const commits = [claim("wp/a", [1, 2], 1), claim("wp/a", [], 2, { paths: [], release: [1] })];
  assert.deepEqual(live({ commits, tips })[0].issues, [2]);
  const noIssue = claim("wp/a", [], 0);
  assert.equal(live({ commits: [noIssue, ...commits], tips }).length, 2, "files alone stay held");
  const undone = claim("wp/a", [], 4, { paths: [], release: "last" });
  assert.equal(live({ commits: [noIssue, claim("wp/a", [5], 3), undone], tips }).length, 1);
  commits.push(claim("wp/a", [], 3, { paths: [], release: "all" }));
  assert.deepEqual(live({ commits, tips }), []);
});

test("files conflict between agents, issues between all branches, areas for everyone else", () => {
  const claims = [{ agent: "codex", branch: "wp/a", at: 1, issues: [1], paths: ["apps/web"] }];
  const want = { agent: "codex", branch: "wp/b", issues: [2], paths: ["apps/web/src"] };
  assert.equal(conflicts(want, claims).length, 0);
  assert.equal(conflicts({ ...want, agent: "claude-ext" }, claims).length, 1);
  assert.equal(conflicts({ ...want, issues: [1] }, claims).length, 1);
  assert.equal(conflicts({ ...want, branch: "wp/a", issues: [1] }, claims).length, 0);
  const areas = [{ agent: "orchestrator", paths: ["apps/web/src/integrations"] }];
  assert.equal(conflicts(want, [], areas).length, 1);
  assert.equal(conflicts({ ...want, agent: "orchestrator" }, [], areas).length, 0);
});

test("the earlier claim wins; after a slow push any other claim wins", () => {
  const mine = { at: 10, branch: "wp/m" };
  assert.equal(lost(mine, other(9), false).length, 1);
  assert.equal(lost(mine, other(11), false).length, 0);
  assert.equal(lost(mine, other(11), true).length, 1);
  assert.equal(lost(mine, other(10), false).length, 0);
  assert.equal(lost(mine, other(10, "wp/a"), false).length, 1);
});

test("two clones: the second is told who holds the issue, and gets it after the release", () => {
  const dir = mkTmp("claims-");
  const env = {
    ...process.env,
    CLAIMS_SETTLE_MS: "300",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_NOSYSTEM: "1",
    ...Object.fromEntries(
      ["AUTHOR", "COMMITTER"].flatMap((w) => [
        [`GIT_${w}_NAME`, "t"],
        [`GIT_${w}_EMAIL`, "t@example.com"],
      ]),
    ),
  };
  const git = (cwd, ...args) => execFileSync("git", args, { cwd, env, encoding: "utf8" });
  const run = (cwd, ...args) =>
    spawnSync(process.execPath, [SCRIPT, ...args], { cwd, env, encoding: "utf8" });
  git(dir, "init", "-q", "--bare", "-b", "main", "o.git");
  git(dir, "clone", "-q", "o.git", "a");
  const [a, b] = [join(dir, "a"), join(dir, "b")];
  git(a, "checkout", "-q", "-B", "main");
  git(a, "commit", "-q", "--allow-empty", "-m", "start");
  git(a, "push", "-q", "origin", "main");
  git(dir, "clone", "-q", "o.git", "b");
  assert.equal(run(a, ...take("codex")).status, 2, "not on main");
  git(a, "checkout", "-q", "-b", "wp/a");
  git(b, "checkout", "-q", "-b", "wp/b");
  writeFileSync(join(a, "half-done.txt"), "x");
  git(a, "add", "half-done.txt");
  const first = run(a, ...take("codex"));
  assert.equal(first.status, 0, first.stderr);
  assert.match(git(a, "status", "--porcelain"), /^A {2}half-done.txt/, "staged work stays out");
  const second = run(b, ...take("claude-ext"));
  assert.equal(second.status, 1, second.stderr);
  assert.match(second.stdout, /taken: .*codex {2}wp\/a {2}#7/);
  assert.equal(git(b, "log", "--oneline").trim().split("\n").length, 1, "nothing claimed");
  assert.equal(run(a, "release", "--agent", "codex").status, 0);
  assert.equal(run(b, "check", "--issues", "7", "--paths", "apps/web").status, 0);
});
