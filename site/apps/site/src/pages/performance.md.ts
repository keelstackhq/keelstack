// /performance.md: the generated advice/dist/performance.md (`bosun advice build`), byte for byte.
const [doc] = Object.values(
  import.meta.glob("../../../../../advice/dist/performance.md", {
    query: "?raw",
    import: "default",
    eager: true,
  }),
) as string[];

if (typeof doc !== "string")
  throw new Error("performance.md: advice/dist/performance.md not found");

export const GET = () =>
  new Response(doc, { headers: { "Content-Type": "text/markdown; charset=utf-8" } });
