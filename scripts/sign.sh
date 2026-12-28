#!/bin/bash
# Signs an app: scripts/sign.sh path/to/Some.app
#
# macOS remembers permissions such as Full Disk Access by who signed the app.
# With one key for every version they stay after an update. The key lives
# outside the repository, in ~/.mojo-signing. Without it the app is signed for
# this Mac only, which is enough to build and try it.
set -euo pipefail
app="$1"
dir="${MOJO_SIGNING:-$HOME/.mojo-signing}"
keys="$dir/release.keychain-db"
if [ ! -f "$keys" ]; then
  codesign --force --sign - "$app"
  echo "Signed for this Mac only: no release key in $dir"
  exit 0
fi
# codesign finds a key only in the list of keychains, so ours joins it shortly.
list=()
while IFS= read -r k; do list+=("$k"); done < <(security list-keychains -d user | sed 's/^ *"//; s/"$//')
back() { security list-keychains -d user -s "${list[@]}"; security lock-keychain "$keys" || true; }
trap back EXIT
security unlock-keychain -p "$(cat "$dir/password")" "$keys"
security list-keychains -d user -s "${list[@]}" "$keys"
id=$(openssl x509 -in "$dir/cert.pem" -noout -fingerprint -sha1 | sed 's/.*=//; s/://g')
codesign --force --timestamp=none --sign "$id" "$app"
codesign --verify --strict "$app"
codesign -d -r- "$app" 2>/dev/null | grep -q certificate || { echo "The release key was not used" >&2; exit 1; }
echo "Signed with the release key"
