#!/bin/sh
# Writes kleene's Homebrew formula for a release: the macOS and Linux downloads of the release, each with its
# SHA-256 (from the .sha256 file beside it).
# Usage: formula.sh <tag> <version> <folder with the release's .tar.gz and .sha256 files>
set -eu
tag=$1 version=$2 dist=$3
base="https://github.com/vsdudakov/kleene/releases/download/$tag"
sum() {
  file="kleene-$tag-$1.tar.gz"
  if [ ! -f "$dist/$file.sha256" ]; then
    echo "no $file.sha256 in $dist" >&2
    exit 1
  fi
  cut -d' ' -f1 < "$dist/$file.sha256"
}
mac=$(sum aarch64-apple-darwin)
linux_x86=$(sum x86_64-unknown-linux-gnu)
linux_arm=$(sum aarch64-unknown-linux-gnu)
cat <<FORMULA
# Written by kleene's release workflow for $tag: do not edit by hand.
class Kleene < Formula
  desc "Coding agent in your terminal that also uses your browser"
  homepage "https://vsdudakov.github.io/kleene/"
  version "$version"
  license "Apache-2.0"

  on_macos do
    depends_on arch: :arm64
    url "$base/kleene-$tag-aarch64-apple-darwin.tar.gz"
    sha256 "$mac"
  end

  on_linux do
    # (The voice's sound: the program links ALSA's library, which a Linux without sound may not have.)
    depends_on "alsa-lib"
    on_intel do
      url "$base/kleene-$tag-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_x86"
    end
    on_arm do
      url "$base/kleene-$tag-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_arm"
    end
  end

  def install
    if OS.linux?
      # (The program finds ALSA's library where Homebrew put it.)
      libexec.install "kleene"
      (bin/"kleene").write_env_script libexec/"kleene", LD_LIBRARY_PATH: "#{Formula["alsa-lib"].opt_lib}\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}"
    else
      bin.install "kleene"
    end
  end

  def caveats
    <<~EOS
      In a project:  cd <your project> && kleene
      Your Chrome:   kleene browser install
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/kleene --version")
  end
end
FORMULA
