// Work claims between agents (COORDINATION.md section 9, piece `coordination`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { mkTmp } from "./helpers.mjs";
import {
  TTL_MS,
  closedBy,
  conflicts,
  formatMessage,
  issuesArg,
  liveClaims,
  lost,
  parseMessage,
  parsePaths,
  pathsArg,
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
  assert.deepEqual(parsePaths("./a/, b ,a c"), ["a", "b", "c"]);
});

test("a folder pattern means the folder, `.` the whole repo", () => {
  assert.deepEqual(parsePaths("src/**, src/*, ./src/, src//, a//b, a/./b, ., **"), [
    "src",
    "a/b",
    ".",
  ]);
  assert.ok(pathsOverlap(".", "apps/web"));
  assert.deepEqual(pathsArg("app/[id]/page.tsx"), ["app/[id]/page.tsx"]);
  for (const bad of ["src/*.ts", "src/{a,b}", "/etc", "../x", " , "])
    assert.throws(() => pathsArg(bad), bad);
});

test("issues that are not plain numbers are refused, not guessed", () => {
  assert.deepEqual(issuesArg("#5, 9 5"), [5, 9]);
  assert.deepEqual(issuesArg(undefined), []);
  for (const bad of ["5-9", "abc", "", "7a"]) assert.throws(() => issuesArg(bad), bad);
});

test("within one second the order of the commits counts, not their names", () => {
  const tips = new Map([["wp/a", 1]]);
  const back = { paths: [], release: "all" };
  for (const [x, y] of ["ab", "ba"]) {
    const taken = { ...claim("wp/a", [1], 1), sha: x };
    const released = { ...claim("wp/a", [], 1, back), sha: y };
    assert.equal(live({ commits: [taken, released], tips }).length, 0);
    assert.equal(live({ commits: [released, taken], tips }).length, 1);
  }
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

const hook = (cwd, body) =>
  writeFileSync(join(cwd, ".git/hooks/pre-push"), `#!/bin/sh\nunset GIT_DIR\n${body}\n`, {
    mode: 0o755,
  });

/** An origin with two clones, `a` on wp/a and `b` on wp/b. */
function clones() {
  const dir = mkTmp("claims-");
  const env = {
    ...process.env,
    CLAIMS_SETTLE_MS: "300",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_AUTHOR_NAME: "t",
    GIT_AUTHOR_EMAIL: "t@example.com",
    GIT_COMMITTER_NAME: "t",
    GIT_COMMITTER_EMAIL: "t@example.com",
  };
  const git = (cwd, ...args) => execFileSync("git", args, { cwd, env, encoding: "utf8" });
  const run = (cwd, ...args) => {
    const extra = typeof args.at(-1) === "object" ? args.pop() : {};
    const options = { cwd, env: { ...env, ...extra }, encoding: "utf8" };
    return spawnSync(process.execPath, [SCRIPT, ...args], options);
  };
  const [a, b] = [join(dir, "a"), join(dir, "b")];
  git(dir, "init", "-q", "--bare", "-b", "main", "o.git");
  git(dir, "clone", "-q", "o.git", "a");
  git(a, "checkout", "-q", "-B", "main");
  git(a, "commit", "-q", "--allow-empty", "-m", "start");
  git(a, "push", "-q", "origin", "main");
  git(dir, "clone", "-q", "o.git", "b");
  assert.equal(run(a, ...take("codex")).status, 2, "not on main");
  git(a, "checkout", "-q", "-b", "wp/a");
  git(b, "checkout", "-q", "-b", "wp/b");
  return { a, b, git, run };
}

test("two clones: the second is told who holds the issue, and gets it after the release", () => {
  const { a, b, git, run } = clones();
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

test("a claim that lost the race is given back", () => {
  const { a, b, git, run } = clones();
  // The other agent committed earlier, and its push lands between our look and our push.
  const message = formatMessage({ agent: "codex", branch: "wp/a", issues: [7], paths: ["apps"] });
  git(a, "commit", "-q", "--allow-empty", "-m", message);
  hook(b, `cd "${a}" && git push -q origin wp/a`);
  const r = run(b, ...take("claude-ext"));
  assert.equal(r.status, 1, r.stdout + r.stderr);
  assert.match(git(b, "log", "-1", "--format=%B"), /^Claim-Release: last$/m);
  const { claims } = JSON.parse(run(b, "list", "--json").stdout);
  assert.deepEqual(
    claims.map((c) => c.branch),
    ["wp/a"],
  );
});

test("a refused push claims nothing and keeps staged work", () => {
  const { b, git, run } = clones();
  hook(b, "exit 1");
  writeFileSync(join(b, "half-done.txt"), "x");
  git(b, "add", "half-done.txt");
  assert.equal(run(b, ...take("codex")).status, 2);
  assert.equal(git(b, "log", "--oneline").trim().split("\n").length, 1);
  assert.match(git(b, "status", "--porcelain"), /^A {2}half-done.txt/);
});

test("a refused release or give-back says that the claim is still live", () => {
  const { a, b, git, run } = clones();
  const message = formatMessage({ agent: "codex", branch: "wp/a", issues: [7], paths: ["apps"] });
  git(a, "commit", "-q", "--allow-empty", "-m", message);
  // The first push of b goes through, after the one of a; the second is refused.
  hook(b, `[ -e pushed ] && exit 1; touch pushed; cd "${a}" && git push -q origin wp/a`);
  const taken = run(b, ...take("claude-ext"));
  assert.equal(taken.status, 2);
  assert.match(taken.stdout, /taken: .*wp\/a/);
  assert.match(taken.stderr, /still live/);
  const released = run(b, "release");
  assert.equal(released.status, 2);
  assert.match(released.stderr, /still live/);
});

test("extra words, a broken area and the reader's git settings never turn taken into free", () => {
  const { a, b, git, run } = clones();
  assert.equal(run(a, ...take("codex")).status, 0);
  assert.equal(run(b, "check", "--issues", "5", "7").status, 2);
  assert.equal(run(b, "check", "--paths", "docs", "apps/web").status, 2);
  git(b, "config", "grep.patternType", "fixed");
  assert.equal(run(b, "check", "--issues", "7").status, 1);
  mkdirSync(join(b, "docs/coordination"), { recursive: true });
  const areas = { areas: [{ agent: "codex", paths: ["ops/*.sh"] }] };
  writeFileSync(join(b, "docs/coordination/areas.json"), JSON.stringify(areas));
  assert.equal(run(b, "check", "--paths", "ops/a.sh").status, 2);
});

test("release gives back issues or the whole claim, and leaves a deleted branch alone", () => {
  const { a, b, git, run } = clones();
  assert.equal(run(a, ...take("codex")).status, 0);
  assert.equal(run(a, "release", "--paths", "apps/web").status, 2);
  assert.equal(run(b, "check", "--issues", "7").status, 1);
  git(a, "push", "-q", "origin", ":wp/a");
  assert.match(run(a, "release").stdout, /nothing is claimed/);
  assert.equal(git(a, "ls-remote", "--heads", "origin", "wp/a"), "");
});

test("no claim on a shared branch, no paths from a subfolder", () => {
  const { a, git, run } = clones();
  mkdirSync(join(a, "docs/coordination"), { recursive: true });
  writeFileSync(join(a, "docs/coordination/areas.json"), '{"integration":["dev"],"areas":[]}');
  git(a, "checkout", "-q", "-b", "dev");
  assert.equal(run(a, ...take("codex")).status, 2);
  assert.equal(run(join(a, "docs"), "check", "--paths", "coordination").status, 2);
});

test("open PRs are read through gh; without it a warning says so", () => {
  const { a, b, git, run } = clones();
  const bin = join(a, "bin");
  mkdirSync(bin);
  const rows = [
    { number: 3, head: { ref: "wp/z" }, created_at: "2026-01-01T00:00:00Z", body: "Closes #7" },
  ];
  const gh = (body) => writeFileSync(join(bin, "gh"), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  // Fetches stay local while the remote's name is one of GitHub's.
  git(b, "config", `url.${join(a, "../o.git")}.insteadOf`, "https://github.com/o/r.git");
  git(b, "config", "remote.origin.url", "https://github.com/o/r.git");
  const look = () => run(b, "check", "--issues", "7", { PATH: `${bin}:${process.env.PATH}` });
  gh(`echo '${JSON.stringify(rows)}'`);
  const taken = look();
  assert.equal(taken.status, 1, taken.stderr);
  assert.match(taken.stdout, /PR #3/);
  gh("exit 1");
  assert.match(look().stderr, /open PRs could not be read/);
});
