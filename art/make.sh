#!/bin/bash
# art/make.sh [names]: renders the pieces and puts them into the app.
# Needs Blender (BLENDER=path) and ImageMagick. Stops itself above 2.5 GB.
set -euo pipefail
cd "$(dirname "$0")"
b=${BLENDER:-/Applications/Blender.app/Contents/MacOS/Blender}
mkdir -p out ../ui/art
nice -n 10 "$b" -b -t 2 -P pieces.py -- out "${PX:-560}" "${SAMPLES:-48}" "$@" > out/log.txt 2>&1 & p=$!
while kill -0 $p 2>/dev/null; do
  m=$(ps -o rss= -p $p | tr -d ' ' || true)
  if [ "${m:-0}" -gt 2500000 ]; then kill $p; echo "stopped: too much memory"; exit 1; fi
  sleep .5
done
wait $p || true
grep -E "^made|Error" out/log.txt || true
for n in $(sed -n 's/^made //p' out/log.txt); do
  magick out/$n.png -strip -quality 86 ../ui/art/$n.webp
done
# The icon: Apple's grid is an 824 px tile inside 1024.
if grep -q "^made logo" out/log.txt; then
  magick out/logo.png -trim +repage -resize 824x824 -background none -gravity center -extent 1024x1024 -strip ../Resources/icon.png
fi
