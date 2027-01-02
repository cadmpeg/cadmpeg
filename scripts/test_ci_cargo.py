# SPDX-License-Identifier: Apache-2.0
import contextlib
import io
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import ci_cargo, ci_codec_families, ci_rustc_lock
from scripts.ci_cargo import command, low_ram_rustc_wrapper, package_name, plan, run, test_binaries
from scripts.ci_rustc_lock import WORKSPACE, crate_name, evaluate_warnings, is_clippy_driver, peak_gib, slots

# Answers `--list` like a libtest binary and runs the tests its arguments
# select: `passes` passes, `fails` fails, `hangs` never finishes, `silent`
# never finishes and prints nothing, `moves` takes half a second, `parts`
# writes its result line in two parts half a second apart, and `slow` reports
# 20 seconds. Like libtest, it flushes each line.
FAKE_LIBTEST = textwrap.dedent('''\
    import sys, time
    TESTS = {TESTS}
    args = sys.argv[1:]
    if '--list' in args:
        print('\\n'.join(name + ': test' for name in TESTS))
        raise SystemExit(0)
    skips = [args[i + 1] for i, a in enumerate(args) if a == '--skip']
    filters = [a for i, a in enumerate(args)
               if not a.startswith('-') and (i == 0 or args[i - 1] != '--skip')]
    failed = False
    for name in TESTS:
        if any(s in name for s in skips) or (filters and not any(f in name for f in filters)):
            continue
        if name.endswith('hangs'):
            print(f'test {{name}} has been running for over 60 seconds', flush=True)
        if name.endswith(('hangs', 'silent')):
            time.sleep(60)
        if 'moves' in name:
            time.sleep(0.5)
        seconds = 20 if 'slow' in name else 0.001
        if name.endswith('parts'):
            print(f'test {{name}} ... o', end='', flush=True)
            time.sleep(0.5)
            print(f'k <{{seconds:.3f}}s>', flush=True)
            continue
        if name.endswith('fails'):
            print(f'test {{name}} ... FAILED <{{seconds:.3f}}s>', flush=True)
            failed = True
        else:
            print(f'test {{name}} ... ok <{{seconds:.3f}}s>', flush=True)
    raise SystemExit(101 if failed else 0)
''')


def fake_binary(path: Path, tests: list[str]) -> str:
    path.write_text(f'#!{sys.executable}\n' + FAKE_LIBTEST.format(TESTS=tests))
    path.chmod(0o755)
    return str(path)


def artifact(package_id: str, kind: str, target: str, executable: str | None,
             test: bool = True) -> str:
    return json.dumps({
        'reason': 'compiler-artifact', 'package_id': package_id,
        'manifest_path': '/w/crates/x/Cargo.toml',
        'target': {'kind': [kind], 'name': target},
        'profile': {'test': test}, 'executable': executable,
    })


class CommandTests(unittest.TestCase):
    def test_scoped_features_reach_selected_packages(self):
        for packages, expected in [
            (["cadmpeg", "cadmpeg-registry", "cadmpeg-codec-freecad"], "cadmpeg/fcstd,cadmpeg-registry/fcstd"),
            (["cadmpeg"], "cadmpeg/fcstd"),
            (["cadmpeg-registry"], "cadmpeg-registry/fcstd"),
        ]:
            with self.subTest(packages=packages):
                args = command(["test", "--no-run", "--bins", "--tests"], packages, codecs=["freecad"])
                self.assertEqual(args[args.index("--features") + 1], expected)
                self.assertIn("--bins", args)
                self.assertNotIn("--lib", args)

    def test_rustc_lock_wrapper_estimates_peak_memory(self):
        self.assertTrue(low_ram_rustc_wrapper().is_file())
        self.assertEqual(crate_name(["--crate-name", "cadmpeg_ir", "src/lib.rs"]), "cadmpeg_ir")
        self.assertEqual(crate_name(["--crate-name=cadmpeg_codec_f3d"]), "cadmpeg_codec_f3d")
        self.assertIsNone(crate_name(["-vV"]))
        crate = str(WORKSPACE / "crates/cadmpeg-asm")
        self.assertGreater(peak_gib(["--crate-name", "cadmpeg_codec_f3d", "--test"], crate),
                           peak_gib(["--crate-name", "cadmpeg_codec_usd", "--test"], crate))
        self.assertGreater(peak_gib(["--crate-name", "cadmpeg_asm", "--test"], crate),
                           peak_gib(["--crate-name", "cadmpeg_asm"], crate))
        self.assertLess(peak_gib(["--crate-name", "serde"], "/registry/serde-1.0.0"),
                        peak_gib(["--crate-name", "cadmpeg_asm"], crate))
        self.assertEqual(slots(5.0, 4.5), 18)
        self.assertEqual(slots(0.1, 4.5), 1)

    def test_rustc_lock_wrapper_runs_claims_beyond_the_budget_one_at_a_time(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = dict(os.environ, CI_RUSTC_LOCK_FILE=f"{tmp}/budget", CI_RUSTC_MEMORY_GIB="12",
                       CI_RUSTC_LOG=f"{tmp}/units.tsv")
            env.pop("CARGO_MANIFEST_DIR", None)
            # `cadmpeg_codec_f3d` and `cadmpeg_ir` each take 40 of 48 slots
            # (10.00 GiB), and `serde` takes 2 slots (0.50 GiB). Stage launch
            # order so `f3d` acquires first, `ir` queues on byte 0 behind `f3d`,
            # and `serde` launches once `ir` holds slots (byte 0 free),
            # deterministically proving `f3d`/`ir` do not overlap while `serde`
            # shares `ir`'s remaining 8 slots.
            script = "import sys, time; open(sys.argv[-1], 'w').write(f'{time.time()} '); time.sleep(0.6); open(sys.argv[-1], 'a').write(f'{time.time()}')"

            def spawn(name: str, *flags: str) -> tuple[str, Path, subprocess.Popen]:
                out = Path(tmp) / name
                proc = subprocess.Popen(
                    [sys.executable, str(low_ram_rustc_wrapper()), sys.executable, "-c", script,
                     "--crate-name", name, *flags, str(out)],
                    env=env,
                )
                return (name, out, proc)

            def wait_for_file(path: Path) -> None:
                deadline = time.monotonic() + 5.0
                while not path.exists() and time.monotonic() < deadline:
                    time.sleep(0.02)
                self.assertTrue(path.exists(), f"timed out waiting for {path.name} to start")

            f3d = spawn("cadmpeg_codec_f3d", "--test")
            wait_for_file(f3d[1])
            ir = spawn("cadmpeg_ir", "--test")
            wait_for_file(ir[1])
            serde = spawn("serde")
            runs = [f3d, ir, serde]
            self.assertEqual([proc.wait() for _, _, proc in runs], [0, 0, 0])
            spans = {name: tuple(map(float, out.read_text().split())) for name, out, _ in runs}
            overlap = lambda a, b: spans[a][0] < spans[b][1] and spans[b][0] < spans[a][1]
            self.assertFalse(overlap("cadmpeg_codec_f3d", "cadmpeg_ir"))
            self.assertTrue(overlap("serde", "cadmpeg_ir"))
            rows = [ci_rustc_lock.parse_telemetry_row(line)
                    for line in Path(f"{tmp}/units.tsv").read_text().splitlines()]
            self.assertEqual(len(rows), 6)
            self.assertTrue(all(row is not None for row in rows))
            self.assertEqual(sum(1 for row in rows if row and row["event"] == "start"), 3)
            self.assertEqual(sum(1 for row in rows if row and row["event"] == "finish"), 3)

    def test_peak_gib_treats_cadmpeg_crates_in_external_temp_dir_as_workspace(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg_unlisted_crate"], tmp),
                ci_rustc_lock.WORKSPACE_LIB_GIB,
            )
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg_unlisted_crate", "--test"], tmp),
                ci_rustc_lock.WORKSPACE_TEST_GIB,
            )
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg_codec_f3d", "--test"], tmp),
                10.00,
            )
            self.assertEqual(
                peak_gib(["--crate-name", "serde"], tmp),
                ci_rustc_lock.DEPENDENCY_GIB,
            )

    def test_clippy_driver_uses_three_tuple_fallback(self):
        self.assertTrue(is_clippy_driver("/usr/bin/clippy-driver"))
        self.assertTrue(is_clippy_driver("C:/rust/bin/clippy-driver.exe"))
        self.assertFalse(is_clippy_driver("/usr/bin/rustc"))
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg_codec_f3d", "--test"], tmp, clippy=True),
                5.50,
            )
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg_ir"], tmp, clippy=True),
                4.75,
            )
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg_f3d_native", "--test"], tmp, clippy=True),
                2.25,
            )
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg", "--test"], tmp, clippy=True),
                1.25,
            )
            self.assertEqual(
                peak_gib(["--crate-name", "cadmpeg_parasolid", "--test"], tmp, clippy=True),
                2.00,
            )

    def test_measure_only_mode_writes_telemetry_without_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "measure.tsv"
            env = {
                k: v for k, v in os.environ.items()
                if k not in ("CI_RUSTC_LOCK_FILE", "CI_RUSTC_MEMORY_GIB", "CI_RUSTC_EMPTY_HARNESS")
            }
            env["CI_RUSTC_LOG"] = str(log_path)
            proc = subprocess.run(
                [sys.executable, str(low_ram_rustc_wrapper()), sys.executable, "-c", "pass",
                 "--crate-name", "cadmpeg_parasolid", "--test"],
                env=env, capture_output=True, text=True, check=True,
            )
            self.assertEqual(proc.stdout, "")
            self.assertEqual(proc.stderr, "")
            rows = [ci_rustc_lock.parse_telemetry_row(line)
                    for line in log_path.read_text().splitlines()]
            self.assertEqual([r["event"] for r in rows if r], ["start", "finish"])
            for row in rows:
                assert row is not None
                self.assertEqual(row["crate"], "cadmpeg_parasolid")
                self.assertEqual(row["kind"], "test")
                self.assertEqual(row["requested_gib"], "2.00")
                self.assertEqual(row["granted_slots"], "0")
                self.assertEqual(row["empty_harness"], "false")

    def test_live_tailer_flushes_start_and_finish_rows(self):
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "live.tsv"
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                tailer = ci_cargo.TelemetryTailer(
                    log_path, poll_interval_s=0.05, sample_interval_s=0.0,
                )
                tailer.start()
                ci_rustc_lock.append_telemetry(log_path, {
                    "event": "start", "crate": "cadmpeg_ir", "kind": "lib",
                    "requested_gib": "7.50", "granted_slots": 30,
                    "empty_harness": "false", "wait_s": "0.0",
                    "runner_ram_gib": "15", "shard": "workspace",
                })
                deadline = time.monotonic() + 2.0
                while "start\tcadmpeg_ir" not in buf.getvalue() and time.monotonic() < deadline:
                    time.sleep(0.02)
                self.assertIn("[telemetry] start\tcadmpeg_ir\tlib\t7.50\t30", buf.getvalue())
                ci_rustc_lock.append_telemetry(log_path, {
                    "event": "finish", "crate": "cadmpeg_ir", "kind": "lib",
                    "requested_gib": "7.50", "granted_slots": 30,
                    "ru_maxrss_gib": "7.20", "exit_status": 0,
                    "empty_harness": "false", "wait_s": "0.0", "run_s": "4.2",
                    "runner_ram_gib": "15", "shard": "workspace",
                })
                tailer.stop()
            self.assertIn("[telemetry] finish\tcadmpeg_ir\tlib\t7.50\t30\t7.20\t0", buf.getvalue())

    def test_windows_guards_and_linux_only_warnings(self):
        self.assertIsNone(ci_rustc_lock.sample_memory(platform="win32"))
        self.assertIsNone(ci_rustc_lock.sample_total_ram_gib(platform="win32"))
        with patch.object(sys, "platform", "win32"):
            fake_proc = subprocess.Popen([sys.executable, "-c", "pass"])
            done, peak = ci_cargo._poll_or_wait(fake_proc, block=True)
            self.assertTrue(done)
            self.assertEqual(peak, 0.0)
            self.assertEqual(fake_proc.returncode, 0)
        high_row = {
            "event": "finish", "crate": "cadmpeg_codec_f3d", "kind": "test",
            "requested_gib": "11.75", "ru_maxrss_gib": "12.00",
            "empty_harness": "false", "runner_ram_gib": "15",
        }
        self.assertTrue(evaluate_warnings(high_row, platform="linux", ram_gib=15))
        self.assertEqual(evaluate_warnings(high_row, platform="darwin", ram_gib=7), [])
        self.assertEqual(evaluate_warnings(high_row, platform="win32", ram_gib=15), [])
        drift_row = {
            "event": "finish", "crate": "cadmpeg_codec_catia", "kind": "test",
            "requested_gib": "4.00", "ru_maxrss_gib": "4.80",
            "empty_harness": "false", "runner_ram_gib": "15",
        }
        self.assertTrue(any("reserved" in w for w in evaluate_warnings(drift_row, platform="linux", ram_gib=15)))

    def test_clippy_all_targets_wraps_compiler_and_skips_windows_lock(self):
        env = {
            "CI_PACKAGES": '["cadmpeg-ir"]',
            "CI_FULL": "false",
            "CI_CODEC_FEATURES": "[]",
            "CI_RUNNER_RAM_GIB": "15",
        }
        with tempfile.TemporaryDirectory() as tmp:
            env["RUNNER_TEMP"] = tmp
            env.pop("CI_RUSTC_LOG", None)
            with patch.dict(os.environ, env, clear=False), \
                    patch("sys.argv", ["ci_cargo.py", "clippy", "--all-targets"]), \
                    patch.object(sys, "platform", "linux"), \
                    patch("scripts.ci_cargo.subprocess.run", return_value=subprocess.CompletedProcess([], 0)) as mock_run:
                os.environ.pop("CI_RUSTC_LOG", None)
                self.assertEqual(ci_cargo.main(), 0)
            child_env = mock_run.call_args.kwargs["env"]
            self.assertEqual(child_env["RUSTC_WRAPPER"], str(low_ram_rustc_wrapper()))
            self.assertEqual(child_env["CI_TEST_SHARD"], "clippy")
            lock_dir = Path(child_env["CI_RUSTC_LOCK_FILE"]).parent
            log_path = Path(child_env["CI_RUSTC_LOG"])
            self.assertFalse(lock_dir.exists())
            self.assertFalse(log_path.resolve().is_relative_to(lock_dir.resolve()))

            win_env = {**env, "CI_FULL": "true", "CARGO_BUILD_JOBS": "4"}
            with patch.dict(os.environ, win_env, clear=False), \
                    patch("sys.argv", ["ci_cargo.py", "clippy", "--all-targets"]), \
                    patch.object(sys, "platform", "win32"), \
                    patch("scripts.ci_cargo.subprocess.run", return_value=subprocess.CompletedProcess([], 0)) as win_run:
                os.environ.pop("CI_RUSTC_LOG", None)
                self.assertEqual(ci_cargo.main(), 0)
            win_child_env = win_run.call_args.kwargs["env"]
            self.assertNotIn("CI_RUSTC_LOCK_FILE", win_child_env)
            self.assertEqual(win_child_env["CARGO_BUILD_JOBS"], "2")

    def test_report_memory_budget_counts_finishes_and_flags_unfinished_starts(self):
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "compile.tsv"
            ci_rustc_lock.append_telemetry(log_path, {
                "event": "start", "crate": "cadmpeg_ir", "kind": "test",
                "requested_gib": "10.50", "granted_slots": 42,
                "empty_harness": "false", "wait_s": "2.5",
                "runner_ram_gib": "15", "shard": "workspace",
            })
            ci_rustc_lock.append_telemetry(log_path, {
                "event": "finish", "crate": "cadmpeg_ir", "kind": "test",
                "requested_gib": "10.50", "granted_slots": 42,
                "ru_maxrss_gib": "10.20", "exit_status": 0,
                "empty_harness": "false", "wait_s": "2.5", "run_s": "12.0",
                "runner_ram_gib": "15", "shard": "workspace",
            })
            ci_rustc_lock.append_telemetry(log_path, {
                "event": "start", "crate": "cadmpeg_codec_f3d", "kind": "test",
                "requested_gib": "11.75", "granted_slots": 47,
                "empty_harness": "false", "wait_s": "1.0",
                "runner_ram_gib": "15", "shard": "workspace",
            })
            buf = io.StringIO()
            with patch.object(sys, "platform", "linux"), contextlib.redirect_stdout(buf):
                ci_cargo.report_memory_budget(log_path, ram_gib=15)
            output = buf.getvalue()
            self.assertIn("rustc memory budget: 1 units, 2 s waiting in total, 1 without finish row", output)


class ShardTests(unittest.TestCase):
    def build(self, shard: str) -> tuple[list[str], dict[str, str]]:
        """Return the build command and environment of one shard of a Fusion change."""
        env = {'CI_PACKAGES': '["cadmpeg","cadmpeg-codec-f3d","cadmpeg-registry"]', 'CI_FULL': 'false',
               'CI_CODEC_FEATURES': '["f3d"]', 'CI_RUNNER_RAM_GIB': '15', 'CI_TEST_SHARD': shard}
        with patch.dict(os.environ, env), patch('sys.argv', ['ci_cargo.py', 'run-tests']), \
                patch('scripts.ci_cargo.run_tests', return_value=0) as run_tests:
            self.assertEqual(ci_cargo.main(), 0)
        return run_tests.call_args.args

    def test_the_codec_shard_builds_only_the_harness_the_cli_shard_leaves_empty(self):
        workspace, workspace_env = self.build('workspace')
        self.assertNotIn('CI_RUSTC_EMPTY_HARNESS', workspace_env)
        cli, cli_env = self.build('CLI')
        self.assertEqual(cli, workspace)
        self.assertEqual(
            cli_env['CI_RUSTC_EMPTY_HARNESS'],
            ','.join(ci_codec_families.crate_identifiers('f3d')),
        )
        codec, codec_env = self.build('codec')
        self.assertNotIn('CI_RUSTC_EMPTY_HARNESS', codec_env)
        family_flags = [arg for crate in ci_codec_families.family_crates('f3d') for arg in ('-p', crate)]
        self.assertEqual(codec, ['cargo', 'test', '-q', '-p', 'cadmpeg', *family_flags,
                                 '--no-default-features', '--features', 'cadmpeg/f3d', '--no-run', '--lib'])

    def test_a_shard_needs_exactly_one_codec(self):
        for codecs in ('[]', '["f3d","step"]'):
            env = {'CI_PACKAGES': '["cadmpeg"]', 'CI_CODEC_FEATURES': codecs, 'CI_TEST_SHARD': 'CLI'}
            with self.subTest(codecs=codecs), patch.dict(os.environ, env), \
                    patch('sys.argv', ['ci_cargo.py', 'run-tests']), self.assertRaises(ValueError):
                ci_cargo.main()

    def test_only_the_named_harness_compiles_from_an_empty_source(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = dict(os.environ, CI_RUSTC_LOCK_FILE=f'{tmp}/budget', CI_RUSTC_MEMORY_GIB='12',
                       CI_RUSTC_EMPTY_HARNESS='cadmpeg_codec_f3d')

            def compiled_source(crate: str, *flags: str) -> str:
                echo = [sys.executable, '-c', 'import sys; print(sys.argv[3])']
                return subprocess.run([sys.executable, str(low_ram_rustc_wrapper()), *echo, '--crate-name',
                                       crate, 'src/lib.rs', *flags],
                                      env=env, capture_output=True, text=True, check=True).stdout.strip()

            self.assertEqual(compiled_source('cadmpeg_codec_f3d', '--test'), os.devnull)
            self.assertEqual(compiled_source('cadmpeg_codec_f3d'), 'src/lib.rs')
            self.assertEqual(compiled_source('cadmpeg_registry', '--test'), 'src/lib.rs')

    def test_codec_family_stubs_comma_separated_harnesses_and_runs_family_lib_tests(self):
        with patch.dict(
            ci_codec_families.CODEC_FAMILIES,
            {'f3d': ('cadmpeg-codec-f3d', 'cadmpeg-f3d-native')},
            clear=True,
        ):
            cli, cli_env = self.build('CLI')
            self.assertEqual(cli_env['CI_RUSTC_EMPTY_HARNESS'], 'cadmpeg_codec_f3d,cadmpeg_f3d_native')
            self.assertIn('-p', cli)
            codec, codec_env = self.build('codec')
            self.assertNotIn('CI_RUSTC_EMPTY_HARNESS', codec_env)
            self.assertEqual(
                codec,
                ['cargo', 'test', '-q', '-p', 'cadmpeg', '-p', 'cadmpeg-codec-f3d',
                 '-p', 'cadmpeg-f3d-native', '--no-default-features', '--features',
                 'cadmpeg/f3d', '--no-run', '--lib'],
            )
        with tempfile.TemporaryDirectory() as tmp:
            env = dict(os.environ, CI_RUSTC_LOCK_FILE=f'{tmp}/budget', CI_RUSTC_MEMORY_GIB='12',
                       CI_RUSTC_EMPTY_HARNESS='cadmpeg_codec_f3d, cadmpeg_f3d_native,')

            def compiled_source(driver: str, crate: str, *flags: str) -> str:
                echo = [sys.executable, '-c', 'import sys; print(sys.argv[3])']
                if driver == 'clippy-driver':
                    clippy_shim = Path(tmp) / 'clippy-driver'
                    clippy_shim.write_text(f'#!{sys.executable}\nimport sys; print(sys.argv[3])\n')
                    clippy_shim.chmod(0o755)
                    target_driver = [str(clippy_shim)]
                else:
                    target_driver = echo
                return subprocess.run(
                    [sys.executable, str(low_ram_rustc_wrapper()), *target_driver,
                     '--crate-name', crate, 'src/lib.rs', *flags],
                    env=env, capture_output=True, text=True, check=True,
                ).stdout.strip()

            self.assertEqual(compiled_source('rustc', 'cadmpeg_codec_f3d', '--test'), os.devnull)
            self.assertEqual(compiled_source('rustc', 'cadmpeg_f3d_native', '--test'), os.devnull)
            self.assertEqual(compiled_source('rustc', 'cadmpeg_f3d_native'), 'src/lib.rs')
            self.assertEqual(compiled_source('clippy-driver', 'cadmpeg_f3d_native', '--test'), 'src/lib.rs')
            self.assertEqual(compiled_source('rustc', 'cadmpeg_registry', '--test'), 'src/lib.rs')


class TestBinaryTests(unittest.TestCase):
    def test_package_names_come_from_both_id_forms(self):
        self.assertEqual(package_name('path+file:///w/crates/cadmpeg-ir#0.6.12'), 'cadmpeg-ir')
        self.assertEqual(package_name('path+file:///w/crates/cli#cadmpeg@0.6.12'), 'cadmpeg')

    def test_only_test_executables_are_run_and_named_by_target(self):
        messages = '\n'.join([
            artifact('path+file:///w/crates/cadmpeg-ir#0.6.12', 'lib', 'cadmpeg_ir', '/t/ir'),
            artifact('path+file:///w/crates/cli#cadmpeg@0.6.12', 'test', 'integration', '/t/int'),
            artifact('path+file:///w/crates/cli#cadmpeg@0.6.12', 'bin', 'cadmpeg', '/t/bin'),
            artifact('path+file:///w/crates/cli#cadmpeg@0.6.12', 'bin', 'cadmpeg', '/t/cli', test=False),
            artifact('path+file:///w/crates/cadmpeg-ir#0.6.12', 'lib', 'cadmpeg_ir', None, test=False),
            '   Compiling cadmpeg-ir',
        ])
        self.assertEqual(test_binaries(messages), [
            ('cadmpeg-ir', '/t/ir', '/w/crates/x'),
            ('cadmpeg::integration', '/t/int', '/w/crates/x'),
            ('cadmpeg::bin/cadmpeg', '/t/bin', '/w/crates/x'),
        ])


class RunTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)

    def plan_and_run(self, binaries: dict[str, list[str]], *, jobs: int = 2,
                     seconds: float = math.inf, log_path: Path | None = None) -> tuple[int, str, list]:
        executables = [(name, fake_binary(self.directory / name, tests), str(self.directory))
                       for name, tests in binaries.items()]
        planned = plan(executables, threads=2)
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            status = run(planned, jobs=jobs, seconds=seconds, log_path=log_path)
        return status, output.getvalue(), planned

    def test_binaries_with_the_most_tests_start_first(self):
        status, _, planned = self.plan_and_run({
            'small': ['a::one'],
            'empty': [],
            'big': ['a::one', 'a::two', 'b::three'],
        })
        self.assertEqual(status, 0)
        self.assertEqual([(binary.name, binary.tests) for binary in planned], [('big', 3), ('small', 1)])

    def test_freecad_binary_starts_before_binaries_with_more_tests(self):
        status, _, planned = self.plan_and_run({
            'big': ['a::one', 'a::two', 'b::three'],
            'cadmpeg-codec-freecad': ['a::one'],
            'small': ['a::one'],
        })
        self.assertEqual(status, 0)
        self.assertEqual(
            [(binary.name, binary.tests) for binary in planned],
            [('cadmpeg-codec-freecad', 1), ('big', 3), ('small', 1)],
        )

    def test_a_build_without_a_test_fails_the_run(self):
        status, output, _ = self.plan_and_run({'crate': []})
        self.assertEqual(status, 1)
        self.assertIn('No built binary has a test.', output)

    def test_slow_tests_are_listed_with_their_times(self):
        status, output, _ = self.plan_and_run({'crate': ['a::passes', 'a::slow']})
        self.assertEqual(status, 0)
        self.assertIn('[   20.0s] crate a::slow', output)
        self.assertNotIn('a::passes', output.split('or more:')[1])

    def test_a_should_panic_test_is_read_like_any_other(self):
        status, output, _ = self.plan_and_run({'crate': ['a::slow - should panic']})
        self.assertEqual(status, 0)
        self.assertIn('[   20.0s] crate a::slow', output)

    def test_a_failing_test_is_named_and_fails_the_run(self):
        status, output, _ = self.plan_and_run({'crate': ['a::passes', 'a::fails']})
        self.assertEqual(status, 1)
        self.assertIn('test a::fails ... FAILED', output)
        self.assertIn('FAIL: crate', output)

    def test_a_hung_test_is_killed_at_the_progress_limit_and_named(self):
        with patch.object(ci_cargo, 'STALL_SECONDS', 3):
            status, output, _ = self.plan_and_run({'crate': ['a::passes', 'a::hangs']})
        self.assertEqual(status, 1)
        self.assertIn('killed at the progress limit, 3s without a finished test; the last test finished', output)
        self.assertIn('1 of 2 finished; running for over 60s: a::hangs', output)
        self.assertNotIn('end of the test time', output)
        self.assertIn('TIMEOUT: crate', output)

    def test_a_kill_counts_the_tests_that_finished_at_different_times(self):
        with patch.object(ci_cargo, 'STALL_SECONDS', 3):
            _, output, _ = self.plan_and_run(
                {'crate': ['a::moves_0', 'a::moves_1', 'a::moves_2', 'a::hangs']})
        self.assertIn('3 of 4 finished', output)

    def test_a_result_line_written_in_parts_counts_as_one_finished_test(self):
        with patch.object(ci_cargo, 'STALL_SECONDS', 3):
            _, output, _ = self.plan_and_run({'crate': ['a::parts', 'a::hangs']})
        self.assertIn('the last test finished', output)
        self.assertIn('1 of 2 finished', output)

    def test_the_telemetry_row_of_a_killed_binary_says_timeout(self):
        log_path = self.directory / 'telemetry.tsv'
        with patch.object(ci_cargo, 'STALL_SECONDS', 2):
            self.plan_and_run({'crate': ['a::hangs']}, log_path=log_path)
        rows = [ci_rustc_lock.parse_telemetry_row(line) for line in log_path.read_text().splitlines()]
        [finish] = [row for row in rows if row is not None and row['event'] == 'finish']
        self.assertEqual(finish['exit_status'], 'timeout')

    def test_a_hang_before_the_first_result_is_killed_at_the_progress_limit(self):
        with patch.object(ci_cargo, 'STALL_SECONDS', 2):
            status, output, _ = self.plan_and_run({'crate': ['a::silent', 'a::passes']})
        self.assertEqual(status, 1)
        self.assertIn('killed at the progress limit, 2s without a finished test; '
                      'no test finished since the start', output)
        self.assertIn('0 of 2 finished; running for over 60s: unknown', output)

    def test_a_binary_that_hangs_while_it_lists_its_tests_fails_the_run(self):
        script = self.directory / 'hangs'
        script.write_text(f'#!{sys.executable}\nimport time\ntime.sleep(60)\n')
        script.chmod(0o755)
        with patch.object(ci_cargo, 'STALL_SECONDS', 1), \
                self.assertRaisesRegex(SystemExit, 'did not list its tests in 1s'):
            plan([('hangs', str(script), str(self.directory))], threads=2)

    def test_a_slow_binary_whose_tests_finish_outlives_the_progress_limit(self):
        with patch.object(ci_cargo, 'STALL_SECONDS', 3):
            status, output, [binary] = self.plan_and_run(
                {'crate': [f'a::moves_{index}' for index in range(9)]})
        self.assertEqual(status, 0, output)
        self.assertGreater(binary.seconds, 3)
        self.assertNotIn('killed', output)

    def test_the_end_of_the_test_time_kills_what_runs_and_starts_nothing_else(self):
        status, output, _ = self.plan_and_run(
            {'first': ['a::passes', 'a::hangs'], 'second': ['a::passes']}, jobs=1, seconds=3)
        self.assertEqual(status, 1)
        self.assertIn('killed at the end of the test time, 3s after the first binary started; '
                      'the last test finished', output)
        self.assertIn('1 of 2 finished; running for over 60s: a::hangs', output)
        self.assertNotIn('progress limit', output)
        self.assertIn('the test time ended before 1 binaries started', output)
        self.assertIn('2 tests in 1 binaries', output)
        self.assertIn('TIMEOUT: first\nNOT RUN: second\n', output)

    def test_the_end_of_the_test_time_comes_from_the_workflow(self):
        built = subprocess.CompletedProcess([], 0, stdout='')
        for end, low, high in ((str(int(time.time()) + 1000), 0, 1000), ('', math.inf, math.inf)):
            with self.subTest(end=end), patch.dict(os.environ, {'CI_TESTS_END': end}), \
                    patch.object(ci_cargo.subprocess, 'run', return_value=built), \
                    patch.object(ci_cargo, 'run', return_value=0) as started, \
                    contextlib.redirect_stdout(io.StringIO()):
                ci_cargo.run_tests(['cargo'], None)
                self.assertTrue(low <= started.call_args.kwargs['seconds'] <= high)

    def test_each_workflow_job_ends_its_tests_before_its_timeout(self):
        workflow = (Path(__file__).resolve().parent.parent / '.github/workflows/ci.yml').read_text()
        runs = [job[:job.index('ci_cargo.py run-tests')] for job in re.split(r'(?m)^  (?=[\w-]+:$)', workflow)
                if 'ci_cargo.py run-tests' in job]
        self.assertEqual(len(runs), 3)
        for run_up in runs:
            [minutes] = re.findall(r'CI_TESTS_END=\$\(\(\$\(date \+%s\) \+ (\d+) \* 60\)\)', run_up)
            timeout = re.findall(r'timeout-minutes: (\d+)', run_up)[-1]
            self.assertLess(int(minutes), int(timeout))

    def test_run_defaults_cadmpeg_threads_to_one(self):
        script = self.directory / 'env_check'
        script.write_text(textwrap.dedent(f'''\
            #!{sys.executable}
            import os, sys
            if '--list' in sys.argv:
                print('a::env: test')
                raise SystemExit(0)
            assert os.environ.get('CADMPEG_THREADS') == os.environ['EXPECT_THREADS']
            assert os.environ.get('RUSTC_BOOTSTRAP') == '1'
            print('test a::env ... ok <0.001s>')
        '''))
        script.chmod(0o755)
        with patch.dict(os.environ, {'EXPECT_THREADS': '1'}, clear=False):
            os.environ.pop('CADMPEG_THREADS', None)
            planned = plan([('env_check', str(script), str(self.directory))], threads=2)
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(run(planned, jobs=1), 0)
        with patch.dict(os.environ, {'CADMPEG_THREADS': '3', 'EXPECT_THREADS': '3'}, clear=False):
            planned = plan([('env_check', str(script), str(self.directory))], threads=2)
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(run(planned, jobs=1), 0)


if __name__ == "__main__":
    unittest.main()
