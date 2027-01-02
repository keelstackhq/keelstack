// /iac/ and /iac.md: the short address to give an agent for infrastructure as code. The text is
// iac.md beside this file; it sends the agent to /docs/add-project/ and /docs/infra/.
import { absoluteLinks } from "../lib/docs-md";
import raw from "./iac.md?raw";

export const iac = {
  title: "Infrastructure as code",
  summary:
    "One address for your agent: add a project to hoist sync, change its infrastructure and secrets, or see what exists.",
};

export const iacMarkdown = (): string =>
  [`# ${iac.title}`, "", `> ${iac.summary}`, "", absoluteLinks(raw.trim()), ""].join("\n");
