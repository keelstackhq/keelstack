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
  at,
  message: formatMessage({ agent: "codex", branch, issues, paths: ["apps/web/src/dm"], ...extra }),
});
/** A branch with these claim commits, and other commits at the times in `more`. */
const onBranch = (name, commits, more = []) => ({
  name,
  commits,
  activity: [...commits.map((c) => c.at), ...more],
});
const live = (over) => liveClaims({ branches: [], prs: [], now: 1000, ...over });
const held = (...commits) => live({ branches: [onBranch("wp/a", commits)] });
const pr = (at) => [{ number: 9, branch: "wp/a", at, body: "" }];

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
    ends: [],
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

test("claims and releases count in the order they were made", () => {
  const taken = claim("wp/a", [1], 1);
  const released = claim("wp/a", [], 1, { paths: [], release: "all" });
  assert.equal(live({ branches: [onBranch("wp/a", [taken, released])] }).length, 0);
  assert.equal(live({ branches: [onBranch("wp/a", [released, taken])] }).length, 1);
});

test("closing words count, plain mentions do not", () => {
  assert.deepEqual(closedBy("Closes #1\nfixes #2, see #3. Resolved: #4"), [1, 2, 4]);
  assert.deepEqual(closedBy(null), []);
});

test("a claim ends after the time limit, unless its branch has an open PR", () => {
  const commits = [claim("wp/a", [1], 0)];
  const now = TTL_MS + 1;
  const count = (over, more) =>
    live({ branches: [onBranch("wp/a", commits, more)], ...over }).length;
  assert.equal(count({ now: TTL_MS }), 1);
  assert.equal(count({ now }), 0);
  assert.equal(count({ now }, [5]), 1, "a later commit renews");
  assert.equal(count({ now: 9 * TTL_MS, prs: pr(1) }), 1);
  assert.equal(count({ now, ttl: Infinity }), 1);
});

test("a claim that ended stays ended, whatever the branch does later", () => {
  const late = 2 * TTL_MS;
  const branches = [onBranch("wp/a", [claim("wp/a", [1, 2], 0), claim("wp/a", [1], late)], [late])];
  const found = live({ branches, now: late });
  assert.deepEqual(
    found.map((c) => [c.issues, c.at]),
    [[[1], late]],
  );
  const prs = [{ number: 9, branch: "wp/a", at: late, body: "" }];
  assert.equal(live({ branches, prs, now: late }).length, 1);
});

test("an open PR counts although its author never claimed", () => {
  const prs = [{ number: 1902, branch: "wp/x", at: 5, body: "Closes #1239" }];
  const [found] = conflicts(
    { agent: "orchestrator", branch: "mine", issues: [1239], paths: ["apps/web"] },
    live({ prs }),
  );
  assert.deepEqual([found.agent, found.issues], ["PR #1902", [1239]]);
});

test("a claim counts on its own branch only, not where a copy of it lands", () => {
  const commits = [claim("wp/a", [1], 1)];
  assert.equal(live({ branches: [onBranch("wp/a-r2", commits)] }).length, 0);
});

test("release gives back some issues or everything", () => {
  const back = (release, at) => claim("wp/a", [], at, { paths: [], release });
  const some = [claim("wp/a", [1, 2], 1), back([1], 2)];
  assert.deepEqual(held(...some)[0].issues, [2]);
  const noIssue = claim("wp/a", [], 0);
  assert.equal(held(noIssue, ...some).length, 2, "files alone stay held");
  assert.equal(held(noIssue, claim("wp/a", [5], 3), back("last", 4)).length, 1);
  assert.deepEqual(held(...some, back("all", 3)), []);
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

const IDENTITY = {
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@example.com",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@example.com",
};

/** An origin with two clones, `a` on wp/a and `b` on wp/b. */
function clones() {
  const dir = mkTmp("claims-");
  const env = {
    ...process.env,
    CLAIMS_SETTLE_MS: "300",
    PATH: `${dir}:${process.env.PATH}`,
    ...IDENTITY,
  };
  const git = (cwd, ...args) => execFileSync("git", args, { cwd, env, encoding: "utf8" });
  const run = (cwd, ...args) => {
    const extra = typeof args.at(-1) === "object" ? args.pop() : {};
    const options = { cwd, env: { ...env, ...extra }, encoding: "utf8" };
    return spawnSync(process.execPath, [SCRIPT, ...args], options);
  };
  const [a, b] = [join(dir, "a"), join(dir, "b")];
  /** What `gh api` answers; no open PRs until a test says otherwise. */
  const gh = (body) => writeFileSync(join(dir, "gh"), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  gh("echo '[]'");
  // The remote has a GitHub name, and git finds it in the folder next door.
  const github = (cwd) => {
    git(cwd, "config", `url.${join(dir, "o.git")}.insteadOf`, "https://github.com/o/r.git");
    git(cwd, "config", "remote.origin.url", "https://github.com/o/r.git");
  };
  git(dir, "init", "-q", "--bare", "-b", "main", "o.git");
  git(dir, "clone", "-q", "o.git", "a");
  github(a);
  git(a, "checkout", "-q", "-B", "main");
  git(a, "commit", "-q", "--allow-empty", "-m", "start");
  git(a, "push", "-q", "origin", "main");
  git(dir, "clone", "-q", "o.git", "b");
  github(b);
  assert.equal(run(a, ...take("codex")).status, 2, "not on main");
  git(a, "checkout", "-q", "-b", "wp/a");
  git(b, "checkout", "-q", "-b", "wp/b");
  return { a, b, gh, git, run };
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
  assert.equal(run(a, "release", "--issues", "99").status, 2);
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

/** A row of the pulls API; `from` is the repo of its branch, null when that was deleted. */
const openPr = (ref, body, from = "o/r") => ({
  number: 3,
  head: { ref, repo: from && { full_name: from } },
  base: { repo: { full_name: "o/r" } },
  created_at: "2026-01-01T00:00:00Z",
  body,
});

test("a PR from a fork claims nothing and keeps no claim of a same-named branch alive", () => {
  const { a, b, gh, run } = clones();
  const rows = [openPr("x", "Closes #5", "evil/r"), openPr("wp/a", "", "evil/r")];
  gh(`echo '${JSON.stringify([...rows, openPr("y", "Closes #6", null)])}'`);
  const early = { GIT_COMMITTER_DATE: new Date(Date.now() - 2 * TTL_MS).toISOString() };
  assert.equal(run(a, ...take("codex"), early).status, 0);
  const r = run(b, "check", "--issues", "5,6,7");
  assert.equal(r.status, 0, r.stdout + r.stderr);
});

test("issues are never called free while open PRs cannot be read", () => {
  const { b, gh, run } = clones();
  gh("exit 1");
  const r = run(b, "check", "--issues", "5");
  assert.equal(r.status, 2);
  assert.doesNotMatch(r.stdout, /free/);
  assert.match(r.stderr, /cannot tell whether #5/);
  assert.equal(run(b, "check", "--paths", "docs").status, 0, "PRs hold no paths");
  const taken = run(b, ...take("codex"));
  assert.equal(taken.status, 0, "an agent without gh can still claim");
  assert.match(taken.stderr, /cannot tell whether #7/);
});

test("open PRs are read through gh; without them an old claim still counts", () => {
  const { a, b, gh, run } = clones();
  gh(`echo '${JSON.stringify([openPr("wp/z", "Closes #5")])}'`);
  const taken = run(b, "check", "--issues", "5");
  assert.equal(taken.status, 1, taken.stderr);
  assert.match(taken.stdout, /PR #3/);
  const early = { GIT_COMMITTER_DATE: new Date(Date.now() - 2 * TTL_MS).toISOString() };
  assert.equal(run(a, ...take("codex"), early).status, 0);
  assert.equal(run(b, "check", "--issues", "7").status, 0);
  gh("exit 1");
  const blind = run(b, "check", "--issues", "7");
  assert.equal(blind.status, 1);
  assert.match(blind.stderr, /open PRs could not be read/);
});

test("a claim that ran out does not outrank the agent that took over", () => {
  const { a, b, git, run } = clones();
  const old = new Date(Date.now() - TTL_MS - 60_000).toISOString();
  const early = { GIT_COMMITTER_DATE: old };
  assert.equal(run(a, ...take("codex"), early).status, 0);
  assert.equal(run(b, ...take("claude-ext")).status, 0);
  assert.equal(run(a, "take", "--agent", "codex", "--issues", "1", "--paths", "docs").status, 0);
  git(a, "tag", "wp/a");
  assert.equal(run(a, ...take("codex")).status, 1, "a tag of the same name changes nothing");
  assert.equal(run(b, ...take("claude-ext")).status, 0);
});

test("a late push does not bring back a claim that somebody took over", () => {
  const { a, b, git, run } = clones();
  const ago = (minutes) => ({
    GIT_COMMITTER_DATE: new Date(Date.now() - minutes * 60_000).toISOString(),
  });
  assert.equal(run(a, ...take("codex"), ago(240)).status, 0);
  assert.equal(run(b, ...take("claude-ext"), ago(30)).status, 0);
  // Work that went on locally without a pause of 3 hours, pushed only now.
  for (const minutes of [180, 120, 60, 5])
    execFileSync("git", ["commit", "-q", "--allow-empty", "-m", "work"], {
      cwd: a,
      env: { ...process.env, ...IDENTITY, ...ago(minutes) },
    });
  git(a, "push", "-q", "origin", "wp/a");
  const { claims } = JSON.parse(run(b, "list", "--json").stdout);
  assert.deepEqual(
    claims.map((c) => c.branch),
    ["wp/b"],
  );
  assert.equal(run(b, ...take("claude-ext")).status, 0, "the new holder can renew");
  assert.equal(run(a, ...take("codex")).status, 1, "the old holder is told");
  assert.equal(run(b, "release").status, 0);
  assert.equal(run(a, ...take("codex")).status, 0, "a new claim of the old holder counts");
});

test("a takeover still counts after its branch was merged and deleted", () => {
  for (const [target, squash] of [
    ["integration", false],
    ["main", false],
    ["main", true],
  ]) {
    const { a, b, git, run } = clones();
    const ago = (minutes) => ({
      GIT_COMMITTER_DATE: new Date(Date.now() - minutes * 60_000).toISOString(),
    });
    assert.equal(run(a, ...take("codex"), ago(240)).status, 0);
    assert.equal(
      run(b, "take", "--agent", "ext", "--issues", "1", "--paths", "x", ago(40)).status,
      0,
    );
    assert.equal(run(b, ...take("ext"), ago(30)).status, 0);
    if (squash) {
      const all = git(b, "log", "--reverse", "--format=* %B", "origin/main..");
      git(b, "reset", "-q", "--hard", "origin/main");
      git(b, "commit", "-q", "--allow-empty", "-m", `squashed (#3)\n\n${all}`);
    }
    git(b, "push", "-q", "origin", `HEAD:${target}`, ":wp/b");
    for (const minutes of [180, 120, 60, 5])
      execFileSync("git", ["commit", "-q", "--allow-empty", "-m", "work"], {
        cwd: a,
        env: { ...process.env, ...IDENTITY, ...ago(minutes) },
      });
    git(a, "push", "-q", "origin", "wp/a");
    assert.deepEqual(JSON.parse(run(b, "list", "--json").stdout).claims, [], `${target} ${squash}`);
  }
});

/** Puts areas.json on a branch of origin, from a clone that goes back to its own branch. */
function publishAreas(cwd, git, branch, areas) {
  const own = git(cwd, "branch", "--show-current").trim();
  git(cwd, "checkout", "-q", "-B", branch, "origin/main");
  mkdirSync(join(cwd, "docs/coordination"), { recursive: true });
  writeFileSync(join(cwd, "docs/coordination/areas.json"), JSON.stringify(areas));
  git(cwd, "add", "docs");
  git(cwd, "commit", "-q", "-m", "areas");
  git(cwd, "push", "-q", "origin", branch);
  git(cwd, "checkout", "-q", own);
}
const ops = (agent) => [{ agent, paths: ["ops"] }];

test("a branch older than areas.json still sees the areas and shared branches of origin", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "main", { integration: ["dev"], areas: ops("codex") });
  const taken = run(b, "check", "--agent", "ext", "--paths", "ops/a.sh");
  assert.equal(taken.status, 1, taken.stderr);
  assert.match(taken.stdout, /codex {2}standing area/);
  assert.equal(taken.stderr, "");
  git(b, "checkout", "-q", "-b", "dev");
  const shared = run(b, "take", "--agent", "ext", "--paths", "x");
  assert.equal(shared.status, 2);
  assert.match(shared.stderr, /not on dev/);
});

test("the integration branch decides on areas, not the default branch or an old copy", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "main", { integration: ["dev"], areas: ops("codex") });
  git(b, "pull", "-q", "origin", "main");
  publishAreas(a, git, "dev", { integration: ["dev"], areas: ops("ext") });
  assert.equal(run(b, "check", "--agent", "ext", "--paths", "ops").status, 0);
  assert.equal(run(b, "check", "--agent", "codex", "--paths", "ops").status, 1);
});

test("a leftover integration branch does not hide the areas of the default branch", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "integration", { integration: ["integration"], areas: [] });
  publishAreas(a, git, "main", { integration: [], areas: ops("codex") });
  const check = () => run(b, "check", "--agent", "ext", "--paths", "ops").status;
  assert.equal(check(), 1);
  // An old checkout that still names the leftover changes nothing.
  mkdirSync(join(b, "docs/coordination"), { recursive: true });
  writeFileSync(join(b, "docs/coordination/areas.json"), '{"integration":["integration"]}');
  assert.equal(check(), 1);
});

test("an integration branch that only this checkout names adds its areas", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "integration", { integration: ["integration"], areas: [] });
  publishAreas(a, git, "main", { integration: ["integration"], areas: [] });
  publishAreas(a, git, "next", { integration: ["next"], areas: ops("codex") });
  git(b, "pull", "-q", "origin", "next");
  assert.equal(run(b, "check", "--agent", "ext", "--paths", "ops").status, 1);
});

test("the default branch is found by any name, also without origin/HEAD", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "develop", { integration: [], areas: ops("codex") });
  git(join(a, "../o.git"), "symbolic-ref", "HEAD", "refs/heads/develop");
  git(b, "remote", "set-head", "origin", "-d");
  assert.equal(run(b, "check", "--agent", "ext", "--paths", "ops").status, 1);
});

test("a claim merged into the default branch is over, whatever that branch is called", () => {
  const { a, b, git, run } = clones();
  git(a, "push", "-q", "origin", "main:develop");
  git(join(a, "../o.git"), "symbolic-ref", "HEAD", "refs/heads/develop");
  assert.equal(run(a, ...take("codex")).status, 0);
  assert.equal(run(b, "check", "--issues", "7").status, 1);
  git(a, "push", "-q", "origin", "wp/a:develop");
  const r = run(b, "check", "--issues", "7");
  assert.equal(r.status, 0, r.stdout + r.stderr);
});

test("a default branch that changed on origin is noticed, although origin/HEAD is old", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "develop", { integration: [], areas: ops("codex") });
  git(b, "remote", "set-head", "origin", "main");
  git(join(a, "../o.git"), "symbolic-ref", "HEAD", "refs/heads/develop");
  assert.equal(run(b, "check", "--agent", "ext", "--paths", "ops").status, 1);
});

test("a default branch that lists itself does not add its old areas to the integration branch", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "main", { integration: ["main", "dev"], areas: ops("codex") });
  publishAreas(a, git, "dev", { integration: ["main", "dev"], areas: ops("ext") });
  assert.equal(run(b, "check", "--agent", "ext", "--paths", "ops").status, 0);
  publishAreas(a, git, "main", { integration: ["main"], areas: ops("codex") });
  git(a, "push", "-q", "origin", ":dev");
  assert.equal(run(b, "check", "--agent", "ext", "--paths", "ops").status, 1, "alone it decides");
});

test("a broken areas.json is named with its branch", () => {
  const { a, b, git, run } = clones();
  publishAreas(a, git, "main", { areas: 5 });
  const r = run(b, "check", "--paths", "ops");
  assert.equal(r.status, 2);
  assert.match(r.stderr, /areas\.json on origin\/main/);
});

test("without areas.json anywhere a warning says that areas are unknown", () => {
  const { a, b, git, run } = clones();
  const r = run(b, "check", "--paths", "ops");
  assert.equal(r.status, 0);
  assert.match(r.stderr, /areas\.json.*unknown/);
  // The name the piece ships with is tried, although nothing here points at it.
  publishAreas(a, git, "integration", { integration: ["integration"], areas: ops("codex") });
  assert.equal(run(b, "check", "--paths", "ops").status, 1);
});

test("a second look that fails says that the claim is out but not confirmed", () => {
  const { a, git, run } = clones();
  // The push still succeeds; every fetch after it asks a repo that is not there.
  hook(
    a,
    'git config remote.origin.pushurl "$(git config remote.origin.url)"; git config remote.origin.url /gone',
  );
  const r = run(a, ...take("codex"));
  assert.equal(r.status, 2);
  assert.match(r.stderr, /claimed, but not confirmed/);
  assert.match(
    git(a, "ls-remote", "--heads", git(a, "config", "remote.origin.pushurl").trim()),
    /wp\/a/,
  );
});

test("signature output in git log does not hide a lost race", () => {
  const { a, b, git, run } = clones();
  const gpg = join(a, "gpg");
  const status = "[GNUPG:] GOODSIG 0 t\\n[GNUPG:] SIG_CREATED ";
  writeFileSync(
    gpg,
    `#!/bin/sh\nprintf '${status}\\n' >&2\nprintf '${status}\\n'\ncat >/dev/null\necho '-----BEGIN PGP SIGNATURE-----'\n`,
    { mode: 0o755 },
  );
  git(b, "config", "gpg.program", gpg);
  git(b, "config", "commit.gpgsign", "true");
  git(b, "config", "log.showSignature", "true");
  const message = formatMessage({ agent: "codex", branch: "wp/a", issues: [7], paths: ["apps"] });
  git(a, "commit", "-q", "--allow-empty", "-m", message);
  hook(b, `cd "${a}" && git push -q origin wp/a`);
  const r = run(b, ...take("claude-ext"));
  assert.match(git(b, "cat-file", "commit", "HEAD"), /gpgsig/, r.stderr);
  assert.equal(r.status, 1, r.stdout + r.stderr);
});
