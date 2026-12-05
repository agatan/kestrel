"""Toggles an edit in detekt-api's Rule.kt of the first copy under <root> (or <root> itself).
body: `findings.add(finding)` <-> `findings += finding` (re-checks detekt-api only).
sig:  `fun report(finding: Finding)` <-> `fun report(finding: Finding, probe: Int = 0)`
      (`report` is called by every rule: re-checks most sessions of that copy).
Two toggles restore the file. `edit.py <root> path` prints the file the edits change (callers
back it up and restore it on exit). Usage: edit.py <root> body|sig|path"""
import glob
import os
import sys

root, kind = sys.argv[1], sys.argv[2]
pairs = {
    'body': ('        findings.add(finding)\n', '        findings += finding\n'),
    'sig': ('    fun report(finding: Finding) {\n', '    fun report(finding: Finding, probe: Int = 0) {\n'),
}
rel = 'detekt-api/src/main/kotlin/dev/detekt/api/Rule.kt'
direct = os.path.join(root, rel)
files = [direct] if os.path.exists(direct) else sorted(glob.glob(os.path.join(root, 'c*', rel)))
if not files:
    raise SystemExit(f'{root}: no {rel}')
f = files[0]
if kind == 'path':
    print(f)
    raise SystemExit(0)
a, b = pairs[kind]
t = open(f).read()
if a in t:
    t = t.replace(a, b)
elif b in t:
    t = t.replace(b, a)
else:
    raise SystemExit(f'{f}: no edit site for {kind}')
open(f, 'w').write(t)
