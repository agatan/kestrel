"""Builds a larger workload from the detekt pilot: N independent copies of the checkout (APFS
clones, `cp -c`) under one root, and one model listing every copy's compilations and detekt tasks
with paths and project names rewritten. The pilot itself is only read.
Usage: make_multi.py <pilot> <out-root> <n>"""
import json
import os
import shutil
import subprocess
import sys

pilot, out, n = sys.argv[1].rstrip('/'), sys.argv[2], int(sys.argv[3])
model = json.load(open(os.path.join(pilot, 'build/kestrel/model.json')))
os.makedirs(out, exist_ok=True)


def rewrite(v, copy_dir):
    if isinstance(v, str):
        return copy_dir + v[len(pilot):] if v == pilot or v.startswith(pilot + '/') else v
    if isinstance(v, list):
        return [rewrite(x, copy_dir) for x in v]
    if isinstance(v, dict):
        return {k: rewrite(x, copy_dir) for k, x in v.items()}
    return v


def prefixed(entry, copy_dir, i):
    entry = rewrite(entry, copy_dir)
    entry['project'] = f':c{i}' + (entry['project'] if entry['project'] != ':' else '')
    return entry


compilations, detekt = [], []
for i in range(n):
    copy_dir = os.path.join(out, f'c{i}')
    if not os.path.isdir(copy_dir):
        subprocess.run(['cp', '-cR', pilot, copy_dir], check=True)
        shutil.rmtree(os.path.join(copy_dir, '.git'), ignore_errors=True)
        shutil.rmtree(os.path.join(copy_dir, 'build/kestrel/go-cache'), ignore_errors=True)
    compilations += [prefixed(c, copy_dir, i) for c in model['compilations']]
    detekt += [prefixed(d, copy_dir, i) for d in model['detekt']]

os.makedirs(os.path.join(out, 'build/kestrel'), exist_ok=True)
with open(os.path.join(out, 'build/kestrel/model.json'), 'w') as f:
    json.dump({'rootDir': out, 'gradleVersion': model['gradleVersion'],
               'compilations': compilations, 'detekt': detekt}, f)
print(len(compilations), 'compilations', len(detekt), 'detekt tasks')
