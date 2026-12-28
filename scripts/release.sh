#!/bin/bash
# Makes the downloads in dist/release: one disk image for Apple chips, one for Intel.
set -euo pipefail
cd "$(dirname "$0")/.."
out=dist/release
rm -rf "$out" && mkdir -p "$out"
for kind in "aarch64 Apple-chip" "x86_64 Intel"; do
  read -r arch label <<<"$kind"
  bash scripts/build_app.sh "$arch-apple-darwin"
  # Counted, not "grep -q": that ends the pipe early, and pipefail then hides the find.
  if [ "$(strings -a dist/TwinGit.app/Contents/MacOS/TwinGit | grep -cF "$HOME" || true)" != 0 ]; then
    echo "The program contains $HOME, not releasing it" >&2
    exit 1
  fi
  room=$(mktemp -d)
  ditto dist/TwinGit.app "$room/TwinGit.app"
  cp LICENSE NOTICE THIRD-PARTY.md "$room/"
  ln -s /Applications "$room/Applications"
  hdiutil create -quiet -volname TwinGit -srcfolder "$room" -format ULFO -ov "$out/TwinGit-$label.dmg"
  rm -r "$room"
done
cd "$out" && shasum -a 256 *.dmg > SHA256SUMS.txt && cat SHA256SUMS.txt && ls -l
