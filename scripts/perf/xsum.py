"""Summarizes a time-profile table exported by profile.sh: top functions by self and inclusive
samples (percent of all samples, idle waits excluded). With --focus <substring>, only samples
with a matching frame count; with --callers <substring>, prints the nearest kestrel frames above
the leaf frames that match.
Usage: xsum.py <xml> [--top N] [--focus S] [--callers S]"""
import argparse
import collections
import re
import xml.etree.ElementTree as ET

ap = argparse.ArgumentParser()
ap.add_argument('xml')
ap.add_argument('--top', type=int, default=40)
ap.add_argument('--focus')
ap.add_argument('--callers')
args = ap.parse_args()

clean = re.compile(r'::h[0-9a-f]{16}$')
idle = ('wait_until', '__psynch', '__ulock', 'swtch_pri', 'thread_switch', 'semaphore_wait',
        'mach_msg', 'park')
frames, bts, weights = {}, {}, {}
selfc, incl, callers = collections.Counter(), collections.Counter(), collections.Counter()
total = idle_total = 0


def frame_name(f):
    if 'ref' in f.attrib:
        return frames[f.attrib['ref']]
    frames[f.attrib['id']] = clean.sub('', f.attrib.get('name', '?'))
    return frames[f.attrib['id']]


for row in ET.parse(args.xml).getroot().iter('row'):
    w = 1
    c = row.find('weight')
    if c is not None:
        if 'ref' in c.attrib:
            w = weights[c.attrib['ref']]
        else:
            w = int(c.text)
            weights[c.attrib['id']] = w
    bt = row.find('tagged-backtrace')
    if bt is None:
        continue
    if 'ref' in bt.attrib:
        names = bts[bt.attrib['ref']]
    else:
        names = [frame_name(f) for f in bt.findall('frame')]
        bts[bt.attrib['id']] = names
    if names and any(k in names[0] for k in idle):
        idle_total += w
        continue
    if args.focus and not any(args.focus in n for n in names):
        continue
    total += w
    if names:
        selfc[names[0]] += w
        if args.callers and args.callers in names[0]:
            ks = [n for n in names[1:] if 'kestrel' in n][:3]
            callers[' < '.join(k[:80] for k in ks)] += w
    for n in set(names):
        incl[n] += w

print(f'total {total / 1e6:.1f} ms of busy samples ({idle_total / 1e6:.1f} ms idle excluded)')
print('--- self')
for n, w in selfc.most_common(args.top):
    print(f'{100 * w / total:5.1f}%  {n[:160]}')
print('--- inclusive')
for n, w in incl.most_common(args.top):
    print(f'{100 * w / total:5.1f}%  {n[:160]}')
if args.callers:
    print('--- callers of', args.callers)
    for k, v in callers.most_common(20):
        print(f'{100 * v / total:5.1f}%  {k}')
