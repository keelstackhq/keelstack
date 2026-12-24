// /advice.md: the generated advice/dist/advice.md (`bosun advice build`), byte for byte.
const [doc] = Object.values(
  import.meta.glob("../../../../../advice/dist/advice.md", {
    query: "?raw",
    import: "default",
    eager: true,
  }),
) as string[];

if (typeof doc !== "string") throw new Error("advice.md: advice/dist/advice.md not found");

export const GET = () =>
  new Response(doc, { headers: { "Content-Type": "text/markdown; charset=utf-8" } });
