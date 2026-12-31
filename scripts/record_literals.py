#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Find or rewrite record literals that name every field.

A record that derives `New` has optional fields. A literal of such a record
that lists all of its fields breaks when the record gains another one. It is
written as `Record { tolerance: Some(t), ..Record::new(id, carrier) }`, or as
`Record::new(id, carrier)` where it states no optional field.

A literal that carries each field over from the same field of one other value,
such as `Record { id: self.id, tolerance: self.tolerance }`, stays: there a new
field has to break it, or its value is lost.

    python3 scripts/record_literals.py [PATH ...]         list full literals
    python3 scripts/record_literals.py --fix [PATH ...]   rewrite them
"""

import re
import sys
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RECORDS = Path("crates/cadmpeg-ir/src")
OPTIONAL = {"Option", "Vec", "BTreeMap", "BTreeSet", "NativeOptions"}
# Constructors written by hand with the meaning of the derived one. The value
# lists their arguments.
WRITTEN = {
    ("products.rs", "Occurrence"): ("id", "prototype", "transform"),
    ("pmi.rs", "PmiAnnotation"): ("id", "targets", "definition"),
}
UNSTATED = re.compile(
    r"(?:None|(?:std::vec::)?Vec::new\(\)|vec!\[\s*\]|"
    r"(?:\w+::)*(?:BTreeMap|BTreeSet|NativeOptions)::new\(\)|"
    r"(?:(?:\w+::)*(?:Option|Vec|BTreeMap|BTreeSet|NativeOptions|Default))::default\(\))\Z"
)
OPAQUE = re.compile(
    r"//[^\n]*|/\*.*?\*/|'(?:\\[^']+|[^'\\])'|'\\''"
    r'|(?<!\w)b?r(?P<hashes>#*)".*?"(?P=hashes)|(?P<text>"(?:[^"\\]|\\.)*")',
    re.DOTALL,
)
OPENED = re.compile(r"\b([A-Z]\w*)(?:::<[^{}();]*>)?\s*\{")
ATTRIBUTE = re.compile(r"\s*#\[(?:[^\[\]]|\[[^\]]*\])*\]")


@dataclass(frozen=True)
class Record:
    name: str
    arguments: tuple
    optional: frozenset
    fields: frozenset


@dataclass(frozen=True)
class Literal:
    record: Record
    path: str
    start: int
    end: int
    parts: tuple


def code(text):
    """`text` with comments and the insides of strings blanked, same length."""
    def blank(match):
        inside = re.sub(r"[^\n]", " ", match[0])
        return f'"{inside[1:-1]}"' if match["text"] else inside
    return OPAQUE.sub(blank, text)


def closing(text, start, angles=False):
    """The bracket that closes the one at `start`."""
    depth = 0
    for at in range(start, len(text)):
        char = text[at]
        if char in "{([" or (angles and char == "<"):
            depth += 1
        elif char in "})]" or (angles and char == ">" and text[at - 1] not in "-="):
            depth -= 1
            if depth == 0:
                return at
    raise ValueError("an unclosed bracket")


def parts(text, start, end, angles=False):
    """The ranges between the commas of `text[start:end]` outside brackets."""
    found, at, begin = [], start, start
    while at < end:
        if text[at] in "{([" or (angles and text[at] == "<"):
            at = closing(text, at, angles)
        elif text.startswith("::<", at):
            at = closing(text, at + 2, True)
        elif text[at] == ",":
            found.append((begin, at))
            begin = at + 1
        at += 1
    if text[begin:end].strip():
        found.append((begin, end))
    return found


@lru_cache
def records(root=ROOT):
    """The records that derive `New` or write it by hand, by name."""
    found = {}
    for path in sorted((root / RECORDS).rglob("*.rs")):
        text = code(path.read_text(encoding="utf-8"))
        name = path.relative_to(root / RECORDS).as_posix()
        for match in re.finditer(r"(?m)^ *pub struct (\w+)", text):
            head = text.rfind("\n\n", 0, match.start())
            written = WRITTEN.get((name, match[1]))
            if not written and "cadmpeg_derive::New" not in text[head:match.start()]:
                continue
            at = match.end()
            if text[at] == "<":
                at = closing(text, at, True) + 1
            at = text.index("{", at)
            fields = []
            for start, end in parts(text, at + 1, closing(text, at), True):
                field = ATTRIBUTE.sub("", text[start:end]).strip()
                stated = re.match(r"(?:pub(?:\s*\([^)]*\))?\s+)?(\w+)\s*:\s*(?:\w*::)*(\w*)", field)
                fields.append((stated[1], stated[2] in OPTIONAL))
            arguments = written or tuple(field for field, optional in fields if not optional)
            names = frozenset(field for field, _ in fields)
            found.setdefault(match[1], []).append(
                Record(match[1], arguments, names - set(arguments), names)
            )
    return found


def patterns(text):
    """The ranges of blanked `text` that `let` and `matches!` take values apart with."""
    found = []
    for match in re.finditer(r"\blet\b", text):
        at = match.end()
        while at < len(text) and text[at] not in "=;})]":
            at = closing(text, at) + 1 if text[at] in "{([" else at + 1
        found.append((match.end(), at))
    for match in re.finditer(r"\bmatches!\s*\(", text):
        end = closing(text, match.end() - 1)
        value = parts(text, match.end(), end)[0]
        guard = re.search(r"\bif\b", text[value[1]:end])
        found.append((value[1], value[1] + guard.start() if guard else end))
    return found


def is_arm(text, end):
    """Whether the braces that end before `end` belong to a match arm or a loop."""
    rest = text[end:].lstrip(" \n)]|,")
    return bool(
        re.match(r"=(?!=)|if\b|in\b|:(?!:)|\.\.\s*\}", rest) or re.match(r"=(?!=)", rest.lstrip(" \n)]}|,"))
    )


def carries(text, fields):
    """Whether each of `fields` takes its value from the same field of one value."""
    sources = [
        set(re.findall(rf"\b(\w+)\s*\.\s*{name}\b", text[value:stop]))
        for name, value, stop, _ in fields
    ]
    return bool(sources and set.intersection(*sources))


def literals(text, known):
    """The full literals of the records `known` in blanked `text`."""
    taken = patterns(text)
    for match in OPENED.finditer(text):
        candidates = known.get(match[1])
        if not candidates:
            continue
        qualified = re.search(r"(?:\w+::)*\Z", text[max(0, match.start() - 200):match.start()])
        begin = match.start() - len(qualified[0])
        before = text[max(0, begin - 80):begin].rstrip()
        if re.search(r"(?:\b(?:struct|enum|trait|union|mod|impl|for|dyn)|->|>)\Z", before):
            continue
        opening = match.end() - 1
        end = closing(text, opening)
        fields = []
        for start, stop in parts(text, opening + 1, end):
            name = re.match(r"\s*(\w+)\s*(:(?!:)|\Z)", text[start:stop])
            if name is None:
                break
            value = start + name.end() if name[2] else start
            fields.append((name[1], value, stop, start))
        else:
            names = [field[0] for field in fields]
            record = next((held for held in candidates if held.fields == set(names)), None)
            if (
                record
                and len(names) == len(set(names))
                and not carries(text, fields)
                and not is_arm(text, end + 1)
                and not (before.endswith("|") and text[end + 1:].lstrip().startswith("|"))
                and not any(start <= begin < stop for start, stop in taken)
            ):
                path = text[begin:match.end() - 1].rstrip()
                yield Literal(record, path, begin, end + 1, tuple(fields))


def rewritten(source, text, literal):
    """`literal` over its constructor, or `None` where a comment would go."""
    fields = {name: (value, stop, start) for name, value, stop, start in literal.parts}
    kept = []
    moved = set(literal.record.arguments)
    for name, value, stop, start in literal.parts:
        if name in literal.record.optional and not UNSTATED.match(text[value:stop].strip()):
            kept.append(source[start:stop].strip())
        else:
            moved.add(name)
    comments = [
        name for name in moved
        if source[fields[name][2]:fields[name][1]].strip()
        and "//" in source[fields[name][2]:fields[name][1]]
        and "//" not in text[fields[name][2]:fields[name][1]]
    ]
    tail = source[literal.parts[-1][2]:literal.end]
    if comments or "//" in tail:
        return None
    arguments = [
        source[fields[name][0]:fields[name][1]].strip() for name in literal.record.arguments
    ]
    # The arguments follow the optional fields and each other. A value that is
    # moved before it is cloned is cloned first and moved last instead.
    values = [held.split(":", 1)[-1].strip() for held in kept] + arguments
    for at, value in enumerate(values):
        clones = [later for later in range(at + 1, len(values)) if values[later] == f"{value}.clone()"]
        if re.fullmatch(r"[a-z_]\w*", value) and clones:
            values[at], values[clones[-1]] = f"{value}.clone()", value
    for at, field in enumerate(kept):
        name = field.split(":", 1)[0]
        if values[at] != field.split(":", 1)[-1].strip():
            kept[at] = f"{name}: {values[at]}"
    built = f"{literal.path}::new({', '.join(values[len(kept):])})"
    return f"{literal.path} {{ {', '.join(kept)}, ..{built} }}" if kept else built


def fix(source, known):
    """`source` with each full literal over its constructor, and those left."""
    while True:
        text = code(source)
        found = list(literals(text, known))
        inner = [
            literal for literal in found
            if not any(
                literal.start < other.start and other.end <= literal.end for other in found
                if rewritten(source, text, other) is not None
            )
        ]
        changed = False
        for literal in sorted(inner, key=lambda held: held.start, reverse=True):
            new = rewritten(source, text, literal)
            if new is not None:
                source = source[:literal.start] + new + source[literal.end:]
                changed = True
        if not changed:
            return source, found


def scan(source):
    """The line and the message of each full literal in a file."""
    known = records()
    if not any(match[1] in known for match in OPENED.finditer(source)):
        return []
    text = code(source)
    return [
        (source.count("\n", 0, literal.start) + 1,
         f"The literal names every field of {literal.record.name}, so a new optional field "
         "breaks it. Run python3 scripts/record_literals.py --fix on this file.")
        for literal in literals(text, known)
    ]


def files(root, paths):
    for path in paths or [root / "crates"]:
        path = Path(path)
        yield from [path] if path.is_file() else sorted(path.rglob("*.rs"))


def main():
    arguments = sys.argv[1:]
    fixing = "--fix" in arguments
    known = records()
    count = 0
    for path in files(ROOT, [held for held in arguments if held != "--fix"]):
        source = path.read_text(encoding="utf-8")
        if not any(match[1] in known for match in OPENED.finditer(source)):
            continue
        if not fixing:
            text = code(source)
            found = list(literals(text, known))
        else:
            new, found = fix(source, known)
            if new != source:
                path.write_text(new, encoding="utf-8")
        for literal in found:
            line = source.count("\n", 0, literal.start) + 1
            print(f"{path}:{line}: {literal.record.name} names every field")
        count += len(found)
    print(f"{count} full literals", file=sys.stderr)


if __name__ == "__main__":
    main()
