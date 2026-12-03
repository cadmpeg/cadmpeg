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
out = Path('.lane/dr1065b-read')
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
        if name.startswith('CLSID_') and ('Constraint' in name or name in classes):
            result[name].append(data)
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
status = []
loaded = {}
for index, path in enumerate(files):
    try:
        loaded[path.stem] = (index, records(path))
        status.append((index, 0))
    except (ValueError, AssertionError, IndexError, struct.error,
            UnicodeError, subprocess.TimeoutExpired):
        status.append((index, 1))
write('status', 'save_index\texit_status', status)
write('inventory', 'save_index\trecord_type\tordinal\tlength', (
    (index, kind, ordinal, len(data))
    for index, records_ in loaded.values()
    for kind, objects in sorted(records_.items())
    for ordinal, data in enumerate(objects)
))
for stem, (index, current) in loaded.items():
    if stem.endswith('-base') or stem.endswith('-start') or stem.endswith('axial5'):
        continue
    base = None
    for suffix in ('-equal', '-operand', '-ratio', '-sense'):
        if stem.endswith(suffix):
            base = stem[:-len(suffix)] + '-base'
    if '-point-' in stem:
        base = 'dr1065ba-point-start' if 'range' not in stem else 'dr1065ba-point-range5'
    if stem.endswith('axial9'):
        base = 'dr1065ba-axial5'
    if base not in loaded or base == stem:
        continue
    left_index, left = loaded[base]
    rows = []
    for kind in sorted(set(left) & set(current)):
        for ordinal, (a, b) in enumerate(zip(left[kind], current[kind])):
            start = None
            for offset in range(max(len(a), len(b)) + 1):
                differs = offset < max(len(a), len(b)) and (
                    offset >= min(len(a), len(b)) or a[offset] != b[offset])
                if differs and start is None:
                    start = offset
                elif not differs and start is not None:
                    rows.append((kind, ordinal, len(a), len(b), start, offset - start))
                    start = None
    write(f'pair-{left_index}-{index}',
          'record_type\tordinal\tleft_length\tright_length\tdiff_offset\tdiff_length', rows)
# Read-back remains private. Return only line counts of automation statuses.
log = store / 'results' / 'dr1065ba.log'
counts = collections.Counter()
if log.is_file():
    with log.open(errors='replace') as stream:
        for line in stream:
            for token in ('FAIL', 'SAVED', 'CALL'):
                if line.strip().startswith(token + ' '):
                    counts[token] += 1
write('readback', 'status_id\tcount', ((i, counts[t]) for i, t in enumerate(('FAIL', 'SAVED', 'CALL'))))
write('summary', 'save_count\tparsed_count\tfailed_count', [(len(files), len(loaded), len(files) - len(loaded))])
PY
