#!/usr/bin/env bash
# Exercise history and policy checks with two local remotes and synthetic content.
set -euo pipefail
source_root=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export GIT_AUTHOR_NAME="Sync fixture" GIT_AUTHOR_EMAIL=fixture@example.invalid
export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL" GIT_EDITOR=true
git init --quiet -b main "$scratch/up"
cd "$scratch/up"
printf 'Upstream introduction\n' > README.md
git add README.md
git commit --quiet -m base
up0=$(git rev-parse HEAD)
git clone --quiet --bare . "$scratch/fork.git"
git clone --quiet "$scratch/fork.git" "$scratch/work"
cd "$scratch/work"
git remote add upstream "$scratch/up"
mkdir -p docs/maintenance
printf '%s\n' "$up0" > docs/maintenance/upstream-main.sha
printf 'CR-Switch introduction\n' > README.md
git add .
git commit --quiet -m fork
git push --quiet origin main
base=$(git rev-parse HEAD)
printf 'Upstream correction\n' > "$scratch/up/README.md"
printf 'Fix one\n' > "$scratch/up/fix.txt"
git -C "$scratch/up" add .
git -C "$scratch/up" commit --quiet -m correction
up1=$(git -C "$scratch/up" rev-parse HEAD)
if "$source_root/scripts/sync-upstream.sh" start; then exit 1; fi
test "$(git diff --name-only --diff-filter=U)" = README.md
branch=$(git branch --show-current)
git merge --abort
test "$(git rev-parse HEAD)" = "$base"
if git merge --no-ff --no-edit "$up1"; then exit 1; fi
printf 'CR-Switch introduction with the correction\n' > README.md
git add README.md
git merge --continue
"$source_root/scripts/sync-upstream.sh" record
git switch --quiet main
git merge --no-ff --no-edit "$branch"
merged=$(git rev-parse HEAD)
git merge-base --is-ancestor "$base" "$merged"
git merge-base --is-ancestor "$up1" "$merged"
git revert --no-edit -m 1 "$merged"
reverted=$(git rev-parse HEAD)
git push --quiet origin main
if "$source_root/scripts/sync-upstream.sh" start; then exit 1; fi
printf '[Provider](https://example.invalid/account?aff=fixture)\n' > "$scratch/up/new-guide.md"
git -C "$scratch/up" add new-guide.md
git -C "$scratch/up" commit --quiet -m guide
up2=$(git -C "$scratch/up" rev-parse HEAD)
if "$source_root/scripts/sync-upstream.sh" start; then exit 1; fi
git revert --no-edit "$reverted"
git push --quiet origin main
"$source_root/scripts/sync-upstream.sh" start
branch=$(git branch --show-current)
test -z "$(git diff --name-only --diff-filter=U)"
if node --experimental-strip-types "$source_root/scripts/check-promotions.ts" new-guide.md; then exit 1; fi
printf '[Provider](https://example.invalid/account)\n' > new-guide.md
node --experimental-strip-types "$source_root/scripts/check-promotions.ts" new-guide.md
git add new-guide.md
git commit --quiet -m neutralize
"$source_root/scripts/sync-upstream.sh" record
git switch --quiet main
git merge --no-ff --no-edit "$branch"
git push --quiet origin main
"$source_root/scripts/sync-upstream.sh" start
test "$(git branch --show-current)" = main
test "$(cat docs/maintenance/upstream-main.sha)" = "$up2"
git merge-base --is-ancestor "$up1" HEAD
git merge-base --is-ancestor "$up2" HEAD
test -f fix.txt
echo "PASS: two syncs, a conflict, a rollback and a newly introduced referral."
