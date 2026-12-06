#!/usr/bin/env bash
set -eu
: "${V9_ZIP:?V9_ZIP is required}"
: "${ST2_ZIP:?ST2_ZIP is required}"
cd "$(dirname "$0")/.."
export PYTHONDONTWRITEBYTECODE=1
python3 - <<'PYTHON'
import collections
import json
import math
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import tomllib

binary = str(Path('zread/bin/cadmpeg').resolve())
out = Path('.lane/asmprobe')
out.mkdir(parents=True, exist_ok=True)
with open('docs/layouts/solidedge.toml', 'rb') as source:
    layout = {r['name']: {f['name']: f['offset'] for f in r.get('field', [])}
              for r in tomllib.load(source)['record']}
count_at = layout['references_collection']['count']
placement = layout['assembly_reference']


def run(*args):
    result = subprocess.run([binary, 'inspect', *map(str, args)],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            timeout=60, check=False)
    if result.returncode:
        raise ValueError('inspect failed')
    return result.stdout


def entries(path):
    return json.loads(run('container', path, '--json'))['entries']


def extract(path, member):
    return run('extract', path, member)


def u16(b, p):
    return struct.unpack_from('<H', b, p)[0]


def u32(b, p):
    return struct.unpack_from('<I', b, p)[0]


def records(members):
    table = members['PSMtypetable']
    assert table[:4] == b'ePyT'
    n = u16(table, 10)
    assert n == u16(table, 14)
    names = []
    at = 20
    for index in range(n):
        assert u32(table, at + 16) == index
        length = u16(table, at + 28)
        names.append(table[at + 30:at + 30 + length].rstrip(b'\0').decode('ascii'))
        at += 32 + length + u16(table, at + 30 + length)
    assert table[at:at + 4] == b'ePyT'
    k = u16(table, at + 10)
    assert k == u16(table, at + 14)
    compact = [u16(table, at + 20 + 26 * i + 18) for i in range(k)]
    assert at + 20 + 26 * k == len(table)
    space = members['PSMspacemap/0x00000000']
    cluster = members['PSMcluster0']
    assert space[:4] == b'sseg'
    assert u32(cluster, 0) == 0x6c90f544
    count = u16(space, 4)
    assert u32(cluster, 4) == count
    at = 12 + 2 * u16(space, 10)
    items = []
    for _ in range(count):
        length = u16(space, at)
        assert length >= 16 and at + length + 2 <= len(space)
        items.append((u32(space, at + 2), u32(space, at + 6),
                      u16(space, at + 10) >> 6, u16(space, at + 16)))
        at += length + 2
    assert at == len(space)
    result = collections.defaultdict(list)
    for i, (start, ident, form, flags) in enumerate(items):
        end = items[i + 1][0] if i + 1 < count else len(cluster)
        assert 8 <= start <= end <= len(cluster)
        data = cluster[start:end]
        assert len(data) >= 8
        assert (u16(data, 0), u16(data, 2), u32(data, 4)) == (0x5151, form, ident)
        decl = form if flags & 0x2000 or form >= k or compact[form] == 0xffff else compact[form]
        result[names[decl]].append(data)
    return result


def proper(data, rotation, translation, unit):
    try:
        r = struct.unpack_from('<9d', data, rotation)
        t = struct.unpack_from('<3d', data, translation)
        u = struct.unpack_from('<d', data, unit)[0]
    except struct.error:
        return False
    if not all(map(math.isfinite, (*r, *t, u))) or abs(u - 1) > 1e-9:
        return False
    for i in range(3):
        for j in range(3):
            dot = sum(r[3*i+k] * r[3*j+k] for k in range(3))
            if not math.isfinite(dot) or abs(dot - (i == j)) > 1e-6:
                return False
    det = (r[0]*(r[4]*r[8]-r[5]*r[7]) - r[1]*(r[3]*r[8]-r[5]*r[6])
           + r[2]*(r[3]*r[7]-r[4]*r[6]))
    return math.isfinite(det) and abs(det - 1) <= 1e-6


def bucket(n):
    return n // 16 * 16


for label, variable in [('v9', 'V9_ZIP'), ('st2', 'ST2_ZIP')]:
    counts = collections.Counter()
    candidates = collections.Counter()
    scratch = Path(tempfile.mkdtemp(dir='/tmp'))
    try:
        archive = Path(os.environ[variable]).resolve()
        members = [e for e in entries(archive)
                   if e['path'].lower().endswith('.asm')]
        for ordinal, entry in enumerate(members):
            path = scratch / str(ordinal)
            path.write_bytes(extract(archive, entry['path']))
            names = [e['path'] for e in entries(path) if e.get('kind') == 'stream']
            streams = {name: extract(path, name) for name in
                       ['PSMtypetable', 'PSMspacemap/0x00000000', 'PSMcluster0']}
            objects = records(streams)
            refs = objects['CLSID_JAsmReference']
            ids = {u32(data, 4) for data in refs}
            sites = len(objects['CLSID_JSite'])
            site_streams = sum(bool(re.fullmatch(r'JSite[0-9]+', name.split('/')[0]))
                               for name in {n.split('/')[0] for n in names})
            counts[('sites', bucket(site_streams), bucket(sites))] += 1
            collections_ = objects['References Collection Object']
            if not collections_:
                counts[('collection-absent',)] += 1
            successes = set()
            for data in collections_:
                declared = u32(data, count_at)
                counts[('collection', bucket(len(data)),
                        str(declared) if declared <= 64 else '>64',
                        'yes' if declared == len(refs) else 'no')] += 1
                if not declared:
                    continue
                for width, code in [(4, 'I'), (2, 'H')]:
                    for aligned in [False, True]:
                        for k in range(65):
                            start = count_at + 4 + k
                            if aligned:
                                start = (start + 3) // 4 * 4
                            if declared > (len(data) - start) // width:
                                continue
                            values = struct.unpack_from('<' + code * declared, data, start)
                            if all(value in ids for value in values):
                                successes.add((width, aligned, k))
            for key in successes:
                candidates[key] += 1
            for data in refs:
                valid = proper(data, placement['rotation'], placement['translation'], placement['unit'])
                counts[('placement', bucket(len(data)), 'yes' if valid else 'no')] += 1
                if not valid:
                    for at in range(0, len(data), 8):
                        if proper(data, at, at + 72, at + 96):
                            counts[('placement-offset', at)] += 1
            counts[('files',)] += 1
        with (out / (label + '.counts.tsv')).open('w') as target:
            for key, count in sorted(counts.items(), key=lambda item: tuple(map(str, item[0]))):
                target.write('\t'.join(map(str, (*key, count))) + '\n')
        for width in [4, 2]:
            for aligned in [False, True]:
                suffix = f'{label}.ids{width * 8}' + ('.aligned' if aligned else '')
                with (out / (suffix + '.counts.tsv')).open('w') as target:
                    for k in range(65):
                        target.write(f'{k}\t{candidates[(width, aligned, k)]}\n')
    finally:
        shutil.rmtree(scratch)
PYTHON
