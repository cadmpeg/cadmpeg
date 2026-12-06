#!/usr/bin/env bash
set -euo pipefail
: "${ST2_ZIP:?ST2_ZIP must name the input ZIP}"
python3 - <<'PY'
import collections
import json
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import zipfile

ROOT = Path.cwd()
OUT = ROOT / '.lane/st2-read7'
NAMES = ('DefaultDistancePrimary', 'DefaultAnglePrimary')
COUNTS = collections.Counter()


def read_int(data, pos, width=4):
    if pos < 0 or pos + width > len(data):
        return None
    return int.from_bytes(data[pos:pos + width], 'little')


def inspect(*args):
    result = subprocess.run([str(ROOT / 'zread/bin/cadmpeg'), 'inspect', *map(str, args)],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=120)
    if result.returncode:
        raise ValueError('inspection failed')
    return result.stdout


def bucket(data, pos, name=None):
    value = read_int(data, pos)
    if value is None:
        return 'absent'
    if name is not None:
        if value == len(name.encode('utf-16le')):
            return "equals this name's byte length"
        if value == len(name):
            return "equals this name's char count"
    if value <= 64:
        return str(value)
    if name is not None and 0 <= pos <= len(data) - 8:
        real = struct.unpack_from('<d', data, pos)[0]
        if math.isfinite(real) and 1e-6 <= abs(real) <= 1e6:
            return 'f64 half: finite plausible'
    return 'large'


def walk(data, first, target, scale, includes_term, padding, alignment):
    pos = first - 12
    for _ in range((target - pos) // 12 + 1):
        if pos < 0 or pos > target - 12:
            return False
        kind = read_int(data, pos)
        count = read_int(data, pos + 8)
        if count is None:
            return False
        size = count * scale
        if not includes_term:
            size += 2
        if size < 4 or size > 512 or size % 2:
            return False
        start = pos + 12
        end = start + size
        raw = data[start:end]
        if len(raw) != size or raw[-2:] != b'\0\0':
            return False
        try:
            name = raw[:-2].decode('utf-16le')
        except UnicodeError:
            return False
        if not name or any(ord(c) < 32 or 127 <= ord(c) <= 159 for c in name):
            return False
        width = {1: 4, 2: 4, 4: 8, 6: 4}.get(kind)
        if width is None or end + padding + width > len(data):
            return False
        if start == target:
            return True
        next_pos = end + padding + width
        pos = (next_pos + alignment - 1) // alignment * alignment
    return False


def scan(data, seen):
    headers = []
    pos = 0
    while True:
        pos = data.find(b'\0\0\0\0QQ', pos)
        if pos < 0:
            break
        if pos + 16 <= len(data):
            headers.append(pos)
        pos += 1
    for i, header in enumerate(headers):
        if read_int(data, header + 8) != 2:
            continue
        limit = headers[i + 1] if i + 1 < len(headers) else len(data)
        for offset in range(0, 16, 4):
            seen.add(('header', 'set2', str(offset), bucket(data, header + offset)))
        positions = []
        for name in NAMES:
            raw = name.encode('utf-16le') + b'\0\0'
            hits = []
            at = header
            while True:
                at = data.find(raw, at, limit)
                if at < 0:
                    break
                hits.append(at)
                at += len(raw)
            seen.add(('coverage', name, 'matches', str(min(len(hits), 2))))
            positions.append(hits)
            for at in hits:
                if name == NAMES[0]:
                    delta = at - header
                    seen.add(('distance_offset', name, 'header_start',
                              str(delta) if 0 <= delta <= 63 else 'outside_0_63'))
                ranges = [('after_terminator', at + len(raw), range(0, 64, 4))]
                if name == NAMES[1]:
                    ranges.append(('before_name', at, range(-64, 0, 4)))
                for region, base, offsets in ranges:
                    for offset in offsets:
                        seen.add((region, name, str(offset), bucket(data, base + offset, name)))
                for width in (2, 4):
                    for offset in (-2, -4):
                        value = read_int(data, at + offset, width)
                        for unit, length in (('chars', len(name)), ('bytes', len(raw) - 2)):
                            for term in (0, 1):
                                expected = length + term * (1 if unit == 'chars' else 2)
                                field = f'u{width * 8}@{offset}:{unit}:term={term}'
                                seen.add(('length', name, field, 'yes' if value == expected else 'no'))
        for scale in (1, 2):
            for term in (False, True):
                for padding in (0, 16):
                    for alignment in (1, 4, 8):
                        layout = f'prefix=12:scale={scale}:term={int(term)}:pad={padding}:align={alignment}'
                        pairs = [(a, b) for a in positions[0] for b in positions[1] if a < b]
                        if not pairs:
                            seen.add(('walk', layout, 'reaches_angle', 'unavailable'))
                        else:
                            for first, target in pairs:
                                ok = walk(data, first, target, scale, term, padding, alignment)
                                seen.add(('walk', layout, 'reaches_angle', 'yes' if ok else 'no'))


scratch = None
try:
    scratch = Path(tempfile.mkdtemp(dir='/tmp'))
    with zipfile.ZipFile(os.environ['ST2_ZIP']) as archive:
        for number, entry in enumerate(archive.infolist()):
            suffix = Path(entry.filename).suffix.lower()
            if entry.is_dir() or suffix not in ('.par', '.psm', '.asm'):
                continue
            path = scratch / (str(number) + suffix)
            with archive.open(entry) as source, path.open('wb') as dest:
                shutil.copyfileobj(source, dest)
            listing = json.loads(inspect('container', path, '--json'))
            seen = {('coverage', 'files', 'selected', 'yes')}
            for stream in listing['entries']:
                if stream['kind'] == 'stream' and stream['path'].casefold() == 'psmcluster0':
                    scan(inspect('extract', path, stream['path']), seen)
            COUNTS.update(seen)
            path.unlink()
    OUT.mkdir(parents=True, exist_ok=True)
    with (OUT / 'units.counts.tsv').open('w') as dest:
        dest.write('section\tproperty_or_layout\toffset_or_test\tbucket\tfiles\n')
        for key, count in sorted(COUNTS.items()):
            dest.write('\t'.join((*key, str(count))) + '\n')
except Exception:
    raise SystemExit('structure read failed; document text suppressed') from None
finally:
    if scratch is not None:
        shutil.rmtree(scratch)
PY
