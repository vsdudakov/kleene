#!/bin/sh
# Makes the Linux downloads: a .deb (Ubuntu, Debian: `sudo apt install ./kleene_<version>_<arch>.deb`, kleene in
# /usr/bin) and a .tar.gz (kleene, README, LICENSE) for any other.
# Usage: build.sh <kleene binary> <version> <deb arch: amd64|arm64> <name of the .tar.gz without extension>
set -eu
binary=$1 version=$2 arch=$3 name=$4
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
Description: A coding agent in the terminal, with voice
 kleene is a coding agent in the terminal, as Claude Code and Codex are, for
 developers and 3D artists: skills, agents and flows of your own, MCP, and a
 voice. For local models, Claude Code and Codex.
CONTROL
dpkg-deb --build --root-owner-group "$deb" "kleene_${version}_${arch}.deb"
mkdir -p "$work/$name"
install -m 755 "$binary" "$work/$name/kleene"
cp "$root/README.md" "$root/LICENSE" "$work/$name/"
tar -C "$work" -czf "$name.tar.gz" "$name"
rm -rf "$work"
