#!/bin/sh
# Puts a release's .deb and .rpm packages into the apt and dnf repositories (a checkout of vsdudakov/packages,
# served by GitHub Pages) and signs their indexes; keeps the last KEEP versions. Needs apt-ftparchive (apt-utils),
# createrepo_c and gpg with the signing key.
# Usage: update.sh <packages checkout> <folder with the release's .deb and .rpm> <GPG key fingerprint>
set -eu
repo=$1 dist=$2 key=$3
KEEP=${KEEP:-3}
here=$(cd "$(dirname "$0")" && pwd)
url=https://vsdudakov.github.io/packages

# The packages, each where its system looks for it.
mkdir -p "$repo/deb/pool/main/k/kleene" "$repo/rpm/x86_64" "$repo/rpm/aarch64"
cp "$dist"/*.deb "$repo/deb/pool/main/k/kleene/"
for rpm in "$dist"/*.rpm; do
  case "$rpm" in
    *.x86_64.rpm) cp "$rpm" "$repo/rpm/x86_64/" ;;
    *.aarch64.rpm) cp "$rpm" "$repo/rpm/aarch64/" ;;
  esac
done
# (The last KEEP versions of each: a repository served by Pages stays small, and one can still go back.)
prune() {
  ls -1 "$@" 2>/dev/null | sort -V | head -n "-$KEEP" | while read -r old; do rm -f "$old"; done
}
for arch in amd64 arm64; do prune "$repo"/deb/pool/main/k/kleene/kleene_*_"$arch".deb; done
for arch in x86_64 aarch64; do prune "$repo"/rpm/"$arch"/kleene-*."$arch".rpm; done

# apt: dists/stable, its Packages per architecture, and Release signed both ways (InRelease, Release.gpg).
cd "$repo/deb"
rm -rf dists
for arch in amd64 arm64; do
  mkdir -p "dists/stable/main/binary-$arch"
  apt-ftparchive --arch "$arch" packages pool > "dists/stable/main/binary-$arch/Packages"
  gzip -9kf "dists/stable/main/binary-$arch/Packages"
done
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=kleene \
  -o APT::FTPArchive::Release::Label=kleene \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o APT::FTPArchive::Release::Components=main \
  -o "APT::FTPArchive::Release::Architectures=amd64 arm64" \
  -o "APT::FTPArchive::Release::Description=kleene: a coding agent in your terminal" \
  release dists/stable > dists/stable/Release
gpg --batch --yes --local-user "$key" --clearsign -o dists/stable/InRelease dists/stable/Release
gpg --batch --yes --local-user "$key" -abs -o dists/stable/Release.gpg dists/stable/Release

# dnf: repodata per architecture, its repomd.xml signed (the packages are signed when they are built).
cd "$repo/rpm"
for arch in x86_64 aarch64; do
  createrepo_c --quiet --update "$arch"
  gpg --batch --yes --local-user "$key" --detach-sign --armor -o "$arch/repodata/repomd.xml.asc" "$arch/repodata/repomd.xml"
done
cat > kleene.repo <<REPO
[kleene]
name=kleene
baseurl=$url/rpm/\$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=$url/kleene.asc
REPO

# The key, and the page that says how to use all this.
cd "$repo"
gpg --armor --export "$key" > kleene.asc
gpg --export "$key" > kleene.gpg
touch .nojekyll
cp "$here/README.md" README.md
cp "$here/index.html" index.html
