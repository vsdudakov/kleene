#!/bin/sh
# Makes the Red Hat package (RHEL, Rocky, Alma 8 and later, Fedora): kleene in /usr/bin, its dependencies read from
# the program by rpmbuild. Run on the system it is built for (AlmaLinux 8: glibc 2.28). Signed when a key is given.
# Usage: build-rpm.sh <kleene binary> <version> [<GPG key fingerprint>]
set -eu
binary=$1 version=$2 key=${3:-}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
mkdir -p "$work/SOURCES"
cp "$binary" "$work/SOURCES/kleene"
cp "$root/README.md" "$root/LICENSE" "$here/kleene.png" "$work/SOURCES/"
rpmbuild -bb --quiet \
  --define "_topdir $work" \
  --define "kleene_version $version" \
  "$here/kleene.spec"
rpm=$(find "$work/RPMS" -name '*.rpm' | head -1)
if [ -n "$key" ]; then
  rpmsign --define "_gpg_name $key" --addsign "$rpm" > /dev/null
  # (Checked against this key alone, in a database of its own: rpm's own keys are the system's.)
  gpg --armor --export "$key" > "$work/key.asc"
  rpm --dbpath "$work/db" --initdb
  rpm --dbpath "$work/db" --import "$work/key.asc"
  rpm --dbpath "$work/db" -K "$rpm"
fi
# (A package that needs nothing found nothing it needs: no package rather than that one.)
if ! rpm -qpR "$rpm" | grep -q 'libasound'; then
  echo "rpmbuild read no dependency on ALSA from kleene" >&2
  exit 1
fi
cp "$rpm" .
basename "$rpm"
rm -rf "$work"
