import { readFileSync } from "node:fs";
import { expect, test } from "vite-plus/test";
import { facts } from "./facts";
import { iacMarkdown } from "./iac";

const dist = (path: string): string =>
  readFileSync(new URL(`../../dist/${path}`, import.meta.url), "utf8");

test("/iac.md leads an agent to the guide, with absolute Markdown links", () => {
  const md = iacMarkdown();
  expect(dist("iac.md")).toBe(md);
  expect(md).toContain("https://keelstack.dev/docs/add-project.md");
  expect(md).toContain("https://keelstack.dev/docs/infra.md");
  expect(md).not.toMatch(/\]\(\//);
  expect(md).not.toMatch(/urbanisierung|[0-9a-f]{32}/);
});

test("/iac.md names only real hoist sync subcommands and keeps writes with the owner", () => {
  const md = iacMarkdown();
  const used = [...md.matchAll(/hoist (?:-C \S+ )?sync ([a-z]+)/g)].map((m) => m[1]!);
  expect(used.length).toBeGreaterThan(4);
  for (const c of used) expect(facts.hoistSync).toContain(c);
  expect(md).toMatch(/Never run `hoist sync apply` or `hoist sync rotate`/);
});

test("/iac/ has the same steps, its links resolve, and the home page links it", () => {
  const html = dist("iac/index.html");
  for (const t of ["Find the two repos", "Pick the task", "Rules for every task"])
    expect(html).toContain(t);
  for (const m of html.matchAll(/href="\/docs\/([a-z-]+)\/(?:#([^"]+))?"/g))
    expect(dist(`docs/${m[1]}/index.html`)).toContain(m[2] ? `id="${m[2]}"` : "<h1");
  expect(dist("index.html")).toContain('href="/iac/"');
});
