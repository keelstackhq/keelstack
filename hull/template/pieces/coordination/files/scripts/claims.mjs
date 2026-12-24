#!/usr/bin/env node
// Who works on what, readable by every agent without a message (COORDINATION.md section 9).
//   list    [--json]                                        live claims and standing areas
//   check   --issues 1,2 --paths a,b [--agent x]            exit 1 when one of them is taken
//   take    --agent x --issues 1,2 --paths a,b              check, then claim on the current branch
//   release [--agent x] [--issues 1,2]                      give back (no --issues: the whole claim)
// Exit: 0 free or done, 1 taken, 2 usage or git error.
// A claim is an empty commit with `Claim-*` trailers, pushed on the agent's own work branch. Every agent
// can push its own branch; not every agent can write labels or comments, so those are never the claim.
// Dependency-free.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";

const HOUR = 3_600_000;
/** A claim without an open PR ends this long after the last commit pushed to its branch. */
export const TTL_MS = 3 * HOUR;
/** How long `take` waits before it looks again for a claim pushed at the same moment. */
const SETTLE_MS = Number(process.env.CLAIMS_SETTLE_MS) || 8_000;
const AREAS_FILE = "docs/coordination/areas.json";

export const parseIssues = (text) => [
  ...new Set((String(text ?? "").match(/\d+/g) ?? []).map(Number)),
];

export const parsePaths = (text) => [
  ...new Set(
    String(text ?? "")
      .split(/[\s,]+/)
      .filter(Boolean)
      // `src/**`, `src/*`, `src/` and `src//` all mean the folder; `.` is the whole repo.
      .map((p) => posix.normalize(p.replace(/(^|\/)\*{1,2}$/, "$1")).replace(/(.)\/+$/, "$1")),
  ),
];

/** `--issues` as typed. A range or a word is refused: read loosely it would claim the wrong issues. */
export function issuesArg(text) {
  const parts = String(text ?? "")
    .split(/[\s,]+/)
    .filter(Boolean);
  const bad = parts.find((p) => !/^#?\d+$/.test(p));
  if (bad !== undefined || (text !== undefined && !parts.length))
    throw new Error(`--issues takes numbers like 12,34, not '${bad ?? text}'`);
  return parseIssues(parts.join(" "));
}

/** `--paths` as typed. What cannot be compared as a folder is refused, never reported as free. */
export function pathsArg(text) {
  const paths = parsePaths(text);
  const bad = paths.find(
    (p) => /[*?{}\\]/.test(p) || p.startsWith("/") || p.split("/").includes(".."),
  );
  if (bad !== undefined || (text !== undefined && !paths.length))
    throw new Error(`--paths takes files and folders of this repo, not '${bad ?? text}'`);
  return paths;
}

/** Same file or folder, or one inside the other. */
export const pathsOverlap = (a, b) =>
  a === b || a === "." || b === "." || a.startsWith(`${b}/`) || b.startsWith(`${a}/`);

/** Releases without issue numbers: everything of the branch, or only its latest claim. */
const WHOLE = new Set(["all", "last"]);

/** The claim or release a commit message carries, else null. */
export function parseMessage(message) {
  const field = (name) => new RegExp(`^${name}:[ \\t]*(.*)$`, "m").exec(message)?.[1].trim();
  const branch = field("Claim-Branch");
  if (!branch) return null;
  const released = field("Claim-Release");
  return {
    branch,
    agent: field("Claim-Agent") ?? "unknown",
    issues: parseIssues(field("Claim-Issues")),
    paths: parsePaths(field("Claim-Paths")),
    ends: endsOf(message),
    release: released === undefined ? null : WHOLE.has(released) ? released : parseIssues(released),
  };
}

export function formatMessage({ agent, branch, issues = [], paths = [], ends = [], release }) {
  const lines = [`Claim-Agent: ${agent}`, `Claim-Branch: ${branch}`];
  if (release) lines.push(`Claim-Release: ${WHOLE.has(release) ? release : numbers(release)}`);
  if (issues.length) lines.push(`Claim-Issues: ${numbers(issues)}`);
  if (paths.length) lines.push(`Claim-Paths: ${paths.join(", ")}`);
  if (ends.length) lines.push(`Claim-Ends: ${ends.join(" ")}`);
  return `chore: ${release ? "release" : "claim"} work\n\n${lines.join("\n")}\n`;
}

const numbers = (list) => list.map((n) => `#${n}`).join(" ");

/** The claims a message ends. A squash commit carries the messages of several claims. */
const endsOf = (message) =>
  [...message.matchAll(/^Claim-Ends:(.*)$/gm)].flatMap(
    (m) => m[1].match(/\b[0-9a-f]{40,64}\b/g) ?? [],
  );

/** The issues a PR body closes. */
export const closedBy = (body) =>
  [...String(body ?? "").matchAll(/\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?\s+#(\d+)/gi)].map(
    (m) => Number(m[1]),
  );

/** What a branch still holds after its own claims and releases, in the order it made them. */
function replay({ name, commits }) {
  let held = [];
  for (const c of commits) {
    const m = parseMessage(c.message);
    // A stacked or integration branch also carries the claims of others; those count on their own branch.
    if (m?.branch !== name) continue;
    if (m.release === "all") held = [];
    else if (m.release === "last") held = held.slice(0, -1);
    else if (m.release) {
      const back = new Set(m.release);
      held = held
        .map((h) => ({ ...h, issues: h.issues.filter((n) => !back.has(n)), had: h.issues.length }))
        .filter((h) => h.issues.length || !h.had);
    } else held = [...held, { ...m, at: c.at, sha: c.sha }];
  }
  return held.map(({ agent, branch, issues, paths, at, sha }) => ({
    agent,
    branch,
    issues,
    paths,
    at,
    sha,
  }));
}

/**
 * Whether the branch never paused longer than the limit since `at`. A claim that ended once stays ended:
 * somebody else may have taken the work, and a later commit must not outrank them.
 */
function unbroken(at, activity, prAt, now, ttl) {
  const end = prAt === undefined ? now : Math.max(at, prAt);
  let last = at;
  for (const t of [...activity.filter((x) => x > at && x < end), end].toSorted((a, b) => a - b)) {
    if (t - last > ttl) return false;
    last = t;
  }
  return true;
}

/**
 * The live claims, oldest first, and the expired ones.
 * branches: [{ name, commits: [{ sha, at, message }], activity: [time of each commit] }], commits parents first
 * (a claim and its release can share a second); prs: open ones [{ number, branch, at, body }]. An open PR
 * keeps the claims of its branch alive, and counts even when its author never claimed. ends: claims (sha) that
 * a takeover ended, also one whose own branch is gone by now.
 */
export function sortClaims({ branches, prs, now, ttl = TTL_MS, ends = [] }) {
  const prAt = new Map(prs.map((p) => [p.branch, p.at]));
  // Commit times cannot show a late push: a claim that somebody took over stays ended by their commit.
  const ended = new Set(ends);
  const claims = [];
  const expired = [];
  for (const b of branches)
    for (const c of replay(b)) {
      const live = !ended.has(c.sha) && unbroken(c.at, b.activity, prAt.get(b.name), now, ttl);
      (live ? claims : expired).push(c);
    }
  for (const p of prs) {
    const known = new Set(claims.filter((c) => c.branch === p.branch).flatMap((c) => c.issues));
    const issues = closedBy(p.body).filter((n) => !known.has(n));
    if (issues.length)
      claims.push({ agent: `PR #${p.number}`, branch: p.branch, issues, paths: [], at: p.at });
  }
  claims.sort((a, b) => a.at - b.at || (a.branch < b.branch ? -1 : 1));
  return { claims, expired };
}

export const liveClaims = (input) => sortClaims(input).claims;

/** What of `want` ({ agent, branch, issues, paths }) somebody else holds. */
export function conflicts(want, claims, areas = []) {
  const out = [];
  for (const c of claims) {
    if (c.branch === want.branch) continue;
    const issues = want.issues.filter((n) => c.issues.includes(n));
    // Sessions of one agent agree on files among themselves; an issue is still taken only once.
    const paths =
      c.agent === want.agent
        ? []
        : want.paths.filter((p) => c.paths.some((q) => pathsOverlap(p, q)));
    if (issues.length || paths.length)
      out.push({ agent: c.agent, branch: c.branch, at: c.at, sha: c.sha, issues, paths });
  }
  for (const a of areas) {
    if (a.agent === want.agent) continue;
    const paths = want.paths.filter((p) => a.paths.some((q) => pathsOverlap(p, q)));
    if (paths.length)
      out.push({ agent: a.agent, branch: "standing area", at: 0, issues: [], paths });
  }
  return out;
}

/**
 * The conflicts that make a pushed claim lose. The earlier claim wins, by time and then branch name.
 * After a slow push the other side may already have looked and not seen this claim, so then it wins.
 */
export const lost = (mine, found, slow) =>
  found.filter((f) => slow || f.at < mine.at || (f.at === mine.at && f.branch < mine.branch));

function git(args, { input, soft } = {}) {
  const r = spawnSync("git", args, { encoding: "utf8", input, maxBuffer: 1 << 28 });
  if (r.status === 0) return r.stdout;
  if (soft) return null;
  throw new Error(`git ${args[0]} failed: ${(r.stderr || String(r.error ?? "")).trim()}`);
}

function repoName() {
  const url = git(["config", "--get", "remote.origin.url"], { soft: true })?.trim() ?? "";
  return /github\.com[/:]([^/\s]+\/[^/\s]+?)(?:\.git)?\/?$/.exec(url)?.[1] ?? null;
}

/**
 * Open PRs of this repo's own branches, or null when GitHub cannot be read (the claims on branches still count).
 * Anybody can open a PR from a fork, so those reserve nothing.
 */
function openPrs() {
  const repo = repoName();
  if (!repo) return null;
  const all = [];
  for (let page = 1; ; page++) {
    const r = spawnSync("gh", ["api", `repos/${repo}/pulls?state=open&per_page=100&page=${page}`], {
      encoding: "utf8",
      maxBuffer: 1 << 28,
    });
    if (r.status !== 0) return null;
    const rows = JSON.parse(r.stdout);
    for (const p of rows) {
      // The base names this repo also after a rename; a deleted fork has no head repo.
      if (p.head.repo?.full_name !== p.base.repo.full_name) continue;
      all.push({
        number: p.number,
        branch: p.head.ref,
        at: Date.parse(p.created_at),
        body: p.body,
      });
    }
    if (rows.length < 100) return all;
  }
}

const LOG = ["log", "--no-show-signature"];

/** areas.json as a branch of origin has it (`name`), or as it lies here; null when there is none. */
function readAreas(root, name) {
  const file = join(root, AREAS_FILE);
  const text = name
    ? git(["show", `refs/remotes/origin/${name}:${AREAS_FILE}`], { soft: true })
    : existsSync(file) && readFileSync(file, "utf8");
  if (!text) return null;
  try {
    const { areas = [], integration = [] } = JSON.parse(text);
    return {
      areas: areas.map((a) => ({ ...a, paths: a.paths.flatMap(pathsArg) })),
      integration: integration.map(String),
    };
  } catch (e) {
    throw new Error(`${AREAS_FILE} ${name ? `on origin/${name}` : "here"}: ${e.message}`, {
      cause: e,
    });
  }
}

/** The default branch of origin. The local origin/HEAD is missing or old in many checkouts, so origin is asked. */
function defaultBranch() {
  const remote = git(["ls-remote", "--symref", "origin", "HEAD"], { soft: true }) ?? "";
  const asked = /^ref: refs\/heads\/(\S+)\s+HEAD$/m.exec(remote)?.[1];
  if (asked) return asked;
  const head = git(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"], { soft: true });
  return head?.trim().replace(/^origin\//, "") ?? "main";
}

/**
 * The standing areas, and the shared branches nobody claims on. A work branch can be older than the file, so
 * origin decides: the integration branches that the default branch names, or the default branch itself when
 * they have no file. Branches that only the copy here names add their areas, they never hide one.
 */
function readProject(root, main) {
  const here = readAreas(root);
  const onMain = readAreas(root, main);
  /** The versions on these branches and on every branch those name, by branch. */
  const follow = (start) => {
    const names = new Set(start);
    const found = new Map();
    // A Set also visits the names added on the way.
    for (const name of names) {
      const version = readAreas(root, name);
      if (!version) continue;
      found.set(name, version);
      for (const n of version.integration) names.add(n);
    }
    return found;
  };
  let deciding = follow(onMain?.integration ?? []);
  // The default branch is always shared; when it lists itself, its older areas still do not count.
  deciding.delete(main);
  if (!deciding.size && onMain) deciding.set(main, onMain);
  for (const [name, version] of follow(here?.integration ?? []))
    if (name !== main) deciding.set(name, version);
  // The name the file ships with, when nothing points at a branch that has it.
  if (!deciding.size) deciding = follow(["integration"]);
  if (!deciding.size && here) deciding.set("", here);
  if (!deciding.size)
    console.error(
      `warning: no ${AREAS_FILE} found; standing areas and shared branches are unknown`,
    );
  const versions = [...deciding.values()];
  const areas = new Map(versions.flatMap((v) => v.areas).map((a) => [JSON.stringify(a), a]));
  return {
    areas: [...areas.values()],
    shared: new Set(
      ["", "main", main].concat(
        ...[here, onMain, ...versions].map((version) => version?.integration ?? []),
      ),
    ),
  };
}

/** The commits of a range that have this claim line, parents first. */
const claimLog = (range, line = "Claim-Branch") =>
  git([
    ...LOG,
    "--topo-order",
    "--reverse",
    "--basic-regexp",
    `--grep=^${line}: `,
    "--format=%H%x1f%ct%x1f%B%x1e",
    ...range,
  ])
    .split("\x1e")
    .map((r) => r.trim().split("\x1f"))
    .filter((r) => r.length === 3)
    .map(([sha, at, message]) => ({ sha, at: Number(at) * 1000, message }));

/** Fetches, then reads the claims of every branch that have not reached the default branch. */
function load(root) {
  git(["fetch", "--quiet", "--prune", "origin", "+refs/heads/*:refs/remotes/origin/*"]);
  const names = new Set(
    git(["for-each-ref", "--format=%(refname:lstrip=3)", "refs/remotes/origin"]).trim().split("\n"),
  );
  const main = defaultBranch();
  const range = names.has(main) ? ["--not", `refs/remotes/origin/${main}`] : [];
  const claiming = new Set(
    claimLog(["--remotes=origin", ...range])
      .map((c) => parseMessage(c.message)?.branch)
      .filter((name) => names.has(name)),
  );
  const branches = [...claiming].map((name) => {
    const ref = `refs/remotes/origin/${name}`;
    const times = git([...LOG, "--first-parent", "--format=%ct", ref, ...range]);
    return {
      name,
      commits: claimLog([ref, ...range]),
      activity: times
        .trim()
        .split("\n")
        .map((t) => Number(t) * 1000),
    };
  });
  const prs = openPrs();
  if (prs === null)
    console.error("warning: open PRs could not be read; claims that look expired are shown too");
  return {
    prsRead: prs !== null,
    // Without the PRs nobody can tell whether an old claim still counts, so it does.
    ...sortClaims({
      branches,
      prs: prs ?? [],
      now: Date.now(),
      ttl: prs === null ? Infinity : TTL_MS,
      // Everywhere: the branch of a takeover may be merged and deleted by now.
      ends: claimLog(["--remotes=origin"], "Claim-Ends").flatMap((c) => endsOf(c.message)),
    }),
    ...readProject(root, main),
  };
}

const clock = (at) => (at ? `${new Date(at).toISOString().slice(0, 16)}Z` : "standing");

const describe = (c) =>
  [clock(c.at), c.agent, c.branch, numbers(c.issues), c.paths.join(", ")]
    .filter(Boolean)
    .join("  ");

function report(found) {
  for (const c of found) console.log(`taken: ${describe(c)}`);
  return 1;
}

const unknown = (issues) =>
  `cannot tell whether ${numbers(issues)} is taken by an open PR: no claim on a branch holds it, look at the PRs`;

const STILL_LIVE = "your claim is still live; update the branch and run release";

function push(message, branch, refused = "nothing is claimed; update the branch and try again") {
  // --only: whatever is staged stays staged and does not travel with the claim.
  git(["commit", "--quiet", "--allow-empty", "--only", "--no-verify", "-F", "-"], {
    input: message,
  });
  const at = Number(git([...LOG, "-1", "--format=%ct"])) * 1000;
  if (
    git(["push", "--quiet", "-u", "origin", `HEAD:refs/heads/${branch}`], { soft: true }) === null
  ) {
    git(["reset", "--quiet", "--soft", "HEAD~1"]);
    throw new Error(`the push was refused: ${refused}`);
  }
  return at;
}

function flags(argv) {
  const out = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--json") out.json = true;
    else if (["--agent", "--issues", "--paths"].includes(a)) {
      const v = argv[++i];
      if (v === undefined || v.startsWith("--")) throw new Error(`${a} needs a value`);
      out[a.slice(2)] = v;
    } else if (a.startsWith("--")) throw new Error(`unknown option ${a}`);
    else out._.push(a);
  }
  // An unquoted `src/*` or `--issues 5 7` arrives as extra words; dropping them would report "free".
  if (out._.length > 1)
    throw new Error(`unexpected '${out._[1]}': separate values with commas and quote patterns`);
  return out;
}

function main(argv) {
  const f = flags(argv);
  const root = git(["rev-parse", "--show-toplevel"]).trim();
  const branch = git(["branch", "--show-current"]).trim();
  if (f.paths !== undefined && git(["rev-parse", "--show-prefix"]).trim())
    throw new Error("--paths start at the root of the repo: run this there");
  const want = {
    agent: f.agent ?? "unknown",
    branch,
    issues: issuesArg(f.issues),
    paths: pathsArg(f.paths),
  };
  switch (f._[0]) {
    case "list": {
      const { claims, areas } = load(root);
      if (f.json) console.log(JSON.stringify({ claims, areas }, null, 2));
      else {
        for (const c of claims) console.log(describe(c));
        for (const a of areas) console.log(`standing  ${a.agent}  ${a.paths.join(", ")}`);
      }
      return 0;
    }
    case "check": {
      if (!want.issues.length && !want.paths.length) throw new Error("name --issues or --paths");
      const { claims, areas, prsRead } = load(root);
      const found = conflicts(want, claims, areas);
      if (found.length) return report(found);
      if (!prsRead && want.issues.length) throw new Error(unknown(want.issues));
      console.log("free");
      return 0;
    }
    case "take": {
      if (!f.agent) throw new Error("take needs --agent");
      if (!want.paths.length)
        throw new Error("take needs --paths (and --issues, if there are any)");
      const before = load(root);
      if (before.shared.has(branch))
        throw new Error(`claim on your own work branch, not on ${branch || "a detached HEAD"}`);
      const found = conflicts(want, before.claims, before.areas);
      if (found.length) return report(found);
      // Not every agent has gh, so this one may still claim, but it is told.
      if (!before.prsRead && want.issues.length) console.error(`warning: ${unknown(want.issues)}`);
      const started = Date.now();
      // Their owner may still push later work: this claim says that theirs were over.
      const ends = conflicts(want, before.expired).map((c) => c.sha);
      const at = push(formatMessage({ ...want, ends }), branch);
      const slow = Date.now() - started > SETTLE_MS;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, SETTLE_MS);
      let after;
      try {
        after = load(root);
      } catch (e) {
        throw new Error(
          `claimed, but not confirmed: run list, then go on or release (${e.message})`,
          { cause: e },
        );
      }
      const winners = lost({ at, branch }, conflicts(want, after.claims), slow);
      if (winners.length) {
        // Only what this call claimed goes back; an earlier claim on the branch stays.
        report(winners);
        push(
          formatMessage({ ...want, issues: [], paths: [], release: "last" }),
          branch,
          STILL_LIVE,
        );
        return 1;
      }
      console.log(`claimed on ${branch}: ${numbers(want.issues)}  ${want.paths.join(", ")}`);
      return 0;
    }
    case "release": {
      if (f.paths !== undefined)
        throw new Error("release takes --issues, or nothing to give back the whole claim");
      // Pushing here would also bring a deleted branch back.
      const own = load(root).claims.filter(
        (c) => c.branch === branch && !c.agent.startsWith("PR #"),
      );
      if (!own.length) {
        console.log(`nothing is claimed on ${branch}`);
        return 0;
      }
      const other = want.issues.filter((n) => !own.some((c) => c.issues.includes(n)));
      if (other.length) throw new Error(`${numbers(other)} is not claimed on ${branch}`);
      push(
        formatMessage({
          agent: want.agent,
          branch,
          release: f.issues ? want.issues : "all",
        }),
        branch,
        STILL_LIVE,
      );
      console.log("released");
      return 0;
    }
    default:
      throw new Error("usage: claims.mjs list | check | take | release (see the top of the file)");
  }
}

const isMain = () => {
  const entry = process.argv[1];
  if (!entry) return false;
  try {
    return realpathSync(entry) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
};
if (isMain()) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (e) {
    console.error(e.message);
    process.exitCode = 2;
  }
}
