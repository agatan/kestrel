#!/usr/bin/env python3
"""Bucket the FP/FN lines of a conformance report (`KESTREL_CONFORMANCE_OUT`) by factory, test
directory and test class, where the class says whether a test exercises stable Kotlin 2.4
behaviour or an experimental / non-default configuration.

Usage:
  scripts/conformance_triage.py REPORT [--top N] [--class stable] [--factory F] [--valid]
      [--lines FP|FN|all]
  scripts/conformance_triage.py --diff OLD NEW [--class stable]
  scripts/conformance_triage.py REPORT --verdicts [--class stable]

Classes (first match wins):
  optin:<Feature>   a `LANGUAGE: +F` or `LANGUAGE_FEATURE_TOGGLED: F` directive for a feature
                    that is not stable in 2.4
                    (`sinceVersion` null or later than 2.4)
  optout:<Feature>  a `LANGUAGE: -F` directive for a feature stable by 2.4 (legacy behaviour)
  optinApi:<Ann>    the test opts into an experimental API that gates a language feature
                    (ExperimentalExtendedContracts: holdsIn, impliesReturn, ...)
  dir:<name>        a directory of an experimental or non-JVM area (collection literals,
                    context-sensitive resolution, PCLA, multiplatform, native, ...)
  latestLV          the test has a `.latestLV.kt` variant: its expectations depend on the
                    features enabled only in latest-language-version tests
  extraCheckers     WITH_EXTRA_CHECKERS / WITH_EXPERIMENTAL_CHECKERS (`-Wextra`)
  stable            everything else
`--diff` compares two reports per factory and per class (lines that appeared / disappeared).
`--verdicts` counts the `VERDICT false-error|missed-error` lines (checker suite) per class and
lists the tests of the selected class.
"""

import argparse
import collections
import os
import re
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(__file__), ".."))
KOTLIN = os.environ.get("KOTLIN_REPO", os.path.join(ROOT, "third_party/kotlin"))
DIAG = os.path.join(KOTLIN, "compiler/testData/diagnostics")
FEATURES = os.path.join(
    os.path.expanduser("~/repos/src/github.com/JetBrains/kotlin"),
    "core/language.version-settings/src/org/jetbrains/kotlin/config/LanguageVersionSettings.kt",
)
STABLE_VERSION = (2, 4)

EXPERIMENTAL_DIRS = [
    "collectionLiterals",
    "contextSensitiveResolutionUsingExpectedType",
    "pcla",
    "builderInference",
    "multiplatform",
    "native",
    "wasm",
    "js",
    "companionBlocks",
    "unnamedLocalVariables",
    "fullValueClasses",
    "nameBasedDestructuring",
    "richErrors",
    "headerMode",
]

RECORD = re.compile(r"^(FP|FN) (\S+) (\S+?):(\d+) `")
VERDICT = re.compile(r"^VERDICT (false-error|missed-error|unmarked-error) (\S+)$")


def feature_versions():
    """Feature name -> sinceVersion tuple, or None when the feature has no version."""
    path = os.environ.get("KESTREL_LANGUAGE_FEATURES", FEATURES)
    for candidate in [path, os.path.join(KOTLIN, os.path.relpath(FEATURES, os.path.expanduser(
            "~/repos/src/github.com/JetBrains/kotlin")))]:
        if os.path.exists(candidate):
            text = open(candidate, encoding="utf-8").read()
            break
    else:
        sys.exit(f"LanguageVersionSettings.kt not found (set KESTREL_LANGUAGE_FEATURES): {path}")
    start = text.index("enum class LanguageFeature(")
    end = text.index("enum class LanguageVersion(", start)
    out = {}
    for m in re.finditer(r"^    ([A-Z][A-Za-z0-9_]*)\((.*)$", text[start:end], re.M):
        first = m.group(2).split(",")[0].strip().removeprefix("sinceVersion = ")
        v = re.match(r"KOTLIN_(\d+)_(\d+)", first)
        out[m.group(1)] = (int(v.group(1)), int(v.group(2))) if v else None
    return out


def parse_report(path):
    """[(kind, factory, test path relative to testData/diagnostics, offset, snippet)]."""
    records = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            m = RECORD.match(line)
            if m:
                kind, factory, test, offset = m.groups()
                rel = os.path.relpath(os.path.normpath(test), DIAG)
                snippet = line[m.end():].rstrip("\n").rstrip("`")
                records.append([kind, factory, rel, int(offset), snippet])
            elif records and not re.match(r"^CRASH ", line):
                records[-1][4] += "\\n" + line.rstrip("\n").rstrip("`")
    return records


class Classifier:
    def __init__(self):
        self.versions = feature_versions()
        self.cache = {}

    def is_valid(self, rel):
        """kotlinc accepts the test (`RUN_PIPELINE_TILL: BACKEND`): its FP are false errors."""
        with open(os.path.join(DIAG, rel), encoding="utf-8") as f:
            return re.search(r"^// ?RUN_PIPELINE_TILL: BACKEND", f.read(), re.M) is not None

    def classify(self, rel):
        if rel in self.cache:
            return self.cache[rel]
        self.cache[rel] = c = self._classify(rel)
        return c

    def _classify(self, rel):
        path = os.path.join(DIAG, rel)
        try:
            text = open(path, encoding="utf-8").read()
        except OSError as e:
            sys.exit(f"{path}: {e}")
        # `LANGUAGE_FEATURE_TOGGLED: F` runs the base file with `F` enabled.
        toggled = ["+" + f.strip() for f in re.findall(r"^// ?LANGUAGE_FEATURE_TOGGLED:(.*)$", text, re.M)]
        for directive in re.findall(r"^// ?LANGUAGE:(.*)$", text, re.M) + toggled:
            for token in re.split(r"[\s,]+", directive.strip()):
                if len(token) < 2 or token[0] not in "+-":
                    continue
                name = token[1:]
                since = self.versions.get(name)
                stable = since is not None and since <= STABLE_VERSION
                if token[0] == "+" and not stable:
                    return f"optin:{name}"
                if token[0] == "-" and stable:
                    return f"optout:{name}"
        if "ExperimentalExtendedContracts" in text:
            return "optinApi:ExperimentalExtendedContracts"
        parts = rel.split(os.sep)
        for d in EXPERIMENTAL_DIRS:
            if d in parts[:-1]:
                return f"dir:{d}"
        if rel.endswith(".latestLV.kt"):
            return "latestLV"
        if re.search(r"^// ?WITH_(EXTRA|EXPERIMENTAL)_CHECKERS", text, re.M):
            return "extraCheckers"
        return "stable"


def group(c):
    return c.split(":")[0] if c.startswith(("optin", "optout", "dir", "optinApi")) else c


def directory(rel, depth=2):
    parts = rel.split(os.sep)[:-1]
    return "/".join(parts[:depth]) or "."


def table(title, counter_fp, counter_fn, top):
    keys = sorted(set(counter_fp) | set(counter_fn), key=lambda k: -(counter_fp[k] + counter_fn[k]))
    print(f"\n## {title}\n")
    print(f"| {'key':<60} | {'FP':>5} | {'FN':>5} |")
    print(f"|{'-' * 62}|{'-' * 7}|{'-' * 7}|")
    for k in keys[:top]:
        print(f"| {k:<60} | {counter_fp[k]:>5} | {counter_fn[k]:>5} |")
    if len(keys) > top:
        rest_fp = sum(counter_fp[k] for k in keys[top:])
        rest_fn = sum(counter_fn[k] for k in keys[top:])
        print(f"| {'(' + str(len(keys) - top) + ' more)':<60} | {rest_fp:>5} | {rest_fn:>5} |")


def report(args):
    cls = Classifier()
    records = parse_report(args.report)
    fp_cls, fn_cls = collections.Counter(), collections.Counter()
    tests_cls = collections.defaultdict(set)
    sel = []
    for r in records:
        c = cls.classify(r[2])
        (fp_cls if r[0] == "FP" else fn_cls)[group(c)] += 1
        tests_cls[group(c)].add(r[2])
        if args.cls and group(c) != args.cls and c != args.cls:
            continue
        if args.factory and r[1] != args.factory:
            continue
        if args.valid and not cls.is_valid(r[2]):
            continue
        sel.append((r, c))
    print(f"# Triage of {args.report}: {sum(fp_cls.values())} FP, {sum(fn_cls.values())} FN")
    print(f"\n## By class (tests = tests with at least one FP/FN line)\n")
    print(f"| {'class':<14} | {'FP':>5} | {'FN':>5} | {'tests':>5} |")
    print(f"|{'-' * 16}|{'-' * 7}|{'-' * 7}|{'-' * 7}|")
    for k in sorted(tests_cls, key=lambda k: -(fp_cls[k] + fn_cls[k])):
        print(f"| {k:<14} | {fp_cls[k]:>5} | {fn_cls[k]:>5} | {len(tests_cls[k]):>5} |")
    detail_fp, detail_fn = collections.Counter(), collections.Counter()
    for r, c in records_by_cls(records, cls):
        if c.startswith(("optin", "optout", "dir", "optinApi")):
            (detail_fp if r[0] == "FP" else detail_fn)[c] += 1
    table("Experimental / non-default classes in detail", detail_fp, detail_fn, args.top)
    scope = f" ({args.cls or 'all classes'}{', ' + args.factory if args.factory else ''}{', valid code' if args.valid else ''})"
    by = lambda key: (collections.Counter(key(r, c) for r, c in sel if r[0] == "FP"),
                      collections.Counter(key(r, c) for r, c in sel if r[0] == "FN"))
    table("By factory" + scope, *by(lambda r, c: r[1]), args.top)
    table("By directory" + scope, *by(lambda r, c: directory(r[2], args.depth)), args.top)
    table("By test" + scope, *by(lambda r, c: r[2]), args.top)
    if args.lines:
        print()
        for r, c in sel:
            if args.lines == "all" or r[0] == args.lines:
                print(f"{r[0]} {r[1]} {r[2]}:{r[3]} `{r[4][:80]}`")


def verdicts(args):
    cls = Classifier()
    per = collections.defaultdict(lambda: collections.Counter())
    sel = []
    with open(args.report, encoding="utf-8") as f:
        for line in f:
            m = VERDICT.match(line.rstrip("\n"))
            if not m:
                continue
            kind, test = m.groups()
            rel = os.path.relpath(os.path.normpath(test), DIAG)
            c = cls.classify(rel)
            per[group(c)][kind] += 1
            if not args.cls or group(c) == args.cls or c == args.cls:
                sel.append((kind, rel, c))
    print(f"| {'class':<14} | {'false-error':>11} | {'missed-error':>12} |")
    print(f"|{'-' * 16}|{'-' * 13}|{'-' * 14}|")
    for k in sorted(per, key=lambda k: -sum(per[k].values())):
        print(f"| {k:<14} | {per[k]['false-error']:>11} | {per[k]['missed-error']:>12} |")
    print()
    for kind, rel, c in sorted(sel):
        print(f"{kind} {c} {rel}")


def records_by_cls(records, cls):
    return [(r, cls.classify(r[2])) for r in records]


def diff(args):
    cls = Classifier()
    old = collections.Counter(tuple(r[:4]) for r in parse_report(args.diff[0]))
    new = collections.Counter(tuple(r[:4]) for r in parse_report(args.diff[1]))
    gone, came = old - new, new - old
    per = collections.defaultdict(lambda: [0, 0, 0, 0])
    for (kind, factory, rel, _), n in gone.items():
        if args.cls and group(cls.classify(rel)) != args.cls:
            continue
        per[factory][0 if kind == "FP" else 2] += n
    for (kind, factory, rel, _), n in came.items():
        if args.cls and group(cls.classify(rel)) != args.cls:
            continue
        per[factory][1 if kind == "FP" else 3] += n
    print(f"| {'factory':<56} | {'FP-':>5} | {'FP+':>5} | {'FN-':>5} | {'FN+':>5} |")
    print(f"|{'-' * 58}|{'-' * 7}|{'-' * 7}|{'-' * 7}|{'-' * 7}|")
    for f in sorted(per, key=lambda f: -sum(per[f])):
        a = per[f]
        print(f"| {f:<56} | {a[0]:>5} | {a[1]:>5} | {a[2]:>5} | {a[3]:>5} |")
    t = [sum(a[i] for a in per.values()) for i in range(4)]
    print(f"| {'TOTAL':<56} | {t[0]:>5} | {t[1]:>5} | {t[2]:>5} | {t[3]:>5} |")
    if args.lines:
        for label, c in (("-", gone), ("+", came)):
            for (kind, factory, rel, off), _ in sorted(c.items()):
                if args.cls and group(cls.classify(rel)) != args.cls:
                    continue
                if args.lines == "all" or kind == args.lines:
                    print(f"{label}{kind} {factory} {rel}:{off}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("report", nargs="?")
    p.add_argument("--diff", nargs=2, metavar=("OLD", "NEW"))
    p.add_argument("--verdicts", action="store_true", help="count and list the VERDICT lines")
    p.add_argument("--class", dest="cls", help="restrict the tables to one class (e.g. stable)")
    p.add_argument("--factory")
    p.add_argument("--valid", action="store_true",
                   help="only tests kotlinc accepts (RUN_PIPELINE_TILL: BACKEND): their FP are false errors")
    p.add_argument("--top", type=int, default=30)
    p.add_argument("--depth", type=int, default=2, help="directory depth for the directory table")
    p.add_argument("--lines", choices=["FP", "FN", "all"], help="also print the selected lines")
    args = p.parse_args()
    if args.diff:
        diff(args)
    elif args.verdicts and args.report:
        verdicts(args)
    elif args.report:
        report(args)
    else:
        p.error("REPORT or --diff OLD NEW")


if __name__ == "__main__":
    main()
