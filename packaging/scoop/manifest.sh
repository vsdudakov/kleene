#!/bin/sh
# Writes kleene's Scoop manifest for a release: the Windows .zip of the release and its SHA-256 (from the .sha256
# file beside it).
# Usage: manifest.sh <tag> <version> <folder with the release's .zip and .sha256 files>
set -eu
tag=$1 version=$2 dist=$3
name="kleene-$tag-x86_64-pc-windows-msvc"
if [ ! -f "$dist/$name.zip.sha256" ]; then
  echo "no $name.zip.sha256 in $dist" >&2
  exit 1
fi
hash=$(cut -d' ' -f1 < "$dist/$name.zip.sha256")
jq -n --arg version "$version" --arg tag "$tag" --arg name "$name" --arg hash "$hash" '{
  version: $version,
  description: "A coding agent in your terminal that also uses your browser",
  homepage: "https://vsdudakov.github.io/kleene/",
  license: "Apache-2.0",
  notes: "Commands run through Git for Windows'"'"'s sh: `scoop install git` if it is not installed. Your Chrome: kleene browser install",
  suggest: { Git: "git" },
  architecture: { "64bit": {
    url: "https://github.com/vsdudakov/kleene/releases/download/\($tag)/\($name).zip",
    hash: $hash,
    extract_dir: $name
  } },
  bin: "kleene.exe",
  checkver: { github: "https://github.com/vsdudakov/kleene" }
}'
