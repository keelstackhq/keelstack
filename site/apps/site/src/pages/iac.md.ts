// /iac.md: the same text as /iac/, as Markdown for agents.
import { iacMarkdown } from "../data/iac";

export const GET = () =>
  new Response(iacMarkdown(), { headers: { "Content-Type": "text/markdown; charset=utf-8" } });
