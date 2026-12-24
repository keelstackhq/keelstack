// /advice.json: the generated advice/dist/advice.json (`bosun advice build`), byte for byte.
const [doc] = Object.values(
  import.meta.glob("../../../../../advice/dist/advice.json", {
    query: "?raw",
    import: "default",
    eager: true,
  }),
) as string[];

if (typeof doc !== "string") throw new Error("advice.json: advice/dist/advice.json not found");

export const GET = () =>
  new Response(doc, { headers: { "Content-Type": "application/json; charset=utf-8" } });
