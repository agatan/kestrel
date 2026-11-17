"""Deterministic mutations of the Kotlin main sources under <root>/c*/: in every 7th file one
edit (rotating operator), so the check reports errors from many sessions and type sources.
Usage: mutate.py <root>"""
import os
import re
import sys

root = sys.argv[1]
ops = [
    (re.compile(r'\blistOf\('), 'listOff('),
    (re.compile(r'^import [^\n]+\n', re.M), ''),
    (re.compile(r': String\b'), ': Int'),
    (re.compile(r'\.size\b'), '.sizee'),
    (re.compile(r'\breturn null\b'), 'return 1'),
    (re.compile(r'\.let \{'), '.lett {'),
    (re.compile(r'\bval (\w+) = '), r'val \1: Boolean = '),
    (re.compile(r'\.isEmpty\(\)'), '.isEmpty(1)'),
]
files = []
for d, _, fs in os.walk(root):
    if '/build/' in d + '/' or '/src/main/' not in d + '/':
        continue
    files += [os.path.join(d, f) for f in fs if f.endswith('.kt')]
files.sort()
n = 0
for i, f in enumerate(files):
    if i % 7:
        continue
    t = open(f).read()
    for k in range(len(ops)):
        pat, rep = ops[(i // 7 + k) % len(ops)]
        u = pat.sub(rep, t, count=1)
        if u != t:
            open(f, 'w').write(u)
            n += 1
            break
print(n, 'files mutated of', len(files))
