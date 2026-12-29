import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vite-plus/test";
import { docHref, docs, readyDocs, sourceUrl } from "./docs";
import { facts, findRoot } from "./facts";

const num = (v: string): [number, number, number] => {
  const [a = 0, b = 0, c = 0] = v.split(".").map(Number);
  return [a, b, c];
};

const dir = new URL("../pages/docs/", import.meta.url);
const repos = [
  "hull",
  "splice",
  "bosun",
  "hoist",
  "hoard",
  "berth",
  "keel",
  "decisions",
  "rust-canary",
];
const fileFor = (slug: string) => (slug === "" ? "index.md" : `${slug}.md`);
const files = readdirSync(dir).filter((f) => f.endsWith(".md"));

describe("docs data", () => {
  it("has the twenty-one pages in order with unique slugs", () => {
    expect(docs.map((d) => d.slug)).toEqual([
      "",
      "start",
      "start-here",
      "start-project",
      "greenfield-bosun",
      "adopt",
      "getting-started",
      "cloud",
      "tasks",
      "plan-and-track",
      "ci",
      "risk",
      "operating-model",
      "update",
      "releases",
      "control-plane",
      "infra",
      "add-project",
      "system",
      "playbook",
      "troubleshooting",
    ]);
    expect(docs.map((d) => d.title)).toEqual([
      "Overview",
      "Start: pick your scenario",
      "Start here",
      "Start a project",
      "Greenfield repo with bosun",
      "Adopt an existing repo",
      "Getting started",
      "Cloud environment",
      "Tasks and sessions",
      "Plan and track",
      "CI and gates",
      "Risk and review",
      "Operating model",
      "Update",
      "Releases and updates",
      "Control plane and migrate",
      "Infrastructure and secrets",
      "Add a project",
      "System description",
      "Playbook",
      "Troubleshooting",
    ]);
    expect(new Set(docs.map((d) => d.slug)).size).toBe(docs.length);
  });

  it("ready entries and page files match", () => {
    for (const d of readyDocs()) expect(files).toContain(fileFor(d.slug));
    const ready = new Set(readyDocs().map((d) => fileFor(d.slug)));
    for (const f of files) expect(ready.has(f)).toBe(true);
  });

  it("ready entries have a summary and valid sources", () => {
    for (const d of readyDocs()) {
      expect(d.summary.trim()).not.toBe("");
      expect(d.sources.length).toBeGreaterThan(0);
      for (const s of d.sources) {
        const [repo, ...rest] = s.split("/");
        expect(rest.join("/")).not.toBe("");
        // A path in the monorepo that exists, or a file of rust-canary (its own repo).
        if (repo === "rust-canary") continue;
        expect([...repos, ".bosun", ".github"], s).toContain(repo);
        expect(existsSync(`${findRoot()}/${s}`), s).toBe(true);
      }
    }
  });

  it("builds hrefs and source urls", () => {
    expect(docHref("")).toBe("/docs/");
    expect(docHref("ci")).toBe("/docs/ci/");
    expect(sourceUrl("bosun/docs/spec.md")).toBe(`${facts.repoUrl}/blob/main/bosun/docs/spec.md`);
    expect(sourceUrl("rust-canary/docs/a.md")).toBe(
      `${facts.orgUrl}/rust-canary/blob/main/docs/a.md`,
    );
  });

  it("page files link only to ready pages and use no old org names", () => {
    const hrefs = new Set(readyDocs().map((d) => docHref(d.slug)));
    for (const f of files) {
      const text = readFileSync(new URL(f, dir), "utf8");
      for (const m of text.matchAll(/(?:\]\(|href=")(\/docs\/[^)"\s]*)/g)) {
        expect(hrefs.has(m[1]!.split("#")[0]!)).toBe(true);
      }
      for (const old of ["@keelstack/", "github.com/keelstack/", "gh:keelstack/"]) {
        expect(text).not.toContain(old);
      }
    }
  });
});

const git = (...args: string[]): string =>
  execFileSync("git", args, { cwd: findRoot(), encoding: "utf8", stdio: "pipe" });

describe("cloud environment page", () => {
  const page = readFileSync(new URL("../pages/docs/cloud.md", import.meta.url), "utf8");
  // bosun's docs/setup-script.sh, copied verbatim at a pinned bosun commit (data/bosun/).
  const copy = readFileSync(new URL("./bosun/setup-script.sh", import.meta.url), "utf8");
  const source = JSON.parse(
    readFileSync(new URL("./bosun/setup-script.json", import.meta.url), "utf8"),
  ) as { repo: string; ref: string; path: string; sha256: string };

  it("embeds bosun's setup script verbatim, from a pinned commit", () => {
    // The commit in this repository (imported history) whose bosun/docs/setup-script.sh it is.
    expect(source.repo).toBe(facts.repoSlug);
    expect(source.path).toBe("bosun/docs/setup-script.sh");
    expect(source.ref).toMatch(/^[0-9a-f]{40}$/);
    expect(createHash("sha256").update(copy).digest("hex")).toBe(source.sha256);
    expect(page.split("```bash\n#!/usr/bin/env bash\n")[1]?.split("```")[0]).toBe(
      copy.replace(/^#!\/usr\/bin\/env bash\n/, ""),
    );
    expect(page).toContain(`${facts.repoUrl}/blob/${source.ref}/bosun/docs/setup-script.sh`);
  });

  it("copies the file at a commit of this branch's history, byte for byte", (ctx) => {
    // The page links the copy at `ref`: it must be an ancestor of HEAD (no orphan commit), and the
    // file there must have the recorded sha256. Skipped outside a git checkout, and in a shallow
    // clone that lacks the commit (CI's ci-site checks out with depth 1).
    try {
      git("rev-parse", "--git-dir");
    } catch {
      return ctx.skip();
    }
    const has = (() => {
      try {
        git("cat-file", "-e", `${source.ref}^{commit}`);
        return true;
      } catch {
        return false;
      }
    })();
    if (!has && git("rev-parse", "--is-shallow-repository").trim() === "true") return ctx.skip();
    expect(has, `${source.ref} is not in this repository`).toBe(true);
    expect(() => git("merge-base", "--is-ancestor", source.ref, "HEAD")).not.toThrow();
    const blob = git("show", `${source.ref}:${source.path}`); // UTF-8 text, hashed as such
    expect(createHash("sha256").update(blob).digest("hex")).toBe(source.sha256);
  });

  it("setup script pins a released bosun no newer than the workspace version", () => {
    // The pages that describe the script derive its pins from the script itself
    // (src/lib/setup-script.ts), so the pin and the pages agree whatever the pin is.
    const pin = /^BOSUN_VERSION=(\S+)$/m.exec(copy)?.[1];
    // The script pins a published release by sha512, so it may lag the page (a version-bump PR
    // raises the workspace version before it is published), never pass it. No release timing.
    const [a, b] = [num(pin ?? ""), num(facts.workspaceVersion)];
    const cmp = a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
    expect(pin).toMatch(/^\d+\.\d+\.\d+$/);
    expect(
      cmp,
      `setup script pins ${pin}, workspace is ${facts.workspaceVersion}`,
    ).toBeLessThanOrEqual(0);
    // The cloud page says which bosun the script installs: the script's own pin.
    expect(page).toContain(`It installs bosun ${pin},`);
  });
});

describe("docspack package", () => {
  const page = readFileSync(new URL("../pages/docs/getting-started.md", import.meta.url), "utf8");
  it("the Getting started page installs it from npm", () => {
    expect(page).toContain("pnpm add -D docspack@1.5.0 @keelstackhq/docspack\n");
    expect(page).not.toContain("keelstack.dev/docspack/");
  });
});

const src = (slug: string) => docs.find((d) => d.slug === slug)!.sources;

describe("sources after the 2026-10-28 refresh", () => {
  it("cites bosun's split spec, not the old single file", () => {
    for (const d of docs) expect(d.sources).not.toContain("bosun/docs/spec.md");
  });

  it("cites the CircleCI, actions and secrets sources", () => {
    expect(src("ci")).toEqual(
      expect.arrayContaining(["hull/docs/actions.md", "hoard/docs/circleci.md"]),
    );
    expect(src("releases")).toContain("hull/template/pieces/secrets/files/docs/agents/secrets.md");
  });
});

describe("Greenfield repo with bosun page", () => {
  const page = readFileSync(new URL("../pages/docs/greenfield-bosun.md", import.meta.url), "utf8");
  it("shows the current bosun tree and a plan that plan check accepts without warnings", () => {
    for (const f of [".npmrc", "signer.yml"]) {
      expect(page).toContain(f);
    }
    // bosun init writes neither (checked by re-running it at versions.bosun): they are not in the tree.
    expect(page).not.toMatch(/^\.bosun\/(intake|session-rules)\.toml /m);
    expect(page).toContain("apps/api/tests/notes_create.test.ts");
    expect(page).toContain('"warnings": []');
    expect(page).toContain("`bosun plan check` accepted with no warnings in that run");
    expect(page).toContain("not re-run against the current release");
    expect(page).toContain("//hull/template-rust");
    // Steps checked against the current bosun --help and docs.
    expect(page).toContain("`bosun pr <task> --ready`");
    expect(page).toContain("`bosun keygen --enroll`");
    expect(page).toContain("--keep-plan-tasks-open");
    expect(page).toContain("required unless you pass `--intake <file>`");
    expect(page).not.toMatch(/as written for\s+bosun 0\.4\.0/);
  });

  it("comes right after Start a project and is linked from it", () => {
    const slugs = docs.map((d) => d.slug);
    expect(slugs.indexOf("greenfield-bosun")).toBe(slugs.indexOf("start-project") + 1);
    const start = readFileSync(new URL("../pages/docs/start-project.md", import.meta.url), "utf8");
    expect(start).toContain("](/docs/greenfield-bosun/)");
  });
  it("shows a plan in bosun's format and the documented order", () => {
    for (const s of [
      "project: ",
      "### Tasks",
      "### Done when",
      "- UC-",
      "bosun plan check",
      "bosun plan import",
      "bosun wave plan",
      "bosun spawn",
    ])
      expect(page).toContain(s);
  });
});

it("no page uses the stale splice/action@v1 tag", () => {
  for (const f of readdirSync(dir).filter((n) => n.endsWith(".md"))) {
    expect(readFileSync(new URL(f, dir), "utf8"), f).not.toContain("splice/action@v1");
  }
});

it("the update bot's workflow and notes pin splice/action by SHA, not @v1", () => {
  const root = new URL("../../../../", import.meta.url);
  for (const f of ["docs/agents/project.md"]) {
    const text = readFileSync(new URL(f, root), "utf8");
    expect(text, f).not.toContain("splice/action@v1");
    expect(text, f).toMatch(/splice\/action@[0-9a-f]{40} # v\d/);
  }
});
