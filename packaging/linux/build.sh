#!/bin/sh
# Makes the Debian package (Ubuntu, Debian: kleene in /usr/bin), its dependencies read from the program by
# dpkg-shlibdeps at the versions it needs (the program is built on glibc 2.28: Ubuntu 20.04, Debian 12 and later).
# Usage: build.sh <kleene binary> <version> <deb arch: amd64|arm64>
set -eu
binary=$1 version=$2 arch=$3
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
deb="$work/deb"
mkdir -p "$deb/DEBIAN" "$deb/usr/bin" "$deb/usr/share/doc/kleene" "$deb/usr/share/icons/hicolor/256x256/apps"
install -m 755 "$binary" "$deb/usr/bin/kleene"
install -m 644 "$root/README.md" "$deb/usr/share/doc/kleene/README.md"
install -m 644 "$root/LICENSE" "$deb/usr/share/doc/kleene/copyright"
install -m 644 "$here/kleene.png" "$deb/usr/share/icons/hicolor/256x256/apps/kleene.png"
size=$(du -sk "$deb/usr" | cut -f1)
# (The libraries the program links, at the versions it was built against, as dpkg-shlibdeps reads them: the C++
# runtime of the voice's ONNX Runtime among them. ALSA is libasound2t64 on newer systems, libasound2 on older.)
mkdir -p "$work/debian" && printf 'Source: kleene\n\nPackage: kleene\nArchitecture: any\n' > "$work/debian/control"
shlibs=$(cd "$work" && dpkg-shlibdeps -O deb/usr/bin/kleene)
depends=$(echo "$shlibs" | sed -n 's/^shlibs:Depends=//p')
# (A package that says it needs nothing installs where kleene cannot start: no package rather than that one.)
if [ -z "$depends" ]; then
  echo "dpkg-shlibdeps read no dependencies of kleene" >&2
  exit 1
fi
depends=$(echo "$depends" | sed -E 's/libasound2t64( \([^)]*\))?/libasound2t64\1 | libasound2\1/')
# (glibc as the program needs it, from the newest GLIBC_ version it asks for: dpkg-shlibdeps on a newer system
# counts libpthread's and libdl's symbols, which moved into libc in 2.34, as needing 2.34.)
glibc=$(objdump -T "$binary" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)
depends=$(echo "$depends" | sed -E "s/libc6 \(>= [^)]*\)/libc6 (>= $glibc)/")
cat > "$deb/DEBIAN/control" <<CONTROL
Package: kleene
Version: $version
Architecture: $arch
Maintainer: vsdudakov <vsdudakov@users.noreply.github.com>
Installed-Size: $size
Depends: $depends
Section: devel
Priority: optional
Homepage: https://github.com/vsdudakov/kleene
Description: A coding agent in your terminal that also uses your browser
 kleene works with Claude Code, Codex or any OpenAI-compatible model, runs
 agents, skills and state-machine flows of your own, and is made for
 full-stack developers and 3D artists, with voice.
CONTROL
dpkg-deb --build --root-owner-group "$deb" "kleene_${version}_${arch}.deb"
rm -rf "$work"
