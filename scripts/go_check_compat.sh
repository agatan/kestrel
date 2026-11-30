#!/bin/sh
# Runs the Rust and the Go `ktrs check` (type check and lint) on Gradle projects (exported
# models) and compares their stdout and exit codes in the three formats. Prints one line per
# project:
#   <project> rust=<exit> go=<exit> text=<same|N differing lines> json=<same|differs> checkstyle=<same|differs>
# KTRS_CHECK_ARGS adds arguments to every run (e.g. --types-only: the type check alone, without
# checkstyle). The two keep separate caches (build/ktrs/cache, build/ktrs/go-cache).
# Usage: scripts/heavy.sh scripts/go_check_compat.sh <rust ktrs> <go ktrs> <project dir>...
set -u
rs=$1; go=$2; shift 2
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for p in "$@"; do
  "$rs" check "$p" ${KTRS_CHECK_ARGS:-} > "$tmp/rs.txt" 2> "$tmp/rs.err"; r=$?
  "$go" check "$p" ${KTRS_CHECK_ARGS:-} > "$tmp/go.txt" 2> "$tmp/go.err"; g=$?
  "$rs" check "$p" ${KTRS_CHECK_ARGS:-} --format json > "$tmp/rs.json" 2> /dev/null
  "$go" check "$p" ${KTRS_CHECK_ARGS:-} --format json > "$tmp/go.json" 2> /dev/null
  n=$(diff "$tmp/rs.txt" "$tmp/go.txt" | grep -c '^[<>]')
  text=same; [ "$n" -gt 0 ] && text="$n differing lines"
  # The JSON documents carry each binary's version.
  json=same; sed 's/"version": "[^"]*"//' "$tmp/rs.json" > "$tmp/rs.j"; sed 's/"version": "[^"]*"//' "$tmp/go.json" > "$tmp/go.j"
  cmp -s "$tmp/rs.j" "$tmp/go.j" || json=differs
  checkstyle=-
  case " ${KTRS_CHECK_ARGS:-} " in
    *" --types-only "*) ;;
    *)
      "$rs" check "$p" --format checkstyle > "$tmp/rs.xml" 2> /dev/null
      "$go" check "$p" --format checkstyle > "$tmp/go.xml" 2> /dev/null
      checkstyle=same; cmp -s "$tmp/rs.xml" "$tmp/go.xml" || checkstyle=differs ;;
  esac
  echo "$(basename "$p") rust=$r go=$g text=$text json=$json checkstyle=$checkstyle"
done
