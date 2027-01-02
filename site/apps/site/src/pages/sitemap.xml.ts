import { docHref, readyDocs } from "../data/docs";
import { canonicalUrl } from "../lib/site";

export const GET = () => {
  // The pages outside the docs list, then every ready docs page.
  const paths = ["/", "/iac/", "/migrate/", ...readyDocs().map((d) => docHref(d.slug))];
  const urls = paths.map((p) => `  <url><loc>${canonicalUrl(p)}</loc></url>`).join("\n");
  return new Response(
    `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls}
</urlset>
`,
    { headers: { "Content-Type": "application/xml; charset=utf-8" } },
  );
};
