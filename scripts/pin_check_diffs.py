#!/usr/bin/env python3
"""Prints pin entries for go/internal/oracle/testdata/pinned_check_diffs.txt from KTRS_CHECKS_DIFF
files of the Go `checks` oracle tests: for each differing block, the lines only Go prints (`+`)
and only Rust prints (`-`). The deviation tag is given; review every entry before committing.
Usage: scripts/pin_check_diffs.py <deviation> <diff file>... >> pinned_check_diffs.txt"""
import collections, re, sys

def suffix(path):
    for anchor in ('third_party/kotlin/', 'crates/ktrs_resolve/tests/'):
        i = path.find(anchor)
        if i >= 0:
            return path[i + len(anchor):]
    sys.exit('no known root in ' + path)

def lines(block):
    return [l for l in block.split('\n') if l and not l.startswith('== ')]

tag, files = sys.argv[1], sys.argv[2:]
seen = set()
for f in files:
    text = open(f).read()
    for chunk in text.split('##### ')[1:]:
        path, rest = chunk.split('\n', 1)
        go, rust = rest.split('--- rust\n', 1)
        go = go.split('--- go\n', 1)[1]
        g, r = collections.Counter(lines(go)), collections.Counter(lines(rust))
        entry = ['=== %s %s' % (tag, suffix(path))]
        entry += ['+' + l for l in sorted((g - r).elements())]
        entry += ['-' + l for l in sorted((r - g).elements())]
        key = '\n'.join(entry)
        if key not in seen:
            seen.add(key)
            print(key)
