"""Diffs the project's own detekt findings with kestrel's lint findings of one public-corpus run
(see run.sh, step `detekt`).

usage: python3 -I lint_diff.py <out-dir> <project-dir>

Reads the checkstyle-format reports of every detekt task of the model at the locations run.sh's
init script recorded (<out-dir>/detekt-reports.tsv), detekt.log (a task without a report must be
NO-SOURCE or SKIPPED there), detekt.rc and kestrel.out of <out-dir>. A finding is
`<file>:<line>:<col> <rule>`; findings of several tasks on one file count once, as in kestrel's
output. Prints the counts per rule; the last line is
`LINT: detekt <n> kestrel <n> matched <n> extra <n> missed <n>`, or `LINT: untrustworthy run` when a
detekt task wrote no report.
"""
import collections
import json
import os
import re
import sys
import xml.etree.ElementTree as ET

KESTREL = re.compile(r"^(/.*?):(\d+):(\d+): .*\[([\w-]+):(\w+)\]$")


def main():
    out, project = sys.argv[1], sys.argv[2]
    model = json.load(open(os.path.join(project, "build/kestrel/model.json")))
    locations = {}
    with open(os.path.join(out, "detekt-reports.tsv")) as f:
        for line in f:
            task, _, report = line.rstrip("\n").partition("\t")
            locations[task] = report
    log = open(os.path.join(out, "detekt.log"), encoding="utf-8", errors="replace").read()
    detekt, missing = set(), []
    for t in model.get("detekt", []):
        task = t["project"].rstrip(":") + ":" + t["task"]
        report = locations.get(task)
        if report is None or not os.path.exists(report):
            if not re.search(r"^> Task " + re.escape(task) + r" (NO-SOURCE|SKIPPED)$", log, re.M):
                missing.append(task)
            continue
        for f in ET.parse(report).getroot().iter("file"):
            path = f.get("name")
            if not os.path.isabs(path):
                path = os.path.join(project, path)
            for e in f.iter("error"):
                rule = e.get("source").split(".")[-1]
                detekt.add((os.path.relpath(os.path.normpath(path), project), int(e.get("line")), int(e.get("column")), rule))
    kestrel = set()
    with open(os.path.join(out, "kestrel.out"), encoding="utf-8", errors="replace") as f:
        for line in f:
            m = KESTREL.match(line.rstrip("\n"))
            if m:
                kestrel.add((os.path.relpath(os.path.normpath(m.group(1)), project), int(m.group(2)), int(m.group(3)), m.group(5)))
    by = collections.defaultdict(lambda: [0, 0, 0])
    for k in detekt & kestrel:
        by[k[3]][0] += 1
    for k in kestrel - detekt:
        by[k[3]][1] += 1
    for k in detekt - kestrel:
        by[k[3]][2] += 1
    rc = open(os.path.join(out, "detekt.rc")).read().strip()
    print(f"detekt tasks: {len(model.get('detekt', []))}, {rc}")
    print(f"{'rule':40} {'matched':>7} {'extra':>7} {'missed':>7}")
    for rule, (a, b, c) in sorted(by.items(), key=lambda kv: (-(kv[1][1] + kv[1][2]), kv[0])):
        print(f"{rule:40} {a:7} {b:7} {c:7}")
    if os.environ.get("SHOW"):
        for k in sorted(kestrel - detekt):
            if k[3] == os.environ["SHOW"]:
                print("extra", *k)
        for k in sorted(detekt - kestrel):
            if k[3] == os.environ["SHOW"]:
                print("missed", *k)
    if missing:
        print("no detekt report: " + ", ".join(missing))
        print("LINT: untrustworthy run")
        return
    print(f"LINT: detekt {len(detekt)} kestrel {len(kestrel)} matched {len(detekt & kestrel)} extra {len(kestrel - detekt)} missed {len(detekt - kestrel)}")


if __name__ == "__main__":
    main()
