#!/usr/bin/env python3
"""Per-line ratchet for the conformance suites: fails when a report has an FP, FN or CRASH line that
the committed baseline does not have (a regression on one upstream test), and prints the lines that
disappeared (improvements; `--bless` writes the report as the new baseline).

Usage:
  scripts/ci/conformance_ratchet.py SUITE REPORT [--bless]

SUITE is the baseline name under crates/ktrs_resolve/tests/conformance_baseline/ (checkers, body,
stable); REPORT is the `KTRS_CONFORMANCE_OUT` file of that suite. A line is keyed by its kind,
factory and `path:offset` relative to the Kotlin checkout (the snippet after it is dropped); keys
are counted, as the suites score positions as multisets. A CRASH line (`CRASH path: reason`, one
per case that panicked, had a file with an internal error, or killed its child process) is keyed by
its kind and path only: the reason (panic message) may change without the case being fixed. A
KOTLINC-CRASH line is such a case on which released kotlinc stops with the same internal error
(`KOTLINC_INTERNAL_ERRORS` in crates/ktrs_conformance/src/shard.rs): the outcomes agree. A
VERDICT line (`VERDICT false-error|missed-error|unmarked-error path`, checker suite: ktrs's verdict on the whole
test, any error of any factory, differs from kotlinc's) is keyed by kind and path.
"""

import collections
import os
import re
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(__file__), "../.."))
BASELINES = os.path.join(ROOT, "crates/ktrs_resolve/tests/conformance_baseline")
LINE = re.compile(r"^(FP|FN) (\S+) (\S+)")
CRASH = re.compile(r"^(CRASH|KOTLINC-CRASH) (\S+): ")
VERDICT = re.compile(r"^VERDICT (false-error|missed-error|unmarked-error) (\S+)$")
# Test paths start at the upstream `compiler/testData/` directory wherever the checkout lives.
UPSTREAM = re.compile(r"^.*?(?=compiler/testData/)")


def keys(lines):
    counts = collections.Counter()
    for line in lines:
        m = CRASH.match(line)
        if m:
            counts[f"{m.group(1)} {UPSTREAM.sub('', m.group(2), count=1)}"] += 1
            continue
        m = VERDICT.match(line.rstrip("\n"))
        if m:
            counts[f"VERDICT {m.group(1)} {UPSTREAM.sub('', m.group(2), count=1)}"] += 1
            continue
        m = LINE.match(line)
        if not m:
            continue
        kind, factory, location = m.groups()
        counts[f"{kind} {factory} {UPSTREAM.sub('', location, count=1)}"] += 1
    return counts


def read_baseline(path):
    counts = collections.Counter()
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            key, _, n = line.rpartition(" x")
            if not key or not n.isdigit():
                raise SystemExit(f"{path}: malformed line: {line}")
            counts[key] = int(n)
    return counts


def write_baseline(path, counts):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write("# FP/FN/CRASH lines of the conformance suite (scripts/ci/conformance_ratchet.py); `key xCOUNT`.\n")
        for key in sorted(counts):
            f.write(f"{key} x{counts[key]}\n")


def main():
    args = [a for a in sys.argv[1:] if a != "--bless"]
    bless = "--bless" in sys.argv[1:]
    if len(args) != 2:
        raise SystemExit(__doc__)
    suite, report = args
    with open(report) as f:
        current = keys(f)
    if not current:
        raise SystemExit(f"{report}: no FP/FN/CRASH lines; not a conformance report?")
    path = os.path.join(BASELINES, f"{suite}.txt")
    if bless:
        write_baseline(path, current)
        print(f"{suite}: wrote {sum(current.values())} lines to {os.path.relpath(path, ROOT)}")
        return
    if not os.path.exists(path):
        raise SystemExit(f"{path} does not exist; run with --bless first")
    baseline = read_baseline(path)
    new = current - baseline
    gone = baseline - current
    for key in sorted(gone):
        print(f"gone ({gone[key]}): {key}")
    for key in sorted(new):
        print(f"NEW ({new[key]}): {key}")
    fp = lambda c: sum(n for k, n in c.items() if k.startswith("FP "))
    fn = lambda c: sum(n for k, n in c.items() if k.startswith("FN "))
    crash = lambda c: sum(n for k, n in c.items() if k.startswith("CRASH "))
    kotlinc_crash = lambda c: sum(n for k, n in c.items() if k.startswith("KOTLINC-CRASH "))
    false_error = lambda c: sum(n for k, n in c.items() if k.startswith("VERDICT false-error "))
    missed_error = lambda c: sum(n for k, n in c.items() if k.startswith("VERDICT missed-error "))
    unmarked_error = lambda c: sum(n for k, n in c.items() if k.startswith("VERDICT unmarked-error "))
    verdicts = ""
    if false_error(baseline) + false_error(current) + missed_error(baseline) + missed_error(current):
        verdicts = (f", false-error tests {false_error(baseline)} -> {false_error(current)}, "
                    f"missed-error tests {missed_error(baseline)} -> {missed_error(current)}, "
                    f"unmarked-error tests {unmarked_error(baseline)} -> {unmarked_error(current)}")
    print(f"{suite}: FP {fp(baseline)} -> {fp(current)}, FN {fn(baseline)} -> {fn(current)}, "
          f"CRASH {crash(baseline)} -> {crash(current)}, "
          f"KOTLINC-CRASH {kotlinc_crash(baseline)} -> {kotlinc_crash(current)}{verdicts}; "
          f"{sum(new.values())} new, {sum(gone.values())} gone")
    if new:
        print(f"{suite}: regressions; fix them, or bless a deliberate trade with --bless", file=sys.stderr)
        sys.exit(1)
    if gone:
        print(f"{suite}: improvements not yet in the baseline: rerun with --bless to lock them in")


if __name__ == "__main__":
    main()
