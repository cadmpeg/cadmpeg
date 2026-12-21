# SPDX-License-Identifier: Apache-2.0
"""A change to a shared crate runs the golden tests of every crate that depends on it.

A change to `cadmpeg-ir`, `cadmpeg-core`, `cadmpeg-asm`, or another crate that
codecs build on can change the goldens of a codec the branch never touched,
for example a body kind that the SAT goldens pin. Running only the changed
crate's tests misses that drift, and CI then fails. The check selects the
reached crates the same way CI does (`scripts/ci_scope.py`) and lists the
dependents that have golden tests. Crate-local test `.rs` files (excluding
`test_support`, which dependents can compile via `feature = "test-support"`)
are ignored because they cannot affect other crates' goldens.
"""

from __future__ import annotations

import contextlib
import importlib.util
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path, PurePosixPath

from preflight import crate_of, is_test_path

NAME = "dependent-goldens"
ORDER = 75

SCOPE = "scripts/ci_scope.py"
GOLDEN_MARKERS = ("src/golden_tests.rs", "src/golden_tests", "tests/golden")


def is_local_test_path(path: str) -> bool:
    """Whether `path` is crate-local test Rust code that cannot affect dependents.

    Excludes `test_support` because crates expose `pub mod test_support` behind
    `feature = "test-support"`, which dependent crates compile in tests.
    """
    if not path.endswith(".rs"):
        return False
    parts = PurePosixPath(path).parts
    if len(parts) <= 2 or parts[0] != "crates":
        return False
    inner = PurePosixPath(*parts[2:])
    if "test_support" in (*inner.parent.parts, inner.stem):
        return False
    return is_test_path(inner.as_posix())


@contextlib.contextmanager
def target_root(context):
    """Yield a filesystem root containing the exact tree under test."""
    if context.rev_mismatch() is None:
        yield context.root
        return
    with tempfile.TemporaryDirectory(prefix="preflight-goldens-") as tmp:
        process = subprocess.Popen(
            ["git", "archive", "--format=tar", context.rev],
            cwd=context.root, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        assert process.stdout is not None and process.stderr is not None
        tar_error: tarfile.TarError | None = None
        try:
            with tarfile.open(fileobj=process.stdout, mode="r|") as archive:
                archive.extractall(tmp, filter="data")
        except tarfile.TarError as error:
            tar_error = error
        finally:
            process.stdout.close()
            stderr = process.stderr.read().decode(errors="replace").strip()
            process.stderr.close()
            status = process.wait()
        if status:
            raise RuntimeError(f"git archive {context.rev} failed: {stderr or f'exit {status}'}")
        if tar_error is not None:
            raise tar_error
        yield Path(tmp)


def packages(root: Path) -> dict[str, str]:
    """Package name -> crate directory, for crates/*."""
    found = {}
    for manifest in sorted(root.glob("crates/*/Cargo.toml")):
        name = tomllib.loads(manifest.read_text()).get("package", {}).get("name")
        if name:
            found[name] = manifest.parent.relative_to(root).as_posix()
    return found


def has_goldens(root: Path, directory: str) -> bool:
    return any((root / directory / marker).exists() for marker in GOLDEN_MARKERS)


def reached(root: Path, paths: list[str], base_lock: str | None) -> list[str] | None:
    spec = importlib.util.spec_from_file_location("preflight_dependent_scope",
                                                  root / SCOPE)
    if spec is None or spec.loader is None:
        return None
    scope = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = scope
    spec.loader.exec_module(scope)
    selection = scope.select(root, paths, base_lock=base_lock)
    return selection.get("packages", []) if selection.get("rust") else []


def run(context):
    paths = context.changed_paths()
    relevant = [path for path in paths if not is_local_test_path(path)]
    candidates = any(
        crate_of(path) is not None
        or path.rsplit("/", 1)[-1] in {"Cargo.toml", "Cargo.lock"}
        for path in relevant
    )
    if not candidates:
        if len(relevant) < len(paths):
            return context.passed("no non-test crate source or manifest changed")
        return context.passed("no crate or manifest changed")
    with target_root(context) as root:
        if not (root / SCOPE).is_file():
            return context.skipped(f"no {SCOPE}")
        directories = packages(root)
        changed = {name for name, directory in directories.items()
                   if any(path.startswith(directory + "/") for path in relevant)}
        manifests = [path for path in relevant
                     if path.rsplit("/", 1)[-1] in {"Cargo.toml", "Cargo.lock"}]
        if not changed and not manifests:
            return context.passed("no crate or manifest changed")
        dependents = sorted(name for name in (reached(root, relevant,
                                                      context.read_base("Cargo.lock")) or [])
                            if name not in changed and name in directories
                            and has_goldens(root, directories[name]))
    if not dependents:
        return context.passed("no other crate's goldens depend on the changed crates")
    changed_list = ", ".join(sorted(changed)) or "shared inputs"
    return context.warned(
        f"changes to {changed_list} reach the goldens of {len(dependents)} other crate(s)",
        *dependents, "run: cargo test-fast golden",
        "regenerate intended changes with UPDATE_GOLDEN=1 cargo test-fast golden",
    )
