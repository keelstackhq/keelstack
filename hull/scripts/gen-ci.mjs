#!/usr/bin/env node
// Writes the GitHub Actions workflow and the CircleCI `ci-ok` job of generated repos from CI_PLAN
// (secrets-ci design §6.2). `--check` exits 1 when a checked-in file differs from the generated one.
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { CI_PLAN, RUST_CI_PLAN } from "./lib/ci-tasks.mjs";
import { isMain } from "./lib/is-main.mjs";

export const GITHUB_CI_PATH = fileURLToPath(
  new URL("../template/pieces/base/files/.github/workflows/ci.yml.jinja", import.meta.url),
);

export const CIRCLECI_OK_PATH = fileURLToPath(
  new URL("../template/pieces/circleci/files/.circleci/src/jobs/ci-ok.yml", import.meta.url),
);

export const RUST_GITHUB_CI_PATH = fileURLToPath(
  new URL("../template-rust/pieces/base/files/.github/workflows/ci.yml.jinja", import.meta.url),
);

export const RUST_CIRCLECI_OK_PATH = fileURLToPath(
  new URL("../template-rust/pieces/circleci/files/.circleci/src/jobs/ci-ok.yml", import.meta.url),
);

const header = `name: ci

on:
  pull_request:
    types: [opened, synchronize, reopened, ready_for_review]
  merge_group:
  push:
    branches: [main]

concurrency:
  group: ci-\${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: \${{ github.event_name == 'pull_request' }}

permissions:
  contents: read

jobs:
  ci:
    if: github.event.pull_request.draft != true
    runs-on: ubuntu-latest
    timeout-minutes: 10
    env:
      GIT_CONFIG_COUNT: 1
      GIT_CONFIG_KEY_0: diff.renames
      GIT_CONFIG_VALUE_0: false
      TURBO_SCM_BASE: \${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha || github.event.before }}
      TURBO_SCM_HEAD: \${{ github.sha }}
    steps:
`;

const footer = `
  ci-ok:
    needs: [ci]
    if: always()
    runs-on: ubuntu-latest
    steps:
      - name: Require ci success
        run: |
          if [ "\${{ github.event.pull_request.draft }}" = "true" ]; then
            echo "draft: CI not run, mark ready for review"
            exit 1
          fi
          if [ "\${{ needs.ci.result }}" != "success" ]; then
            echo "ci result: \${{ needs.ci.result }}"
            exit 1
          fi
`;

// The postgres piece adds a service container to the one job (and DATABASE_URL to its env); the
// text is spliced in after the last line of the job `env:` block, so other repos render no change.
const POSTGRES_AFTER = "      TURBO_SCM_HEAD: ${{ github.sha }}\n";
const POSTGRES_CI = `      DATABASE_URL: postgres://postgres:postgres@localhost:5432/postgres
    services:
      postgres:
        image: postgres:19-alpine
        env:
          POSTGRES_PASSWORD: postgres
        ports:
          - 5432:5432
        options: >-
          --health-cmd "pg_isready -U postgres"
          --health-interval 5s
          --health-timeout 5s
          --health-retries 10
`;

/** The full GitHub workflow text for `CI_PLAN`. */
export function githubCi(plan = CI_PLAN) {
  const steps = plan.map((s) => `      # step: ${s.id}\n${s.github}`).join("");
  return `${header}${steps}${footer}`;
}

/**
 * The checked-in template source: the workflow behind the `circleci-only` guard (no trailing
 * newline after `endif`, so the normal render ends in exactly one newline and the circleci-only
 * render is empty, secrets-ci design §6.1).
 */
export function githubCiTemplate(plan = CI_PLAN) {
  const [before, after] = githubCi(plan).split(POSTGRES_AFTER);
  return `{% if "circleci-only" in pieces %}{% else %}{% raw %}${before}${POSTGRES_AFTER}{% endraw %}{% if "postgres" in pieces %}${POSTGRES_CI}{% endif %}{% raw %}${after}{% endraw %}{% endif %}`;
}

/** The CircleCI `ci-ok` job (body of `.circleci/src/jobs/ci-ok.yml`) for `CI_PLAN`. */
export function circleciOk(plan = CI_PLAN) {
  const steps = plan.map((s) => `  # step: ${s.id}\n${s.circleci}`).join("");
  return `executor: node\nsteps:\n${steps}`;
}

const rustHeader = `name: ci

on:
  pull_request:
    types: [opened, synchronize, reopened, ready_for_review]
  merge_group:
  push:
    branches: [main]

concurrency:
  group: ci-\${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: \${{ github.event_name == 'pull_request' }}

permissions:
  contents: read

env:
  CARGO_TERM_COLOR: always

jobs:
  ci:
    if: github.event.pull_request.draft != true
    runs-on: ubuntu-latest
    timeout-minutes: 15
    env:
      GIT_CONFIG_COUNT: 1
      GIT_CONFIG_KEY_0: diff.renames
      GIT_CONFIG_VALUE_0: false
      BASE: \${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha || github.event.before }}
    steps:
`;

/** The `template-rust` GitHub workflow text for `RUST_CI_PLAN` (same footer as `githubCi`). */
export function rustGithubCi(plan = RUST_CI_PLAN) {
  const steps = plan.map((s) => `      # step: ${s.id}\n${s.github}`).join("");
  return `${rustHeader}${steps}${footer}`;
}

/** The checked-in template-rust source: `rustGithubCi` behind the same `circleci-only` guard. */
export function rustGithubCiTemplate(plan = RUST_CI_PLAN) {
  return `{% if "circleci-only" in pieces %}{% else %}{% raw %}${rustGithubCi(plan)}{% endraw %}{% endif %}`;
}

/** The `template-rust` CircleCI `ci-ok` job for `RUST_CI_PLAN`. */
export function rustCircleciOk(plan = RUST_CI_PLAN) {
  const steps = plan.map((s) => `  # step: ${s.id}\n${s.circleci}`).join("");
  return `executor: rust\nsteps:\n${steps}`;
}

async function main() {
  const files = [
    [GITHUB_CI_PATH, githubCiTemplate(), "ci.yml.jinja"],
    [CIRCLECI_OK_PATH, circleciOk(), "ci-ok.yml"],
    [RUST_GITHUB_CI_PATH, rustGithubCiTemplate(), "template-rust ci.yml.jinja"],
    [RUST_CIRCLECI_OK_PATH, rustCircleciOk(), "template-rust ci-ok.yml"],
  ];
  if (process.argv.includes("--check")) {
    for (const [path, text, name] of files) {
      const current = await readFile(path, "utf8").catch(() => "");
      if (current !== text) {
        console.error(`${name} is out of date; run \`pnpm gen:ci\``);
        process.exit(1);
      }
    }
    return;
  }
  for (const [path, text] of files) {
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, text);
  }
}

if (isMain(import.meta.url)) await main();
