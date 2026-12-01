#!/usr/bin/env python3
"""Prints pin entries for the pin files of go/internal/oracle/testdata from the diff files of the
Go oracle tests (KTRS_CHECKS_DIFF, KTRS_BODIES_DIFF, KTRS_SEMANTIC_DIFF, KTRS_JAVA_SYMBOL_DIFF,
KTRS_MEMBER_SCOPE_DIFF): for each differing block, the lines only Go prints (`+`)
and only Rust prints (`-`). The deviation tag is given; review every entry before committing.
Usage: scripts/pin_check_diffs.py <deviation> <diff file>... >> pinned_check_diffs.txt"""
import collections, re, sys

def suffix(path):
    for anchor in ('third_party/kotlin/', 'crates/ktrs_resolve/tests/'):
        i = path.find(anchor)
        if i >= 0:
            return path[i + len(anchor):]
    # Java symbol and member scope queries are keyed by the query itself (`class a/b/C`).
    if path.startswith(('class ', 'scope ')) or ' ' in path:
        return path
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
