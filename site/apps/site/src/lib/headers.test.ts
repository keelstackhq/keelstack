import { createHash } from "node:crypto";
import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, it } from "vite-plus/test";

const headers = readFileSync(new URL("../../public/_headers", import.meta.url), "utf8");
const dist = fileURLToPath(new URL("../../dist/", import.meta.url));

/** The headers of the `/*` rule, which every response gets. */
const everywhere = new Map(
  (headers.split(/^\/\*\n/m)[1] ?? "")
    .split("\n")
    .filter((l) => l.startsWith("  "))
    .map((l) => [l.slice(2, l.indexOf(":")), l.slice(l.indexOf(":") + 1).trim()]),
);

const csp = new Map(
  (everywhere.get("Content-Security-Policy") ?? "").split(";").map((d) => {
    const [name, ...values] = d.trim().split(/\s+/);
    return [name, values];
  }),
);

/** `'sha256-…'` of every inline script in the built pages. */
function inlineScriptHashes(): string[] {
  const hashes = new Set<string>();
  for (const page of globSync("**/*.html", { cwd: dist })) {
    const html = readFileSync(dist + page, "utf8");
    for (const [, attrs, body] of html.matchAll(/<script([^>]*)>(.*?)<\/script>/gs)) {
      if (/\ssrc=/.test(attrs!)) continue;
      hashes.add(`'sha256-${createHash("sha256").update(body!).digest("base64")}'`);
    }
  }
  return [...hashes].toSorted();
}

it("caches hashed assets for a year and keeps the Markdown and assess types", () => {
  expect(headers).toMatch(/\/_astro\/\*\n {2}Cache-Control: public, max-age=31536000, immutable/);
  expect(headers).toContain("text/markdown");
  expect(headers).toContain("text/javascript");
  expect(headers).toContain("X-Content-Type-Options: nosniff");
});

it("allows exactly the inline scripts of the built pages, by hash", () => {
  const built = inlineScriptHashes();
  expect(built.length).toBeGreaterThan(0);
  const [self, ...hashes] = csp.get("script-src") ?? [];
  expect(self).toBe("'self'");
  expect(hashes.toSorted()).toEqual(built);
});

it("locks down everything else", () => {
  expect(csp.get("default-src")).toEqual(["'self'"]);
  expect(csp.get("object-src")).toEqual(["'none'"]);
  expect(csp.get("base-uri")).toEqual(["'none'"]);
  expect(csp.get("form-action")).toEqual(["'none'"]);
  expect(csp.get("frame-ancestors")).toEqual(["'none'"]);
});

it("sends HSTS, Permissions-Policy and the referrer policy", () => {
  expect(everywhere.get("Strict-Transport-Security")).toBe("max-age=31536000; includeSubDomains");
  expect(everywhere.get("Permissions-Policy")).toBe(
    "camera=(), geolocation=(), microphone=(), payment=(), usb=()",
  );
  expect(everywhere.get("Referrer-Policy")).toBe("strict-origin-when-cross-origin");
  // Cloudflare Pages ignores a longer header line.
  for (const line of headers.split("\n")) expect(line.length).toBeLessThanOrEqual(2000);
});
