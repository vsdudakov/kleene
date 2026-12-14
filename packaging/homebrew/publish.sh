#!/bin/sh
# Updates kleene's Homebrew formula (vsdudakov/homebrew-tap) for a release, from the release itself: once it holds
# the macOS and both Linux .tar.gz (each with its .sha256), and not before. The release workflow runs it when Linux's
# files are in and again when macOS's are (macOS may wait long for a runner, or be built on a Mac and added by
# packaging/macos/release.sh): whichever comes last publishes the formula. Running it twice writes the same file.
# Usage: publish.sh <tag>. Needs gh (signed in, or GH_TOKEN). Pushes with the key in TAP_KEY when set (the
# workflow's deploy key), else with your own git access to github.com.
set -eu
tag=$1
version=${tag#v}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# The release's checksums, taken anew each time the formula is written (a file replaced meanwhile, `--clobber`, has
# another): none written, and nothing done, until the release holds all three downloads, each uploaded whole.
# GitHub not answering is an error, not "not yet": the run that would have published must not end as if it had
# nothing to do.
sums() {
  rm -rf "$work/dist" && mkdir "$work/dist"
  uploaded=$(gh release view "$tag" --repo vsdudakov/kleene --json assets \
    --jq '.assets[] | select(.state == "uploaded") | .name')
  for target in aarch64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
    for file in "kleene-$tag-$target.tar.gz" "kleene-$tag-$target.tar.gz.sha256"; do
      if ! printf '%s\n' "$uploaded" | grep -qxF "$file"; then
        echo "$tag has no $file yet: the formula is written when it has"
        exit 0
      fi
    done
    gh release download "$tag" --repo vsdudakov/kleene --pattern "kleene-$tag-$target.tar.gz.sha256" --dir "$work/dist"
  done
}
sums
if [ -n "${TAP_KEY:-}" ]; then
  printf '%s\n' "$TAP_KEY" > "$work/key" && chmod 600 "$work/key"
  export GIT_SSH_COMMAND="ssh -i $work/key -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new"
  url=git@github.com:vsdudakov/homebrew-tap.git
else
  url=https://github.com/vsdudakov/homebrew-tap.git
fi
git clone -q "$url" "$work/tap"
cd "$work/tap"
git config user.name "kleene release" && git config user.email "kleene-release@users.noreply.github.com"
# The formula written over what the tap holds now, unless it is a newer kleene's (an older release published late).
write() {
  current=$(sed -n 's/^  version "\(.*\)"$/\1/p' Formula/kleene.rb 2> /dev/null || true)
  if [ -n "$current" ] && [ "$current" != "$version" ] \
    && [ "$(printf '%s\n%s\n' "$current" "$version" | sort -V | tail -1)" = "$current" ]; then
    echo "the formula is kleene $current's, newer than $version: left as it is"
    exit 0
  fi
  mkdir -p Formula
  "$here/formula.sh" "$tag" "$version" "$work/dist" > Formula/kleene.rb
  git add -A
  if git diff --cached --quiet; then
    echo "the formula is kleene $version's already"
    exit 0
  fi
  git commit -q -m "kleene $tag"
}
write
# (Another publisher pushed first, of this release or another: written again over what it pushed, and tried again.)
for _ in 1 2 3; do
  if git push -q origin HEAD; then
    echo "the formula is kleene $version's"
    exit 0
  fi
  git fetch -q origin
  git reset -q --hard "origin/$(git rev-parse --abbrev-ref HEAD)"
  sums
  write
done
echo "the formula could not be pushed" >&2
exit 1
