#!/bin/sh
# Interleaved benchmark of `ktrs check` binaries on one workload: each round runs every binary
# once (A, B, A, B, ...), so load drift and warm file caches favor none. Run it under
# scripts/heavy.sh. Prints one line per measured run:
#   <label> <scenario> <wall s> <cpu s (user+sys)> <max RSS MB> rc=<exit> load=<1-min load>
# Scenarios:
#   cold       no cache
#   unchanged  cache of the same binary, nothing edited
#   body       body edit of detekt-api Rule.kt (2 measured runs per round: edit, revert)
#   sig        signature edit of Rule.kt.report (2 measured runs per round: edit, revert)
# The cache key includes the executable, so warm scenarios start each round with an unmeasured
# cold run of that binary. Fails on exit codes other than 0/1 (findings).
# KTRS_BENCH_STDERR=<file> keeps the stderr of the last measured run.
# KTRS_BENCH_WRAP=<command> runs each binary under that command (a profiler launcher such as a
# script around `xctrace record --launch --`); the times then include the wrapper.
# KTRS_CHECK_ARGS adds arguments to every `ktrs check` (e.g. --types-only for the type check
# alone); the Go ktrs keeps its cache in build/ktrs/go-cache.
# Usage: bench.sh <workload> <scenario> <rounds> <label>=<binary>... (summarize with stats.py)
set -u
w=$1; sc=$2; rounds=$3; shift 3
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

measure() { # label binary
  load=$(sysctl -n vm.loadavg | awk '{print $2}')
  /usr/bin/time -l ${KTRS_BENCH_WRAP:-} "$2" check "$w" ${KTRS_CHECK_ARGS:-} > "$tmp/out" 2> "$tmp/err"
  rc=$?
  # KTRS_BENCH_STDERR=<file> keeps the stderr of the last measured run (profiles, debug output).
  if [ -n "${KTRS_BENCH_STDERR:-}" ]; then cp "$tmp/err" "$KTRS_BENCH_STDERR"; fi
  if [ $rc -gt 1 ]; then
    echo "$1: exit $rc" >&2; tail -20 "$tmp/err" >&2; exit 1
  fi
  python3 -I - "$tmp/err" "$1" "$sc" "$rc" "$load" <<'EOF'
import re, sys
t = open(sys.argv[1]).read()
real = re.search(r'([\d.]+) real\s+([\d.]+) user\s+([\d.]+) sys', t)
rss = re.search(r'(\d+)\s+maximum resident set size', t)
cpu = float(real.group(2)) + float(real.group(3))
print(sys.argv[2], sys.argv[3], real.group(1), f'{cpu:.2f}', round(int(rss.group(1)) / 1e6),
      'rc=' + sys.argv[4], 'load=' + sys.argv[5], flush=True)
EOF
}

r=0
while [ $r -lt "$rounds" ]; do
  for lb in "$@"; do
    label=${lb%%=*}; bin=${lb#*=}
    rm -rf "$w/build/ktrs/cache" "$w/build/ktrs/go-cache"
    case $sc in
      cold) measure "$label" "$bin" ;;
      unchanged)
        "$bin" check "$w" ${KTRS_CHECK_ARGS:-} > /dev/null 2>&1
        measure "$label" "$bin" ;;
      body|sig)
        "$bin" check "$w" ${KTRS_CHECK_ARGS:-} > /dev/null 2>&1
        python3 -I "$here/edit.py" "$w" "$sc" || exit 1
        measure "$label" "$bin"
        python3 -I "$here/edit.py" "$w" "$sc" || exit 1
        measure "$label" "$bin" ;;
      *) echo "unknown scenario $sc" >&2; exit 2 ;;
    esac
  done
  r=$((r + 1))
done
