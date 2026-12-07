#!/bin/sh
# Time Profiler trace (xctrace) of one `kestrel check` of a workload; exports the time-profile table
# to <out>.xml for xsum.py. Run it under scripts/heavy.sh; profile runs are not benchmark runs.
# Usage: profile.sh <binary> <workload> <out-prefix> [cold|unchanged|body]
set -eu
bin=$1; w=$2; out=$3; sc=${4:-cold}
here=$(cd "$(dirname "$0")" && pwd)
rm -rf "$w/build/kestrel/go-cache" "$out.trace"
case $sc in
  cold) ;;
  unchanged) "$bin" check "$w" > /dev/null 2>&1 || true ;;
  body) "$bin" check "$w" > /dev/null 2>&1 || true; python3 -I "$here/edit.py" "$w" body ;;
  *) echo "unknown scenario $sc" >&2; exit 2 ;;
esac
status=0
xctrace record --time-limit 120s --template 'Time Profiler' --output "$out.trace" --launch -- \
  "$bin" check "$w" > "$out.log" 2>&1 || status=$?
if [ "$sc" = body ]; then python3 -I "$here/edit.py" "$w" body; fi
grep -q 'Output file saved' "$out.log" || { echo "xctrace failed (exit $status), see $out.log" >&2; exit 1; }
xctrace export --input "$out.trace" \
  --xpath '/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]' > "$out.xml"
ls -la "$out.xml"
