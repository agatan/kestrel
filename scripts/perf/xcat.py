"""Splits the busy samples of a time-profile table (profile.sh) into categories: each sample goes
to the first category (in argument order) with a frame containing the category's substring.
Usage: xcat.py <xml> <name>=<substring>[|<substring>...]..."""
import collections
import sys
import xml.etree.ElementTree as ET

path, specs = sys.argv[1], [a.split('=', 1) for a in sys.argv[2:]]
cats = [(name, subs.split('|')) for name, subs in specs]
idle = ('wait_until', '__psynch', '__ulock', 'swtch_pri', 'thread_switch', 'semaphore_wait',
        'mach_msg', 'park')
frames, bts, weights = {}, {}, {}
counts = collections.Counter()
total = 0


def frame_name(f):
    if 'ref' in f.attrib:
        return frames[f.attrib['ref']]
    frames[f.attrib['id']] = f.attrib.get('name', '?')
    return frames[f.attrib['id']]


for row in ET.parse(path).getroot().iter('row'):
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
        continue
    total += w
    cat = next((n for n, subs in cats if any(s in f for f in names for s in subs)), '<other>')
    counts[cat] += w

print(f'total {total / 1e6:.1f} ms of busy samples')
for n, _ in cats + [('<other>', None)]:
    print(f'{100 * counts[n] / total:5.1f}%  {counts[n] / 1e6:8.1f} ms  {n}')
