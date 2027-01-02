import { readyDocs } from "../data/docs";
import { hero, quickstart } from "../data/content";
import { tools } from "../data/tools";
import { scenarios } from "../data/scenarios";
import { pinsLine } from "../data/versions";
import { docMdPath } from "./docs-md";
import { startMdPath } from "./start-md";
import { SITE_URL } from "./site";

// An index, not a copy: every exact command block lives once, in /docs/start.md.
export function buildLlmsTxt(): string {
  const toolLines = tools.map((t) => `[${t.name}](${t.repo})`).join(", ");
  const docLines = readyDocs().map((d) => `- [${d.title}](${SITE_URL}${docMdPath(d.slug)})`);
  const fields = quickstart.agents.fields.map((f) => `\`${f}\``).join(", ");
  const codes = quickstart.agents.exitCodes.map(([n, name]) => `${n} ${name}`).join(", ");
  return [
    "# keelstack",
    "",
    `> ${hero.body}`,
    "",
    "## Start here",
    "",
    `To set up, adopt or upgrade a repo, first read ${SITE_URL}/agents.md in full.`,
    "",
    `Rules: ${SITE_URL}/advice.md ${SITE_URL}/security.md ${SITE_URL}/performance.md`,
    "",
    `${pinsLine()} Read only your scenario's file.`,
    "",
    ...scenarios.map(
      (s) => `- ${s.id.toUpperCase()}. ${s.title}: ${s.summary} ${SITE_URL}${startMdPath(s.id)}`,
    ),
    "",
    `Agents: bosun prints one JSON object per command (${fields}). Do \`error.fix\`, then the calls in \`next\`; never work around a refusal. Exit codes: ${codes}.`,
    "",
    "## Docs",
    "",
    `One file: ${SITE_URL}/llms-full.txt; offline: https://www.npmjs.com/package/@keelstackhq/docspack. Pages:`,
    "",
    ...docLines,
    `- [Move to bosun booster](${SITE_URL}/migrate.md)`,
    "",
    `Tools: ${toolLines}.`,
    "",
  ].join("\n");
}
