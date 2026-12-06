#!/usr/bin/env bash
set -euo pipefail
: "${ST2_ZIP:?ST2_ZIP must name the input ZIP}"
python3 - <<'PY'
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
import zipfile

ROOT = Path.cwd()
OUT = ROOT / '.lane/st2-read8'
NAMES = ('DefaultDistancePrimary', 'DefaultAnglePrimary')
COUNTS = collections.Counter()
FILES = collections.Counter()
LETTERS = re.compile(rb'(?:[A-Za-z]\x00){6,}')


def read_int(data, pos, width=4):
    if pos < 0 or pos + width > len(data):
        return None
    return int.from_bytes(data[pos:pos + width], 'little')


def bucket(value):
    if value is None:
        return 'absent'
    return str(value) if value <= 64 else 'large'


def inspect(*args):
    result = subprocess.run([str(ROOT / 'zread/bin/cadmpeg'), 'inspect', *map(str, args)],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=120)
    if result.returncode:
        raise ValueError
    return result.stdout


def scan(data, counts):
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
        block = data[header:limit]
        counts[('coverage', 'set2', 'headers', 'present')] += 1
        positions = []
        for name in NAMES:
            raw = name.encode('utf-16le') + b'\0\0'
            hits = []
            at = 0
            while True:
                at = block.find(raw, at)
                if at < 0:
                    break
                hits.append(at)
                at += len(raw)
            counts[('coverage', name, 'matches', str(len(hits)))] += 1
            positions.append(hits)
            for at in hits:
                end = at + len(raw)
                next_byte = end
                while next_byte < len(block) and block[next_byte] == 0:
                    next_byte += 1
                counts[('zero_run', name, 'bytes', str(next_byte - end))] += 1
                for modulus in (2, 4, 8, 16):
                    counts[('name_start', name, f'mod{modulus}',
                            str((header + at) % modulus))] += 1
                value = read_int(block, next_byte)
                counts[('next_u32', name, 'offset_from_name',
                        str(next_byte - at) if value is not None else 'absent')] += 1
                counts[('next_u32', name, 'value', bucket(value))] += 1
                real_ok = False
                if next_byte + 8 <= len(block):
                    real = struct.unpack_from('<d', block, next_byte)[0]
                    real_ok = math.isfinite(real) and 1e-9 <= abs(real) <= 1e9
                counts[('next_u32', name, 'finite_f64_in_range',
                        'yes' if real_ok else 'no')] += 1
                following = read_int(block, next_byte + 4)
                counts[('next_u32', name, 'following_u32_in_0_64',
                        'yes' if following is not None and following <= 64 else 'no')] += 1
                if name == NAMES[0]:
                    for offset in (-16, -12, -8):
                        counts[('before_name', name, str(offset),
                                bucket(read_int(block, at + offset)))] += 1
        for first in positions[0]:
            for last in positions[1]:
                if first >= last:
                    continue
                distance = last - first
                counts[('name_distance', 'distance_to_angle', 'bytes', str(distance))] += 1
                for modulus in (2, 4, 8, 16, 32, 64, 128, 256, 512):
                    counts[('name_distance', 'distance_to_angle', f'mod{modulus}',
                            str(distance % modulus))] += 1
                start = first + len(NAMES[0].encode('utf-16le')) + 2
                other = [m.start() for m in LETTERS.finditer(block, start, last)]
                counts[('other_strings', 'distance_to_angle', 'count', str(len(other)))] += 1
                starts = [first, *other, last]
                for a, b in zip(starts, starts[1:]):
                    counts[('string_gaps', 'including_unit_endpoints', 'bytes', str(b - a))] += 1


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
            counts = collections.Counter({('coverage', 'files', 'selected', 'yes'): 1})
            for stream in listing['entries']:
                if stream['kind'] == 'stream' and stream['path'].casefold() == 'psmcluster0':
                    scan(inspect('extract', path, stream['path']), counts)
            COUNTS.update(counts)
            FILES.update(counts.keys())
            path.unlink()
    OUT.mkdir(parents=True, exist_ok=True)
    with (OUT / 'units.counts.tsv').open('w') as dest:
        dest.write('section\tproperty\tmeasurement\tbucket\toccurrences\tfiles\n')
        for key, count in sorted(COUNTS.items()):
            dest.write('\t'.join((*key, str(count), str(FILES[key]))) + '\n')
except Exception:
    raise SystemExit(1) from None
finally:
    if scratch is not None:
        shutil.rmtree(scratch)
PY
