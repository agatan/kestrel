"""Median [min-max] of wall, CPU and max RSS, and the median 1-minute load average, per
(label, scenario) of bench.sh lines. Usage: stats.py <bench-output>..."""
import collections
import statistics
import sys

runs = collections.OrderedDict()
for path in sys.argv[1:]:
    for line in open(path):
        p = line.split()
        if len(p) != 7 or not p[5].startswith('rc='):
            continue
        label, sc, wall, cpu, rss, rc, load = p
        runs.setdefault((label, sc), []).append(
            (float(wall), float(cpu), int(rss), rc[3:], float(load[5:])))


def fmt(xs, d=2):
    return f'{statistics.median(xs):.{d}f} [{min(xs):.{d}f}-{max(xs):.{d}f}]'


print(f"{'label':<14}{'scenario':<10}{'n':>3}  {'wall s':<20}{'cpu s':<22}{'maxrss MB':<20}{'load':<6}rc")
for (label, sc), rs in runs.items():
    print(f"{label:<14}{sc:<10}{len(rs):>3}  {fmt([r[0] for r in rs]):<20}{fmt([r[1] for r in rs]):<22}"
          f"{fmt([r[2] for r in rs], 0):<20}{statistics.median(r[4] for r in rs):<6.1f}"
          f"{','.join(sorted(set(r[3] for r in rs)))}")
