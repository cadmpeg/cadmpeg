#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Remove the obsolete loss argument from CADIR validation calls."""
import argparse
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ARITIES = {
    'validate_neutral': 2, 'validate_neutral_for_decode': 3,
    'validate_neutral_with_annotations': 3,
    'validate_neutral_with_source_fidelity': 3,
    'validate_neutral_with_source_fidelity_for_decode': 4,
    'validate_neutral_with_additional_native_identities': 3,
    'admit': 4, 'admit_with_annotations': 5,
    'admit_with_additional_native_identities': 5,
    'admit_with_native_unknowns': 6, 'check_with_context': 6,
}
# Mask literals and comments while retaining byte offsets and delimiters.
TOKEN = re.compile(r'//[^\n]*|/\*|(?:br|r)(\#*)"|b?"|b?\x27(?:\\.|[^\x27\\])\x27', re.S)

def mask(text):
    out = list(text)
    pos = 0
    while match := TOKEN.search(text, pos):
        start, end = match.span()
        token = match.group()
        if token == '/*':
            depth = 1
            while depth and end < len(text):
                if text.startswith('/*', end):
                    depth += 1; end += 2
                elif text.startswith('*/', end):
                    depth -= 1; end += 2
                else:
                    end += 1
        elif match.group(1) is not None:
            closing = '"' + match.group(1)
            finish = text.find(closing, end)
            if finish < 0: raise ValueError('unterminated raw string')
            end = finish + len(closing)
        elif token.endswith('"'):
            while end < len(text):
                if text[end] == '\\': end += 2
                elif text[end] == '"':
                    end += 1; break
                else: end += 1
        for i in range(start, end):
            if text[i] != '\n': out[i] = ' '
        pos = end
    return ''.join(out)

def changes(path, text):
    masked = mask(text)
    pattern = r'\b(' + '|'.join(ARITIES) + r')\s*\('
    edits = []
    for match in re.finditer(pattern, masked):
        name = match.group(1)
        prefix = masked[max(0, match.start()-120):match.start()]
        if re.search(r'\bfn\s*$', prefix) or prefix.rstrip().endswith('.'):
            continue
        if name == 'admit':
            qualified = re.search(r'\bcadmpeg_ir::\s*$', prefix)
            local = path.startswith('crates/cadmpeg-ir/') and (
                re.search(r'\b(?:super|crate|admit)::\s*$', prefix)
                or path.startswith('crates/cadmpeg-ir/src/validate/admit')
            )
            imported = re.search(r'\buse\s+cadmpeg_ir::(?:admit\s*;|\{[^;]*\badmit\b[^;]*\})', masked)
            if not (qualified or local or imported):
                continue
        stack = []
        commas = []
        start = match.end()
        end = start
        pairs = {')':'(', ']':'[', '}':'{'}
        while end < len(masked):
            c = masked[end]
            if c in '([{': stack.append(c)
            elif c in ')]}':
                if not stack:
                    if c != ')': raise ValueError(f'{path}: unbalanced call')
                    break
                if stack.pop() != pairs[c]: raise ValueError(f'{path}: unbalanced call')
            elif c == ',' and not stack: commas.append(end)
            end += 1
        if end == len(masked): raise ValueError(f'{path}: unterminated call')
        boundaries = [start] + [c + 1 for c in commas] + [end]
        args = [(boundaries[i], (commas + [end])[i]) for i in range(len(boundaries)-1)]
        args = [(a,b) for a,b in args if masked[a:b].strip()]
        if len(args) != ARITIES[name]: continue
        index = -2 if name == 'check_with_context' else -1
        a, b = args[index]
        if index == -1:
            edits.append((commas[len(args)-2], b))
        else:
            edits.append((a, commas[len(args)-2] + 1))
    if any(a2 < b1 for (a1, b1), (a2, b2) in zip(edits, edits[1:])):
        raise ValueError(f'{path}: overlapping validation calls')
    return edits

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    opts = parser.parse_args()
    count = 0
    names = subprocess.check_output(
        ['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', 'crates/**/*.rs'],
        cwd=ROOT,
    ).decode().split('\0')
    for path in sorted(set(filter(None, names))):
        file = ROOT / path
        text = file.read_text()
        edits = changes(path, text)
        if edits:
            count += len(edits)
            if opts.check:
                for a, _ in edits: print(f'{path}:{text.count(chr(10), 0, a)+1}')
            else:
                for a, b in reversed(edits): text = text[:a] + text[b:]
                file.write_text(text)
    print(f'{count} obsolete calls')
    return int(opts.check and count > 0)

if __name__ == '__main__': sys.exit(main())
