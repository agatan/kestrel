#!/usr/bin/env python3
"""List the `VERDICT missed-error` tests of a checker conformance report with the error factories
kotlinc expects in each (from the test's `<!FACTORY!>` markup and the factory table's severities).

Usage:
  scripts/verdict_misses.py [REPORT] [--by-factory] [--factory F] [--no-markup]

REPORT defaults to the committed baseline. Default output: one line per test,
`<path>\t<error factories>`. `--by-factory` ranks factories by tests (second column: tests where
it is the only expected error factory). `--no-markup` lists the tests marked
`RUN_PIPELINE_TILL: FRONTEND` whose markup has no error at all: kotlinc's frontend accepts them
(nearly all use the CHECK_TYPE helper), so they are not missed errors.
"""

import argparse
import collections
import os
import re
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(__file__), ".."))
KOTLIN = os.environ.get("KOTLIN_REPO", os.path.join(ROOT, "third_party/kotlin"))
BASELINE = os.path.join(ROOT, "crates/ktrs_resolve/tests/conformance_baseline/checkers.txt")
TABLE = os.path.join(ROOT, "crates/ktrs_resolve/src/checkers/factory_table.rs")


def error_factories():
    errors = set()
    with open(TABLE, encoding="utf-8") as f:
        for line in f:
            m = re.search(r'name: "(\w+)", severity: (\w+)', line)
            if m and m.group(2) == "Error":
                errors.add(m.group(1))
    if not errors:
        sys.exit(f"no error factories read from {TABLE}")
    return errors


def expected_errors(test, errors):
    with open(os.path.join(KOTLIN, test), encoding="utf-8") as f:
        text = f.read()
    found = set()
    for m in re.finditer(r"<!([^!]+?)!>", text):
        for name in m.group(1).split(","):
            name = re.sub(r"[({].*", "", name.strip())
            if name in errors:
                found.add(name)
    return sorted(found)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("report", nargs="?", default=BASELINE)
    parser.add_argument("--by-factory", action="store_true")
    parser.add_argument("--factory")
    parser.add_argument("--no-markup", action="store_true")
    args = parser.parse_args()

    errors = error_factories()
    with open(args.report, encoding="utf-8") as f:
        tests = [line.split()[2] for line in f if line.startswith("VERDICT missed-error ")]
    rows = [(t, expected_errors(t, errors)) for t in tests]

    if args.no_markup:
        for test, found in rows:
            if not found:
                print(test)
        return
    rows = [(t, found) for t, found in rows if found]
    if args.factory:
        rows = [(t, found) for t, found in rows if args.factory in found]
    if args.by_factory:
        total = collections.Counter()
        alone = collections.Counter()
        for _, found in rows:
            total.update(found)
            if len(found) == 1:
                alone[found[0]] += 1
        for name, count in total.most_common():
            print(f"{count:4} {alone[name]:4} {name}")
        return
    for test, found in rows:
        print(f"{test}\t{','.join(found)}")


if __name__ == "__main__":
    main()
