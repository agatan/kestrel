#!/usr/bin/env bash
# Replaces third_party/kotlin/<path> with upstream Kotlin test data at the commit pinned in
# third_party/kotlin/COMMIT, for every path (directory or single file) in
# third_party/kotlin/PATHS.
# Usage: scripts/sync_kotlin_testdata.sh [<commit>]   (a commit argument re-pins first)
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/third_party/kotlin"
[[ $# -ge 1 ]] && printf '%s\n' "$1" > "$dest/COMMIT"
commit="$(tr -d '[:space:]' < "$dest/COMMIT")"
paths=()
while IFS= read -r line; do
  [[ -n "$line" && "$line" != \#* ]] && paths+=("$line")
done < "$dest/PATHS"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
git init --quiet "$work/kotlin"
patterns=()
for p in "${paths[@]}"; do patterns+=("/$p" "/$p/"); done
git -C "$work/kotlin" sparse-checkout set --no-cone "${patterns[@]}" /license/
git -C "$work/kotlin" fetch --quiet --depth 1 --filter=blob:none https://github.com/JetBrains/kotlin.git "$commit"
git -C "$work/kotlin" checkout --quiet FETCH_HEAD

for p in "${paths[@]}"; do
  [[ -e "$work/kotlin/$p" ]] || { echo "error: $p does not exist at $commit" >&2; exit 1; }
  rm -rf "${dest:?}/$p"
  mkdir -p "$(dirname "$dest/$p")"
  cp -R "$work/kotlin/$p" "$dest/$p"
done
cp "$work/kotlin/license/LICENSE.txt" "$dest/LICENSE.txt"
cp "$work/kotlin/license/NOTICE.txt" "$dest/NOTICE.txt"
echo "synced ${#paths[@]} paths at $commit into $dest"
