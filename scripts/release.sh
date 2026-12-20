#!/usr/bin/env bash
# Bump the version, commit, tag and push. The tag triggers .github/workflows/release.yml.
#   scripts/release.sh            # patch: 0.1.0 → 0.1.1
#   scripts/release.sh minor      # 0.1.0 → 0.2.0
#   scripts/release.sh major      # 0.1.0 → 1.0.0
#   scripts/release.sh 0.3.0-rc.1 # explicit version (a "-" suffix makes a prerelease)
# Add -y to skip the confirmation before pushing.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

bump=patch yes=
for a in "$@"; do
  case "$a" in
    -y|--yes) yes=1 ;;
    -h|--help) sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) bump="$a" ;;
  esac
done

die() { echo "release: $*" >&2; exit 1; }

branch=$(git symbolic-ref --short HEAD 2>/dev/null) || die "detached HEAD; check out main first"
[[ "$branch" == main ]] || die "on '$branch'; releases are tagged from main"
[[ -z "$(git status --porcelain)" ]] || die "working tree not clean; commit or stash first"

git fetch -q --tags origin
behind=$(git rev-list --count HEAD..origin/main)
[[ "$behind" == 0 ]] || die "main is $behind commit(s) behind origin/main; pull first"

current=$(perl -ne 'if (/^version = "([^"]+)"/) { print $1; exit }' src-tauri/Cargo.toml)
[[ "$current" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+) ]] || die "can't parse version '$current' in src-tauri/Cargo.toml"
maj=${BASH_REMATCH[1]} min=${BASH_REMATCH[2]} pat=${BASH_REMATCH[3]}

case "$bump" in
  patch) next="$maj.$min.$((pat + 1))" ;;
  minor) next="$maj.$((min + 1)).0" ;;
  major) next="$((maj + 1)).0.0" ;;
  *) [[ "$bump" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] \
       || die "expected patch, minor, major or a version like 1.2.3, got '$bump'"
     next="$bump" ;;
esac
tag="v$next"
git rev-parse -q --verify "refs/tags/$tag" >/dev/null && die "tag $tag already exists"

# Same edits as the release workflow's Version step: only the package's own version.
V="$next" perl -0pi -e 's/^version = "[^"]*"/version = "$ENV{V}"/m' src-tauri/Cargo.toml
V="$next" perl -0pi -e 's/^  "version": "[^"]*"/  "version": "$ENV{V}"/m' src-tauri/tauri.conf.json
V="$next" perl -0pi -e 's/(\[\[package\]\]\nname = "purr"\nversion = )"[^"]*"/$1"$ENV{V}"/' Cargo.lock

git diff --stat
[[ "$(git diff --name-only | wc -l | tr -d ' ')" == 3 ]] || { git checkout -- .; die "expected 3 changed files; reverted"; }

git commit -q -am "Release $tag"
git tag -a "$tag" -m "purr $tag"
echo "Committed and tagged $tag ($current → $next)."

if [[ -z "$yes" ]]; then
  read -r -p "Push main and $tag to origin? [y/N] " ok || ok=
  if [[ "$ok" != [yY]* ]]; then
    echo "Not pushed. To undo: git tag -d $tag && git reset --hard HEAD~1"
    echo "To push later: git push --atomic origin main $tag"
    exit 0
  fi
fi
git push -q --atomic origin main "$tag"
echo "Pushed $tag. The release workflow builds it: $(git remote get-url origin | sed -E 's#(git@|https://)github.com[:/]#https://github.com/#; s#\.git$##')/actions"
