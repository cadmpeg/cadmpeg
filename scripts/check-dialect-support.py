#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check the dialect capability registry, ``crates/cadmpeg-registry/docs/dialect-support.toml``.

The identity registry (``crates/cadmpeg-registry/docs/dialects.toml``, checked by
``scripts/check-dialects.py``) says which dialects exist. This one says what
cadmpeg does with each of them, and it changes per commit. It is a sibling
script rather than a section of the identity checker because its inputs are
different in kind: the identity checker reads one TOML file, while this one
reads three TOML files and the golden snapshot domains on disk.

The rules, all cross-referencing:

* every ``[[support]]`` row names a dialect the identity registry declares;
* every identity row has exactly one support row (totality, both ways);
* each unknown-row category has the read disposition declared by its
  ``unknown_kind``;
* **fixture gating** -- a row may not claim a read score (``L0``..``L9``)
  with no golden snapshot domain. ``detected`` is the honest cell for an unwitnessed
  dialect, and the resulting unevenness is the output, not a defect;
* a row that is ``read = "refused"`` carries a closed structural refusal
  cause and a ``reason`` that references that row's dialect id;
* compiled write-catalog policy is checked in ``cadmpeg-registry`` tests,
  against the embedded identity and support registries.

Fixture self-verification (design section 5, "decode each fixture, read back
the emitted dialect id") is a Rust duty and lives with the per-codec golden
suites. This checker derives each dialect's snapshot domain from those
checked-in results and uses it directly as the read-score gate.

Run ``python3 -m unittest discover -q -s scripts -p test_check_dialect_support.py`` for checker tests.
"""

from __future__ import annotations

import argparse
import datetime
import json
import re
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path

from dialect_support_data import REGISTRY_ONLY_FORMATS, RegistryDataError, load_documents

ROOT = Path(__file__).resolve().parent.parent
IDENTITY_REL = Path("crates") / "cadmpeg-registry" / "docs" / "dialects.toml"
SUPPORT_REL = Path("crates") / "cadmpeg-registry" / "docs" / "dialect-support.toml"
EVALUATIONS_REL = Path("docs") / "evaluations.toml"

ROW_KEYS = frozenset({"dialect", "read", "write", "refusal", "reason"})
REQUIRED_ROW_KEYS = ("dialect", "read", "write")
FORMAT_KEYS = frozenset({"level", "scored", "inapplicable", "extras"})
REQUIRED_FORMAT_KEYS = ("level", "scored")
EXTRA_KEYS = frozenset({"read_geometry", "read_design", "write_geometry", "write_design"})
EXTRA_VALUES = frozenset({"partial", "full"})
CAPABILITY_RANK = {"none": 0, "partial": 1, "full": 2}
EVALUATION_KEYS = frozenset({"dialect", "date", "level", "files", "result"})
REQUIRED_EVALUATION_KEYS = ("dialect", "date", "level", "files", "result")
PATH_LIKE = re.compile(r"(?:[/\\]|(?:^|\s)\.\.?(?:[/\\]|$)|\b[A-Za-z]:[/\\])")

FIXTURE_DIR_OVERRIDES = {
    "cadmpeg-codec-freecad": Path("corpus/freecad_fcstd/fixtures"),
    "cadmpeg-codec-step": Path("crates/cadmpeg-codec-step/tests/fixtures"),
}

# `L0`..`L9` are the ladder; the other three are the non-score dispositions
# (design section 6.2). `detected` is the floor an unwitnessed row may claim.
READ_SCORES = frozenset(f"L{n}" for n in range(10))
READ_OTHER = frozenset({"detected", "refused", "unclassified-recovered"})
READ_VALUES = READ_SCORES | READ_OTHER

WRITE_VALUES = frozenset({"verified", "emitted", "preserved", "none"})
REFUSAL_VALUES = frozenset({"alternate-encoding-no-grammar", "no-framing-grammar"})
REGISTRY_ID = re.compile(r"`([a-z0-9]+:[a-z0-9.-]+)`")

# Unknown-row categories state whether classification recovers or refuses the
# unmatched input, or cannot produce a report. Their capability row must state
# the corresponding disposition.
UNKNOWN_KIND_READS = {
    "detect-unreachable": "refused",
    "recovered-residual": "unclassified-recovered",
    "refused-residual": "refused",
}


def _is_table(value: object) -> bool:
    return isinstance(value, dict)


# --------------------------------------------------------------------------
# Row rules.
# --------------------------------------------------------------------------


def check_row(
    row: object,
    index: int,
    known: set[str],
    snapshot_domains: dict[str, list[str]],
    failures: list[str],
):
    """Validate one ``[[support]]`` row. Returns ``(dialect id, read, write)``."""
    if not _is_table(row):
        failures.append(f"support #{index}: not a table")
        return None, None, None
    raw = row.get("dialect")
    label = raw if isinstance(raw, str) and raw else f"support #{index}"

    for key in REQUIRED_ROW_KEYS:
        if key not in row:
            failures.append(f"{label}: missing {key}")
    for key in sorted(set(row) - ROW_KEYS):
        failures.append(f"{label}: unknown key {key}")

    dialect_id: str | None = None
    if "dialect" in row:
        if not isinstance(raw, str):
            failures.append(f"{label}: dialect must be a string")
        elif raw not in known:
            failures.append(f"{label}: no identity row for dialect {raw}")
        else:
            dialect_id = raw

    read = row.get("read")
    if "read" in row and read not in READ_VALUES:
        failures.append(f"{label}: read must be one of L0..L9, detected, refused, unclassified-recovered")
        read = None

    write = row.get("write")
    if "write" in row and write not in WRITE_VALUES:
        failures.append(f"{label}: write must be one of verified, emitted, preserved, none")
        write = None

    refusal_present = "refusal" in row
    refusal = row.get("refusal")
    if refusal_present and (
        not isinstance(refusal, str) or refusal not in REFUSAL_VALUES
    ):
        failures.append(
            f"{label}: refusal must be one of "
            "alternate-encoding-no-grammar, no-framing-grammar"
        )

    reason = row.get("reason")
    if "reason" in row and (not isinstance(reason, str) or not reason.strip()):
        failures.append(f"{label}: reason must be a non-empty string")
        reason = None

    # Snapshot-domain gating. A score is a claim about decoded files; without
    # a golden result that emits this dialect, `detected` is the honest cell.
    if read in READ_SCORES and dialect_id not in snapshot_domains:
        failures.append(
            f"{label}: read {read} with no golden snapshot domain; "
            "an unwitnessed row cannot claim above detected"
        )

    if read == "refused" and not (isinstance(reason, str) and reason.strip()):
        failures.append(f"{label}: read refused requires a reason")
    if read == "refused" and not refusal_present:
        failures.append(f"{label}: read refused requires a structural refusal cause")
    elif read != "refused" and refusal_present:
        failures.append(f"{label}: refusal is only valid when read is refused")
    if read == "refused" and isinstance(reason, str):
        referenced_ids = set(REGISTRY_ID.findall(reason))
        for unknown_id in sorted(referenced_ids - known):
            failures.append(f"{label}: refusal reason references unknown registry id {unknown_id}")
        if dialect_id is not None and dialect_id not in referenced_ids:
            failures.append(
                f"{label}: refusal reason must reference its own dialect id {dialect_id}"
            )
    return dialect_id, read, write


def check_totality(known: set[str], covered: Counter[str], failures: list[str]) -> None:
    """Both directions: no identity row uncovered, no dialect covered twice."""
    for dialect_id in sorted(known - set(covered)):
        failures.append(f"{dialect_id}: identity row has no support row")
    for dialect_id, count in sorted(covered.items()):
        if count > 1:
            failures.append(f"{dialect_id}: {count} support rows; expected one")


def check_unknown_dispositions(
    identity: dict, reads: dict[str, object], failures: list[str]
) -> None:
    """Require each unknown-row category to match its read disposition."""
    for row in identity.get("dialect", []):
        if not _is_table(row):
            continue
        dialect_id = row.get("id")
        expected = UNKNOWN_KIND_READS.get(row.get("unknown_kind"))
        if not isinstance(dialect_id, str) or expected is None or dialect_id not in reads:
            continue
        actual = reads[dialect_id]
        if actual != expected:
            failures.append(
                f"{dialect_id}: unknown_kind {row['unknown_kind']} requires "
                f"read {expected}, got {actual}"
            )


def check_formats(
    value: object, known: set[str], failures: list[str]
) -> dict[str, tuple[int, list[str], tuple[int, ...], dict[str, str]]]:
    """Validate owner-declared levels, scored cuts, inapplicable levels, and extras."""
    if not _is_table(value):
        failures.append("format: must be a table")
        return {}
    codec_formats = {dialect_id.partition(":")[0] for dialect_id in known} - REGISTRY_ONLY_FORMATS
    for format_id in sorted(set(value) - codec_formats):
        failures.append(f"format.{format_id}: unknown codec format")
    for format_id in sorted(codec_formats - set(value)):
        failures.append(f"format.{format_id}: missing format block")
    checked: dict[str, tuple[int, list[str], tuple[int, ...], dict[str, str]]] = {}
    for format_id in sorted(codec_formats & set(value)):
        block = value[format_id]
        label = f"format.{format_id}"
        if not _is_table(block):
            failures.append(f"{label}: must be a table")
            continue
        for key in REQUIRED_FORMAT_KEYS:
            if key not in block:
                failures.append(f"{label}: missing {key}")
        for key in sorted(set(block) - FORMAT_KEYS):
            failures.append(f"{label}: unknown key {key}")
        level = block.get("level")
        if not isinstance(level, int) or isinstance(level, bool) or not 0 <= level <= 9:
            failures.append(f"{label}: level must be an integer from 0 through 9")
            level = None
        scored = block.get("scored")
        valid_scored: list[str] = []
        if not isinstance(scored, list) or not scored:
            failures.append(f"{label}: scored must be a non-empty list")
        else:
            counts = Counter(entry for entry in scored if isinstance(entry, str))
            for dialect_id, count in sorted(counts.items()):
                if count > 1:
                    failures.append(f"{label}: duplicate scored dialect {dialect_id}")
            for entry in scored:
                if not isinstance(entry, str) or not entry:
                    failures.append(f"{label}: scored dialect must be a non-empty string")
                elif entry not in known:
                    failures.append(f"{label}: scored dialect {entry} has no identity row")
                elif not entry.startswith(format_id + ":"):
                    failures.append(f"{label}: scored dialect {entry} belongs to another format")
                else:
                    valid_scored.append(entry)
        inapplicable: tuple[int, ...] = ()
        if "inapplicable" in block:
            raw_inapp = block["inapplicable"]
            if not isinstance(raw_inapp, list) or not raw_inapp:
                failures.append(f"{label}: inapplicable must be a non-empty list of levels")
            else:
                parsed: list[int] = []
                valid_items = True
                for item in raw_inapp:
                    if not isinstance(item, int) or isinstance(item, bool) or not 0 <= item <= 9:
                        failures.append(f"{label}: inapplicable level must be an integer from 0 through 9")
                        valid_items = False
                    else:
                        parsed.append(item)
                if valid_items:
                    if len(set(parsed)) != len(parsed) or parsed != sorted(parsed):
                        failures.append(f"{label}: inapplicable levels must be strictly ascending without duplicates")
                    else:
                        inapplicable = tuple(parsed)
        extras: dict[str, str] = {}
        if "extras" in block:
            raw_extras = block["extras"]
            if not _is_table(raw_extras) or not raw_extras:
                failures.append(f"{label}: extras must be a non-empty table")
            else:
                for key, val in sorted(raw_extras.items()):
                    if key not in EXTRA_KEYS:
                        failures.append(f"{label}: unknown extra {key}")
                    elif not isinstance(val, str) or val not in EXTRA_VALUES:
                        failures.append(f"{label}: extras.{key} must be one of partial, full")
                    else:
                        extras[key] = val
        if 4 in inapplicable and 6 in inapplicable:
            for key in ("read_design", "write_design"):
                if key in extras:
                    failures.append(f"{label}: extras.{key} contradicts inapplicable levels [4, 6]")
        if level is not None:
            checked[format_id] = (level, valid_scored, inapplicable, extras)
    return checked


def check_evaluations(value: object, known: set[str], failures: list[str]) -> dict[str, list[int]]:
    """Validate evaluation records and return levels by dialect."""
    rows = value.get("evaluation") if _is_table(value) else None
    if not isinstance(rows, list):
        failures.append("evaluations.toml: [[evaluation]] must be an array of tables")
        return {}
    levels: dict[str, list[int]] = {}
    for index, row in enumerate(rows):
        label = f"evaluation #{index}"
        if not _is_table(row):
            failures.append(f"{label}: not a table")
            continue
        dialect = row.get("dialect")
        if isinstance(dialect, str) and dialect:
            label = dialect
        for key in REQUIRED_EVALUATION_KEYS:
            if key not in row:
                failures.append(f"{label}: missing {key}")
        for key in sorted(set(row) - EVALUATION_KEYS):
            failures.append(f"{label}: unknown key {key}")
        if not isinstance(dialect, str) or not dialect:
            failures.append(f"{label}: dialect must be a non-empty string")
            dialect = None
        elif dialect not in known:
            failures.append(f"{label}: no identity row for dialect {dialect}")
        date = row.get("date")
        if not isinstance(date, datetime.date) or isinstance(date, datetime.datetime):
            failures.append(f"{label}: date must be a TOML local date")
        level = row.get("level")
        if not isinstance(level, int) or isinstance(level, bool) or not 0 <= level <= 9:
            failures.append(f"{label}: level must be an integer from 0 through 9")
            level = None
        files = row.get("files")
        if not isinstance(files, int) or isinstance(files, bool) or files < 1:
            failures.append(f"{label}: files must be a positive integer")
        result = row.get("result")
        if not isinstance(result, str) or not result.strip():
            failures.append(f"{label}: result must be a non-empty string")
        for key, entry in row.items():
            if isinstance(entry, str) and PATH_LIKE.search(entry):
                failures.append(f"{label}: {key} must not contain a path-like string")
        if dialect in known and level is not None:
            levels.setdefault(dialect, []).append(level)
    return levels


def _base_capabilities(level: int, writes: bool, no_design: bool) -> dict[str, str]:
    return {
        "read_geometry": "full" if level >= 3 else "partial" if level == 2 else "none",
        "read_design": "none" if no_design else "full" if level >= 4 else "none",
        "write_geometry": "full" if level >= 9 else "partial" if writes else "none",
        "write_design": "none" if no_design else "full" if level >= 9 else "none",
    }


def check_declared_levels(
    formats: dict[str, tuple[int, list[str], tuple[int, ...], dict[str, str]]],
    reads: dict[str, object],
    writes: dict[str, object],
    evaluations: dict[str, list[int]],
    failures: list[str],
) -> None:
    """Reject scored rows or extras that contradict dialect dispositions or base levels."""
    writable_formats = {
        dialect_id.partition(":")[0]
        for dialect_id, write in writes.items()
        if write in {"verified", "emitted"}
    }
    for format_id, (level, scored, inapplicable, extras) in sorted(formats.items()):
        for dialect_id in scored:
            read = reads.get(dialect_id)
            if read == "refused":
                failures.append(f"{format_id}: scored dialect {dialect_id} is refused")
            elif read == "unclassified-recovered" and dialect_id not in evaluations:
                failures.append(
                    f"{format_id}: scored unclassified-recovered dialect {dialect_id} requires an evaluation"
                )
        has_write = format_id in writable_formats
        no_design = 4 in inapplicable and 6 in inapplicable
        base = _base_capabilities(level, has_write, no_design)
        for key, val in sorted(extras.items()):
            if key in ("write_geometry", "write_design") and not has_write:
                failures.append(
                    f"format.{format_id}: extras.{key} = {val} requires at least one verified or emitted write dialect"
                )
                continue
            if CAPABILITY_RANK[val] <= CAPABILITY_RANK[base[key]]:
                failures.append(
                    f"format.{format_id}: extras.{key} = {val} duplicates or downgrades base capability {base[key]}"
                )


# --------------------------------------------------------------------------
# Snapshot cross-check: the Python half of fixture self-verification.
# --------------------------------------------------------------------------


def golden_snapshots(root: Path) -> list[Path]:
    """Every checked-in golden snapshot, in both layouts the harness writes.

    Codecs with more than one branch write ``tests/golden/<branch>/<stem>.json``
    (``inspect``, ``decode``, ``encode``); a codec with one branch writes
    ``tests/golden/<stem>.json`` flat. Both are read: ``inspect`` pins the
    dialect for a fixture whose ``decode`` refuses.
    """
    snaps = sorted(root.glob("crates/*/tests/golden/*/*.json"))
    snaps += sorted(root.glob("crates/*/tests/golden/*.json"))
    return snaps


def snapshot_dialects(root: Path) -> dict[str, set[str]]:
    """Map each golden snapshot's fixture path to the ids it pins."""
    found: dict[str, set[str]] = {}
    indexes: dict[Path, dict[str, list[Path]]] = {}
    for snap in golden_snapshots(root):
        try:
            data = json.loads(snap.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        ids = _walk_dialect_ids(data)
        if not ids:
            continue
        crate = snap.relative_to(root).parts[1]
        for candidate in _fixture_candidates(root, crate, snap.stem, indexes):
            found.setdefault(candidate.relative_to(root).as_posix(), set()).update(ids)
            break
    return found


def _fixture_candidates(
    root: Path, crate: str, stem: str,
    indexes: dict[Path, dict[str, list[Path]]] | None = None,
) -> list[Path]:
    """Fixture files a golden snapshot basename can name, in harness order.

    The shared harness takes the crate's ``tests/golden/fixtures`` by default.
    A crate-scoped override replaces that directory; it is never searched for
    another codec's snapshot.
    """
    override = FIXTURE_DIR_OVERRIDES.get(crate)
    base = (
        root / override
        if override is not None
        else root / "crates" / crate / "tests" / "golden" / "fixtures"
    )
    if indexes is None or any(char in stem for char in "*?["):
        return sorted(base.rglob(stem + ".*")) if base.is_dir() else []
    if base not in indexes:
        index: dict[str, list[Path]] = {}
        for path in sorted(base.rglob("*.*")):
            # A multi-extension fixture matches every prefix ending before a dot.
            for offset, char in enumerate(path.name):
                if char == ".":
                    index.setdefault(path.name[:offset], []).append(path)
        indexes[base] = index
    return indexes[base].get(stem, [])


def check_fixture_dir_overrides(root: Path, failures: list[str]) -> None:
    """Keep the checker's crate-scoped roots aligned with harness overrides."""
    actual: set[str] = set()
    crates = root / "crates"
    if crates.is_dir():
        rg = shutil.which("rg")
        if rg is not None:
            result = subprocess.run(
                [rg, "--no-config", "-l", "-0", "-g", "*.rs", "-F", ".with_fixture_dir(", str(crates)],
                capture_output=True, text=True, errors="replace",
            )
            if result.returncode in (0, 1):
                crates_resolved = crates.resolve()
                for entry in result.stdout.split("\0"):
                    if entry:
                        rel = Path(entry).resolve().relative_to(crates_resolved)
                        if len(rel.parts) >= 3 and rel.parts[1] == "src":
                            actual.add(rel.parts[0])
            else:
                rg = None
        if rg is None:
            for source in crates.glob("*/src/**/*.rs"):
                try:
                    body = source.read_text(encoding="utf-8")
                except OSError:
                    continue
                if ".with_fixture_dir(" in body:
                    actual.add(source.relative_to(crates).parts[0])
    expected = {
        crate
        for crate in FIXTURE_DIR_OVERRIDES
        if (crates / crate / "src").is_dir()
    }
    for crate in sorted(actual - expected):
        failures.append(
            f"{crate}: Harness::with_fixture_dir has no checker fixture-root override"
        )
    for crate in sorted(expected - actual):
        failures.append(
            f"{crate}: checker fixture-root override has no Harness::with_fixture_dir call"
        )


def _walk_dialect_ids(node: object) -> set[str]:
    ids: set[str] = set()
    if isinstance(node, dict):
        for key, value in node.items():
            if key == "dialect" and isinstance(value, str) and ":" in value:
                ids.add(value)
            elif key == "dialects" and isinstance(value, list):
                for entry in value:
                    if isinstance(entry, dict) and isinstance(entry.get("dialect"), str):
                        ids.add(entry["dialect"])
            else:
                ids |= _walk_dialect_ids(value)
    elif isinstance(node, list):
        for entry in node:
            ids |= _walk_dialect_ids(entry)
    return ids


def snapshot_domains(root: Path) -> dict[str, list[str]]:
    """Return the golden fixture paths that emit each dialect id."""
    domains: dict[str, list[str]] = {}
    for path, dialects in sorted(snapshot_dialects(root).items()):
        for dialect_id in sorted(dialects):
            domains.setdefault(dialect_id, []).append(path)
    return domains


# --------------------------------------------------------------------------
# Driver.
# --------------------------------------------------------------------------


def check(root: Path) -> tuple[list[str], str]:
    """Check the capability registry under ``root``. Returns failures + summary."""
    failures: list[str] = []

    try:
        identity, support, evaluations_doc = load_documents(root)
    except RegistryDataError as error:
        failures.append(str(error))
        return failures, ""

    known = {
        row["id"]
        for row in identity.get("dialect", [])
        if _is_table(row) and isinstance(row.get("id"), str)
    }
    if not known:
        failures.append(f"{IDENTITY_REL.as_posix()}: no identity rows to support")
        return failures, ""
    formats = check_formats(support.get("format"), known, failures)
    evaluations = check_evaluations(evaluations_doc, known, failures)
    check_fixture_dir_overrides(root, failures)
    domains = snapshot_domains(root)

    rows = support.get("support")
    if rows is None:
        failures.append("no [[support]] rows")
        return failures, ""
    if not isinstance(rows, list) or not rows:
        failures.append("[[support]] must be a non-empty array of tables")
        return failures, ""

    covered: Counter[str] = Counter()
    writes: dict[str, object] = {}
    reads: dict[str, object] = {}
    tally: Counter[str] = Counter()
    for index, row in enumerate(rows):
        dialect_id, read, write = check_row(row, index, known, domains, failures)
        if dialect_id is None:
            continue
        covered[dialect_id] += 1
        writes[dialect_id] = write
        reads[dialect_id] = read
        if isinstance(read, str):
            tally[read] += 1

    check_totality(known, covered, failures)
    check_unknown_dispositions(identity, reads, failures)
    check_declared_levels(formats, reads, writes, evaluations, failures)
    scored = sum(n for value, n in tally.items() if value in READ_SCORES)
    fixture_total = sum(len(paths) for paths in domains.values())
    summary = (
        f"dialect-support: ok ({len(rows)} rows covering {len(known)} identity rows; "
        f"{scored} scored, {tally['detected']} detected, {tally['refused']} refused, "
        f"{tally['unclassified-recovered']} unclassified-recovered; "
        f"{fixture_total} golden fixture-domain confirmations; "
        f"{sum(1 for value in writes.values() if value == 'preserved')} preserved)"
    )
    return failures, summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "root",
        nargs="?",
        type=Path,
        default=ROOT,
        help="repository root (default: parent of scripts/)",
    )
    args = parser.parse_args(argv)
    failures, summary = check(args.root.resolve())
    if failures:
        for failure in failures:
            print(f"error: {failure}", file=sys.stderr)
        return 1
    print(summary)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
