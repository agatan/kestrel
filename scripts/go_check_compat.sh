#!/bin/sh
# Runs the Rust and the Go `ktrs check --types-only` on Gradle projects (exported models) and
# compares their stdout (text, then --format json). Prints one line per project:
#   <project> rust=<exit> go=<exit> text=<same|N differing lines> json=<same|differs>
# Usage: scripts/heavy.sh scripts/go_check_compat.sh <rust ktrs> <go ktrs> <project dir>...
set -u
rs=$1; go=$2; shift 2
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for p in "$@"; do
  "$rs" check "$p" --types-only > "$tmp/rs.txt" 2> "$tmp/rs.err"; r=$?
  "$go" check "$p" --types-only > "$tmp/go.txt" 2> "$tmp/go.err"; g=$?
  "$rs" check "$p" --types-only --format json > "$tmp/rs.json" 2> /dev/null
  "$go" check "$p" --types-only --format json > "$tmp/go.json" 2> /dev/null
  n=$(diff "$tmp/rs.txt" "$tmp/go.txt" | grep -c '^[<>]')
  text=same; [ "$n" -gt 0 ] && text="$n differing lines"
  json=same; cmp -s "$tmp/rs.json" "$tmp/go.json" || json=differs
  echo "$(basename "$p") rust=$r go=$g text=$text json=$json"
done
