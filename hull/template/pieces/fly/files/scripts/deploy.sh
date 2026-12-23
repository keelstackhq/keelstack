#!/usr/bin/env bash
# Deploy to Fly.io: bash scripts/deploy.sh staging|production [flyctl deploy args]
# FLY_API_TOKEN must come from the caller's environment, never from this repo or a GitHub
# environment (D-032: a private repo on GitHub Free has no environment protection). Wrap it:
#   hoist secrets exec --env prod --keys FLY_API_TOKEN -- bash scripts/deploy.sh production
#   sops exec-env ../secrets/app.enc.yaml 'bash scripts/deploy.sh staging'
# See docs/deploy.md for which wrapper runs where.
set -euo pipefail

usage() { echo "usage: bash scripts/deploy.sh staging|production [flyctl deploy args]" >&2; exit 2; }
[ $# -ge 1 ] || usage
target="$1"
shift
case "$target" in
  staging) config=fly.staging.toml ;;
  production) config=fly.toml ;;
  *) usage ;;
esac
if [ -z "${FLY_API_TOKEN:-}" ]; then
  echo "deploy: FLY_API_TOKEN is not set; run this under hoist secrets exec or sops exec-env (docs/deploy.md)" >&2
  exit 3
fi
command -v flyctl >/dev/null || { echo "deploy: flyctl is not installed" >&2; exit 3; }
cd "$(dirname "$0")/.."
# --ha: two machines on the first deploy; --remote-only: build on Fly, no local Docker needed.
exec flyctl deploy --config "$config" --remote-only --ha=true "$@"
