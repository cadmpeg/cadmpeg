#!/usr/bin/env bash
set -eu
: "${V9_ZIP:?V9_ZIP is required}"
: "${ST2_ZIP:?ST2_ZIP is required}"
cd "$(dirname "$0")/.."
export PYTHONDONTWRITEBYTECODE=1
python3 - <<'PYTHON'
import sys
try:
    import collections
    import json
    import os
    from pathlib import Path
    import re
    import shutil
    import struct
    import subprocess
    import tempfile
    import tomllib
    
    binary = str(Path('zread/bin/cadmpeg').resolve())
    out = Path('.lane/asmprobe2')
    out.mkdir(parents=True, exist_ok=True)
    with open('docs/layouts/solidedge.toml', 'rb') as source:
        layout = {r['name']: {f['name']: f['offset'] for f in r.get('field', [])}
                  for r in tomllib.load(source)['record']}
    count_at = layout['references_collection']['count']
    placement = layout['assembly_reference']
    
    
    def run(*args):
        result = subprocess.run([binary, 'inspect', *map(str, args)],
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                timeout=60, check=False)
        if result.returncode:
            raise ValueError('inspect failed')
        return result.stdout
    
    
    def entries(path):
        return json.loads(run('container', path, '--json'))['entries']
    
    
    def extract(path, member):
        return run('extract', path, member)
    
    
    def u16(b, p):
        return struct.unpack_from('<H', b, p)[0]
    
    
    def u32(b, p):
        return struct.unpack_from('<I', b, p)[0]
    
    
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
            assert decl < len(names)
            name = names[decl]
            assert re.fullmatch(r'[A-Za-z_][A-Za-z0-9_ :.-]*', name)
            result[name].append(data)
        return result
    
    
    def entry_name(entry):
        name = entry.get('name') or entry.get('path')
        if not isinstance(name, str):
            raise ValueError('entry name absent')
        return name
    
    
    def pattern(name):
        if re.fullmatch(r'JSite[0-9]+', name):
            return 'JSite<N>'
        if name == '\x01Ole':
            return r'\x01Ole'
        matches = [word for word in ('Ole', 'Link', 'Moniker', 'Attach')
                   if word.lower() in name.lower()]
        return '+'.join(matches) if matches else 'other'
    
    
    for label, variable in [('v9', 'V9_ZIP'), ('st2', 'ST2_ZIP')]:
        counts = collections.Counter()
        scratch = Path(tempfile.mkdtemp(dir=str(out.resolve())))
        try:
            archive = Path(os.environ[variable]).resolve()
            assemblies = [entry_name(e) for e in entries(archive)
                          if entry_name(e).lower().endswith('.asm')]
            if not assemblies:
                raise ValueError('no assemblies')
            for ordinal, member in enumerate(assemblies):
                path = scratch / str(ordinal)
                path.write_bytes(extract(archive, member))
                directory = entries(path)
                streams = {name: extract(path, name) for name in
                           ['PSMtypetable', 'PSMspacemap/0x00000000', 'PSMcluster0']}
                objects = records(streams)
                by_id = {}
                for name, group in objects.items():
                    for data in group:
                        ident = u32(data, 4)
                        assert ident not in by_id
                        by_id[ident] = name
                refs = objects['CLSID_JAsmReference']
                sites = objects['CLSID_JSite']
                counts[('files',)] += 1
                roots = [entry_name(e) for e in directory
                         if e.get('kind') == 'stream' and '/' not in entry_name(e)]
                site_roots = {entry_name(e).split('/')[0] for e in directory
                              if re.fullmatch(r'JSite[0-9]+', entry_name(e).split('/')[0])}
                if label == 'v9':
                    for name, group in objects.items():
                        if any(word in name for word in
                               ('Asm', 'Ref', 'Occ', 'Site', 'Link', 'Member', 'Comp', 'Moniker', 'Ole')):
                            counts[('cluster-class', name)] += len(group)
                    for name in roots:
                        counts[('root-stream', pattern(name))] += 1
                    # Root storage classes include sites whose streams are nested.
                    for name in site_roots:
                        counts[('root-storage', pattern(name))] += 1
                    collections_ = objects['References Collection Object']
                    counts[('collection-absent',)] += int(not collections_)
                    for data in collections_:
                        declared = u32(data, count_at)
                        starts = [('current', count_at + 4 + (declared + 7) // 8)]
                        starts += [(str(k), count_at + 4 + k) for k in range(17)]
                        for offset, start in starts:
                            room = max(0, (len(data) - start) // 4)
                            counts[('collection-id', offset, 'truncated')] += max(0, declared - room)
                            for index in range(min(declared, room)):
                                target = by_id.get(u32(data, start + 4 * index), 'missing')
                                counts[('collection-id', offset, target)] += 1
                else:
                    no_sites = not sites and not site_roots
                    counts[('site-group', 'none' if no_sites else 'present')] += 1
                    if no_sites:
                        for name in roots:
                            counts[('no-sites-root-stream', pattern(name))] += 1
                    all_sites = True
                    for data in refs:
                        if len(data) < placement['site'] + 4:
                            target = 'truncated'
                        else:
                            site = u32(data, placement['site'])
                            target = 'zero' if site == 0 else by_id.get(site, 'missing')
                        if no_sites:
                            counts[('no-sites-reference-site', target)] += 1
                        else:
                            valid = target == 'CLSID_JSite'
                            all_sites = all_sites and valid
                            counts[('reference-site-is-JSite', 'yes' if valid else 'no')] += 1
                    if not no_sites:
                        counts[('every-reference-site-is-JSite', 'yes' if all_sites else 'no')] += 1
            lines = ['\t'.join(map(str, (*key, count)))
                     for key, count in sorted(counts.items()) if count]
            (out / (label + '.counts.tsv')).write_text('\n'.join(lines) + '\n')
            for line in lines:
                print(label + '\t' + line)
        finally:
            shutil.rmtree(scratch)
except BaseException:
    print("probe-failed\t1", file=sys.stderr)
    sys.exit(1)
PYTHON
