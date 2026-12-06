#!/usr/bin/env bash
set -euo pipefail
: "${SE_PRIVATE_DR:?SE_PRIVATE_DR is required}"
cd "$(dirname "$0")/.."
export PYTHONDONTWRITEBYTECODE=1
python3 - <<'PY'
import atexit
import shutil
import tempfile
import collections
import itertools
import re
import os
from pathlib import Path
import struct
import subprocess

store = Path(os.environ['SE_PRIVATE_DR'])
scratch = Path(tempfile.mkdtemp(dir='/tmp'))
atexit.register(shutil.rmtree, scratch)
out = Path('.lane/dr1065h')
out.mkdir(parents=True, exist_ok=True)
classes = (
    'CLSID_JAsmGroundConstraint', 'CLSID_SEAssemblyRigidSetConstraint',
    'CLSID_JAsmCoordinateSystemConstraint', 'CLSID_SECenterPlaneConstraint',
    'CLSID_JAsmPointConstraint', 'CLSID_JAsmAxialConstraint',
    'CLSID_JAsmGearConstraint', 'CLSID_JDoubleValue',
    'CLSID_JMembassy', 'CLSID_JAsmReference', 'CLSID_JAuspice',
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
    payload = scratch / 'member'
    payload.write_bytes(result.stdout)
    return payload.read_bytes()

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
        if name in classes:
            result[name].append((ident, data))
    return result

def write(name, header, rows):
    part = 0
    stream = None
    size = 900000
    try:
        for row in rows:
            line = '\t'.join(map(str, row)) + '\n'
            if size + len(line) > 900000:
                if stream is not None:
                    stream.close()
                stream = (out / (name + '-' + str(part) + '.counts.tsv')).open('w')
                stream.write(header + '\n')
                size = len(header) + 1
                part += 1
            stream.write(line)
            size += len(line)
        if stream is None:
            (out / (name + '-0.counts.tsv')).write_text(header + '\n')
    finally:
        if stream is not None:
            stream.close()

def runs(left, right):
    start = None
    limit = max(len(left), len(right))
    for at in range(limit + 1):
        changed = at < limit and (at >= len(left) or at >= len(right) or
                                 left[at] != right[at])
        if changed and start is None:
            start = at
        elif not changed and start is not None:
            yield start, at - start
            start = None


files = sorted((store / 'native').glob('dr1065h-*.asm'))
if not files:
    files = sorted((store / 'native').glob('dr1065g-*.asm'))
status, sizes, links, differences, pairs = [], [], [], [], []
states = []
saves = {}
for index, path in enumerate(files):
    try:
        current = records(path)
        saves[index] = current
        targets = {ident: (kind, ordinal)
                   for kind, objects in current.items()
                   for ordinal, (ident, _) in enumerate(objects)}
        for kind in classes:
            objects = current.get(kind, [])
            sizes.append((index, kind, len(objects), sum(len(d) for _, d in objects)))
            for ordinal, (_, data) in enumerate(objects):
                if kind != 'CLSID_SECenterPlaneConstraint':
                    continue
                states.append((index, ordinal, u32(data, 40)))
                for at in range(8, 40, 4):
                    target = targets.get(u32(data, at))
                    if target is not None:
                        links.append((index, ordinal, at, target[0], target[1]))
        status.append((index, 0))
    except (ValueError, AssertionError, IndexError, struct.error,
            UnicodeError, OSError, subprocess.TimeoutExpired):
        saves.pop(index, None)
        status.append((index, 1))

for left, right in itertools.combinations(sorted(saves), 2):
    for kind in classes:
        a, b = saves[left].get(kind, []), saves[right].get(kind, [])
        pairs.append((left, right, kind, len(a), len(b)))
        for ordinal in range(max(len(a), len(b))):
            x = a[ordinal][1] if ordinal < len(a) else b''
            y = b[ordinal][1] if ordinal < len(b) else b''
            for offset, length in runs(x, y):
                differences.append((left, right, kind, ordinal,
                                    len(x), len(y), offset, length))

write('states', 'save_index\trecord_ordinal\tstate_word', states)
write('status', 'save_index\texit_status', status)
write('inventory', 'save_index\trecord_type\tcount\ttotal_length', sizes)
write('links', 'save_index\trecord_ordinal\toffset\ttarget_type\ttarget_ordinal', links)
write('pairs', 'left_index\tright_index\trecord_type\tleft_count\tright_count', pairs)
write('differences',
      'left_index\tright_index\trecord_type\trecord_ordinal\tleft_length\tright_length\toffset\tlength',
      differences)
counts = collections.Counter()
log = store / 'results' / 'dr1065h.log'
if not log.is_file():
    log = store / 'results' / 'dr1065g.log'
if log.is_file():
    with log.open(errors='replace') as stream:
        for line in stream:
            for token in ('FAIL', 'SAVED', 'CALL'):
                if re.search(r'\b' + token + r'\s', line):
                    counts[token] += 1
write('readback', 'status_id\tcount',
      ((i, counts[t]) for i, t in enumerate(('FAIL', 'SAVED', 'CALL'))))
write('coverage', 'assembly_count\texpected_count\tparsed_count\tlog_count',
      [(len(files), 10 if any(p.name.startswith('dr1065h-') for p in files) else 8, len(saves), int(log.is_file()))])
PY
