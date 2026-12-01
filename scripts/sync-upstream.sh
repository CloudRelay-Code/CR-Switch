#!/usr/bin/env bash
# Prepare an upstream merge for review. Only the current local branch is modified.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
marker=docs/maintenance/upstream-main.sha

clean_tree() {
  if [[ -n "$(git status --porcelain)" ]]; then
    echo "Commit the reviewed changes or use a clean worktree before continuing." >&2
    exit 1
  fi
}

case "${1:-start}" in
  start)
    clean_tree
    git fetch --no-tags origin refs/heads/main:refs/remotes/origin/main
    git fetch --no-tags upstream refs/heads/main:refs/remotes/upstream/main
    base=$(git rev-parse origin/main)
    target=$(git rev-parse upstream/main)
    old=$(git show "${base}:${marker}")
    if [[ ! "$old" =~ ^[0-9a-f]{40}$ ]] || [[ "$(git merge-base --all "$base" "$target")" != "$old" ]]; then
      echo "The recorded upstream SHA and shared history disagree. Review reverted merges or rewritten history." >&2
      exit 1
    fi
    if [[ "$target" == "$old" ]]; then
      echo "The fork already includes $target"
      exit 0
    fi
    branch="sync/upstream-${target:0:12}-${base:0:8}"
    git log --oneline "$old..$target"
    git diff --stat "$old" "$target"
    git switch --no-track -c "$branch" "$base"
    git config --local "branch.$branch.crBase" "$base"
    git config --local "branch.$branch.crTarget" "$target"
    git merge --no-ff --no-edit "$target"
    echo "Review the changes, then run scripts/sync-upstream.sh record."
    ;;
  record)
    clean_tree
    branch=$(git branch --show-current)
    base=$(git config --get "branch.$branch.crBase")
    target=$(git config --get "branch.$branch.crTarget")
    old=$(git show "${base}:${marker}")
    git merge-base --is-ancestor "$base" HEAD
    git merge-base --is-ancestor "$target" HEAD
    if [[ "$(cat "$marker")" != "$old" ]]; then
      echo "This branch already recorded a different or completed sync." >&2
      exit 1
    fi
    printf '%s\n' "$target" > "$marker"
    git add -- "$marker"
    git commit -m "chore(sync): record upstream ${target:0:12}"
    printf 'Fork base %s\nPrevious upstream %s\nReviewed upstream %s\n' "$base" "$old" "$target"
    git diff --stat "$base" HEAD
    git diff --stat "$target" HEAD
    ;;
  *)
    echo "Usage: scripts/sync-upstream.sh [start|record]" >&2
    exit 2
    ;;
esac
