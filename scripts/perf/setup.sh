#!/bin/sh
# Builds the performance workloads under <perf-dir>: w8 (8 APFS clones of the detekt pilot under
# one generated model) and w8m (the same with deterministic mutations, many errors). The pilot
# needs build/kestrel/model.json (`./gradlew kestrelModel` there) and is never modified.
# Usage: scripts/perf/setup.sh <perf-dir> [pilot-dir]
set -eu
dir=$1
pilot=${2:-$HOME/repos/src/github.com/detekt/detekt-pilot}
here=$(cd "$(dirname "$0")" && pwd)
python3 -I "$here/make_multi.py" "$pilot" "$dir/w8" 8
if [ ! -d "$dir/w8m" ]; then
  python3 -I "$here/make_multi.py" "$pilot" "$dir/w8m" 8
  python3 -I "$here/mutate.py" "$dir/w8m"
fi
echo "w8: $(find "$dir/w8" -name '*.kt' | wc -l) .kt files"
