"""Diffs kotlinc's and kestrel's diagnostics of one public-corpus run (see run.sh).

usage: python3 -I diff.py <out-dir> <project-dir>

Reads <out-dir>/kotlinc.log, kotlinc.tasks, kotlinc.rc, kestrel.out, kestrel.err, kestrel.rc and the
project's build/kestrel/model.json. A diagnostic is `<severity> <file>:<line>:<col> <first line of
the message>`; both sides are compared as multisets. The last line is `RESULT: identical` only
when the diagnostics are equal and both runs are trustworthy (every compile task ran, kestrel
checked every session); `RESULT: same diagnostics, other messages` when only message texts
differ at the same positions.
"""
import collections
import json
import os
import re
import sys

DIAG = re.compile(r"^([ew]): file://(.+?):(\d+):(\d+) (.*)$")
GLOBAL = re.compile(r"^([ew]): (?!file://)(.*)$")
TASK = re.compile(r"^> Task (\S+)(?: (\S.*))?$")


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read().splitlines()


def diagnostics(lines, project):
    found = collections.Counter()
    other = []
    for line in lines:
        m = DIAG.match(line)
        if m:
            sev, path, ln, col, msg = m.groups()
            found[(os.path.relpath(path, project), int(ln), int(col), sev, msg.rstrip())] += 1
        elif GLOBAL.match(line):
            other.append(line)
    return found, other


def fmt(d):
    path, ln, col, sev, msg = d
    return f"{sev}: {path}:{ln}:{col} {msg}"


def main():
    out, project = sys.argv[1], sys.argv[2]
    problems = []
    model = json.load(open(os.path.join(project, "build/kestrel/model.json")))
    comps = model["compilations"]
    stdlibs = sorted({m.group(1) for c in comps for lib in c.get("libraries", [])
                      for m in [re.search(r"/kotlin-stdlib-(\d[^/]*?)\.jar$", lib)] if m})
    files = sum(len([s for s in c.get("sources", []) if s.endswith(".kt")]) for c in comps)
    for c in comps:
        if "error" in c:
            problems.append(f"model: {c['project']}:{c['task']} not exported: {c['error'][:160]}")
    print(f"project: {project}")
    print(f"model: {len(comps)} compilations, {files} Kotlin source files, kotlin-stdlib {', '.join(stdlibs) or '?'}")

    klog = read(os.path.join(out, "kotlinc.log"))
    krc = read(os.path.join(out, "kotlinc.rc"))[0]
    tasks = read(os.path.join(out, "kotlinc.tasks"))
    outcome = {}
    for line in klog:
        m = TASK.match(line)
        if m:
            outcome[m.group(1)] = m.group(2) or "EXECUTED"
    kotlinc, kotlinc_other = diagnostics(klog, project)
    not_run = [t for t in tasks if t not in outcome]
    by_outcome = collections.Counter(outcome.get(t, "NOT RUN") for t in tasks)
    print(f"kotlinc: {krc}; {len(tasks)} tasks: " + ", ".join(f"{k} {v}" for k, v in sorted(by_outcome.items())))
    if not_run:
        problems.append(f"kotlinc: tasks not run: {' '.join(not_run)}")
    up_to_date = [t for t in tasks if outcome.get(t) in ("UP-TO-DATE", "FROM-CACHE")]
    if up_to_date:
        problems.append(f"kotlinc: tasks not executed (--rerun-tasks ignored?): {' '.join(up_to_date)}")
    failed = [t for t in tasks if outcome.get(t) == "FAILED"]
    if (krc != "exit 0" or failed) and not any(d[3] == "e" for d in kotlinc):
        problems.append(f"kotlinc: build failed without a Kotlin error (failed tasks: {' '.join(failed) or 'none'}), see {out}/kotlinc.log")

    kestrel, kestrel_other = diagnostics(read(os.path.join(out, "kestrel.out")), project)
    trc = read(os.path.join(out, "kestrel.rc"))[0]
    err = read(os.path.join(out, "kestrel.err"))
    summary = [l for l in err if re.match(r"^\d+ sessions|^\d+ diagnostics|^\d+ detekt tasks", l)]
    print(f"kestrel: {trc}; " + "; ".join(summary))
    # Exit 2 also comes from the lint setup (e.g. no detekt tasks with a classpath); the type
    # check is trustworthy when its summary is there, every session was checked and no file failed.
    for l in err:
        if l.startswith("error"):
            print(f"kestrel stderr: {l[:240]}")
        if re.search(r"panicked|not checked|[1-9]\d* files failed|[1-9]\d* diagnostics in incomplete", l):
            problems.append(f"kestrel: {l}")
    if not any(re.match(r"^\d+ diagnostics", l) for l in err):
        problems.append(f"kestrel: {trc} without a diagnostics summary, see {out}/kestrel.err")

    both = kotlinc & kestrel
    only_kotlinc = kotlinc - kestrel
    only_kestrel = kestrel - kotlinc
    # The same position and severity with another text: a message difference (e.g. a project on
    # an older kotlinc than the 2.4.21 whose texts kestrel prints), not a missed or false diagnostic.
    message_diffs = []
    for key in sorted({d[:4] for d in only_kotlinc} & {d[:4] for d in only_kestrel}):
        k = sorted(d for d in only_kotlinc.elements() if d[:4] == key)
        t = sorted(d for d in only_kestrel.elements() if d[:4] == key)
        for a, b in zip(k, t):
            message_diffs.append((a, b))
            only_kotlinc[a] -= 1
            only_kestrel[b] -= 1
    only_kotlinc += collections.Counter()
    only_kestrel += collections.Counter()

    def count(c, sev):
        return sum(n for d, n in c.items() if d[3] == sev)

    for name, c in (("kotlinc", kotlinc), ("kestrel", kestrel), ("identical", both),
                    ("only kotlinc (missed)", only_kotlinc), ("only kestrel (false alarms)", only_kestrel)):
        print(f"{name}: {count(c, 'e')} errors, {count(c, 'w')} warnings")
    print(f"same position, other message: {len(message_diffs)}")
    for title, c in (("only kotlinc", only_kotlinc), ("only kestrel", only_kestrel)):
        if c:
            print(f"--- {title}")
            for d in sorted(c):
                print(("" if c[d] == 1 else f"{c[d]}x ") + fmt(d))
    if message_diffs:
        print("--- same position, other message (kotlinc, then kestrel)")
        for a, b in message_diffs:
            print(fmt(a))
            print("   kestrel: " + b[4])
    for title, lines in (("kotlinc without position", kotlinc_other), ("kestrel without position", kestrel_other)):
        if lines:
            print(f"--- {title} (not compared)")
            for l in sorted(set(lines)):
                print(l)
    for p in problems:
        print(f"PROBLEM: {p}")
    if problems:
        print("RESULT: untrustworthy run")
    elif only_kotlinc or only_kestrel:
        print("RESULT: different")
    elif message_diffs:
        print("RESULT: same diagnostics, other messages")
    else:
        print("RESULT: identical")


main()
