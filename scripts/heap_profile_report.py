"""Aggregates the output of a `--features heap-profile` build of ktrs (stderr lines starting
with HEAPPROF) by call stack, symbolized with atos (macOS).

usage: scripts/heap_profile_report.py <ktrs binary> <stderr file> [depth=6] [rows=60]
`depth` is the number of non-library frames that form a group key.
"""
import sys, subprocess, re, collections
binary, path = sys.argv[1], sys.argv[2]
depth = int(sys.argv[3]) if len(sys.argv) > 3 else 6
load = None
stacks = []
for line in open(path):
    if not line.startswith('HEAPPROF '):
        continue
    parts = line.split()
    if parts[1] == 'load_address':
        load = parts[2]; total = int(parts[4]); continue
    stacks.append((int(parts[1]), parts[2:]))
addrs = sorted({a for _, fr in stacks for a in fr})
out = subprocess.run(['atos', '-o', binary, '-l', load] + addrs, capture_output=True, text=True).stdout.splitlines()
sym = {}
for a, s in zip(addrs, out):
    s = re.sub(r'::h[0-9a-f]{16}', '', s)
    s = re.sub(r' \(in ktrs[^)]*\)', '', s)
    sym[a] = s
SKIP = re.compile(r'heap_profile|__rust_|alloc::|core::|hashbrown::|smallvec::|thin_vec::|std::|<.* as core::clone|boxcar::|_\$LT\$alloc|backtrace|mi_|realloc|malloc|RawVec|<alloc|<core|<hashbrown|<smallvec|<thin_vec|<std|<boxcar|ktrs_sema::intern::|Box<|clone')
def key(fr):
    names = [sym[a] for a in fr]
    useful = [n for n in names if not SKIP.search(n.split(' (')[0])]
    return ' <- '.join(n.split(' (')[0][:110] for n in useful[:depth])
agg = collections.Counter()
for b, fr in stacks:
    agg[key(fr)] += b
print(f"total live {total/1e6:.0f} MB in {len(stacks)} stacks")
for k, b in agg.most_common(int(sys.argv[4]) if len(sys.argv) > 4 else 60):
    print(f"{b/1e6:8.1f} MB  {k}")
