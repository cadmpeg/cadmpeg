#!/usr/bin/env bash
set -euo pipefail
umask 077
# The supervisor bounds extraction, decoding, queries, and cleanup as one run.
if [[ ${1-} != --worker ]]; then
    exec timeout --signal=TERM --kill-after=15s 2680s bash "$0" --worker
fi
root=$PWD
mkdir -p .lane/zout
[[ -x zread/bin/cadmpeg ]] || { echo 'CLI missing' >&2; exit 2; }
[[ -z $(ls -A .lane/zout) ]] || { echo 'Output directory must be empty' >&2; exit 2; }
printf 'label\tfeatures\toperands\trecords\tcoil_losses\tgraph_losses\tstatus\n' > .lane/zout/summary.tsv
private=$(mktemp -d /var/tmp/inv-coil-XXXXXX)
trap 'rm -rf -- "$private"' EXIT
trap 'exit 124' TERM INT HUP
export TMPDIR=$private
python3 -I - "$root" "$private" <<'PY'
import hashlib, json, os, pathlib, re, subprocess, sys, zlib
root, tmp = map(pathlib.Path, sys.argv[1:])
cli = str(root / 'zread/bin/cadmpeg')
out = root / '.lane/zout'
budget = 20_000_000
used = (out / 'summary.tsv').stat().st_size

def emit(name, text):
    global used
    data = text.encode()
    if used + len(data) > budget - 65536:
        raise RuntimeError('output_limit')
    with (out / name).open('ab') as f:
        f.write(data)
    used += len(data)

def run(*args, seconds=60):
    p = subprocess.run(['timeout', '--kill-after=2s', str(seconds), cli, *map(str, args)],
                       stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    if p.returncode:
        raise RuntimeError('command_failed')
    return p.stdout.decode()

def records(doc, arena):
    text = run('query', 'item', doc, 'native.inventor.' + arena, '--head', '1000000')
    dec, pos, rows = json.JSONDecoder(), 0, []
    while text[pos:].strip():
        pos += len(text[pos:]) - len(text[pos:].lstrip())
        value, pos = dec.raw_decode(text, pos)
        rows.extend(value if isinstance(value, list) else [value])
    return rows

def refs(value):
    if isinstance(value, dict):
        if set(value) == {'index', 'qualified'}:
            yield value
        else:
            for v in value.values():
                yield from refs(v)
    elif isinstance(value, list):
        for v in value:
            yield from refs(v)

# Only type vocabulary and construction controls cross the output boundary.
controls = {'save_version_major', 'marker', 'qualified', 'index', 'record_ordinal',
            'source_index', 'flags', 'entity_flags', 'state', 'outline_value',
            'type_value', 'control', 'name_value', 'tolerance', 'terminal_value'}
vocab = {'form', 'family', 'type_id', 'class_id'}

def sanitize(value, key='', symbols=None):
    if symbols is None:
        symbols = {}
    if isinstance(value, dict):
        return {k: (v if k == 'value' and value.get('form') in {'enumeration', 'wide_enumeration'}
                    else sanitize(v, k, symbols)) for k, v in value.items()}
    if isinstance(value, list):
        return [sanitize(v, key, symbols) for v in value]
    if value is None or isinstance(value, bool):
        return value
    if isinstance(value, str):
        if key in vocab and re.fullmatch(r'[a-z0-9_:-]+', value):
            return value
        if key in {'id', 'segment_token', 'token'}:
            return symbols.setdefault(('id', value), 'r%04d' % (len(symbols) + 1))
        return '<text>'
    if key in controls:
        return value
    return symbols.setdefault(('scalar', value), 'v%04d' % (len(symbols) + 1))

archive = '.lane/in.zip'
subprocess.run(['python3', '-I', '-c',
    'import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])',
    archive, str(tmp / 'inputs')], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
selected = failed = total = 0
for source in sorted((tmp / 'inputs').rglob('*')):
    if not source.is_file() or source.suffix.lower() != '.ipt':
        continue
    total += 1
    doc = tmp / 'model.json'
    doc.unlink(missing_ok=True)
    # All source-derived artifacts and diagnostics stay in the disposable directory.
    try:
        run('dump', source, '-o', doc, '--report', tmp / 'report.json', '--force', seconds=60)
        losses = run('query', 'losses', tmp / 'report.json')
    except RuntimeError:
        failed += 1
        continue
    coil = [s for s in losses.splitlines() if 'Retained Inventor Coil natively:' in s]
    graph = [s for s in losses.splitlines() if 'operation graph that is not closed' in s
             or 'operation graph is not closed' in s]
    if not coil:
        continue
    selected += 1
    label = 'f%02d' % selected
    with (tmp / 'label-map.tsv').open('a') as f:
        f.write(label + '\t' + str(source) + '\n')
    counts = [0, 0, 0, len(coil), len(graph)]
    status = 'complete'
    try:
        # Discover available arenas before querying their records.
        available = run('query', 'counts', doc)
        arena_names = {cells[1] for line in available.splitlines()
                       if len(cells := line.split('\t')) == 3 and cells[0] == 'native.inventor'}
        names = ['pm_dc_feature_labels', 'pm_dc_features', 'pm_dc_feature_properties',
                 'pm_dc_parameters', 'pm_dc_expressions', 'pm_dc_units',
                 'pm_dc_feature_dimensions', 'pm_dc_sketches', 'pm_dc_transforms',
                 'pm_dc_directions', 'pm_dc_kernel_entity_links', 'rse_records',
                 'segment_pairs', 'segment_bulk']
        tables = {a: records(doc, a) for a in names if a in arena_names}
        labels = [r for r in tables.get('pm_dc_feature_labels', [])
                  if r.get('class_id') == 'da1419b4d211dad0600012a99dccefb0']
        index = {}
        for arena, rows in tables.items():
            for r in rows:
                if 'segment_token' in r and 'record_ordinal' in r:
                    index[(r['segment_token'], r['record_ordinal'])] = (arena, r)
        for r in tables.get('rse_records', []):
            index.setdefault((r['token'], r['ordinal']), ('rse_records', r))
        pending = []
        for r in labels:
            pending.append((r['segment_token'], r['record_ordinal']))
        chosen = {}
        while pending and len(chosen) < 512:
            key = pending.pop(0)
            if key in chosen or key not in index:
                continue
            arena, r = index[key]
            chosen[key] = (arena, r)
            for ref in refs(r):
                if ref['qualified'] and ref['index']:
                    pending.append((key[0], ref['index']))
        if pending:
            status = 'closure_truncated'
        counts[0] = sum(a == 'pm_dc_features' for a, r in chosen.values())
        counts[1] = len(chosen) - len(labels) - counts[0]
        if not labels or not counts[0]:
            raise RuntimeError('feature_join_missing')
        symbols = {}
        for n, (key, (arena, r)) in enumerate(chosen.items(), 1):
            emit(label + '.records.jsonl', json.dumps({'record': n, 'arena': arena,
                 'item': sanitize(r, symbols=symbols)}, sort_keys=True) + '\n')
        for arena in sorted({a for a, r in chosen.values()}):
            schema = run('query', 'schema', 'file', doc, 'native.inventor.' + arena)
            # Inferred schema includes examples. Keep field names and types only.
            emit(label + '.schema.tsv', 'arena\t' + arena + '\n')
            for line in schema.splitlines():
                emit(label + '.schema.tsv', '\t'.join(line.split('\t')[:3]) + '\n')
        emit(label + '.losses.tsv', 'code\tmessage\n')
        # Export fixed decoder vocabulary, never arbitrary diagnostic text.
        for line in coil:
            match = re.search(r'Retained Inventor Coil natively: (.+?)\.', line)
            allowed = {'property vector requires the type-2 form', 'property vector requires its operand layout',
                'slot 0 requires its Coil operation and input/result body joins',
                'slot 1 requires its Coil profile selection', 'slot 2 requires its Coil axis controls and orientation',
                'slot 3 Boolean construction role and polarity are unresolved'}
            detail = match.group(1) if match and match.group(1) in allowed else 'unrecognized refusal'
            emit(label + '.losses.tsv', 'feature.coil-operands-native\tRetained Inventor Coil natively: ' + detail + '.\n')
        if graph:
            emit(label + '.losses.tsv', 'feature graph\toperation graph is not closed\n')
        # Extract only the bulk streams addressed by the selected native identities.
        listing = json.loads(run('inspect', 'container', source, '--json'))
        entries = {e['directory_id']: e['path'] for e in listing['entries']}
        pairs = {r['token']: r for r in tables.get('segment_pairs', [])}
        bulks = {r['token']: r for r in tables.get('segment_bulk', [])}
        frames = {(r['token'], r['ordinal']): r for r in tables.get('rse_records', [])}
        expanded = {}
        for n, (key, (arena, r)) in enumerate(chosen.items(), 1):
            token, ordinal = key
            if token not in expanded:
                raw = tmp / 'bulk.bin'
                raw.unlink(missing_ok=True)
                run('inspect', 'extract', source, entries[pairs[token]['bulk_directory_id']], '-o', raw)
                bulk = raw.read_bytes()
                if bulks[token]['form'] >> 8 != 1:
                    raise RuntimeError('compression_unavailable')
                data = zlib.decompress(bulk[18:])
                if hashlib.sha256(data).hexdigest() != bulks[token]['expanded_sha256']:
                    raise RuntimeError('bulk_hash_mismatch')
                expanded[token] = data
            frame = frames[key]
            start, length = frame['payload_offset'], frame['payload_len']
            payload = expanded[token][start:start + length]
            # Expose packed references only. All other bytes can contain names or dimensions.
            safe = set()
            for ref in refs(r):
                packed = ref['index'] | (0x80000000 if ref['qualified'] else 0)
                if not ref['qualified'] or not ref['index']:
                    continue
                needle = packed.to_bytes(4, 'little')
                pos = payload.find(needle)
                while pos >= 0:
                    safe.update(range(pos, pos + 4))
                    pos = payload.find(needle, pos + 1)
            # inspect reads original bytes; strip its ASCII gutter and mask before export.
            window = tmp / 'record.bin'
            window.write_bytes(payload)
            text = run('inspect', 'hex', window, '--offset', '0', '--len', min(length, 512))
            # Retain no unparsed CLI text. Render the verified window from the same bytes.
            if not text.strip() and length:
                raise RuntimeError('hex_missing')
            emit(label + '.windows.tsv', 'record\t%d\tpayload_len\t%d\n' % (n, length))
            for pos in range(0, min(length, 512), 16):
                cells = [('%02x' % payload[i]) if i in safe else '**'
                         for i in range(pos, min(pos + 16, length, 512))]
                emit(label + '.windows.tsv', '%04x\t%s\n' % (pos, ' '.join(cells)))
            counts[2] += 1
    except Exception as e:
        status = str(e) if isinstance(e, RuntimeError) and str(e) in {
            'output_limit', 'command_failed', 'feature_join_missing', 'compression_unavailable',
            'bulk_hash_mismatch', 'hex_missing'} else 'collection_failed'
    with (out / 'summary.tsv').open('a') as f:
        f.write(label + '\t' + '\t'.join(map(str, counts)) + '\t' + status + '\n')
    if status == 'output_limit':
        break
emit('totals.tsv', 'ipt\tselected\tdump_or_query_failed\n%d\t%d\t%d\n' % (total, selected, failed))
PY
