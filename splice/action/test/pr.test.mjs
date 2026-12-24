// Runs pr.sh as action.yml does, against a local bare remote, a depth-1 checkout and a stub `gh`.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../pr.sh", import.meta.url));
const BOT = "41898282+github-actions[bot]@users.noreply.github.com";
const HUMAN = "ann@example.com";
const BRANCH = "splice/update";

const GH = `#!/usr/bin/env bash
echo "$*" >> "$GH_LOG"
case "$1 $2" in
  "pr list") jq -r "\${@: -1}" <<< "$PRS" ;; # the last argument is the --jq filter
  "pr create" | "pr edit") echo "https://example.invalid/pull/1" ;;
  "repo view") echo main ;;
esac
`;

function setup(t) {
  const root = mkdtempSync(join(tmpdir(), "splice-pr-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const env = { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" };
  const git = (dir, ...args) => {
    const r = spawnSync("git", ["-C", dir, ...args], { encoding: "utf8", env });
    assert.equal(r.status, 0, `git ${args.join(" ")}\n${r.stderr}`);
    return r.stdout.trim();
  };
  const origin = join(root, "origin.git");
  const dev = join(root, "dev");
  const clone = join(root, "clone");
  git(root, "init", "-q", "--bare", "-b", "main", origin);
  git(root, "init", "-q", "-b", "main", dev);
  git(dev, "remote", "add", "origin", origin);
  const commit = (file, author = HUMAN, committer = author) => {
    writeFileSync(join(dev, file), "x\n");
    git(dev, "add", "-A");
    git(dev, "-c", "user.name=x", "-c", `user.email=${committer}`, "commit", "-q", "-m", file, `--author=x <${author}>`);
  };
  const push = (branch) => git(dev, "push", "-q", "origin", `HEAD:refs/heads/${branch}`);
  for (const f of ["base1", "base2", "base3"]) commit(f);
  push("main");
  const bin = join(root, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "gh"), GH);
  chmodSync(join(bin, "gh"), 0o755);
  const log = join(root, "gh.log");
  const output = join(root, "output");
  const body = join(root, "body.md");
  for (const f of [log, output, body]) writeFileSync(f, "");
  // The bot branch as an earlier run left it: one commit per [author, committer] on `main`.
  const botBranch = (...people) => {
    git(dev, "switch", "-q", "-c", "work");
    people.forEach(([author, committer], i) => commit(`pr${i}`, author, committer));
    push(BRANCH);
    git(dev, "switch", "-q", "main");
  };
  const checkout = (...args) =>
    git(root, "-c", "protocol.file.allow=always", "clone", "-q", ...args, `file://${origin}`, clone);
  const run = (mode, extra = {}) => {
    if (!existsSync(clone)) checkout("--depth=1");
    if (mode === "push") writeFileSync(join(clone, "updated"), "x\n");
    const r = spawnSync("bash", [script, mode], {
      encoding: "utf8",
      cwd: root,
      env: {
        ...env,
        PATH: `${bin}:${process.env.PATH}`,
        // A consumer job may set its own identity; the bot's commits must still be the bot's.
        GIT_AUTHOR_NAME: "job",
        GIT_AUTHOR_EMAIL: "job@example.com",
        GIT_COMMITTER_NAME: "job",
        GIT_COMMITTER_EMAIL: "job@example.com",
        GH_LOG: log,
        GITHUB_OUTPUT: output,
        BRANCH,
        LABELS: "",
        WORKDIR: clone,
        TITLE: "chore: splice update",
        BODY_FILE: body,
        PRS: JSON.stringify([
          ...(extra.FORK_PR ? [{ number: +extra.FORK_PR, isCrossRepository: true }] : []),
          ...(extra.PR_NUMBER ? [{ number: +extra.PR_NUMBER, isCrossRepository: false }] : []),
        ]),
        ...extra,
      },
    });
    return { ...r, gh: readFileSync(log, "utf8"), output: readFileSync(output, "utf8") };
  };
  const tip = (branch = BRANCH) => git(origin, "for-each-ref", "--format=%(objectname)", `refs/heads/${branch}`);
  // Push a human commit to the bot branch right after the script fetched (and before it pushes).
  const raceAfterFetch = () => {
    checkout("--depth=1");
    git(dev, "switch", "-q", "work");
    commit("late");
    const late = git(dev, "rev-parse", "HEAD");
    const hook = join(clone, ".git/hooks/reference-transaction");
    mkdirSync(join(clone, ".git/hooks"), { recursive: true });
    writeFileSync(
      hook,
      `#!/usr/bin/env bash
[ "$1" = committed ] && grep -q "refs/remotes/origin/${BRANCH}" || exit 0
unset GIT_DIR
git -C "${dev}" push -q origin "work:refs/heads/${BRANCH}"
`,
    );
    chmodSync(hook, 0o755);
    return late;
  };
  return { git, origin, dev, clone, commit, push, botBranch, checkout, run, tip, raceAfterFetch };
}

function assertUntouched(r, before, after) {
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /^::warning::.*splice\/update.*delete the branch/m);
  assert.equal(after, before);
  assert.doesNotMatch(r.gh, /pr (create|edit|close|comment)/);
  assert.equal(r.output, "");
}

test("push: no remote branch, pushes one bot commit and opens the PR", (t) => {
  const s = setup(t);
  const r = s.run("push");
  assert.equal(r.status, 0, r.stderr);
  assert.equal(s.git(s.origin, "log", "-1", "--format=%ae %ce", BRANCH), `${BOT} ${BOT}`);
  assert.equal(s.git(s.origin, "rev-list", "--count", `main..${BRANCH}`), "1");
  assert.match(r.gh, /^pr create --base main --head splice\/update/m);
  assert.match(r.output, /^url=https:\/\/example\.invalid\/pull\/1$/m);
});

test("push: a branch with only bot commits is rewritten, also when main moved on", (t) => {
  const s = setup(t);
  s.botBranch([BOT], [BOT]);
  const before = s.tip();
  s.commit("base4");
  s.push("main");
  const r = s.run("push", { PR_NUMBER: "1" });
  assert.equal(r.status, 0, r.stderr);
  assert.doesNotMatch(r.stdout, /::warning::/);
  assert.notEqual(s.tip(), before);
  assert.equal(s.git(s.origin, "rev-list", "--count", `main..${BRANCH}`), "1");
  assert.match(r.gh, /^pr edit 1 /m);
});

test("push: a second run over the bot's own push is not blocked by the job's git identity", (t) => {
  const s = setup(t);
  assert.equal(s.run("push").status, 0);
  s.git(s.clone, "switch", "-q", "main");
  const r = s.run("push", { PR_NUMBER: "1" });
  assert.equal(r.status, 0, r.stderr);
  assert.doesNotMatch(r.stdout, /::warning::/);
});

for (const [name, people] of [
  ["a human commit on top", [[BOT], [HUMAN]]],
  ["a human commit under a bot commit", [[BOT], [HUMAN], [BOT]]],
  ["a human author with the bot as committer", [[HUMAN, BOT]]],
  ["a bot author with a human committer", [[BOT, HUMAN]]],
]) {
  test(`push: ${name} stays`, (t) => {
    const s = setup(t);
    s.botBranch(...people);
    const before = s.tip();
    assertUntouched(s.run("push", { PR_NUMBER: "1" }), before, s.tip());
  });

  test(`close: ${name} stays`, (t) => {
    const s = setup(t);
    s.botBranch(...people);
    const before = s.tip();
    assertUntouched(s.run("close", { PR_NUMBER: "1" }), before, s.tip());
  });
}

test("push: a full clone works too", (t) => {
  const s = setup(t);
  s.botBranch([BOT], [HUMAN], [BOT]);
  s.checkout();
  const before = s.tip();
  assertUntouched(s.run("push"), before, s.tip());
});

test("push: a commit pushed after the check is refused by the lease", (t) => {
  const s = setup(t);
  s.botBranch([BOT]);
  const late = s.raceAfterFetch();
  assertUntouched(s.run("push", { PR_NUMBER: "1" }), late, s.tip());
});

test("close: a commit pushed after the check is refused by the lease", (t) => {
  const s = setup(t);
  s.botBranch([BOT]);
  const late = s.raceAfterFetch();
  assertUntouched(s.run("close", { PR_NUMBER: "1" }), late, s.tip());
});

test("push: an unreachable remote and a rejected push fail", (t) => {
  const s = setup(t);
  s.checkout("--depth=1");
  s.git(s.clone, "remote", "set-url", "origin", `file://${s.origin}-gone`);
  assert.notEqual(s.run("push").status, 0);
  s.git(s.clone, "remote", "set-url", "origin", `file://${s.origin}`);
  mkdirSync(join(s.origin, "hooks"), { recursive: true });
  writeFileSync(join(s.origin, "hooks/pre-receive"), "#!/bin/sh\nexit 1\n");
  chmodSync(join(s.origin, "hooks/pre-receive"), 0o755);
  const r = s.run("push");
  assert.notEqual(r.status, 0);
  assert.doesNotMatch(r.stdout, /::warning::/);
  assert.doesNotMatch(r.gh, /pr create/);
});

test("push: the default branch is refused as bot branch", (t) => {
  const s = setup(t);
  const before = s.tip("main");
  const r = s.run("push", { BRANCH: "main" });
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /default branch/);
  assert.equal(s.tip("main"), before);
});

test("close: a bot-only branch is deleted and its PR closed", (t) => {
  const s = setup(t);
  s.botBranch([BOT]);
  const r = s.run("close", { PR_NUMBER: "1" });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(s.tip(), "");
  assert.match(r.gh, /^pr comment 1 --body Already up to date\.$/m);
  assert.match(r.gh, /^pr close 1$/m);
});

test("close: without an open PR nothing happens", (t) => {
  const s = setup(t);
  s.botBranch([BOT]);
  const before = s.tip();
  const r = s.run("close");
  assert.equal(r.status, 0, r.stderr);
  assert.equal(s.tip(), before);
  assert.doesNotMatch(r.gh, /pr (comment|close)/);
});

test("action.yml pushes and closes only through pr.sh", () => {
  const yml = readFileSync(new URL("../action.yml", import.meta.url), "utf8");
  assert.match(yml, /run: bash "\$GITHUB_ACTION_PATH\/pr\.sh" push$/m);
  assert.match(yml, /run: bash "\$GITHUB_ACTION_PATH\/pr\.sh" close$/m);
  assert.doesNotMatch(yml, /git .*push|--delete-branch/);
});

test("a fork's pull request with the same branch name is not the bot's", (t) => {
  const s = setup(t);
  s.botBranch([BOT, BOT]);
  const r = s.run("close", { FORK_PR: "7" });
  assert.equal(r.status, 0, r.stderr);
  assert.doesNotMatch(r.gh, /pr (close|comment)/);
});
