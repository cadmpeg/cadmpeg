#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Read each codec's `format.toml` and write the tables that name every format.

    python3 scripts/format_manifests.py           write the tables
    python3 scripts/format_manifests.py --check   fail where one is out of date

A manifest is `crates/cadmpeg-codec-*/format.toml`:

    id = "dgn"                  registry id, Cargo feature and dialect prefix
    name = "MicroStation DGN"   heading in the release notes
    scopes = ["dgn"]            commit scopes for the release notes
    codec = "DgnCodec"          the crate's `Codec`
    extensions = ["dgn"]        input extensions
    requires = ["step"]         other formats that this one needs (optional)

    [write]                     only where the crate has an `Encoder`
    extensions = ["dgn"]        output extensions
    binary = true               whether the output is binary

`built_by_hand = true` states that `descriptors.rs` builds the codec, because
it needs more than its type. The other keys still hold.
"""

import argparse
import re
import sys
import tomllib
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REGISTRY = Path("crates/cadmpeg-registry/Cargo.toml")
CLI = Path("crates/cadmpeg/Cargo.toml")
DESCRIPTORS = Path("crates/cadmpeg-registry/src/descriptors/formats.rs")
KEYS = {"id", "name", "scopes", "codec", "extensions", "requires", "write", "built_by_hand"}


@dataclass(frozen=True)
class Format:
    crate: str
    id: str
    name: str
    scopes: tuple
    codec: str
    extensions: tuple
    requires: tuple
    writes: tuple
    binary: bool
    built_by_hand: bool

    @property
    def constant(self):
        digits = {"3": "THREE_"}
        name = self.id.upper()
        return digits.get(name[0], name[0]) + name[1:]

    @property
    def kind(self):
        if not self.writes:
            return "_reader"
        return "_binary" if self.binary else "_writer"


def formats(root=ROOT):
    """The formats by id."""
    found = []
    for path in sorted((root / "crates").glob("cadmpeg-codec-*/format.toml")):
        data = tomllib.loads(path.read_text(encoding="utf-8"))
        write = data.get("write", {})
        unknown = data.keys() - KEYS | write.keys() - {"extensions", "binary"}
        if unknown:
            raise ValueError(f"{path}: unknown keys {sorted(unknown)}")
        found.append(Format(
            crate=path.parent.name, id=data["id"], name=data["name"],
            scopes=tuple(data["scopes"]), codec=data["codec"],
            extensions=tuple(data["extensions"]), requires=tuple(data.get("requires", ())),
            writes=tuple(write.get("extensions", ())), binary=write.get("binary", False),
            built_by_hand=data.get("built_by_hand", False),
        ))
    missing = [path.name for path in sorted((root / "crates").glob("cadmpeg-codec-*"))
               if (path / "Cargo.toml").exists() and not (path / "format.toml").exists()]
    if missing:
        raise ValueError(f"no format.toml in {', '.join(missing)}")
    return sorted(found, key=lambda held: held.id)


def strings(values):
    return ", ".join(f'"{value}"' for value in values)


def region(text, name, body, comment="#"):
    """`text` with `body` between the two markers of the region `name`."""
    start, end = f"{comment} generated: {name}\n", f"{comment} /generated: {name}\n"
    if text.count(start) != 1 or text.count(end) != 1:
        raise ValueError(f"the region {name} needs one start and one end marker")
    head, rest = text.split(start)
    return head + start + body + end + rest.split(end)[1]


def registry(text, held):
    defaults = "".join(f'  "{form.id}",\n' for form in held)
    features = "".join(
        f"{form.id} = [{strings((form.kind, f'dep:{form.crate}', *form.requires))}]\n"
        for form in held
    )
    dependencies = "".join(
        f"{crate} = {{ workspace = true, optional = true }}\n"
        for crate in sorted(form.crate for form in held)
    )
    text = region(text, "default formats", defaults, "  #")
    text = region(text, "format features", features)
    return region(text, "format crates", dependencies)


def cli(text, held):
    # The CLI depends on a codec directly only where its tests do.
    direct = set(re.findall(r"(?m)^(cadmpeg-codec-[\w-]+) = \{[^}]*optional = true", text))
    defaults = "".join(f'  "{form.id}",\n' for form in held)
    features = "".join(
        "{} = [{}]\n".format(form.id, strings((
            f"cadmpeg-registry/{form.id}",
            *([f"dep:{form.crate}"] if form.crate in direct else ()),
            *form.requires,
        )))
        for form in held
    )
    return region(region(text, "default formats", defaults, "  #"), "format features", features)


def descriptors(held):
    lines = [
        "// SPDX-License-Identifier: Apache-2.0",
        "//! Written by `scripts/format_manifests.py` from each codec's `format.toml`.",
        "",
        "#[allow(clippy::wildcard_imports)] // The names depend on the features.",
        "use super::*;",
        "",
    ]
    for form in held:
        if form.built_by_hand:
            continue
        codec = f"|| Box::new({form.crate.replace('-', '_')}::{form.codec})"
        shared = (
            f"{form.constant}, %scadmpeg_ir::format_id!(\"{form.id}\"), "
            f"&[{strings(form.extensions)}], {codec}"
        )
        lines.append(f'#[cfg(feature = "{form.id}")]')
        if form.writes:
            physics = "OutputPhysics::Binary" if form.binary else "OutputPhysics::Text"
            lines.append(
                f"writable!({shared % (form.constant + '_OUTPUT, ')}, "
                f"&[{strings(form.writes)}], {physics}, {codec});"
            )
        else:
            lines.append(f"reader!({shared % ''});")
    lines += ["", "/// The compiled formats by id, then CADIR."]
    lines.append("pub(crate) static FORMAT_DESCRIPTORS: &[&FormatDescriptor] = &[")
    for form in held:
        lines += [f'    #[cfg(feature = "{form.id}")]', f"    &{form.constant},"]
    lines += ["    &CADIR,", "];", ""]
    return "\n".join(lines)


def tables(root=ROOT):
    """The path and the text of each table."""
    held = formats(root)
    return {
        REGISTRY: registry((root / REGISTRY).read_text(encoding="utf-8"), held),
        CLI: cli((root / CLI).read_text(encoding="utf-8"), held),
        DESCRIPTORS: descriptors(held),
    }


def tokens(text):
    """`text` without the layout that rustfmt decides."""
    return re.sub(r"[\s{}]+|,(?=\s*[)\]])", "", text)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()
    stale = []
    for path, text in tables().items():
        target = ROOT / path
        now = target.read_text(encoding="utf-8") if target.exists() else ""
        same = tokens(now) == tokens(text) if path.suffix == ".rs" else now == text
        if same:
            continue
        stale.append(str(path))
        if not arguments.check:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8")
    if arguments.check and stale:
        print(f"format-manifests: out of date: {', '.join(stale)}; "
              "run python3 scripts/format_manifests.py", file=sys.stderr)
        return 1
    print(f"format-manifests: {'wrote ' + ', '.join(stale) if stale else 'ok'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
