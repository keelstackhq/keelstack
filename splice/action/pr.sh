#!/usr/bin/env bash
# Push the update and open or edit its pull request, or close a stale one. A commit on the bot
# branch that the bot did not make is never overwritten or deleted.
#   bash pr.sh push    env BRANCH, WORKDIR, TITLE, BODY_FILE, LABELS, GITHUB_OUTPUT, GH_TOKEN
#   bash pr.sh close   env BRANCH, WORKDIR, GH_TOKEN
set -euo pipefail

BOT_NAME="github-actions[bot]"
BOT_EMAIL="41898282+github-actions[bot]@users.noreply.github.com"
# Explicit, because GIT_AUTHOR_* and GIT_COMMITTER_* of the job would beat `git config`.
export GIT_AUTHOR_NAME="$BOT_NAME" GIT_AUTHOR_EMAIL="$BOT_EMAIL"
export GIT_COMMITTER_NAME="$BOT_NAME" GIT_COMMITTER_EMAIL="$BOT_EMAIL"
export LC_ALL=C # leased_push reads git's messages

mode=$1
ref="refs/heads/$BRANCH"
cd "$WORKDIR"

keep_and_exit() {
  echo "::warning::${BRANCH//%/%25} has commits the splice bot did not make, so it was left untouched. To resume, merge or close its pull request and delete the branch."
  exit 0
}

# inspect [KEPT_REV]: set `sha` to the remote bot branch (empty: absent). Exits with the warning
# when a commit on it is neither the bot's nor on the default branch (nor reachable from KEPT_REV).
inspect() {
  sha=""
  local code=0 people
  git ls-remote --exit-code origin "$ref" > /dev/null || code=$?
  [ "$code" -ne 2 ] || return 0
  [ "$code" -eq 0 ] || exit "$code"
  # Full history: in a shallow one a human commit can hide below the cut, and the default
  # branch's own commits can look like the bot branch's.
  local depth=()
  if [ "$(git rev-parse --is-shallow-repository)" = true ]; then depth=(--unshallow); fi
  git fetch --no-tags "${depth[@]}" origin \
    "+$ref:refs/remotes/origin/$BRANCH" "+refs/heads/$base:refs/remotes/origin/$base"
  sha=$(git rev-parse --verify "refs/remotes/origin/$BRANCH")
  people=$(git log --no-show-signature --format="%ae %ce" "$sha" --not "refs/remotes/origin/$base" "$@" --)
  if [ -n "$people" ] && grep -qvxF "$BOT_EMAIL $BOT_EMAIL" <<< "$people"; then keep_and_exit; fi
}

# leased_push SRC: update (empty SRC: delete) the bot branch only if it is still at `sha`.
leased_push() {
  local code=0 out
  # The empty extraheader resets one checkout left with persist-credentials: true.
  out=$(git -c "http.https://github.com/.extraheader=" push --porcelain \
    --force-with-lease="$ref:$sha" origin "$1:$ref") || code=$?
  printf '%s\n' "$out"
  [ "$code" -ne 0 ] || return 0
  if grep -q '^!.*(stale info)$' <<< "$out"; then keep_and_exit; fi
  exit "$code"
}

base=$(gh repo view --json defaultBranchRef --jq .defaultBranchRef.name)
if [ "$BRANCH" = "$base" ]; then
  echo "error: \`branch\` must not be the default branch" >&2
  exit 1
fi

open_pr() {
  # --head matches the branch name in forks too: only a PR from this repository is the bot's.
  gh pr list --head "$BRANCH" --state open --json number,isCrossRepository \
    --jq 'map(select(.isCrossRepository | not))[0].number // empty'
}

case "$mode" in
  push)
    inspect HEAD # the new commit sits on HEAD, so the push keeps everything below it
    git switch -C "$BRANCH"
    git add -A
    git commit -m "$TITLE"
    leased_push HEAD
    number=$(open_pr)
    if [ -n "$number" ]; then
      out=$(gh pr edit "$number" --title "$TITLE" --body-file "$BODY_FILE")
    else
      out=$(gh pr create --base "$base" --head "$BRANCH" --title "$TITLE" --body-file "$BODY_FILE")
    fi
    url=$(printf '%s\n' "$out" | tail -n 1)
    echo "url=$url" >> "$GITHUB_OUTPUT"
    if [ -n "$LABELS" ]; then
      gh pr edit "$url" --add-label "$LABELS" || echo "::warning::could not add labels"
    fi
    ;;
  close)
    number=$(open_pr)
    [ -n "$number" ] || exit 0
    inspect
    # Not `gh pr close --delete-branch`: it deletes without a lease. Deleting first keeps the pull
    # request open when the lease is refused; GitHub may close it itself, so the comment is separate.
    if [ -n "$sha" ]; then leased_push ""; fi
    gh pr comment "$number" --body "Already up to date."
    gh pr close "$number"
    ;;
  *)
    echo "usage: pr.sh push|close" >&2
    exit 1
    ;;
esac
