#!/bin/sh
# Makes the macOS disk image: Kleene.app (the program, its icon, and a launcher that opens it in Terminal) beside a
# link to Applications, to be dragged there. Usage: build-dmg.sh <kleene binary> <version> <out.dmg>
set -eu
binary=$1 version=$2 out=$3
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
app="$work/image/Kleene.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
sed "s/VERSION/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"
cp "$binary" "$app/Contents/MacOS/kleene"
cp "$here/launch" "$app/Contents/MacOS/launch"
cp "$here/Kleene.command" "$app/Contents/Resources/Kleene.command"
cp "$here/kleene.icns" "$app/Contents/Resources/kleene.icns"
chmod +x "$app/Contents/MacOS/kleene" "$app/Contents/MacOS/launch" "$app/Contents/Resources/Kleene.command"
# (Not signed by a developer certificate: signed ad hoc, which Apple silicon needs to run it at all; the program
# first, then the app around it.)
codesign --force --sign - "$app/Contents/MacOS/kleene"
codesign --force --sign - "$app"
ln -s /Applications "$work/image/Applications"
hdiutil create -volname "Kleene $version" -srcfolder "$work/image" -format UDZO -ov "$out" > /dev/null
rm -rf "$work"
echo "$out"
