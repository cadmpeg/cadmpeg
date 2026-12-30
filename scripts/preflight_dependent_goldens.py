# SPDX-License-Identifier: Apache-2.0
"""A change to a shared crate runs the golden tests of every crate that depends on it.

A change to `cadmpeg-ir`, `cadmpeg-core`, `cadmpeg-asm`, or another crate that
codecs build on can change the goldens of a codec the branch never touched,
for example a body kind that the SAT goldens pin. Running only the changed
crate's tests misses that drift, and CI then fails. The check selects the
reached crates the same way CI does (`scripts/ci_scope.py`), keeps the
dependents whose goldens the change can move, and prints the one command that
checks those goldens. Crate-local test `.rs` files (excluding `test_support`,
which dependents can compile via `feature = "test-support"`) are ignored
because they cannot affect other crates' goldens.
"""

from __future__ import annotations

import contextlib
import importlib.util
import inspect
import re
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
# The package and test target that walk every committed golden document.
SWEEP = ("cadmpeg-test-support", "golden_unknown_key_sweep")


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


def dependencies(root: Path, directory: str, *kinds: str) -> set[str]:
    manifest = tomllib.loads((root / directory / "Cargo.toml").read_text())
    return {name for table in (manifest, *manifest.get("target", {}).values())
            for kind in kinds for name in table.get(kind, {})}


def built_on(root: Path, directories: dict[str, str], changed: set[str]) -> set[str]:
    """`changed` and every crate whose non-test build contains one of them."""
    builds = {name: dependencies(root, directory, "dependencies", "build-dependencies")
              for name, directory in directories.items()}
    found = set(changed)
    while new := {name for name, uses in builds.items() if uses & found} - found:
        found |= new
    return found


def golden_source(root: Path, directory: str) -> str:
    """The text of a crate's golden tests and of the `test_support` modules they name."""
    source = root / directory / "src"
    modules: dict[str, list[Path]] = {}
    for path in sorted((source / "test_support").rglob("*.rs")):
        modules.setdefault(path.relative_to(source / "test_support").parts[0].removesuffix(".rs"),
                           []).append(path)
    pending = [source / "golden_tests.rs", *sorted((source / "golden_tests").rglob("*.rs")),
               source / "test_support.rs", *modules.pop("mod", [])]
    text = ""
    while pending:
        path = pending.pop()
        if not path.is_file():
            continue
        # A `mod name;` item declares a module and does not use it.
        added = re.sub(r"\bmod \w+;", "", path.read_text())
        text += added
        for name in set(re.findall(r"\w+", added)) & modules.keys():
            pending += modules.pop(name)
    return text


def goldens_name(root: Path, directory: str, carriers: set[str]) -> bool:
    """Whether golden tests use one of `carriers`, which the crate has as dev-dependencies.

    A dev-dependency reaches every test of a crate, and often no golden test.
    """
    crates = {name.replace("-", "_") for name in dependencies(root, directory, "dev-dependencies") & carriers}
    return not crates.isdisjoint(re.findall(r"\w+", golden_source(root, directory)))


def reached(root: Path, paths: list[str], directories: dict[str, str],
            base_lock: str | None, *, base_manifest: str | None = None,
            statuses: dict[str, str] | None = None) -> tuple[set[str], set[str]]:
    """The packages that CI tests for `paths`, and those that need no dependency to be reached.

    A package can read a changed file itself, and a shared input or a manifest
    reaches packages in ways that the dependency tables do not show.
    """
    spec = importlib.util.spec_from_file_location("preflight_dependent_scope",
                                                  root / SCOPE)
    if spec is None or spec.loader is None:
        return set(), set()
    scope = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = scope
    spec.loader.exec_module(scope)
    parameters = inspect.signature(scope.select).parameters
    kwargs: dict[str, object] = {"base_lock": base_lock}
    if "base_manifest" in parameters:
        kwargs["base_manifest"] = base_manifest
    if "statuses" in parameters:
        kwargs["statuses"] = statuses
    selection = scope.select(root, paths, **kwargs)
    packages = set(selection["packages"]) if selection["rust"] else set()
    if selection["full"] or any(PurePosixPath(path).name == "Cargo.lock" for path in paths):
        return packages, packages
    read_by = scope.readers(root, tuple(sorted((directory, name) for name, directory in directories.items())))
    return packages, {name for path in paths
                      for prefix in (path, *map(str, PurePosixPath(path).parents))
                      for name in read_by.get(prefix, ())}


def run(context):
    paths = context.changed_paths()
    relevant = [path for path in paths if not is_local_test_path(path)]
    candidates = any(
        crate_of(path) is not None or path.startswith("corpus/")
        or path.rsplit("/", 1)[-1] in {"Cargo.toml", "Cargo.lock"}
        for path in relevant
    )
    if not candidates:
        if len(relevant) < len(paths):
            return context.passed("no non-test crate source, manifest or corpus fixture changed")
        return context.passed("no crate, manifest or corpus fixture changed")
    with target_root(context) as root:
        if not (root / SCOPE).is_file():
            return context.skipped(f"no {SCOPE}")
        directories = packages(root)
        changed = {name for name, directory in directories.items()
                   if any(path.startswith(directory + "/") for path in relevant)}
        golden = {name for name, directory in directories.items() if has_goldens(root, directory)}
        selected, direct = reached(
            root, relevant, directories, context.read_base("Cargo.lock"),
            base_manifest=(context.read_base("corpus/manifest.toml")
                           if "corpus/manifest.toml" in relevant else None),
            statuses=context.changed_statuses(),
        )
        carriers = built_on(root, directories, changed | direct)
        dependents = [name for name in sorted(golden & selected - changed)
                      if name in carriers or goldens_name(root, directories[name], carriers)]
    if not dependents:
        return context.passed("no other crate's goldens depend on the changed crates")
    changed_list = ", ".join(sorted(changed)) or "shared inputs"
    sweep_package, sweep_target = SWEEP
    packages_tested = sorted({*dependents, *(changed & golden), sweep_package})
    command = (f"cargo test -q --no-fail-fast {' '.join(f'-p {name}' for name in packages_tested)} "
               f"--lib --test {sweep_target} -- golden")
    return context.warned(
        f"changes to {changed_list} reach the goldens of {len(dependents)} other crate(s)",
        *dependents, f"run: {command}",
        f"regenerate intended changes with UPDATE_GOLDEN=1 {command}",
    )
