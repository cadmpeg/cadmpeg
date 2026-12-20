#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check Rust formatting across all workspace crates in parallel.

Runs ``rustfmt --edition <edition> --config skip_children=true --check`` over
workspace Rust files discovered from ``cargo metadata --no-deps``. Setting
``skip_children=true`` prevents each ``rustfmt`` invocation from re-walking
child modules and lets files be formatted in balanced parallel buckets.
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
JOBS_ENV = "CADMPEG_JOBS"
MAX_CMD_CHARS = 16000
SCAN_DIRS = ("src", "tests", "benches", "examples")


def default_jobs() -> int:
    configured = os.environ.get(JOBS_ENV, "").strip()
    if configured:
        if not configured.isdigit() or int(configured) < 1:
            raise SystemExit(f"{JOBS_ENV} must be a positive integer, not {configured!r}")
        return int(configured)
    process_cpu_count = getattr(os, "process_cpu_count", None)
    if process_cpu_count is not None:
        return process_cpu_count() or 1
    return os.cpu_count() or 1


def workspace_rust_files(root: Path) -> dict[str, list[Path]]:
    """Return ``{edition: [file, ...]}`` for all workspace members."""
    result = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=root,
        capture_output=True,
        text=True,
        check=True,
    )
    metadata = json.loads(result.stdout)
    by_edition: dict[str, list[Path]] = {}
    for package in metadata["packages"]:
        edition = package["edition"]
        package_dir = Path(package["manifest_path"]).parent
        files = by_edition.setdefault(edition, [])
        build_rs = package_dir / "build.rs"
        if build_rs.is_file():
            files.append(build_rs)
        for name in SCAN_DIRS:
            directory = package_dir / name
            if directory.is_dir():
                files.extend(sorted(directory.rglob("*.rs")))
    return by_edition


def build_batches(
    by_edition: dict[str, list[Path]],
    workers: int,
    root: Path,
) -> list[tuple[str, list[str]]]:
    """Partition files into size-balanced batches respecting command length."""
    batches: list[tuple[str, list[str]]] = []
    for edition, paths in sorted(by_edition.items()):
        sized = sorted(
            ((path.stat().st_size, path.relative_to(root).as_posix()) for path in paths),
            reverse=True,
        )
        bucket_count = min(max(1, workers), len(sized))
        buckets: list[list[str]] = [[] for _ in range(bucket_count)]
        loads = [0] * bucket_count
        for size, rel in sized:
            index = min(range(bucket_count), key=loads.__getitem__)
            buckets[index].append(rel)
            loads[index] += size
        for bucket in buckets:
            chunk: list[str] = []
            chunk_len = 0
            for rel in bucket:
                if chunk and chunk_len + len(rel) + 1 > MAX_CMD_CHARS:
                    batches.append((edition, chunk))
                    chunk = []
                    chunk_len = 0
                chunk.append(rel)
                chunk_len += len(rel) + 1
            if chunk:
                batches.append((edition, chunk))
    return batches


def run_batch(
    root: Path,
    edition: str,
    files: list[str],
    *,
    check: bool,
) -> tuple[int, str, str]:
    command = ["rustfmt", "--edition", edition, "--config", "skip_children=true"]
    if check:
        command.append("--check")
    command.extend(files)
    result = subprocess.run(command, cwd=root, capture_output=True, text=True)
    return result.returncode, result.stdout, result.stderr


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="format files in place instead of checking")
    parser.add_argument("--jobs", type=int, help="worker thread count (default: CPU count or CADMPEG_JOBS)")
    args = parser.parse_args(argv)
    workers = args.jobs if args.jobs is not None else default_jobs()
    if workers < 1:
        parser.error("--jobs must be a positive integer")
    by_edition = workspace_rust_files(ROOT)
    batches = build_batches(by_edition, workers, ROOT)
    check = not args.write
    with ThreadPoolExecutor(max_workers=min(workers, max(1, len(batches)))) as pool:
        outcomes = list(pool.map(lambda batch: run_batch(ROOT, batch[0], batch[1], check=check), batches))
    failed = False
    for returncode, stdout, stderr in outcomes:
        if stdout:
            sys.stdout.write(stdout)
        if stderr:
            sys.stderr.write(stderr)
        if returncode != 0:
            failed = True
    if failed:
        return 1
    total = sum(len(paths) for paths in by_edition.values())
    if check:
        print(f"fmt: ok ({total} files)")
    else:
        print(f"fmt: formatted {total} files")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
