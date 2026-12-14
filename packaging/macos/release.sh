#!/bin/sh
# Builds kleene for macOS (Apple silicon) here, on a Mac, packs it as the release workflow does, adds it to the
# release and updates the Homebrew formula: for when GitHub's macOS runners keep the release's own build waiting.
# The program is built from the tag's commit alone: the working tree must be that commit, with nothing changed.
# Usage: packaging/macos/release.sh <tag>. Needs gh, signed in.
set -eu
tag=$1
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
if [ "$(git rev-parse HEAD)" != "$(git rev-parse "$tag^{commit}")" ] || [ -n "$(git status --porcelain)" ]; then
  echo "check out $tag, with nothing changed, first: the release's program is built from its commit" >&2
  exit 1
fi
target=aarch64-apple-darwin
cargo build --release --locked -p kleene --target "$target"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
name="kleene-$tag-$target"
mkdir "$work/$name"
cp "target/$target/release/kleene" README.md LICENSE "$work/$name/"
# (Signed ad hoc, as Apple silicon needs: Homebrew installs it.)
codesign --force --sign - "$work/$name/kleene"
(cd "$work" && tar -czf "$name.tar.gz" "$name" && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
"$work/$name/kleene" --version
gh release upload "$tag" "$work/$name.tar.gz" "$work/$name.tar.gz.sha256" --repo vsdudakov/kleene --clobber
"$root/packaging/homebrew/publish.sh" "$tag"
