/** Tasks every generated repo's CI runs, in order (spec §8.1). */
export const CI_TASKS = Object.freeze(["lint", "format:check", "typecheck", "test", "build"]);

const yml = (...lines) => `${lines.join("\n")}\n`;
const tasks = CI_TASKS.join(" ");
const notSkipped = "steps.affected.outputs.skip != 'true'";
const extraRun = "if [ -f scripts/ci-extra.sh ]; then bash scripts/ci-extra.sh; fi";
const preRun = "if [ -f scripts/ci-pre.sh ]; then bash scripts/ci-pre.sh; fi";
const preName = "Repo CI prelude (scripts/ci-pre.sh)";
const extraName = "Repo CI extras (scripts/ci-extra.sh)";
const ifRust = `${notSkipped} && steps.rust.outputs.rust == 'true'`;
// specs piece (docs/specs.md): present only when scripts/spec-parity.mjs was rendered.
const specsRun =
  "node scripts/spec-parity.mjs check --allow-missing-reports && node scripts/spec-parity.mjs drift";
const specsName = "Spec parity and contract drift (specs piece)";

/**
 * Steps of the generated CI job, in order (secrets-ci design §6.2). `github` is the YAML text of
 * the step as it appears in the GitHub Actions workflow (6-space indent, trailing newline).
 * `scripts/gen-ci.mjs` writes the workflow from this list; `# step: <id>` comments mark each step.
 */
const GITHUB_STEPS = [
  {
    id: "timer",
    github: yml(
      "      - name: Start timer",
      '        run: echo "CI_START=$(date +%s)" >> "$GITHUB_ENV"',
    ),
  },
  {
    id: "checkout",
    github: yml(
      "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1",
      "        with:",
      "          fetch-depth: 0",
      "          filter: blob:none",
      "          persist-credentials: false",
    ),
  },
  {
    id: "agents-index",
    github: yml(
      "      - name: Agents index current?",
      "        run: node scripts/agents-index.mjs --check",
    ),
  },
  {
    id: "licenses",
    github: yml(
      "      - name: Licenses list current?",
      "        run: node scripts/licenses.mjs --check",
    ),
  },
  {
    id: "workflows",
    github: yml(
      "      - name: Workflows parse?",
      "        run: node .github/scripts/workflows.mjs",
    ),
  },
  {
    id: "affected",
    github: yml(
      "      - name: Anything affected?",
      "        id: affected",
      "        env:",
      "          TURBO_VERSION: 2.11.17",
      "          # sha256 of the registry tarball linux-64-2.11.17.tgz, computed 2026-12-24",
      "          TURBO_SHA256: 90bd1ecdd11e9eec6bd38bfe904e63f575d119553de42f3009bdefe6793bbbbd",
      "        run: |",
      "          # A PR is checked out as a merge into the current base branch: diff against its first",
      "          # parent, not the base sha from when the PR was opened (stale: it would count",
      "          # everything merged since).",
      '          if [ "$GITHUB_EVENT_NAME" = pull_request ] && [ "$(git rev-list --parents -n 1 HEAD | wc -w)" -eq 3 ]; then',
      '            TURBO_SCM_BASE="$(git rev-parse HEAD^1)"',
      "            export TURBO_SCM_BASE",
      '            echo "TURBO_SCM_BASE=$TURBO_SCM_BASE" >> "$GITHUB_ENV"',
      "          fi",
      "          set +e",
      '          curl -fsSL -o "$RUNNER_TEMP/turbo.tgz" "https://registry.npmjs.org/@turbo/linux-64/-/linux-64-$TURBO_VERSION.tgz"',
      '          echo "$TURBO_SHA256  $RUNNER_TEMP/turbo.tgz" | sha256sum -c - || exit 1',
      '          tar -xzf "$RUNNER_TEMP/turbo.tgz" -C "$RUNNER_TEMP" --strip-components=2 turbo-linux-x64/bin/turbo',
      `          "$RUNNER_TEMP/turbo" query affected --tasks ${tasks} > "$RUNNER_TEMP/affected.json"`,
      "          code=$?",
      "          set -e",
      '          if [ "$code" -eq 0 ]; then',
      '            node .github/scripts/affected.mjs < "$RUNNER_TEMP/affected.json" >> "$GITHUB_OUTPUT"',
      "          else",
      '            echo "::warning::turbo query affected failed (exit $code); running everything"',
      '            echo "skip=false" >> "$GITHUB_OUTPUT"',
      "          fi",
    ),
  },
  {
    id: "ci-pre",
    github: yml(`      - name: ${preName}`, `        if: ${notSkipped}`, `        run: ${preRun}`),
  },
  {
    id: "setup-pnpm-node",
    github: yml(
      "      - uses: pnpm/action-setup@73e46992e05b19abd31f2f3c20e0e7370d762115 # v6.1.1",
      `        if: ${notSkipped}`,
      "      - uses: actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce # v7.2.0",
      `        if: ${notSkipped}`,
      "        with:",
      "          node-version-file: .node-version",
      "          cache: pnpm",
    ),
  },
  {
    id: "install",
    github: yml(
      "      - name: Install",
      `        if: ${notSkipped}`,
      "        run: pnpm install --frozen-lockfile --prefer-offline",
    ),
  },
  {
    id: "turbo-cache",
    github: yml(
      "      # Turborepo remote cache in the GitHub Actions cache; exports TURBO_API/TURBO_TOKEN/TURBO_TEAM",
      "      - uses: keelstackhq/keelstack/hoard@d4f998363f07415ec61b8ab5c3c0f67c0072e6e4 # v0.30.0",
      `        if: ${notSkipped}`,
    ),
  },
  {
    id: "rust-affected",
    github: yml(
      "      - name: Rust affected?",
      "        id: rust",
      `        if: ${notSkipped} && hashFiles('.github/scripts/rust-affected.mjs') != ''`,
      "        run: |",
      "          set +e",
      '          pnpm turbo query affected --packages > "$RUNNER_TEMP/rust.json"',
      "          code=$?",
      "          set -e",
      '          if [ "$code" -eq 0 ]; then',
      '            node .github/scripts/rust-affected.mjs < "$RUNNER_TEMP/rust.json" >> "$GITHUB_OUTPUT"',
      "          else",
      '            echo "::warning::turbo query affected --packages failed (exit $code); running Rust steps"',
      '            echo "rust=true" >> "$GITHUB_OUTPUT"',
      "          fi",
    ),
  },
  {
    id: "rust-toolchain",
    github: yml(
      "      - name: Rust toolchain (from rust-toolchain.toml)",
      "        id: toolchain",
      `        if: ${ifRust}`,
      "        run: rustup toolchain install",
    ),
  },
  {
    id: "rust-cache",
    github: yml(
      "      - uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3",
      `        if: ${ifRust}`,
      "        with:",
      "          key: ${{ hashFiles('rust-toolchain.toml') }}",
    ),
  },
  {
    id: "rust-tools",
    github: yml(
      "      - uses: taiki-e/install-action@8ec25d6ca4de8cb6c8261af8377a9b9bab4fa112 # v2.91.5",
      `        if: ${ifRust}`,
      "        with:",
      "          tool: cargo-nextest@0.9.154,cargo-deny@0.22.3",
    ),
  },
  {
    id: "run-affected",
    github: yml(
      "      - name: Run affected tasks",
      `        if: ${notSkipped}`,
      `        run: pnpm turbo run ${tasks} --affected --output-logs=errors-only`,
    ),
  },
  {
    id: "spec-parity",
    github: yml(
      `      - name: ${specsName}`,
      `        if: ${notSkipped} && hashFiles('scripts/spec-parity.mjs') != ''`,
      `        run: ${specsRun}`,
    ),
  },
  {
    id: "ci-extra",
    github: yml(
      `      - name: ${extraName}`,
      `        if: ${notSkipped}`,
      `        run: ${extraRun}`,
    ),
  },
  {
    id: "duration",
    github: yml(
      "      - name: Job duration",
      "        if: always()",
      "        continue-on-error: true",
      "        run: |",
      "          secs=$(( $(date +%s) - ${CI_START:-$(date +%s)} ))",
      '          echo "ci job: ${secs} s (budget: 45 s typical PR, 15 s docs-only)" >> "$GITHUB_STEP_SUMMARY"',
    ),
  },
];

// CircleCI bodies (list items of the job's `steps:`, 2-space indent). The GitHub `if: skip` guards
// become `circleci-agent step halt` in `affected`, which ends the job successfully (S§6.4).
// Caches are not branch-scoped on CircleCI: a PR could plant what the default branch restores, so
// saving is limited to the default branch (hull's default; the same condition hoard.yml uses).
const onDefault = (...steps) => [
  "  - when:",
  "      condition:",
  "        equal: [main, << pipeline.git.branch >>]",
  "      steps:",
  ...steps.map((l) => `    ${l}`),
];
// A same-repo PR runs its own .circleci config and can write cache keys the default branch will
// use, so the default branch restores no cache and always builds clean; only PRs reuse its caches.
const offDefault = (...steps) => [
  "  - when:",
  "      condition:",
  "        not:",
  "          equal: [main, << pipeline.git.branch >>]",
  "      steps:",
  ...steps.map((l) => `    ${l}`),
];
const hoardStart = [
  "  - hoard:",
  "      step: start",
  "      version: 0.30.0",
  "      sha256: 37577938a0de28459463301f137cb887466afe98a9c91cfe04df91d987e31742",
];
const rustOnly = '[ "$RUST" = true ] || exit 0';
const CIRCLECI = {
  timer: yml('  - run: echo "export CI_START=$(date +%s)" >> "$BASH_ENV"'),
  checkout: yml(
    "  - checkout:",
    "      method: blobless",
    "  - run:",
    "      name: Turbo diff base (scm-base.sh)",
    "      command: |",
    "        git fetch --no-tags origin main",
    '        echo "export TURBO_SCM_HEAD=$CIRCLE_SHA1" >> "$BASH_ENV"',
    // Assign first: CircleCI runs bash -eo pipefail, so a failing scm-base.sh stops the job.
    "        base=$(sh .circleci/scripts/scm-base.sh '<< pipeline.git.base_revision >>')",
    '        echo "export TURBO_SCM_BASE=$base" >> "$BASH_ENV"',
  ),
  "agents-index": yml(
    "  - run:",
    "      name: Agents index current?",
    "      command: node scripts/agents-index.mjs --check",
  ),
  licenses: yml(
    "  - run:",
    "      name: Licenses list current?",
    "      command: node scripts/licenses.mjs --check",
  ),
  workflows: yml(
    "  - run:",
    "      name: Workflows parse?",
    "      command: node .github/scripts/workflows.mjs",
  ),
  affected: yml(
    "  - run:",
    "      name: Anything affected?",
    "      environment:",
    "        TURBO_VERSION: 2.11.17",
    "        # sha256 of the registry tarball linux-64-2.11.17.tgz, computed 2026-12-24",
    "        TURBO_SHA256: 90bd1ecdd11e9eec6bd38bfe904e63f575d119553de42f3009bdefe6793bbbbd",
    "      command: |",
    '        t="$(mktemp -d)"',
    '        curl -fsSL -o "$t/turbo.tgz" "https://registry.npmjs.org/@turbo/linux-64/-/linux-64-$TURBO_VERSION.tgz"',
    '        echo "$TURBO_SHA256  $t/turbo.tgz" | sha256sum -c - || exit 1',
    '        tar -xzf "$t/turbo.tgz" -C "$t" --strip-components=2 turbo-linux-x64/bin/turbo',
    "        set +e",
    `        "$t/turbo" query affected --tasks ${tasks} > "$t/affected.json"`,
    "        code=$?",
    "        set -e",
    '        if [ "$code" -eq 0 ]; then',
    '          node .github/scripts/affected.mjs < "$t/affected.json" > "$t/out"',
    '          if grep -qx "skip=true" "$t/out"; then circleci-agent step halt; fi',
    "        else",
    '          echo "turbo query affected failed (exit $code); running everything"',
    "        fi",
  ),
  "ci-pre": yml("  - run:", `      name: ${preName}`, `      command: ${preRun}`),
  "setup-pnpm-node": yml(
    "  - run:",
    "      name: pnpm (corepack, version from packageManager)",
    "      command: |",
    '        mkdir -p "$HOME/.local/bin"',
    '        corepack enable --install-directory "$HOME/.local/bin"',
    '        echo \'export PATH="$HOME/.local/bin:$PATH"\' >> "$BASH_ENV"',
  ),
  install: yml(
    ...offDefault(
      "  - restore_cache:",
      "      keys:",
      '        - pnpm-v1-{{ checksum "pnpm-lock.yaml" }}',
      "        - pnpm-v1-",
    ),
    "  - run:",
    "      name: Install",
    "      command: pnpm install --frozen-lockfile --prefer-offline",
    ...onDefault(
      "  - save_cache:",
      '      key: pnpm-v1-{{ checksum "pnpm-lock.yaml" }}',
      "      paths: [~/.local/share/pnpm/store]",
    ),
  ),
  // hoard's Trust rule (docs/circleci.md): the default branch skips the cache restore and builds
  // clean (`restore: false`); PRs restore what main saved (spec §12 item 15).
  "turbo-cache": yml(
    "  # hoard 0.30.0, verified 2026-12-24; sha256 is the linux-x64 musl archive",
    ...onDefault(...hoardStart, "      restore: false"),
    ...offDefault(...hoardStart),
  ),
  "rust-affected": yml(
    "  - run:",
    "      name: Rust affected?",
    "      command: |",
    // The cache key file is all the Rust cache steps key on: "skip" when there is no Rust work.
    "        echo skip > .rust-cache-key",
    "        [ -f .github/scripts/rust-affected.mjs ] || exit 0",
    '        t="$(mktemp -d)"',
    "        rust=false",
    '        if pnpm turbo query affected --packages > "$t/rust.json"; then',
    '          node .github/scripts/rust-affected.mjs < "$t/rust.json" > "$t/out"',
    '          if grep -qx "rust=true" "$t/out"; then rust=true; fi',
    "        else",
    '          echo "turbo query affected --packages failed; running Rust steps"',
    "          rust=true",
    "        fi",
    '        if [ "$rust" = true ]; then',
    '          echo "export RUST=true" >> "$BASH_ENV"',
    // Missing files are fine (cat exits 1, so `|| true` keeps bash -eo pipefail alive).
    '          { cat Cargo.lock Cargo.toml rust-toolchain.toml 2>/dev/null || true; } | sha256sum | cut -d" " -f1 > .rust-cache-key',
    "        fi",
  ),
  "rust-toolchain": yml(
    "  - run:",
    "      name: Rust toolchain (from rust-toolchain.toml)",
    "      command: |",
    `        ${rustOnly}`,
    "        # rustup 1.29.4, verified 2026-12-18 (static.rust-lang.org rustup-init.sha256)",
    '        curl -fsSL -o /tmp/rustup-init "https://static.rust-lang.org/rustup/archive/1.29.4/x86_64-unknown-linux-gnu/rustup-init"',
    '        echo "5be191e8c70a5007074254cb74d78dbfdd25cd5a61c27de7b8e5410122ec24f4  /tmp/rustup-init" | sha256sum -c - || exit 1',
    "        chmod +x /tmp/rustup-init",
    "        /tmp/rustup-init -y --profile minimal --default-toolchain none",
    '        echo \'export PATH="$HOME/.cargo/bin:$PATH"\' >> "$BASH_ENV"',
    '        . "$HOME/.cargo/env"',
    "        rustup toolchain install",
  ),
  "rust-cache": yml(
    ...offDefault(
      "  - restore_cache:",
      "      keys:",
      '        - rust-v2-{{ checksum ".rust-cache-key" }}',
    ),
  ),
  "rust-tools": yml(
    "  - run:",
    "      name: cargo-nextest and cargo-deny",
    "      command: |",
    `        ${rustOnly}`,
    "        # Tools live in $HOME/.hull-tools, which no cache ever restores or saves, and come first on",
    "        # PATH: a binary from a cache (CircleCI caches are not branch-scoped) is never trusted.",
    '        tools="$HOME/.hull-tools"',
    '        mkdir -p "$tools/bin"',
    '        echo "export PATH=\\"$tools/bin:\\$PATH\\"" >> "$BASH_ENV"',
    "        # cargo-nextest 0.9.154 linux-gnu release asset; sha256 computed 2026-12-18 by downloading",
    "        # https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-x86_64-unknown-linux-gnu.tar.gz",
    "        # (no checksum file is published)",
    '        t="$(mktemp -d)"',
    '        curl -fsSL -o "$t/nextest.tgz" "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-x86_64-unknown-linux-gnu.tar.gz"',
    '        echo "4168dffaa1d41dd9490c7027e4f59fe654d0a139cebcc96bf418d42c7c4b0e31  $t/nextest.tgz" | sha256sum -c - || exit 1',
    '        tar -xzf "$t/nextest.tgz" -C "$t" cargo-nextest',
    '        install -m 755 "$t/cargo-nextest" "$tools/bin/cargo-nextest"',
    "        # cargo-deny 0.22.3 musl, sha256 from the release's .sha256 asset, 2026-12-18",
    '        curl -fsSL -o "$t/deny.tgz" "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-unknown-linux-musl.tar.gz"',
    '        echo "f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c  $t/deny.tgz" | sha256sum -c - || exit 1',
    '        tar -xzf "$t/deny.tgz" -C "$t" --strip-components=1 cargo-deny-0.22.3-x86_64-unknown-linux-musl/cargo-deny',
    '        install -m 755 "$t/cargo-deny" "$tools/bin/cargo-deny"',
  ),
  "run-affected": yml(
    "  - run:",
    "      name: Run affected tasks",
    `      command: pnpm turbo run ${tasks} --affected --output-logs=errors-only`,
    "  - run: mkdir -p ~/.cargo/registry target",
    ...onDefault(
      "  - save_cache:",
      '      key: rust-v2-{{ checksum ".rust-cache-key" }}',
      "      paths: [~/.cargo/registry, target]",
    ),
  ),
  "spec-parity": yml(
    "  - run:",
    `      name: ${specsName}`,
    "      command: |",
    "        [ -f scripts/spec-parity.mjs ] || exit 0",
    `        ${specsRun}`,
  ),
  "ci-extra": yml("  - run:", `      name: ${extraName}`, `      command: ${extraRun}`),
  duration: yml(
    "  - hoard:",
    "      step: stop",
    "      version: 0.30.0",
    "  - run:",
    "      name: Job duration",
    "      when: always",
    "      command: |",
    "        secs=$(( $(date +%s) - ${CI_START:-$(date +%s)} ))",
    '        echo "ci job: ${secs} s (budget: 75 s typical PR, 30 s docs-only)"',
  ),
};

export const CI_PLAN = Object.freeze(
  GITHUB_STEPS.map((s) => Object.freeze({ ...s, circleci: CIRCLECI[s.id] })),
);

/**
 * Commands the CI of a `template-rust` repo runs, in order (spec §15). The generated ci.yml,
 * the generated AGENTS.md, the verify skill and dogfood all run exactly these.
 */
export const RUST_CI_STEPS = Object.freeze([
  "cargo fmt --all --check",
  "cargo clippy --workspace --all-targets --locked -- -D warnings",
  "node scripts/deny.mjs",
  "cargo nextest run --workspace --locked --profile ci",
  "cargo test --workspace --doc --locked",
]);

const NOT_DOCS = "steps.affected.outputs.skip != 'true'";
const RUST_RUN_NAMES = [
  ["fmt", "Format"],
  ["clippy", "Clippy"],
  ["deny", "Dependency policy"],
  ["nextest", "Tests"],
  ["doc-tests", "Doc tests"],
];
if (RUST_RUN_NAMES.length !== RUST_CI_STEPS.length)
  throw new Error("RUST_RUN_NAMES must name every RUST_CI_STEPS entry");

const ccRun = (name, ...lines) => [`  - run:`, `      name: ${name}`, ...lines];
const rustRun = ([id, name], i) => {
  const cmd = RUST_CI_STEPS[i];
  const last = i === RUST_RUN_NAMES.length - 1;
  return {
    id,
    github: yml(`      - name: ${name}`, `        if: ${NOT_DOCS}`, `        run: ${cmd}`),
    circleci: yml(
      ...ccRun(name, `      command: ${cmd}`),
      ...(last
        ? [
            "  - run: mkdir -p ~/.cargo/registry target",
            ...onDefault(
              "  - save_cache:",
              '      key: rust-v2-{{ checksum ".rust-cache-key" }}',
              "      paths: [~/.cargo/registry, target]",
            ),
          ]
        : []),
    ),
  };
};

// No turbo and no hoard here: BASE (what docs-only.mjs diffs against) comes from scm-base.sh.
const RUST_CHECKOUT = yml(
  "  - checkout:",
  "      method: blobless",
  "  - run:",
  "      name: Diff base (scm-base.sh)",
  "      command: |",
  "        git fetch --no-tags origin main",
  // Assign first: CircleCI runs bash -eo pipefail, so a failing scm-base.sh stops the job.
  "        base=$(sh .circleci/scripts/scm-base.sh '<< pipeline.git.base_revision >>')",
  '        echo "export BASE=$base" >> "$BASH_ENV"',
);

const RUST_CIRCLECI_TOOLS = CIRCLECI["rust-tools"].replaceAll(`        ${rustOnly}\n`, "");

/**
 * Steps of the generated `template-rust` CI job, in order (secrets-ci design §6.2, §7). Same
 * shape as `CI_PLAN`; the run steps' commands are exactly `RUST_CI_STEPS`. GitHub and CircleCI
 * bodies differ only where the provider forces it (no turbo, no pnpm, docs-only early exit).
 */
export const RUST_CI_PLAN = Object.freeze(
  [
    { id: "timer", github: GITHUB_STEPS[0].github, circleci: CIRCLECI.timer },
    { id: "checkout", github: GITHUB_STEPS[1].github, circleci: RUST_CHECKOUT },
    {
      id: "agents-index",
      github: yml(
        "      # The runner's preinstalled node runs both scripts (Node built-ins only); no setup step.",
        "      - name: Agents index current?",
        "        run: node scripts/agents-index.mjs --check",
      ),
      circleci: CIRCLECI["agents-index"],
    },
    { id: "licenses", github: GITHUB_STEPS[3].github, circleci: CIRCLECI.licenses },
    { id: "workflows", github: GITHUB_STEPS[4].github, circleci: CIRCLECI.workflows },
    {
      // Before docs-only: always runs: pins.toml, rust-toolchain.toml and Cargo.toml must agree.
      id: "pins",
      github: yml(
        "      - name: Pins current? (pins.toml)",
        "        id: pins",
        '        run: node scripts/pins.mjs --check --github-output >> "$GITHUB_OUTPUT"',
      ),
      // CircleCI keeps sha256-pinned downloads (a checksum belongs to one version); a hull test
      // keeps them equal to pins.toml.
      circleci: yml(
        ...ccRun("Pins current? (pins.toml)", "      command: node scripts/pins.mjs --check"),
      ),
    },
    {
      id: "docs-only",
      github: yml(
        "      - name: Docs only?",
        "        id: affected",
        '        run: node .github/scripts/docs-only.mjs >> "$GITHUB_OUTPUT"',
      ),
      circleci: yml(
        ...ccRun(
          "Docs only?",
          "      command: |",
          // The cache key file is all the Rust cache steps key on: "skip" when docs-only.
          "        echo skip > .rust-cache-key",
          '        t="$(mktemp -d)"',
          '        node .github/scripts/docs-only.mjs > "$t/out"',
          '        if grep -qx "skip=true" "$t/out"; then circleci-agent step halt; fi',
          // Missing files are fine (cat exits 1, so `|| true` keeps bash -eo pipefail alive).
          '        { cat Cargo.lock Cargo.toml rust-toolchain.toml 2>/dev/null || true; } | sha256sum | cut -d" " -f1 > .rust-cache-key',
        ),
      ),
    },
    {
      id: "ci-pre",
      github: yml(`      - name: ${preName}`, `        if: ${NOT_DOCS}`, `        run: ${preRun}`),
      circleci: CIRCLECI["ci-pre"],
    },
    {
      id: "rust-toolchain",
      github: yml(
        "      - name: Rust toolchain (from rust-toolchain.toml)",
        `        if: ${NOT_DOCS}`,
        "        run: rustup toolchain install",
      ),
      circleci: CIRCLECI["rust-toolchain"].replace(`        ${rustOnly}\n`, ""),
    },
    {
      id: "rust-cache",
      github: yml(
        "      - uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3",
        `        if: ${NOT_DOCS}`,
        "        with:",
        "          key: ${{ hashFiles('rust-toolchain.toml') }}",
        // PR and merge-queue runs only restore: a cache save in the post step cannot cancel a green job.
        "          save-if: ${{ github.ref == 'refs/heads/main' }}",
      ),
      circleci: CIRCLECI["rust-cache"],
    },
    {
      id: "rust-tools",
      github: yml(
        "      - uses: taiki-e/install-action@8ec25d6ca4de8cb6c8261af8377a9b9bab4fa112 # v2.91.5",
        `        if: ${NOT_DOCS}`,
        "        with:",
        "          tool: cargo-nextest@${{ steps.pins.outputs.nextest }},cargo-deny@${{ steps.pins.outputs.cargo_deny }}",
      ),
      circleci: RUST_CIRCLECI_TOOLS,
    },
    ...RUST_RUN_NAMES.map(rustRun),
    {
      id: "ci-extra",
      github: yml(
        `      - name: ${extraName}`,
        `        if: ${NOT_DOCS}`,
        `        run: ${extraRun}`,
      ),
      circleci: CIRCLECI["ci-extra"],
    },
    {
      id: "duration",
      // No fixed budget for Rust yet: a cold build runs up to the job timeout.
      github: yml(
        "      - name: Job duration",
        "        if: always()",
        "        continue-on-error: true",
        "        run: |",
        "          secs=$(( $(date +%s) - ${CI_START:-$(date +%s)} ))",
        '          echo "ci job: ${secs} s (cold build up to the job timeout; measure with gh run list, see README)" >> "$GITHUB_STEP_SUMMARY"',
      ),
      circleci: yml(
        ...ccRun(
          "Job duration",
          "      when: always",
          "      command: |",
          "        secs=$(( $(date +%s) - ${CI_START:-$(date +%s)} ))",
          '        echo "ci job: ${secs} s (budget: 75 s typical PR, 30 s docs-only)"',
        ),
      ),
    },
  ].map((s) => Object.freeze(s)),
);
