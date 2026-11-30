#!/usr/bin/env python3
"""Prints the Go PortedFactories list: the factories reported only by ported Rust checker files
(a factory also reported by an unported file is not compared by the checks oracle yet).
Usage: go_ported_checker_factories.py <crates/ktrs_resolve/src/checkers> <ported_rust_files.txt>"""
import os, re, sys
root, listfile = sys.argv[1], sys.argv[2]
table = set(re.findall(r'name: "([A-Z0-9_]+)"', open(os.path.join(root, 'factory_table.rs')).read()))
skip = {'factory_table.rs', 'message_table.rs', 'non_suppressible.rs', 'tests.rs', 'messages.rs', 'factory.rs', 'mod.rs'}
ported = {l.partition('#')[0].strip() for l in open(listfile)} - {''}
by_file = {}
for dp, _, fs in os.walk(root):
    for f in fs:
        if not f.endswith('.rs') or f in skip: continue
        rel = os.path.relpath(os.path.join(dp, f), root)
        names = set()
        for lit in re.findall(r'"([A-Z][A-Z0-9_]+)"', open(os.path.join(dp, f)).read()):
            if lit in table: names.add(lit)
            for suf in ('_ERROR', '_WARNING'):
                if lit + suf in table: names.add(lit + suf)
        by_file[rel] = names
reported_by_unported = set().union(*(n for f, n in by_file.items() if f not in ported))
out = sorted(set().union(*(by_file[f] for f in ported if f in by_file)) - reported_by_unported)
missing = [f for f in ported if f not in by_file]
if missing: sys.exit('unknown files: %s' % missing)
for n in out: print(n)
