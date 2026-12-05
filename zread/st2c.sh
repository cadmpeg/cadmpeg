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
binary = root / 'zread/bin/cadmpeg'
out = root / '.lane/st2-read3'
# Output names come from source literals, never from document text.
source = '\n'.join(p.read_text() for p in (root / 'crates').glob('*/src/**/*.rs'))
rules = set(re.findall(r'"([a-z][a-z0-9_/]*\.[a-z0-9-]+)"', source))
check_source = (root / 'crates/cadmpeg-ir/src/report/check.rs').read_text()
kinds = set(re.findall(r'nonblank_literal!\("([a-z_]+)"\)', check_source))
spec = (root / 'docs/formats/solidedge.md').read_text()
known_streams = {'JSitesList', 'PSMroots', 'FamilyInfo', 'FOAPublishData', 'PSMcluster0'}
known_streams.update(re.findall(r'`([^`\n]+)`', spec.split('## 3.')[0]))
# Only literal stream names in the reader extend the stream classes.
for p in (root / 'crates/cadmpeg-codec-solidedge/src').glob('*.rs'):
    known_streams.update(re.findall(r'"((?:PSM|JSites|FamilyInfo|FOAPublishData)[A-Za-z0-9]+)"', p.read_text()))
known_streams = {n.casefold(): n for n in known_streams if re.fullmatch(r'[A-Za-z][A-Za-z0-9]+', n)}
properties = ('DefaultDistancePrimary', 'DefaultAnglePrimary')
units = collections.Counter()
streams = collections.Counter()
findings = collections.Counter()
status = collections.Counter()

def run(args, allowed=(0,)):
    p = subprocess.run([str(binary), *map(str, args)], stdout=subprocess.PIPE,
                       stderr=subprocess.DEVNULL, timeout=120)
    if p.returncode not in allowed:
        raise ValueError('command failed')
    return p

def u32(b, at):
    return struct.unpack_from('<I', b, at)[0]

def scan(b):
    headers = closed = closed2 = candidate2 = 0
    counts = []
    seen = {n: set() for n in properties}
    at = 0
    while True:
        start = b.find(b'\0\0\0\0QQ', at)
        if start < 0 or start + 16 > len(b):
            break
        headers += 1
        index, count = struct.unpack_from('<II', b, start + 8)
        candidate2 += index == 2
        pos = start + 16
        valid = count <= (len(b) - pos) // 24
        for _ in range(count if valid else 0):
            if pos + 4 > len(b):
                valid = False
                break
            n = u32(b, pos)
            if not (4 <= n <= 512 and n % 2 == 0 and pos + 16 + n <= len(b)):
                valid = False
                break
            raw = b[pos + 4:pos + 4 + n]
            try:
                name = raw[:-2].decode('utf-16le', errors='strict')
            except UnicodeError:
                valid = False
                break
            if raw[-2:] != b'\0\0' or not name or any(ord(c) < 32 or 127 <= ord(c) <= 159 for c in name):
                valid = False
                break
            typ = u32(b, pos + 12 + n)
            if index == 2 and name in seen:
                seen[name].add(typ)
            width = {1: 4, 2: 4, 4: 8, 6: 4}.get(typ)
            if width is None or pos + 16 + n + width > len(b):
                valid = False
                break
            pos += 16 + n + width
        if valid:
            closed += 1
            if index == 2:
                closed2 += 1
                counts.append(count)
            at = pos
        else:
            at = start + 1
    return headers, closed, candidate2, closed2, counts, seen

def stream_class(name):
    if name.casefold() in known_streams:
        return known_streams[name.casefold()]
    if re.fullmatch(r'PSMcluster[0-9]+', name):
        return 'PSMcluster'
    if re.fullmatch(r'PSMspacemap/0x[0-9a-fA-F]{8}', name):
        return 'PSMspacemap'
    return 'other'

def write(name, header, rows):
    with (out / (name + '.counts.tsv')).open('w') as f:
        f.write('\t'.join(header) + '\n')
        for key, count in sorted(rows.items()):
            f.write('\t'.join(map(str, (*key, count))) + '\n')

scratch = Path(tempfile.mkdtemp(dir='/tmp'))
try:
    with zipfile.ZipFile(os.environ['ST2_ZIP']) as archive:
        # Numeric destinations prevent member paths from controlling extraction.
        for i, entry in enumerate(archive.infolist()):
            ext = Path(entry.filename).suffix.lower()
            if entry.is_dir() or ext not in ('.par', '.psm', '.asm'):
                continue
            path = scratch / (str(i) + ext)
            with archive.open(entry) as src, path.open('wb') as dst:
                shutil.copyfileobj(src, dst)
            listing = json.loads(run(['inspect', 'container', path, '--json']).stdout)
            names = [e['path'] for e in listing['entries'] if e['kind'] == 'stream']
            classes = collections.Counter(map(stream_class, names))
            for cls, count in classes.items():
                streams[(ext, 'streams', cls)] += count
                streams[(ext, 'files_with_stream_class', cls)] += 1
            folded = {n.casefold() for n in names}
            missing = False
            for required in ('JSitesList', 'PSMroots', 'PSMcluster0'):
                present = required.casefold() in folded
                streams[(ext, 'required_present' if present else 'required_missing', required)] += 1
                missing |= not present
            streams[(ext, 'expected_required_list_differs', 'yes' if missing else 'no')] += 1
            streams[(ext, 'unclassified_streams_present', 'yes' if classes['other'] else 'no')] += 1
            cluster = next((n for n in names if n.casefold() == 'psmcluster0'), None)
            units[(ext, 'PSMcluster0', 'yes' if cluster else 'no')] += 1
            b = run(['inspect', 'extract', path, cluster]).stdout if cluster else b''
            headers, closed, candidate2, closed2, counts, seen = scan(b)
            for metric, value in [('header_present', 'yes' if headers else 'no'),
                                  ('headers', headers), ('sets_closed', closed),
                                  ('set2_candidate_present', 'yes' if candidate2 else 'no'),
                                  ('set2_present', 'yes' if closed2 else 'no')]:
                units[(ext, metric, value)] += 1
            for count in counts:
                units[(ext, 'set2_record_count', count)] += 1
            for name, types in seen.items():
                units[(ext, name, 'yes' if types else 'no')] += 1
                for typ in types:
                    units[(ext, name + '_type', typ)] += 1
            p = run(['check', path, '--json'], (0, 1))
            report = json.loads(p.stdout)
            fs = report['check_report']['findings']
            unique = set()
            for finding in fs:
                rule, kind, severity = (finding['rule'], finding['check'], finding['severity'])
                if rule not in rules or kind not in kinds or severity not in ('info', 'warning', 'error', 'blocking'):
                    raise ValueError('finding outside source allowlist')
                unique.add((rule, kind, severity))
            for rule, kind, severity in unique:
                findings[(ext, p.returncode, rule, kind, severity)] += 1
            status[(ext, p.returncode)] += 1
    out.mkdir(parents=True, exist_ok=True)
    write('units', ('extension', 'structure', 'state_or_count_or_type', 'files_or_sets'), units)
    write('streams', ('extension', 'metric', 'class_or_state', 'count'), streams)
    write('findings', ('extension', 'exit', 'rule', 'check', 'severity', 'files'), findings)
    write('check', ('extension', 'exit', 'files'), status)
except Exception:
    raise SystemExit('ST2 read failed; no document text emitted') from None
finally:
    shutil.rmtree(scratch)
PY
