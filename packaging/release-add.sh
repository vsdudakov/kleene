#!/bin/sh
# Adds downloads to a release, each with its .sha256, and never replaces one that is there: a download once
# published stays as it is (someone may be fetching it, and the Homebrew formula, the Scoop manifest and the
# repositories hold its checksum). So a build that comes late, or again (a rerun, the workflow's macOS build after
# one made on a Mac by packaging/macos/release.sh), leaves the first one in place, and its own file here is made
# that one: what is published next from this job (the Scoop manifest, the workflow's artifacts) is the release's.
# Usage: release-add.sh <tag> <file>... (each <file> beside its <file>.sha256; .sha256 files given are skipped).
set -eu
tag=$1
shift
there=$(gh release view "$tag" --repo vsdudakov/kleene --json assets \
  --jq '.assets[] | select(.state == "uploaded") | .name')
# (What an upload cut short left under a name, with nothing in it: no upload takes that name until it is removed.)
has() { printf '%s\n' "$there" | grep -qxF "$1"; }
# (Looked at now, not at the start: another build may have put the whole download there since.)
clear() {
  cut=$(gh release view "$tag" --repo vsdudakov/kleene --json assets \
    --jq '.assets[] | select(.state != "uploaded") | .name')
  if printf '%s\n' "$cut" | grep -qxF "$1"; then
    gh release delete-asset "$tag" "$1" --repo vsdudakov/kleene --yes || true
  fi
}
sum() { if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi; }
for file in "$@"; do
  case "$file" in *.sha256) continue ;; esac
  name=$(basename "$file")
  dir=$(dirname "$file")
  if ! has "$name"; then
    # (The download, then its checksum: a .sha256 left by an upload that failed is replaced, with this one's.)
    clear "$name"
    gh release upload "$tag" "$file" --repo vsdudakov/kleene
    gh release upload "$tag" "$file.sha256" --repo vsdudakov/kleene --clobber
    echo "$name added to $tag"
    continue
  fi
  echo "$name is in $tag already: kept as it is, and taken here in place of this build's"
  gh release download "$tag" --repo vsdudakov/kleene --pattern "$name" --dir "$dir" --clobber
  if has "$name.sha256"; then
    gh release download "$tag" --repo vsdudakov/kleene --pattern "$name.sha256" --dir "$dir" --clobber
  else
    # (Its checksum never came, an upload cut short: made from the download that is there.)
    (cd "$dir" && sum "$name" > "$name.sha256")
    gh release upload "$tag" "$file.sha256" --repo vsdudakov/kleene
    echo "$name.sha256 added to $tag, from the download there"
  fi
done
