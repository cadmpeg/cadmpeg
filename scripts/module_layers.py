#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check that the top-level production modules of each crate form layers.

`check-source-policy.py` runs `scan` as the rule `module_layers`. Run this file with a
crate name to list each reference that `docs/module-layers.toml` still allows to point
the wrong way.
"""

from __future__ import annotations

import importlib.util
import re
import sys
import tomllib
from collections import defaultdict
from pathlib import Path
from typing import Iterable, NamedTuple

LAYERS = "docs/module-layers.toml"
USE = re.compile(r"(?<![\w!])use\s+([^;]+);")
PATH = re.compile(r"(?<![\w:])(crate|super|self|%s)\b((?:\s*::\s*(?:r#)?[A-Za-z_]\w*)+)")
LEAF = re.compile(r"^(?:::\s*)?((?:r#)?\w+|\*)\s*(?:::\s*(.*)|(?:as\s+(\w+))\s*)?$", re.DOTALL)


class Reference(NamedTuple):
    path: Path
    line: int


Edges = dict[tuple[str, str], list[Reference]]


def split_commas(body: str) -> list[str]:
    parts, depth, start = [], 0, 0
    for index, char in enumerate(body):
        depth += (char == "{") - (char == "}")
        if char == "," and depth == 0:
            parts.append(body[start:index])
            start = index + 1
    return [part.strip() for part in [*parts, body[start:]] if part.strip()]


def use_leaves(tree: str, prefix: tuple[str, ...] = ()) -> Iterable[tuple[tuple[str, ...], str]]:
    """Yield the path and the bound name of each leaf of a `use` tree."""
    tree = tree.strip()
    if tree.startswith("{"):
        for part in split_commas(tree[1:tree.rfind("}")]):
            yield from use_leaves(part, prefix)
        return
    match = LEAF.match(tree)
    if match is None:
        return
    head, rest, alias = match.groups()
    if rest is not None:
        yield from use_leaves(rest, (*prefix, head))
    elif head == "self":
        yield prefix, alias or (prefix[-1] if prefix else head)
    else:
        yield (*prefix, head), alias or head


def module_of(relative: Path) -> tuple[str, ...]:
    parts = relative.with_suffix("").parts
    return parts[:-1] if parts[-1] in {"mod", "lib", "main"} else parts


def module_edges(crate: str, files: dict[Path, str], source_root: Path) -> tuple[set[str], Edges]:
    """Return the top-level modules of a crate and the references between them.

    `files` maps each production file to its code without comments, literals, and tests.
    A name that the crate root re-exports counts as a reference to the module that owns it.
    """
    modules = {path: module_of(path.relative_to(source_root)) for path in files}
    top = {module[0] for module in modules.values() if module}
    crate_ident = crate.replace("-", "_")
    paths = re.compile(PATH.pattern % re.escape(crate_ident))
    root_names: dict[str, str] = {}
    for path, module in modules.items():
        if module:
            continue
        for use in USE.finditer(files[path]):
            for leaf, name in use_leaves(use.group(1)):
                leaf = leaf[1:] if leaf and leaf[0] in {"crate", "self"} else leaf
                if len(leaf) > 1 and leaf[0] in top:
                    root_names[name] = leaf[0]
    edges: Edges = defaultdict(list)
    for path, module in modules.items():
        if not module:
            continue
        code = files[path]
        found: list[tuple[tuple[str, ...], int]] = []
        uses = [(use.start(), use.end()) for use in USE.finditer(code)]
        for use in USE.finditer(code):
            found += [(leaf, use.start()) for leaf, _ in use_leaves(use.group(1))]
        for match in paths.finditer(code):
            if not any(start <= match.start() < end for start, end in uses):
                segments = tuple(part.strip() for part in match.group(2).split("::") if part.strip())
                found.append(((match.group(1), *segments), match.start()))
        for segments, offset in found:
            target = resolve(segments, module, crate_ident)
            if not target:
                continue
            owner = target[0] if target[0] in top else root_names.get(target[0])
            if owner is not None and owner != module[0]:
                edges[module[0], owner].append(Reference(path, code.count("\n", 0, offset) + 1))
    return top, edges


def resolve(segments: tuple[str, ...], module: tuple[str, ...], crate_ident: str) -> tuple[str, ...]:
    if segments[0] in {"crate", crate_ident}:
        return segments[1:]
    if segments[0] == "self":
        return (*module, *segments[1:])
    supers = 0
    while supers < len(segments) and segments[supers] == "super":
        supers += 1
    if supers == 0 or supers > len(module):
        return ()
    return (*module[: len(module) - supers], *segments[supers:])


def find_cycle(edges: Iterable[tuple[str, str]]) -> list[str]:
    """Return the modules of one shortest dependency cycle, or an empty list."""
    after: dict[str, set[str]] = defaultdict(set)
    for user, used in edges:
        after[user].add(used)
    best: list[str] = []
    for start in sorted(after):
        previous: dict[str, str] = {}
        queue = [start]
        for module in queue:
            for used in sorted(after.get(module, ())):
                if used == start:
                    cycle = [module]
                    while cycle[-1] != start:
                        cycle.append(previous[cycle[-1]])
                    if not best or len(cycle) < len(best):
                        best = cycle[::-1]
                    queue = []
                    break
                if used not in previous and used != start:
                    previous[used] = module
                    queue.append(used)
            else:
                continue
            break
        if len(best) == 2:
            break
    return best


def reaches(edges: Iterable[tuple[str, str]], start: str, goal: str) -> bool:
    after: dict[str, set[str]] = defaultdict(set)
    for user, used in edges:
        after[user].add(used)
    seen, pending = {start}, [start]
    while pending:
        fresh = after.get(pending.pop(), set()) - seen
        seen |= fresh
        pending += fresh
    return goal in seen


def crate_problems(top: set[str], edges: Edges, rules: dict) -> Iterable[tuple[Reference | None, str]]:
    """Yield each broken layer rule of one crate with the reference that breaks it."""
    backward = {(user, used) for user, targets in rules.get("backward", {}).items() for used in targets}
    order = rules.get("order", [])
    rank = {module: index for index, layer in enumerate(order) for module in layer}
    for module in sorted(set(rank) - top):
        yield None, f"`order` names the module {module}, which does not exist; remove it from {LAYERS}."
    for user, used in sorted(edges):
        if rank.get(user, len(order)) < rank.get(used, -1) and (user, used) not in backward:
            yield edges[user, used][0], f"The module {user} uses {used}, which `order` in {LAYERS} puts above it."
    forward = set(edges) - backward
    cycle = find_cycle(forward)
    if cycle:
        closing = min(zip(cycle, [*cycle[1:], cycle[0]]), key=lambda edge: (len(edges[edge]), edge))
        yield (edges[closing][0],
               f"Production modules depend on each other in a cycle: {' -> '.join([*cycle, cycle[0]])}. "
               f"{closing[0]} uses {closing[1]} in {len(edges[closing])} places; move what it uses to a lower module.")
        return
    for user, used in sorted(backward):
        if (user, used) not in edges:
            yield None, f"The module {user} no longer uses {used}; remove the entry from `backward` in {LAYERS}."
        elif not reaches(forward, used, user) and rank.get(user, len(order)) >= rank.get(used, -1):
            yield None, f"{user} -> {used} no longer closes a cycle; remove the entry from `backward` in {LAYERS}."


def load_rules(root: Path) -> dict[str, dict]:
    path = root / LAYERS
    return tomllib.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}


def scan_crate(root: Path, crate: str, production: dict[Path, str]) -> Iterable[tuple[str, int, str]]:
    """Yield the path, line, and message of each finding for the production code of one crate."""
    top, edges = module_edges(crate, production, root / "crates" / crate / "src")
    for reference, message in crate_problems(top, edges, load_rules(root).get(crate, {})):
        if reference is None:
            yield LAYERS, 1, f"{crate}: {message}"
        else:
            yield reference.path.relative_to(root).as_posix(), reference.line, message


def unknown_crates(root: Path) -> Iterable[tuple[str, int, str]]:
    for crate in sorted(load_rules(root)):
        if not (root / "crates" / crate / "src").is_dir():
            yield LAYERS, 1, f"{crate} is not a crate; remove its table."


def crate_production(policy, root: Path, crate: str) -> dict[Path, str]:
    source_root = root / "crates" / crate / "src"
    return {path: policy.production_source(path.read_text(encoding="utf-8"))[0]
            for path in sorted(source_root.rglob("*.rs")) if policy.is_production_rs(path)}


def load_policy():
    spec = importlib.util.spec_from_file_location("source_policy", Path(__file__).with_name("check-source-policy.py"))
    policy = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = policy
    spec.loader.exec_module(policy)
    return policy


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print(__doc__)
        return 2
    policy = load_policy()
    root, crate = policy.ROOT, argv[0]
    _, edges = module_edges(crate, crate_production(policy, root, crate), root / "crates" / crate / "src")
    total = 0
    for user, targets in load_rules(root).get(crate, {}).get("backward", {}).items():
        for used in targets:
            references = edges.get((user, used), [])
            total += len(references)
            print(f"{user} -> {used}: {len(references)}")
            for path, line in references:
                print(f"    {path.relative_to(root).as_posix()}:{line}")
    print(f"{total} references point the wrong way in {crate}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
