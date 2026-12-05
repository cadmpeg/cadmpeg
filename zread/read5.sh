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
import tomllib

store = Path(os.environ['SE_PRIVATE_DR'])
out = Path('.lane/dr1065d-read')
out.mkdir(parents=True, exist_ok=True)
binary = 'zread/bin/cadmpeg'
saves = (
    ('pin', '.par'), ('rigid-base', '.asm'), ('rigid-equal', '.asm'),
    ('rigid-suppress', '.asm'), ('coordinate-base', '.asm'),
    ('coordinate-equal', '.asm'), ('coordinate-suppress', '.asm'),
    ('coordinate-pick1', '.asm'), ('coordinate-pick2', '.asm'),
)
classes = {
    'rigid': ('CLSID_SEAssemblyRigidSetConstraint', 'assembly_rigid_set'),
    'coordinate': ('CLSID_JAsmCoordinateSystemConstraint', 'assembly_coordinate_system'),
}
pairs = (
    ('rigid', 'rigid-suppress', 'rigid-base', 'rigid-equal'),
    ('coordinate', 'coordinate-suppress', 'coordinate-base', 'coordinate-equal'),
    ('coordinate', 'coordinate-pick1', 'coordinate-base', 'coordinate-equal'),
    ('coordinate', 'coordinate-pick2', 'coordinate-base', 'coordinate-equal'),
)

with open('docs/layouts/solidedge.toml', 'rb') as stream:
    layout = tomllib.load(stream)
slots = {}
sizes = {}
for kind, (_, name) in classes.items():
    record = next(r for r in layout['record'] if r['name'] == name)
    sizes[kind] = record['size']
    fields = []
    for field in record.get('field', []):
        count = int(field['type'].split('[')[1].rstrip(']')) if '[' in field['type'] else 1
        width = {'u32': 4, 'u16': 2, 'f64': 8}[field['type'].split('[')[0]]
        fields.append((field['name'], field['offset'], width * count))
    slots[kind] = [('header', 0, 8)] + fields

def u16(b, p):
    return struct.unpack_from('<H', b, p)[0]

def u32(b, p):
    return struct.unpack_from('<I', b, p)[0]

def extract(path, member):
    result = subprocess.run(
        [binary, 'inspect', 'extract', str(path), member],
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
        if name.startswith('CLSID_'):
            result[name].append((ident, data))
    return result

def runs(a, b, mask):
    found = []
    start = None
    for at in range(min(len(a), len(b)) + 1):
        differs = at < min(len(a), len(b)) and a[at] != b[at] and at not in mask
        if differs and start is None:
            start = at
        elif not differs and start is not None:
            found.append((start, at - start))
            start = None
    return found

def slot_names(kind, start, length):
    hit = [name for name, offset, width in slots[kind]
           if start < offset + width and offset < start + length]
    return ','.join(hit) if hit else 'unstated'

def write(name, header, rows):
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

def note_counts(value):
    if isinstance(value, list):
        relation = sum('relation' in json.dumps(item).lower() for item in value)
        return len(value), relation
    if isinstance(value, dict):
        total = sum(v for v in value.values() if isinstance(v, int))
        relation = sum(v for k, v in value.items()
                       if isinstance(v, int) and 'relation' in k.lower())
        return total, relation
    if isinstance(value, int):
        return value, -1
    return -1, -1

status, lengths, notes, parsed = [], [], [], {}
for index, (stem, suffix) in enumerate(saves):
    path = store / 'native' / ('dr1065d-' + stem + suffix)
    present = int(path.is_file())
    code = 1
    if present:
        try:
            current = records(path)
            parsed[stem] = current
            for kind, (clsid, _) in classes.items():
                for ordinal, (_, data) in enumerate(current.get(clsid, [])):
                    lengths.append((index, stem, kind, ordinal, len(data),
                                    int(len(data) == sizes[kind])))
            code = 0
        except (ValueError, AssertionError, IndexError, struct.error,
                UnicodeError, subprocess.TimeoutExpired):
            code = 1
    status.append((index, stem, present, code))
    inspect_code, total, relation = -1, -1, -1
    if present:
        try:
            result = subprocess.run(
                [binary, 'inspect', str(path), '--json'],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                timeout=120, check=False,
            )
            inspect_code = result.returncode
            document = json.loads(result.stdout or b'null')
            value = (document or {}).get('summary', {}).get('summary', {}).get('notes')
            total, relation = note_counts(value)
        except (subprocess.TimeoutExpired, ValueError, AttributeError):
            inspect_code = 124 if inspect_code < 0 else inspect_code
    notes.append((index, stem, inspect_code, total, relation))

differences, noise = [], []
for kind, test, base, equal in pairs:
    clsid = classes[kind][0]
    groups = [parsed.get(name, {}).get(clsid, []) for name in (base, equal, test)]
    if any(not group for group in groups):
        differences.append((kind, test, base, -1, -1, -1, -1, -1, 'absent'))
        continue
    for ordinal in range(min(len(group) for group in groups)):
        a, e, t = (group[ordinal][1] for group in groups)
        mask = set()
        for start, length in runs(a, e, set()):
            noise.append((kind, base, equal, ordinal, start, length,
                          slot_names(kind, start, length)))
            mask.update(range(start, start + length))
        if len(a) != len(t):
            differences.append((kind, test, base, ordinal, -1, -1, len(a), len(t),
                                'length'))
        for start, length in runs(a, t, mask):
            differences.append((kind, test, base, ordinal, start, length, len(a),
                                len(t), slot_names(kind, start, length)))

write('saves', 'save_index\tstem\tpresent\texit_status', status)
write('record-lengths', 'save_index\tstem\trecord_class\tordinal\tlength\tmatches_layout',
      lengths)
write('inspect-notes', 'save_index\tstem\tinspect_exit\tnote_count\trelation_note_count',
      notes)
write('noise-runs', 'record_class\tbase\tequal\tordinal\toffset\tlength\tslots', noise)
write('diff-runs',
      'record_class\tvariant\tbase\tordinal\toffset\tlength\tbase_length\t'
      'variant_length\tslots',
      differences)
PY
