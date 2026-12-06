#!/usr/bin/env bash
set -euo pipefail
: "${ST2_ZIP:?ST2_ZIP is required}"
cd "$(dirname "$0")/.."
export PYTHONDONTWRITEBYTECODE=1
python3 - <<'PY'
import bisect
import collections
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import unicodedata
import zipfile

root = Path.cwd()
out = root / '.lane/st2-read6'
source = (root / 'crates/cadmpeg-codec-solidedge/src/settings.rs').read_text()
properties = re.findall(r'const (?:LENGTH|ANGLE)_PROPERTY: &str = "([A-Za-z0-9]+)";', source)
if len(properties) != 2:
    raise SystemExit('unit property allowlist changed')
counts = collections.Counter()
class_counts = collections.Counter()

def run(args):
    result = subprocess.run([str(root / 'zread/bin/cadmpeg'), *map(str, args)],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=120)
    if result.returncode:
        raise ValueError('inspection failed')
    return result.stdout

def u32(b, at):
    return struct.unpack_from('<I', b, at)[0] if 0 <= at <= len(b) - 4 else None

def word_bucket(n):
    return 'absent' if n is None else str(n) if n <= 16 else 'large'

def length_bucket(n):
    if n is None:
        return 'absent'
    if n <= 16:
        return str(n)
    if n <= 512:
        return '17-512'
    if n <= 65535:
        return '513-65535'
    return '65536-plus'

def fields(b, end, prefix, add):
    for offset in (0, 4, 8, 12):
        add(prefix + '_end_plus_' + str(offset),
            word_bucket(u32(b, end + offset)) if end is not None else 'absent')

def walk(b, start, text_test=True):
    pos = start + 16
    records = {}
    count = u32(b, start + 12)
    if count > (len(b) - pos) // 24:
        return records, pos, 'count_bound'
    for ordinal in range(1, count + 1):
        n = u32(b, pos)
        if n is None or not (4 <= n <= 512 and n % 2 == 0) or pos + 4 + n > len(b):
            return records, pos, 'name_length'
        raw = b[pos + 4:pos + 4 + n]
        try:
            name = raw[:-2].decode('utf-16le')
        except UnicodeError:
            return records, pos, 'name_encoding'
        if raw[-2:] != b'\0\0':
            return records, pos, 'name_terminator'
        if text_test and (not name or any(unicodedata.category(c) == 'Cc' for c in name)):
            return records, pos, 'name_text'
        end = pos + 4 + n
        width = {1: 4, 2: 4, 4: 8, 6: 4}.get(u32(b, end + 8))
        if width is None:
            return records, pos, 'type'
        if end + 12 + width > len(b):
            return records, pos, 'value_bounds'
        records[pos + 4] = ordinal
        pos = end + 12 + width
    return records, None, 'closed'

def scan(b, seen):
    headers = []
    at = 0
    while True:
        start = b.find(b'\0\0\0\0QQ', at)
        if start < 0:
            break
        if start + 16 <= len(b):
            headers.append(start)
        at = start + 1
    cache = {}
    relaxed = {}
    for start in headers:
        if u32(b, start + 8) != 2:
            continue
        cache[start] = walk(b, start)
        relaxed[start] = walk(b, start, text_test=False)
        _, failed, status = cache[start]
        seen.add(('all', '2', 'all', 'relaxed_walk', relaxed[start][2]))
        seen.add(('all', '2', 'all', 'relaxed_closed',
                  'yes' if relaxed[start][2] == 'closed' else 'no'))
        if failed is None:
            continue
        n = u32(b, failed)
        if n is None or not (4 <= n <= 512 and n % 2 == 0) or failed + 4 + n > len(b):
            seen.add(('all', '2', 'all', 'failed_test', 'other'))
            continue
        raw = b[failed + 4:failed + 4 + n - 2]
        units = struct.unpack('<' + 'H' * (len(raw) // 2), raw)
        failures = set()
        try:
            raw.decode('utf-16le')
        except UnicodeError:
            failures.add('lone_surrogate')
        if any(u < 32 for u in units):
            failures.add('below_32')
        if any(127 <= u <= 159 for u in units):
            failures.add('127-159')
        for failure in failures or {'other'}:
            seen.add(('all', '2', 'all', 'failed_test', failure))
        for u in units:
            cls = ('ASCII_letter' if 65 <= u <= 90 or 97 <= u <= 122 else
                   'digit' if 48 <= u <= 57 else 'space' if u == 32 else
                   'punctuation' if 33 <= u <= 126 else
                   'Latin1_160_plus' if 160 <= u <= 255 else
                   'surrogate' if 0xD800 <= u <= 0xDFFF else
                   'control' if u < 32 or 127 <= u <= 159 else 'other_BMP')
            class_counts[cls] += 1
    for name in properties:
        raw = name.encode('utf-16le')
        at = 0
        while True:
            found = b.find(raw, at)
            if found < 0:
                break
            at = found + 1
            h = bisect.bisect_right(headers, found) - 1
            start = headers[h] if h >= 0 else None
            index = str(u32(b, start + 8)) if start is not None else 'absent'
            if start is not None and start not in cache:
                cache[start] = walk(b, start)
            records, failed, status = cache[start] if start is not None else ({}, None, 'no_header')
            ordinal = str(records[found]) if found in records else 'fails before' if failed is not None else 'outside_walk'
            def add(field, bucket):
                seen.add((name, index, ordinal, field, bucket))
            add('walk', status)
            if start is not None and u32(b, start + 8) == 2:
                rr, _, _ = relaxed[start]
                exact = (found in rr and u32(b, found - 4) == len(raw) + 2
                         and b[found + len(raw):found + len(raw) + 2] == b'\0\0')
                add('relaxed_record_name', 'yes' if exact else 'no')
                if exact:
                    add('relaxed_record_ordinal', str(rr[found]))
            if start is not None:
                add('distance_from_header_64', str(((found - start) // 64) * 64))
                for offset in (4, 8, 12, 16, 20, 24):
                    value = u32(b, found - offset)
                    bucket = (str(value) if value is not None and value <= 16 else
                              'equals_name_bytes_incl_terminator' if value == len(raw) + 2 else
                              'equals_name_chars' if value == len(name) else
                              'absent' if value is None else 'large')
                    add('name_start_minus_' + str(offset), bucket)
            n = u32(b, found - 4)
            add('preceding_u32', 'equals_len_with_term' if n == len(raw) + 2 else
                'equals_len_without' if n == len(raw) else 'other')
            # The name end includes the terminator, as in the record layout.
            fields(b, found + len(raw) + 2, 'unit_name', add)
            add('unit_terminator', 'yes' if b[found + len(raw):found + len(raw) + 2] == b'\0\0' else 'no')
            if failed is not None:
                n = u32(b, failed)
                add('failed_name_bytes', length_bucket(n))
                end = failed + 4 + n if n is not None else None
                fields(b, end, 'failed_name', add)

scratch = None
try:
    scratch = Path(tempfile.mkdtemp(dir='/tmp'))
    with zipfile.ZipFile(os.environ['ST2_ZIP']) as archive:
        for i, entry in enumerate(archive.infolist()):
            ext = Path(entry.filename).suffix.lower()
            if entry.is_dir() or ext not in ('.par', '.psm', '.asm'):
                continue
            path = scratch / (str(i) + ext)
            with archive.open(entry) as src, path.open('wb') as dst:
                shutil.copyfileobj(src, dst)
            listing = json.loads(run(['inspect', 'container', path, '--json']))
            seen = set()
            for stream in listing['entries']:
                if stream['kind'] == 'stream' and stream['path'].casefold() == 'psmcluster0':
                    scan(run(['inspect', 'extract', path, stream['path']]), seen)
            counts.update(seen)
            path.unlink()
    out.mkdir(parents=True, exist_ok=True)
    with (out / 'units.counts.tsv').open('w') as f:
        f.write('property\tset_index\trecord_ordinal\tfield\tbucket\tfiles\n')
        for key, count in sorted(counts.items()):
            f.write('\t'.join(map(str, (*key, count))) + '\n')
    with (out / 'classes.counts.tsv').open('w') as f:
        f.write('class\tcode_units\n')
        for cls in ('ASCII_letter', 'digit', 'space', 'punctuation',
                    'Latin1_160_plus', 'other_BMP', 'control', 'surrogate'):
            f.write(f'{cls}\t{class_counts[cls]}\n')
except Exception:
    raise SystemExit('structure read failed; document text suppressed') from None
finally:
    if scratch is not None:
        shutil.rmtree(scratch)
PY
