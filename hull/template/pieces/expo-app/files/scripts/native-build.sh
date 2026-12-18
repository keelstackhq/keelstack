#!/usr/bin/env bash
# Local, manual native build. Never runs in CI (D-007), never in GitHub.
#
#   pnpm build:native android|ios [profile]       profile defaults to `production` (eas.json)
#
# Unsigned: needs nothing. Signed: SIGNING_JSON points at a decrypted EAS credentials.json (see
# apps/<name>/AGENTS.md for the exact command); it is copied next to eas.json for the build and
# deleted on exit (files it references by path are not copied or deleted: keep them outside the
# repo). Needs the Android SDK / Xcode locally.
set -eo pipefail
cd "$(dirname "$0")/.."

platform="$1"
case "$platform" in
  android | ios) ;;
  *)
    echo "usage: build:native android|ios [profile]" >&2
    exit 2
    ;;
esac
profile=production
if [ -n "$2" ]; then profile="$2"; fi

trap 'rm -f credentials.json' EXIT
if [ -n "$SIGNING_JSON" ]; then
  cp "$SIGNING_JSON" credentials.json
  chmod 600 credentials.json
fi

# eas-cli is pinned; `--local` builds on this machine and uploads nothing.
npx --yes eas-cli@28.5.0 build --local --platform "$platform" --profile "$profile" --non-interactive
