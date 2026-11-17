"""Timeline of a time-profile table (profile.sh): per bucket, the average number of busy threads
and the most frequent marker frames (first matching substring of each sample).
Usage: xtime.py <xml> <bucket-ms> <marker-substring>..."""
import collections
import sys
import xml.etree.ElementTree as ET

path, bucket = sys.argv[1], float(sys.argv[2]) * 1e6
markers = sys.argv[3:]
idle = ('wait_until', '__psynch', '__ulock', 'swtch_pri', 'thread_switch', 'semaphore_wait',
        'mach_msg', 'park')
frames, bts, times, weights = {}, {}, {}, {}
buckets = collections.defaultdict(collections.Counter)
busy = collections.Counter()


def frame_name(f):
    if 'ref' in f.attrib:
        return frames[f.attrib['ref']]
    frames[f.attrib['id']] = f.attrib.get('name', '?')
    return frames[f.attrib['id']]


for row in ET.parse(path).getroot().iter('row'):
    st = row.find('sample-time')
    if 'ref' in st.attrib:
        t = times[st.attrib['ref']]
    else:
        t = int(st.text)
        times[st.attrib['id']] = t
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
    b = int(t // bucket)
    busy[b] += w
    m = next((mk for n in names for mk in markers if mk in n), '<other>')
    buckets[b][m] += w

for b in sorted(buckets):
    top = ', '.join(f'{k} {100 * v / busy[b]:.0f}%' for k, v in buckets[b].most_common(3))
    print(f'{b * bucket / 1e6:7.0f} ms  busy {busy[b] / bucket:5.1f}  {top}')
