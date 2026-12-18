# Mobile app

Expo SDK 58 (React Native 0.88) app, Expo Router. `app/` holds routes only; tests and helpers go in
`src/`. UI is React Native components (cascivo is web only).

- PR CI runs `lint`, `format:check`, `typecheck` and `test` only: jest-expo plus
  `scripts/check-workspace.mjs`. No native builds (D-007).
- `scripts/check-workspace.mjs` fails unless the lockfile holds exactly one `react-native` version and
  the shared packages this app depends on (`workspace:*`) import no react, preact or DOM API. Web apps
  alias `react` to `preact/compat`; mobile uses real React. Keep shared code framework-free.
- Dependency versions come from the `expo` catalog in `pnpm-workspace.yaml` (Expo's bundled set for the
  SDK). Bump them together with `npx expo install --check` rules, never one by one.
- Native builds are manual and local: `pnpm build:native android|ios [profile]` runs
  `eas build --local` (profiles in `eas.json`; unsigned works without keys). Signed: keep an EAS
  `credentials.json` (keystore and certificate as files) sops-encrypted in the secrets repo and run
  `sops exec-file --no-fifo <creds>.sops.json 'SIGNING_JSON={} pnpm build:native android'`; the
  decrypted files live only in sops' temp dir and the script deletes its copy on exit. Never put
  keystores, certificates or profiles in GitHub or the repo.
- pnpm installs isolated. Only if a native module fails to resolve under Metro, set
  `nodeLinker: hoisted` in `pnpm-workspace.yaml` and reinstall.
