#!/usr/bin/env bash
set -euo pipefail
: "${ST2_ZIP:?ST2_ZIP is required}"
cd "$(dirname "$0")/.."
export PYTHONDONTWRITEBYTECODE=1
python3 - <<'PY'
import collections
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import zipfile

root = Path.cwd()
out = root / '.lane/st2-read4'
source = (root / 'crates/cadmpeg-codec-solidedge/src/settings.rs').read_text()
properties = re.findall(r'const (?:LENGTH|ANGLE)_PROPERTY: &str = "([A-Za-z0-9]+)";', source)
if len(properties) != 2:
    raise SystemExit('unit property allowlist changed')
spec = (root / 'docs/formats/solidedge.md').read_text()
known = {'JSitesList', 'PSMroots', 'FamilyInfo', 'FOAPublishData', 'PSMcluster0'}
known.update(re.findall(r'`([A-Za-z][A-Za-z0-9]+)`', spec.split('## 3.')[0]))
known = {name.casefold(): name for name in known}
sets = collections.Counter()
names = collections.Counter()

def run(args):
    result = subprocess.run([str(root / 'zread/bin/cadmpeg'), *map(str, args)],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=120)
    if result.returncode:
        raise ValueError('inspection failed')
    return result.stdout

def u32(b, at):
    return struct.unpack_from('<I', b, at)[0] if 0 <= at <= len(b) - 4 else None

def bucket(n):
    if n is None:
        return 'absent'
    if n <= 16:
        return str(n)
    if n <= 512:
        return '17-512'
    if n <= 65535:
        return '513-65535'
    return '65536-plus'

def candidate(n):
    return str(n) if n is not None and n <= 16 else 'other'

def stream_class(name):
    if name.casefold() in known:
        return known[name.casefold()]
    if re.fullmatch(r'PSMcluster[0-9]+', name):
        return 'PSMcluster'
    if re.fullmatch(r'PSMspacemap/0x[0-9a-fA-F]{8}', name):
        return 'PSMspacemap'
    return 'other'

def walk(b, start, count):
    pos = start + 16
    if count > (len(b) - pos) // 24:
        return None
    for _ in range(count):
        n = u32(b, pos)
        if n is None or not (4 <= n <= 512 and n % 2 == 0 and pos + 16 + n <= len(b)):
            return None
        raw = b[pos + 4:pos + 4 + n]
        try:
            name = raw[:-2].decode('utf-16le')
        except UnicodeError:
            return None
        if raw[-2:] != b'\0\0' or not name or any(ord(c) < 32 or 127 <= ord(c) <= 159 for c in name):
            return None
        width = {1: 4, 2: 4, 4: 8, 6: 4}.get(u32(b, pos + n + 12))
        if width is None or pos + n + 16 + width > len(b):
            return None
        pos += n + 16 + width
    return pos

def scan(b, file_id):
    at = 0
    ordinal = 0
    while True:
        start = b.find(b'\0\0\0\0QQ', at)
        if start < 0 or start + 16 > len(b):
            return
        index, count = struct.unpack_from('<II', b, start + 8)
        end = walk(b, start, count)
        # Candidate fields use bounded buckets.
        key = (file_id, ordinal, index, 'yes' if end is not None else 'no')
        sets[(*key, 'walk', 'closed' if end is not None else 'open')] += 1
        if end is None:
            pos = start + 16
            n = u32(b, pos)
            sets[(*key, 'first_name_bytes', bucket(n))] += 1
            for offset in (0, 4, 8, 12):
                value = u32(b, pos + 4 + n + offset) if n is not None else None
                sets[(*key, 'type_at_name_end_plus_' + str(offset), candidate(value))] += 1
        ordinal += 1
        at = end if end is not None else start + 1

def write(name, header, rows):
    with (out / (name + '.counts.tsv')).open('w') as f:
        f.write('\t'.join(header) + '\n')
        for key, count in sorted(rows.items()):
            f.write('\t'.join(map(str, (*key, count))) + '\n')

scratch = Path(tempfile.mkdtemp(dir=root / '.lane'))
try:
    with zipfile.ZipFile(os.environ['ST2_ZIP']) as archive:
        for i, entry in enumerate(archive.infolist()):
            ext = Path(entry.filename).suffix.lower()
            if entry.is_dir() or ext not in ('.par', '.psm', '.asm'):
                continue
            path = scratch / (str(i) + ext)
            with archive.open(entry) as src, path.open('wb') as dst:
                shutil.copyfileobj(src, dst)
            listing = json.loads(run(['inspect', 'container', path, '--json']))
            for entry in listing['entries']:
                if entry['kind'] != 'stream':
                    continue
                stream = entry['path']
                b = run(['inspect', 'extract', path, stream])
                cls = stream_class(stream)
                for name in properties:
                    names[(i, cls, name)] += b.count(name.encode('utf-16le'))
                if stream.casefold() == 'psmcluster0':
                    scan(b, i)
    out.mkdir(parents=True, exist_ok=True)
    write('sets', ('file', 'set_ordinal', 'set_index', 'walks_closed', 'field', 'bucket', 'count'), sets)
    write('names', ('file', 'stream_class', 'property', 'occurrences'), names)
except Exception:
    raise SystemExit('structure read failed; document text suppressed') from None
finally:
    shutil.rmtree(scratch)
PY
