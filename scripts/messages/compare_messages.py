#!/usr/bin/env python3
"""Compares the messages of ktrs (ktrs.txt) and kotlinc (kotlinc.txt) of the case directories
written by scripts/messages/compare_conformance.sh: every ktrs diagnostic at the position and
severity of a kotlinc diagnostic is compared. Prints totals and per-factory counts; with
--mismatches, every differing message."""
import collections
import re
import sys
from pathlib import Path

HEADER = re.compile(r'^([we]): file://(.+?):(\d+):(\d+) (.*)$')


def kotlinc_messages(text):
    """(severity, file, line, col) -> [message]; continuation lines belong to the message."""
    out = collections.defaultdict(list)
    current = None
    for line in text.split('\n'):
        m = HEADER.match(line)
        if m:
            current = [m[5]]
            out[(m[1], Path(m[2]).name, int(m[3]), int(m[4]))].append(current)
        elif current is not None and not re.match(r'^(i|v|info|warning|error|exception): ', line):
            current.append(line)
        else:
            current = None
    return {k: ['\n'.join(x).rstrip('\n') for x in v] for k, v in out.items()}


def renderer_counts():
    """factory -> number of parameters of its message (crates/ktrs_resolve/src/checkers/message_table.rs)."""
    table = Path(__file__).resolve().parents[2] / 'crates/ktrs_resolve/src/checkers/message_table.rs'
    counts = {}
    for line in table.read_text().split('\n'):
        m = re.match(r'    \("([A-Z0-9_]+)", ".*", &\[(.*)\]\),$', line)
        if m:
            counts[m[1]] = len([x for x in m[2].split(',') if x.strip()])
    return counts


def main():
    root = Path(sys.argv[1])
    counts = renderer_counts()
    wrong_arity = collections.Counter()
    show = '--mismatches' in sys.argv
    compared = identical = 0
    per = collections.defaultdict(lambda: [0, 0])
    mismatches = []
    for case in sorted(p for p in root.iterdir() if (p / 'kotlinc.txt').exists() and (p / 'ktrs.txt').exists()):
        expected = kotlinc_messages((case / 'kotlinc.txt').read_text(errors='replace'))
        for line in (case / 'ktrs.txt').read_text(errors='replace').split('\n'):
            if not line:
                continue
            body, factory, nargs = line.rsplit('\t', 2)
            if factory in counts and counts[factory] != int(nargs):
                wrong_arity[(factory, int(nargs), counts[factory])] += 1
            m = HEADER.match(body)
            key = (m[1], Path(m[2]).name, int(m[3]), int(m[4]))
            message = m[5].replace('\\n', '\n')
            candidates = expected.get(key)
            if not candidates:
                continue
            compared += 1
            per[factory][0] += 1
            if message in candidates:
                identical += 1
                per[factory][1] += 1
                candidates.remove(message)
            else:
                mismatches.append(f'{case.name}:{key[2]}:{key[3]} {factory}\n  ktrs:    {message!r}\n  kotlinc: {candidates!r}')
    print(f'compared {compared} identical {identical}')
    for f, (c, i) in sorted(per.items(), key=lambda x: x[1][1] - x[1][0]):
        if c != i:
            print(f'  {f}: {i}/{c}')
    for (f, n, want), c in sorted(wrong_arity.items()):
        print(f'  arguments: {f} has {n}, its message {want} ({c} diagnostics)')
    if show:
        print('\n'.join(mismatches))


main()
