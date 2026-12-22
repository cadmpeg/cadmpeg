#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check that committed files under `corpus/` stay within the repository size budget.

Admit a CAD file into `corpus/` only when a test in this repository reads it.
Bulk datasets and systematic control sets belong in `cadmpeg/corpus`.

Raising `MAX_TOTAL_BYTES` or `MAX_FILE_BYTES`, or adding an entry to
`GRANDFATHERED_FILES`, requires a reviewed edit to this script.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS_DIR = ROOT / "corpus"

MAX_TOTAL_BYTES = 64 * 1024 * 1024  # 64 MiB
MAX_FILE_BYTES = 1 * 1024 * 1024  # 1 MiB per new file

# Existing specimens committed before the 1 MiB per-file budget was introduced,
# capped at their committed byte size so they cannot grow silently.
GRANDFATHERED_FILES: dict[str, int] = {
    "f3d/1WireRGBWController.f3d": 1_280_360,
    "nist-pmi/catia/nist_ftc_07_asme1_rd_ct5290_ra.CATPart": 1_524_108,
    "nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt": 1_206_573,
    "nist-pmi/step/nist_ctc_02_asme1_ap242-e2.stp": 1_981_342,
    "nist-pmi/step/nist_ctc_04_asme1_ap242-e1.stp": 1_287_291,
    "nist-pmi/step/nist_ftc_06_asme1_ap242-e2.stp": 1_971_192,
    "nist-pmi/step/nist_ftc_07_asme1_ap242-e2.stp": 1_478_375,
    "nist-pmi/step/nist_ftc_10_asme1_ap242-e2.stp": 1_879_881,
}


def check_corpus_budget(
    corpus_dir: Path,
    max_total_bytes: int = MAX_TOTAL_BYTES,
    max_file_bytes: int = MAX_FILE_BYTES,
    grandfathered: dict[str, int] | None = None,
) -> tuple[int, int, list[str]]:
    if grandfathered is None:
        grandfathered = GRANDFATHERED_FILES

    if not corpus_dir.is_dir():
        return 0, 0, [f"corpus directory not found: {corpus_dir}"]

    errors: list[str] = []
    total_bytes = 0
    file_count = 0
    seen_grandfathered: set[str] = set()

    for path in sorted(corpus_dir.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(corpus_dir).as_posix()
        size = path.stat().st_size
        total_bytes += size
        file_count += 1

        if rel in grandfathered:
            seen_grandfathered.add(rel)
            ceiling = grandfathered[rel]
            if size > ceiling:
                errors.append(
                    f"corpus/{rel}: size {size} bytes exceeds grandfathered ceiling "
                    f"{ceiling} bytes"
                )
            elif size <= max_file_bytes:
                errors.append(
                    f"corpus/{rel}: size {size} bytes is within {max_file_bytes} bytes; "
                    "remove it from GRANDFATHERED_FILES"
                )
        elif size > max_file_bytes:
            errors.append(
                f"corpus/{rel}: size {size} bytes exceeds per-file budget of "
                f"{max_file_bytes} bytes ({max_file_bytes // (1024 * 1024)} MiB); "
                "place large datasets in cadmpeg/corpus instead"
            )

    for stale in sorted(set(grandfathered) - seen_grandfathered):
        errors.append(
            f"corpus/{stale}: listed in GRANDFATHERED_FILES but not present on disk; "
            "remove the stale entry"
        )

    if total_bytes > max_total_bytes:
        errors.append(
            f"corpus/: total size {total_bytes} bytes "
            f"({total_bytes / (1024 * 1024):.2f} MiB) exceeds budget of "
            f"{max_total_bytes} bytes ({max_total_bytes // (1024 * 1024)} MiB); "
            "place bulk datasets in cadmpeg/corpus or update MAX_TOTAL_BYTES in a reviewed edit"
        )

    return file_count, total_bytes, errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Check committed corpus/ size budget.")
    parser.add_argument(
        "--corpus-dir",
        type=Path,
        default=CORPUS_DIR,
        help="Path to the corpus directory (defaults to repository corpus/).",
    )
    args = parser.parse_args(argv)

    file_count, total_bytes, errors = check_corpus_budget(args.corpus_dir)
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    print(
        f"OK: corpus/ has {file_count} files totaling {total_bytes} bytes "
        f"({total_bytes / (1024 * 1024):.2f} MiB / {MAX_TOTAL_BYTES // (1024 * 1024)} MiB budget)."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
