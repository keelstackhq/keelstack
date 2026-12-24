import { existsSync, globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, it } from "vite-plus/test";
import { docHref, readyDocs } from "../data/docs";
import { SITE_URL } from "./site";

// Reads the build output that src/test/build-once.ts builds once per test run.
const dist = fileURLToPath(new URL("../../dist/", import.meta.url));
const read = (path: string) => readFileSync(dist + path, "utf8");
const pages = globSync("**/*.html", { cwd: dist }).filter((p) => p !== "404.html");

it("lists every page, and only those, in sitemap.xml", () => {
  const listed = [...read("sitemap.xml").matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1]!);
  const built = pages.map((p) => `${SITE_URL}/${p.replace(/index\.html$/, "")}`);
  expect(listed.toSorted()).toEqual(built.toSorted());
  for (const d of readyDocs()) expect(listed).toContain(SITE_URL + docHref(d.slug));
});

it("points robots.txt at the sitemap", () => {
  expect(read("robots.txt")).toBe(`User-agent: *\nAllow: /\n\nSitemap: ${SITE_URL}/sitemap.xml\n`);
});

it("gives every page an Open Graph image and a large Twitter card", () => {
  for (const page of pages) {
    const html = read(page);
    expect(html, page).toContain(`<meta property="og:image" content="${SITE_URL}/og.png">`);
    expect(html, page).toContain('<meta name="twitter:card" content="summary_large_image">');
  }
  expect(existsSync(dist + "og.png")).toBe(true);
  const png = readFileSync(dist + "og.png");
  // Width and height of the IHDR chunk.
  const ihdr = new DataView(png.buffer, png.byteOffset);
  expect([ihdr.getUint32(16), ihdr.getUint32(20)]).toEqual([1200, 630]);
});
