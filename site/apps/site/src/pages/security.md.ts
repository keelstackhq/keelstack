// /security.md: the generated advice/dist/security.md (`bosun advice build`), byte for byte.
const [doc] = Object.values(
  import.meta.glob("../../../../../advice/dist/security.md", {
    query: "?raw",
    import: "default",
    eager: true,
  }),
) as string[];

if (typeof doc !== "string") throw new Error("security.md: advice/dist/security.md not found");

export const GET = () =>
  new Response(doc, { headers: { "Content-Type": "text/markdown; charset=utf-8" } });
