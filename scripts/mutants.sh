#!/bin/sh
# Mutation measure of C2 (docs/STATUS.md): mutates the valid cases of the everyday corpus
# (scripts/mutants.py), lets released kotlinc decide which mutants are rejected and with which
# diagnostics, and reports what ktrs does with them (the report of tests/everyday_corpus.rs:
# per-operator recall, missed factories ranked by mutants, false alarms on accepted mutants).
#   scripts/mutants.sh [out dir]        # default: target/mutants; report in <out>/report.txt
# Nothing under <out> is committed.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$root/target/mutants}
version=2.4.21
python3 "$root/scripts/mutants.py" generate "$out"
ls "$out" | EVERYDAY_ROOT="$out" EVERYDAY_CLASSIFY=1 xargs -P 4 -I{} "$root/scripts/everyday_expectations.sh" "$version" "{}/"
python3 "$root/scripts/mutants.py" classify "$out"
cd "$root"
KTRS_EVERYDAY_DIR="$out" KTRS_EVERYDAY_OUT="$out/report.txt" scripts/heavy.sh cargo test --profile iter -p ktrs_resolve --test everyday_corpus
sed -n '1,/^missed error factories/p' "$out/report.txt"
