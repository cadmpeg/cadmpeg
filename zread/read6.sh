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
import re
import struct
import subprocess
import tomllib

store = Path(os.environ['SE_PRIVATE_DR'])
out = Path('.lane/dr1065e-read')
out.mkdir(parents=True, exist_ok=True)
binary = 'zread/bin/cadmpeg'
tag = 'dr1065e'
modes = ('RotaryRotary', 'RotaryLinear', 'LinearLinear')
RUN_CAP = 32

saves = [('pin', '.par'), ('bar', '.par')]
saves += [('rigid-' + s, '.asm') for s in ('base', 'equal', 'suppress')]
saves += [('coordinate-' + s, '.asm')
          for s in ('base', 'equal', 'suppress', 'pick1', 'pick2')]
saves += [('point-' + s, '.asm') for s in ('start', 'start-equal', 'end')]
saves += [('gear-%s-%s' % (m, s), '.asm')
          for m in modes for s in ('base', 'equal', 'ratio', 'sense')]

relation_classes = {
    'CLSID_SEAssemblyRigidSetConstraint', 'CLSID_JAsmCoordinateSystemConstraint',
    'CLSID_JAsmPointConstraint', 'CLSID_JAsmGearConstraint',
    'CLSID_SECenterPlaneConstraint',
}

# (comparison, test, base, noise pairs that form the mask)
comparisons = []
for family, tests in (('rigid', ('suppress',)),
                      ('coordinate', ('suppress', 'pick1', 'pick2'))):
    noise = ((family + '-base', family + '-equal'),)
    for test in tests:
        comparisons.append((family + ':' + test, family + '-' + test,
                            family + '-base', noise))
comparisons.append(('point:end', 'point-end', 'point-start',
                    (('point-start', 'point-start-equal'),)))
for m in modes:
    noise = (('gear-%s-base' % m, 'gear-%s-equal' % m),)
    for test in ('ratio', 'sense'):
        comparisons.append(('gear-%s:%s' % (m, test), 'gear-%s-%s' % (m, test),
                            'gear-%s-base' % m, noise))
for i, m in enumerate(modes):
    for n in modes[i + 1:]:
        comparisons.append(('gear:%s-vs-%s' % (n, m), 'gear-%s-base' % n,
                            'gear-%s-base' % m,
                            (('gear-%s-base' % m, 'gear-%s-equal' % m),
                             ('gear-%s-base' % n, 'gear-%s-equal' % n))))
noise_pairs = sorted({pair for _, _, _, pairs in comparisons for pair in pairs})

with open('docs/layouts/solidedge.toml', 'rb') as stream:
    layout = tomllib.load(stream)
widths = {'bytes': 1, 'u8': 1, 'u16': 2, 'u32': 4, 'f64': 8}
by_class = {}
for record in layout['record']:
    found = re.search(r'`(CLSID_\w+)` object is \d+ bytes long', record.get('anchor', ''))
    if not found or found.group(1) in by_class:
        continue
    fields = [('header', 0, 8)]
    for field in record.get('field', []):
        base = field['type'].split('[')[0]
        count = int(field['type'].split('[')[1].rstrip(']')) if '[' in field['type'] else 1
        fields.append((field['name'], field['offset'], widths[base] * count))
    by_class[found.group(1)] = (record['size'], str(record.get('section', '')), fields)


def u16(b, p):
    return struct.unpack_from('<H', b, p)[0]


def u32(b, p):
    return struct.unpack_from('<I', b, p)[0]


def run_binary(args, timeout):
    return subprocess.run([binary] + args, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, timeout=timeout, check=False)


def extract(path, member):
    result = run_binary(['inspect', 'extract', str(path), member], 60)
    if result.returncode:
        raise ValueError('extract')
    return result.stdout


def streams(path):
    result = run_binary(['inspect', 'container', str(path), '--json'], 60)
    if result.returncode:
        raise ValueError('container')
    document = json.loads(result.stdout)
    names = [e['path'] for e in document.get('entries', []) if e.get('kind') == 'stream']
    return {name: extract(path, name) for name in names}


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


def units(save):
    """Comparable byte units: cluster records by class and ordinal, then streams."""
    found = {}
    for name, group in save['records'].items():
        for ordinal, data in enumerate(group):
            found[('record', name, ordinal)] = data
    for name, data in save['streams'].items():
        found[('stream', name, 0)] = data
    return found


def runs(a, b, mask):
    if a == b:
        return []
    found = []
    start = None
    limit = min(len(a), len(b))
    for at in range(limit + 1):
        differs = at < limit and a[at] != b[at] and at not in mask
        if differs and start is None:
            start = at
        elif not differs and start is not None:
            found.append((start, at - start))
            start = None
    return found


def slot_info(kind, name, start, length):
    if kind != 'record' or name not in by_class:
        return 'unstated', '', 0
    _, section, fields = by_class[name]
    hit = [field for field, offset, width in fields
           if start < offset + width and offset < start + length]
    slots = ','.join(hit) if hit else 'unstated'
    stated = int(section == '9.11' and bool(hit) and hit != ['header'])
    return slots, section, stated


def write(name, header, rows):
    path = out / (name + '.counts.tsv')
    with path.open('w') as stream:
        stream.write(header + '\n')
        size = len(header) + 1
        for row in rows:
            line = '\t'.join(map(str, row)) + '\n'
            if size + len(line) > 900000:
                stream.write('truncated\n')
                break
            stream.write(line)
            size += len(line)


def is_relation(text):
    return 'relation' in text.lower()


def note_counts(document):
    summary = (document or {}).get('summary')
    path = 'summary.notes'
    if isinstance(summary, dict) and 'notes' not in summary and isinstance(summary.get('summary'), dict):
        summary = summary['summary']
        path = 'summary.summary.notes'
    if not isinstance(summary, dict) or not isinstance(summary.get('notes'), list):
        return 'absent', -1, -1, -1, -1
    notes = [str(n) for n in summary['notes']]
    losses = [json.dumps(n) for n in summary.get('losses') or []]
    return (path, len(notes), sum(map(is_relation, notes)),
            len(losses), sum(map(is_relation, losses)))


def locate(stem, suffix):
    native = store / 'native'
    if stem.startswith('gear-'):
        _, mode, variant = stem.split('-', 2)
        hits = sorted(native.glob('%s-gear-*%s-%s%s' % (tag, mode, variant, suffix)))
        return hits[0] if len(hits) == 1 else None
    path = native / ('%s-%s%s' % (tag, stem, suffix))
    return path if path.is_file() else None


status, lengths, notes, parsed = [], [], [], {}
for index, (stem, suffix) in enumerate(saves):
    path = locate(stem, suffix)
    present = int(path is not None)
    code, stream_count, record_count = 1, -1, -1
    if present:
        try:
            members = streams(path)
            stream_count = len(members)
            current = {'streams': members, 'records': {}}
            if suffix == '.asm':
                current['records'] = records(members)
                record_count = sum(map(len, current['records'].values()))
                for name, group in current['records'].items():
                    if name not in relation_classes and name != 'CLSID_JDoubleValue':
                        continue
                    size = by_class.get(name, (-1, '', []))[0]
                    for ordinal, data in enumerate(group):
                        lengths.append((index, stem, name, ordinal, len(data), size,
                                        int(len(data) == size)))
            parsed[stem] = current
            code = 0
        except (ValueError, AssertionError, IndexError, KeyError, struct.error,
                UnicodeError, subprocess.TimeoutExpired):
            code = 1
    status.append((index, stem, present, code, stream_count, record_count))
    inspect_code, counts = -1, ('absent', -1, -1, -1, -1)
    if present:
        try:
            result = run_binary(['inspect', str(path), '--json'], 120)
            inspect_code = result.returncode
            counts = note_counts(json.loads(result.stdout or b'null'))
        except subprocess.TimeoutExpired:
            inspect_code = 124
        except (ValueError, AttributeError):
            pass
    notes.append((index, stem, inspect_code) + counts)

noise_rows, masks = [], {}
for base, equal in noise_pairs:
    if base not in parsed or equal not in parsed:
        noise_rows.append((base, equal, 'absent', '', -1, -1, -1, '', '', 0))
        continue
    ua, ue = units(parsed[base]), units(parsed[equal])
    for key in sorted(set(ua) | set(ue)):
        kind, name, ordinal = key
        if key not in ua or key not in ue:
            noise_rows.append((base, equal, kind, name, ordinal, -1, -1,
                               'unpaired', '', 0))
            continue
        if len(ua[key]) != len(ue[key]):
            noise_rows.append((base, equal, kind, name, ordinal, -1, -1, 'length', '', 0))
        for start, length in runs(ua[key], ue[key], set()):
            masks.setdefault((base, equal, key), set()).update(range(start, start + length))
            noise_rows.append((base, equal, kind, name, ordinal, start, length)
                              + slot_info(kind, name, start, length))

diff_rows, unit_rows, count_rows = [], [], []
for label, test, base, pairs in comparisons:
    if test not in parsed or base not in parsed:
        unit_rows.append((label, test, base, 'absent', '', -1, -1, -1, 0, -1, -1, 0))
        continue
    for name in sorted(set(parsed[base]['records']) | set(parsed[test]['records'])):
        a = len(parsed[base]['records'].get(name, []))
        b = len(parsed[test]['records'].get(name, []))
        if a != b:
            count_rows.append((label, test, base, name, int(name in relation_classes), a, b))
    ub, ut = units(parsed[base]), units(parsed[test])
    for key in sorted(set(ub) | set(ut)):
        kind, name, ordinal = key
        relation = int(kind == 'record' and name in relation_classes)
        if key not in ub or key not in ut:
            unit_rows.append((label, test, base, kind, name, ordinal,
                              len(ub[key]) if key in ub else -1,
                              len(ut[key]) if key in ut else -1, relation, -1, -1, 0))
            continue
        mask = set()
        for pair in pairs:
            mask |= masks.get(pair + (key,), set())
        found = runs(ub[key], ut[key], mask)
        if not found and len(ub[key]) == len(ut[key]):
            continue
        unit_rows.append((label, test, base, kind, name, ordinal, len(ub[key]),
                          len(ut[key]), relation, len(found),
                          sum(length for _, length in found), min(len(found), RUN_CAP)))
        for start, length in found[:RUN_CAP]:
            diff_rows.append((label, test, base, kind, name, ordinal, relation, start,
                              length, len(ub[key]), len(ut[key]))
                             + slot_info(kind, name, start, length))

write('saves', 'save_index\tstem\tpresent\texit_status\tstream_count\tcluster_record_count',
      status)
write('record-lengths',
      'save_index\tstem\trecord_class\tordinal\tlength\tlayout_size\tmatches_layout', lengths)
write('inspect-notes',
      'save_index\tstem\tinspect_exit\tnote_path\tnote_count\trelation_note_count\t'
      'loss_count\trelation_loss_count', notes)
write('noise-runs',
      'base\tequal\tunit_kind\tunit\tordinal\toffset\tlength\tslots\tsection\tin_9_11_slot',
      noise_rows)
write('diff-units',
      'comparison\tvariant\tbase\tunit_kind\tunit\tordinal\tbase_length\tvariant_length\t'
      'relation_record\trun_count\tdiffering_bytes\truns_listed', unit_rows)
write('diff-runs',
      'comparison\tvariant\tbase\tunit_kind\tunit\tordinal\trelation_record\toffset\tlength\t'
      'base_length\tvariant_length\tslots\tsection\tin_9_11_slot', diff_rows)
write('record-counts',
      'comparison\tvariant\tbase\trecord_class\trelation_record\tbase_count\tvariant_count',
      count_rows)
PY
