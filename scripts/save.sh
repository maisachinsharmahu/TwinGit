#!/bin/bash
# Format, look for secrets and home folders, commit the given paths, push.
#   save.sh "message" path...
set -euo pipefail
cd "$(dirname "$0")/.."
m=$1; shift
cargo fmt
git add -- "$@"
if git diff --cached | grep -E '^\+' | grep -vE '^\+ *Copyright \([cC]\) ' | grep -nIE '/Users/[a-z]+|BEGIN [A-Z ]*PRIVATE|[A-Za-z0-9._-]+@gmail|sk-[A-Za-z0-9]{20}|AKIA[0-9A-Z]{16}'; then
  echo "Looks private, not committed"; git reset -q; exit 1
fi
git commit -qm "$m" && git push -q && git log --oneline -1
