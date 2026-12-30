#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``scripts/check-crate-package.py``."""

from __future__ import annotations

import importlib.util
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = Path(__file__).with_name("check-crate-package.py")
SPEC = importlib.util.spec_from_file_location("check_crate_package", SCRIPT)
assert SPEC and SPEC.loader
pkg_check = importlib.util.module_from_spec(SPEC)
import sys
sys.modules[SPEC.name] = pkg_check
SPEC.loader.exec_module(pkg_check)


def write_files(root: Path, files: dict[str, str | bytes]) -> None:
    for rel, content in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, bytes):
            path.write_bytes(content)
        else:
            path.write_text(content, encoding="utf-8")


def make_crate_tarball(path: Path, name: str, version: str, files: dict[str, bytes]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(path, "w:gz") as archive:
        for rel, data in files.items():
            info = tarfile.TarInfo(name=f"{name}-{version}/{rel}")
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))


class GlobAndStaticTests(unittest.TestCase):
    def test_glob_matching_matches_cargo_exclude_semantics(self) -> None:
        patterns = (
            "tests/golden/**",
            "src/integration_tests/**",
            "src/integration_tests.rs",
            "src/test_support/**",
            "src/test_support.rs",
            "src/**/tests/**",
            "src/**/tests.rs",
            "src/**/*_tests/**",
            "src/**/*_tests.rs",
            "src/**/test_support/**",
            "src/**/test_support.rs",
        )
        for path in (
            "tests/golden/a.json",
            "tests/golden/sub/b.bin",
            "src/integration_tests/x.rs",
            "src/integration_tests.rs",
            "src/test_support/mod.rs",
            "src/test_support.rs",
            "src/tests.rs",
            "src/a/tests.rs",
            "src/a/b/tests/c.rs",
            "src/foo_tests.rs",
            "src/a/foo_tests/b.rs",
            "src/a/test_support.rs",
            "src/a/test_support/h.rs",
        ):
            with self.subTest(excluded=path):
                self.assertTrue(pkg_check.matches_exclude(path, patterns))
        for path in (
            "Cargo.toml",
            "src/lib.rs",
            "src/design.rs",
            "src/integration_tests_extra.rs",
            "src/test_support_api.rs",
            "src/my_tests_helper.rs",
            "tests/api.rs",
        ):
            with self.subTest(included=path):
                self.assertFalse(pkg_check.matches_exclude(path, patterns))

    def test_repo_passes_static_check(self) -> None:
        self.assertEqual(pkg_check.check_static(ROOT), [])

    def test_skips_unpublishable_crates(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_files(root, {
                "Cargo.toml": '[workspace]\nmembers = ["crates/internal"]\n[workspace.package]\nversion = "0.1.0"\n',
                "crates/internal/Cargo.toml": (
                    '[package]\nname = "internal"\nversion.workspace = true\n'
                    'publish = false\nexclude = ["src/lib.rs"]\n'
                ),
                "crates/internal/src/lib.rs": "mod missing;\n",
            })
            self.assertEqual(pkg_check.check_static(root), [])

    def test_rejects_test_support_exclusion_when_feature_exists(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_files(root, {
                "Cargo.toml": '[workspace]\nmembers = ["crates/core"]\n[workspace.package]\nversion = "0.1.0"\n',
                "crates/core/Cargo.toml": (
                    '[package]\nname = "core"\nversion.workspace = true\n'
                    'exclude = ["src/test_support/**"]\n'
                    '[features]\ntest-support = []\n'
                ),
                "crates/core/src/lib.rs": "pub fn ok() {}\n",
                "crates/core/src/test_support/mod.rs": "pub fn helper() {}\n",
            })
            findings = pkg_check.check_static(root)
            self.assertTrue(any("test-support" in str(f) for f in findings), findings)

    def test_detects_ungated_mod_path_and_include_but_allows_cfg_test(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_files(root, {
                "Cargo.toml": '[workspace]\nmembers = ["crates/demo"]\n[workspace.package]\nversion = "0.1.0"\n',
                "crates/demo/Cargo.toml": (
                    '[package]\nname = "demo"\nversion.workspace = true\n'
                    'exclude = ["tests/golden/**", "src/**/tests.rs", "src/test_support/**", "src/foo_tests.rs"]\n'
                ),
                "crates/demo/src/lib.rs": (
                    "mod bad;\n"
                    '#[path = "foo_tests.rs"]\n'
                    "mod renamed;\n"
                    'const X: &str = include_str!("../tests/golden/a.txt");\n'
                    'const Y: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/test_support/b.bin"));\n'
                    "#[cfg(test)]\n"
                    "mod tests;\n"
                    "#[cfg(all(test, unix))]\n"
                    "mod unix_tests {\n"
                    '    const Z: &[u8] = include_bytes!("test_support/b.bin");\n'
                    "}\n"
                    "#[cfg(test)]\n"
                    'const T: &str = include_str!("../tests/golden/a.txt");\n'
                    "#[cfg(any(test, feature = \"extra\"))]\n"
                    "mod sometimes_live {\n"
                    '    const W: &[u8] = include_bytes!("test_support/b.bin");\n'
                    "}\n"
                ),
                "crates/demo/src/bad/tests.rs": "",
                "crates/demo/src/bad.rs": "mod tests;\n",
                "crates/demo/src/foo_tests.rs": "",
                "crates/demo/src/tests.rs": "",
                "crates/demo/src/test_support/b.bin": b"abc",
                "crates/demo/tests/golden/a.txt": "hi",
            })
            messages = [str(f) for f in pkg_check.check_static(root)]
            self.assertTrue(any("mod renamed" in m for m in messages), messages)
            self.assertTrue(any("include_str!" in m and "tests/golden/a.txt" in m for m in messages), messages)
            self.assertTrue(any("include_bytes!" in m and "src/test_support/b.bin" in m for m in messages), messages)
            self.assertTrue(any("mod tests" in m and "src/bad/tests.rs" in m for m in messages), messages)
            self.assertTrue(any("sometimes_live" not in m and "test_support/b.bin" in m and ":16:" in m for m in messages), messages)
            self.assertFalse(any("unix_tests" in m or ":10:" in m or ":11:" in m for m in messages), messages)
            self.assertFalse(any("demo/src/lib.rs:6:" in m or "demo/src/lib.rs:7:" in m for m in messages), messages)

    def test_skips_files_only_reachable_under_cfg_test_mod(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_files(root, {
                "Cargo.toml": '[workspace]\nmembers = ["crates/demo"]\n[workspace.package]\nversion = "0.1.0"\n',
                "crates/demo/Cargo.toml": (
                    '[package]\nname = "demo"\nversion.workspace = true\n'
                    'exclude = ["tests/golden/**"]\n'
                ),
                "crates/demo/src/lib.rs": "#[cfg(test)]\nmod integration_tests;\n",
                "crates/demo/src/integration_tests.rs": 'const FIX: &[u8] = include_bytes!("../tests/golden/a.bin");\n',
                "crates/demo/tests/golden/a.bin": b"abc",
            })
            self.assertEqual(pkg_check.check_static(root), [])

    def test_dialect_style_path_attr_resolves_relative_to_file_parent(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_files(root, {
                "Cargo.toml": '[workspace]\nmembers = ["crates/demo"]\n[workspace.package]\nversion = "0.1.0"\n',
                "crates/demo/Cargo.toml": (
                    '[package]\nname = "demo"\nversion.workspace = true\n'
                    'exclude = ["src/**/tests.rs"]\n'
                ),
                "crates/demo/src/lib.rs": "mod sub;\n",
                "crates/demo/src/sub.rs": '#[path = "sub/tests.rs"]\npub(crate) mod leaked;\n',
                "crates/demo/src/sub/tests.rs": "",
            })
            messages = [str(f) for f in pkg_check.check_static(root)]
            self.assertEqual(len(messages), 1, messages)
            self.assertIn("sub/tests.rs", messages[0])


class PackagingTierTests(unittest.TestCase):
    def test_allow_dirty_rejected_in_ci(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            with patch.dict(os.environ, {"CI": "true"}, clear=False):
                _, _, status = pkg_check._run_package_tier(
                    ROOT, Path(tmp), allow_dirty=True, skip_fetch=True, selected_names=None,
                )
            self.assertEqual(status, 1)

    def test_tarball_inspection_catches_leaked_excluded_paths(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tarball = Path(tmp) / "demo-0.1.0.crate"
            make_crate_tarball(tarball, "demo", "0.1.0", {
                "Cargo.toml": b'[package]\nname = "demo"\n',
                "src/lib.rs": b"",
                "src/foo_tests.rs": b"",
                "tests/golden/x.json": b"{}",
            })
            leaked = pkg_check._inspect_tarball(
                tarball, "demo", "0.1.0", ("tests/golden/**", "src/**/*_tests.rs"),
            )
            self.assertEqual(leaked, ["src/foo_tests.rs", "tests/golden/x.json"])
            self.assertEqual(pkg_check._inspect_tarball(tarball, "demo", "0.1.0", ()), [])

    def test_lockfile_subset_assertion(self) -> None:
        root_lock = (
            '[[package]]\nname = "cadmpeg-core"\nversion = "0.7.17"\n'
            '[[package]]\nname = "serde"\nversion = "1.0.229"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
        )
        ok_temp = (
            '[[package]]\nname = "cadmpeg-core"\nversion = "0.7.17"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
            '[[package]]\nname = "serde"\nversion = "1.0.229"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
        )
        bad_temp = (
            '[[package]]\nname = "serde"\nversion = "1.0.228"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
        )
        self.assertEqual(pkg_check.assert_lockfile_subset(root_lock, bad_temp), [
            ("serde", "1.0.228", "registry+https://github.com/rust-lang/crates.io-index")
        ])
        self.assertEqual(pkg_check.assert_lockfile_subset(root_lock, ok_temp), [
            ("cadmpeg-core", "0.7.17", "registry+https://github.com/rust-lang/crates.io-index")
        ])
        same_temp = (
            '[[package]]\nname = "serde"\nversion = "1.0.229"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
        )
        self.assertEqual(pkg_check.assert_lockfile_subset(root_lock, same_temp), [])

    def test_synthetic_workspace_omits_locked_and_copies_dev_profile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            unpack_dir = Path(tmp) / "unpacked"
            unpack_dir.mkdir()
            root_manifest = {
                "profile": {
                    "dev": {
                        "debug": "line-tables-only",
                        "package": {"sha2": {"opt-level": 3}},
                    }
                }
            }
            meta_crates = [
                {"name": "cadmpeg-core", "version": "0.7.17", "targets": [{"kind": ["lib"]}]},
                {"name": "cadmpeg-codec-f3d", "version": "0.7.17", "targets": [{"kind": ["lib"]}]},
            ]
            manifest_path = pkg_check._write_synthetic_workspace(
                root_manifest, unpack_dir, meta_crates, ["cadmpeg-codec-f3d"],
            )
            text = manifest_path.read_text(encoding="utf-8")
            self.assertIn('members = ["cadmpeg-codec-f3d-0.7.17"]', text)
            self.assertIn("[profile.dev]", text)
            self.assertIn("[profile.dev.package.sha2]", text)
            self.assertIn("opt-level = 3", text)
            self.assertIn("[patch.crates-io]", text)
            self.assertIn('cadmpeg-core = { path = "cadmpeg-core-0.7.17" }', text)
            self.assertIn('cadmpeg-codec-f3d = { path = "cadmpeg-codec-f3d-0.7.17" }', text)

    def test_unpacked_check_invokes_cargo_without_locked_and_sets_rustc_lock_env(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = tmp_path / "repo"
            write_files(repo, {
                "Cargo.toml": '[workspace]\nmembers = []\n[profile.dev]\ndebug = "line-tables-only"\n',
                "Cargo.lock": (
                    '[[package]]\nname = "serde"\nversion = "1.0.229"\n'
                    'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
                ),
            })
            tarball = tmp_path / "cadmpeg-codec-f3d-0.7.17.crate"
            make_crate_tarball(tarball, "cadmpeg-codec-f3d", "0.7.17", {
                "Cargo.toml": b'[package]\nname = "cadmpeg-codec-f3d"\nversion = "0.7.17"\n',
                "src/lib.rs": b"pub fn ok() {}\n",
            })
            meta = [{"name": "cadmpeg-codec-f3d", "version": "0.7.17", "targets": [{"kind": ["lib"]}]}]
            captured: dict[str, object] = {}

            def fake_run(cmd, cwd=None, env=None, **_kwargs):
                captured["cmd"] = cmd
                captured["env"] = env
                return type("Proc", (), {"returncode": 0})()

            with patch.dict(os.environ, {"CI_RUNNER_RAM_GIB": "15", "RUNNER_TEMP": str(tmp_path / "rt")}, clear=False):
                with patch.object(pkg_check.subprocess, "run", side_effect=fake_run):
                    status = pkg_check._run_unpacked_check(
                        repo, {"cadmpeg-codec-f3d": tarball}, meta,
                        ["cadmpeg-codec-f3d"], tmp_path / "work", target_dir=None,
                    )
            self.assertEqual(status, 0)
            self.assertEqual(captured["cmd"], ["cargo", "check", "--offline", "-p", "cadmpeg-codec-f3d", "--lib"])
            self.assertNotIn("--locked", captured["cmd"])
            env = captured["env"]
            assert isinstance(env, dict)
            self.assertEqual(env["CARGO_INCREMENTAL"], "0")
            self.assertEqual(env["CARGO_PROFILE_DEV_DEBUG"], "0")
            self.assertEqual(env["CI_RUSTC_MEMORY_GIB"], "11.75")
            self.assertTrue(env["CI_RUSTC_LOCK_FILE"].endswith("rustc-lock/budget"))
            self.assertTrue(env["RUSTC_WRAPPER"].endswith("scripts/ci_rustc_lock.py"))
            self.assertTrue(env["CI_RUSTC_LOG"].endswith("cadmpeg-telemetry/crate-package.tsv"))

    def test_safe_extract_rejects_traversal_and_symlink(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / "out"
            dest.mkdir()
            bad = Path(tmp) / "bad.crate"
            with tarfile.open(bad, "w:gz") as archive:
                info = tarfile.TarInfo(name="../escape.txt")
                info.size = 1
                archive.addfile(info, io.BytesIO(b"x"))
            with self.assertRaises(ValueError):
                pkg_check._safe_extract_crate(bad, dest)

    def test_workflows_never_pass_allow_dirty_and_ci_wires_tiers(self) -> None:
        ci_yml = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        publish_yml = (ROOT / ".github/workflows/publish-crates.yml").read_text(encoding="utf-8")
        self.assertNotIn("--allow-dirty", ci_yml)
        self.assertNotIn("--allow-dirty", publish_yml)
        self.assertIn("python3 scripts/check-crate-package.py\n", ci_yml)
        self.assertIn("python3 scripts/check-crate-package.py package --skip-fetch", ci_yml)
        self.assertIn("python3 scripts/check-crate-package.py check --skip-fetch --scope-non-golden-excludes", ci_yml)
        self.assertIn("python3 scripts/check-crate-package.py package --skip-fetch", publish_yml)
        self.assertLess(
            publish_yml.index("Verify package sizes and members"),
            publish_yml.index("Publish workspace to crates.io"),
        )


if __name__ == "__main__":
    unittest.main()
