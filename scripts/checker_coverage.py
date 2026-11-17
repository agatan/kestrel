#!/usr/bin/env python3
"""Checker port coverage: upstream FIR checkers (common + JVM registries) with the diagnostic
factories they report, how often the Kotlin test data expects each factory, and whether a
conformance runner scores it (a factory is scored once its checker is ported).

  scripts/checker_coverage.py [--all] [rows]

Prints unported checkers ranked by expected diagnostics (with --all, every checker).
Kotlin checkout: $KOTLIN_REPO or ~/repos/src/github.com/JetBrains/kotlin.
"""
import collections, os, re, sys

repo = os.environ.get('KOTLIN_REPO', os.path.expanduser('~/repos/src/github.com/JetBrains/kotlin'))
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
checkers = os.path.join(repo, 'compiler/fir/checkers')

def scored():
    out = set()
    for runner in ('header', 'body', 'checkers'):
        text = open(os.path.join(root, 'crates/ktrs_resolve/tests/conformance_%s.rs' % runner)).read()
        m = re.search(r'const FACTORIES: &\[&str\] = &\[(.*?)\];', text, re.S)
        out |= set(re.findall(r'"([A-Z_0-9]+)"', m.group(1)))
    return out

def expected():
    count = collections.Counter()
    data = os.path.join(repo, 'compiler/testData/diagnostics')
    for sub in ('tests', 'testsWithStdLib', 'testsWithJava17', 'testsWithJava21'):
        for d, _, files in os.walk(os.path.join(data, sub)):
            for f in files:
                if not f.endswith('.kt') or f.endswith(('.fir.kt', '.ll.kt', '.latestLV.kt', '.reversed.kt')):
                    continue
                path = os.path.join(d, f)
                fir = path[:-3] + '.fir.kt'
                with open(fir if os.path.exists(fir) else path, encoding='utf-8', errors='replace') as h:
                    text = h.read()
                for m in re.finditer(r'<!([^!]+?)!>', text):
                    for name in re.split(r',\s*(?![^()]*\))', m.group(1)):
                        name = name.strip().split('(')[0]
                        if re.fullmatch(r'[A-Z][A-Z_0-9]+', name):
                            count[name] += 1
    return count

def sources():
    by_name = {}
    for d, _, files in os.walk(checkers):
        if '/src/' not in d + '/':
            continue
        for f in files:
            if f.endswith('.kt'):
                by_name.setdefault(f[:-3], os.path.join(d, f))
    return by_name

def registered():
    out = []
    # The common registries moved from checkers.common/src to src (Kotlin 2.4); either layout.
    layouts = {
        'common': ('checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers', 'src/org/jetbrains/kotlin/fir/analysis/checkers'),
        'jvm': ('checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers',),
    }
    for platform, rels in layouts.items():
        for kind in ('Declaration', 'Expression', 'Type'):
            file = ('Common' if platform == 'common' else 'Jvm') + kind + 'Checkers.kt'
            paths = [os.path.join(checkers, rel, file) for rel in rels if os.path.exists(os.path.join(checkers, rel, file))]
            if not paths:
                sys.exit(f'{file} not found under {checkers} (layouts: {", ".join(rels)})')
            path = paths[0]
            for name in re.findall(r'^\s+(Fir[A-Za-z0-9]+)(?:\.[A-Za-z0-9.]+)?,', open(path).read(), re.M):
                out.append((platform, kind, name))
    return out

def main():
    args = [a for a in sys.argv[1:] if a != '--all']
    rows = int(args[0]) if args else 60
    show_all = '--all' in sys.argv
    score, count, src = scored(), expected(), sources()
    seen, table = set(), []
    for platform, kind, name in registered():
        if name in seen:
            continue
        seen.add(name)
        path = src.get(name)
        factories = sorted(set(re.findall(r'\bFir(?:Jvm)?Errors\.([A-Z][A-Z_0-9]+)', open(path).read()))) if path else []
        missing = [f for f in factories if f not in score]
        table.append((sum(count[f] for f in missing), platform, kind, name, factories, missing))
    table.sort(key=lambda r: (-r[0], r[3]))
    ported = [r for r in table if r[4] and not r[5]]
    print('registered checkers: %d; all factories scored: %d; with unscored factories: %d; no direct factory: %d' % (len(table), len(ported), sum(1 for r in table if r[5]), sum(1 for r in table if not r[4])))
    print('expected diagnostics of unscored factories (reported directly by a registered checker): %d' % sum(r[0] for r in table))
    for total, platform, kind, name, factories, missing in table[:None if show_all else rows]:
        if not show_all and not missing:
            continue
        print('%5d %-6s %-11s %s: %s' % (total, platform, kind, name, ', '.join('%s %d' % (f, count[f]) for f in (factories if show_all else missing))))

main()
