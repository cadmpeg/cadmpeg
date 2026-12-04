#!/usr/bin/env bash
set -eu
: "${SE_PRIVATE_DR:?SE_PRIVATE_DR is required}"
cd "$(dirname "$0")/.."
export PYTHONDONTWRITEBYTECODE=1
python3 - <<'PY'
import collections
import json
import os
from pathlib import Path
import struct
import subprocess

store = Path(os.environ['SE_PRIVATE_DR'])
out = Path('.lane/dr1065b-read2')
out.mkdir(parents=True, exist_ok=True)
classes = (
    'CLSID_JAsmGroundConstraint', 'CLSID_SEAssemblyRigidSetConstraint',
    'CLSID_JAsmCoordinateSystemConstraint', 'CLSID_SECenterPlaneConstraint',
    'CLSID_JAsmPointConstraint', 'CLSID_JAsmAxialConstraint',
    'CLSID_JAsmGearConstraint', 'CLSID_JDoubleValue',
)

def u16(b, p):
    return struct.unpack_from('<H', b, p)[0]

def u32(b, p):
    return struct.unpack_from('<I', b, p)[0]

def extract(path, member):
    result = subprocess.run(
        ['zread/bin/cadmpeg', 'inspect', 'extract', str(path), member],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=60,
        check=False,
    )
    if result.returncode:
        raise ValueError('extract')
    return result.stdout

def records(path):
    table = extract(path, 'PSMtypetable')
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
    space = extract(path, 'PSMspacemap/0x00000000')
    cluster = extract(path, 'PSMcluster0')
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
        name = names[decl]
        # Only class identifiers enter returned tables.
        if name.startswith('CLSID_'):
            result[name].append((ident, data))
    return result

def write(name, header, rows):
    # Bound each returned table below the private-job transfer limit.
    path = out / (name + '.counts.tsv')
    with path.open('w') as stream:
        stream.write(header + '\n')
        size = len(header) + 1
        for row in rows:
            line = '\t'.join(map(str, row)) + '\n'
            if size + len(line) > 900000:
                raise ValueError('table limit')
            stream.write(line)
            size += len(line)

files = sorted((store / 'native').glob('dr1065ba-*.asm'))
status, links, checks = [], [], []
for index, path in enumerate(files):
    try:
        current = records(path)
        targets = {ident: kind for kind, objects in current.items() for ident, _ in objects}
        for kind in classes:
            for ordinal, (_, data) in enumerate(current.get(kind, [])):
                for at in range(8, len(data) - 3):
                    target = targets.get(u32(data, at))
                    if target in ('CLSID_JAsmReference', 'CLSID_JMembassy',
                                  'CLSID_JAsmConstraintNode', 'CLSID_JAsmConstraintNodes'):
                        links.append((index, kind, ordinal, at, target))
                if kind == 'CLSID_JAsmAxialConstraint':
                    expected = {'dr1065ba-axial5': 0.005,
                                'dr1065ba-axial9': 0.009}.get(path.stem)
                    actual = struct.unpack_from('<d', data, 40)[0]
                    checks.append((index, int(expected is not None and
                                             abs(actual - expected) < 1e-12)))
        status.append((index, 0))
    except (ValueError, AssertionError, IndexError, struct.error,
            UnicodeError, subprocess.TimeoutExpired):
        status.append((index, 1))
write('status', 'save_index\texit_status', status)
write('links', 'save_index\trecord_type\tordinal\toffset\ttarget_type', links)
write('axial-control', 'save_index\tmatching_count', checks)
import re
counts = collections.Counter()
log = store / 'results' / 'dr1065ba.log'
if log.is_file():
    with log.open(errors='replace') as stream:
        for line in stream:
            for token in ('FAIL', 'SAVED', 'CALL'):
                if re.search(r'\b' + token + r'\s', line):
                    counts[token] += 1
write('readback', 'status_id\tcount',
      ((i, counts[t]) for i, t in enumerate(('FAIL', 'SAVED', 'CALL'))))
PY
