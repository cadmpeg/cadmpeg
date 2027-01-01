#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run a Cargo gate with CI's selected packages without shell interpolation."""

import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

try:
    from . import ci_codec_families, ci_rustc_lock
except ImportError:
    import ci_codec_families
    import ci_rustc_lock


# Packages that are host-only (CLI binary or test-only tooling) and do not
# target `wasm32-unknown-unknown`.
NON_WASM_PACKAGES = frozenset({'cadmpeg', 'cadmpeg-test-support', 'cadmpeg-layout-tables'})


def is_wasm32_target(arguments: list[str]) -> bool:
    for index, argument in enumerate(arguments):
        if argument == '--target' and index + 1 < len(arguments):
            return arguments[index + 1].startswith('wasm32-')
        if argument.startswith('--target='):
            return argument.removeprefix('--target=').startswith('wasm32-')
    return False


def command(arguments: list[str], packages: list[str], *, full: bool = False,
            codecs: list[str] | None = None) -> list[str]:
    if not arguments or (not full and not packages):
        raise ValueError('Cargo gate requires a subcommand and selected packages')
    wasm32 = is_wasm32_target(arguments)
    if full:
        scope = ['--workspace']
        if wasm32:
            for excluded in sorted(NON_WASM_PACKAGES):
                scope += ['--exclude', excluded]
    else:
        selected = [package for package in packages if not wasm32 or package not in NON_WASM_PACKAGES]
        if not selected:
            raise ValueError('Cargo gate requires at least one eligible package')
        scope = [argument for package in selected for argument in ('-p', package)]
        packages = selected
    if codecs and not full:
        registry = Path(__file__).resolve().parent.parent / 'crates/cadmpeg-registry/Cargo.toml'
        features = tomllib.loads(registry.read_text())['features']
        codec_features = {
            dependency.removeprefix('dep:cadmpeg-codec-'): feature
            for feature, dependencies in features.items()
            for dependency in dependencies
            if dependency.startswith('dep:cadmpeg-codec-')
        }
        selected_features = [
            f'{package}/{codec_features[codec]}' for codec in codecs
            for package in ('cadmpeg', 'cadmpeg-registry') if package in packages
        ]
        if selected_features:
            scope += ['--no-default-features', '--features', ','.join(selected_features)]
    return ['cargo', arguments[0], '-q', *scope, *arguments[1:]]


# Windows runners at or below this GiB ceiling cap broad builds at two
# parallel jobs. Elsewhere `ci_rustc_lock.py` keeps the build inside RAM.
BROAD_BUILD_CAP_RAM_GIB = 18
# RAM left to the OS and the runner when sizing the rustc memory budget.
RESERVED_RAM_GIB = 2.5 if sys.platform == 'darwin' else 3.25


def low_ram_rustc_wrapper() -> Path:
    """Return the path to the memory-budget `RUSTC_WRAPPER` script."""
    return Path(__file__).resolve().parent / 'ci_rustc_lock.py'


def telemetry_log_path(namespace: str, shard: str | None = None) -> Path:
    """Return a persistent telemetry log path outside `target/` and `lock_dir`."""
    return ci_rustc_lock.telemetry_log_path(namespace, shard)


class TelemetryTailer:
    """Tail a persistent telemetry log live and flush rows and RAM samples to stdout."""

    def __init__(
        self,
        log_path: Path,
        *,
        start_offset: int = 0,
        poll_interval_s: float = 0.25,
        sample_interval_s: float = 30.0,
    ) -> None:
        self.log_path = log_path
        self._offset = start_offset
        self._pending = b''
        self._poll_interval_s = poll_interval_s
        self._sample_interval_s = sample_interval_s
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._loop, daemon=True)
        self._last_sample = time.monotonic()

    def start(self) -> None:
        self._thread.start()

    def drain(self) -> None:
        if not self.log_path.is_file():
            return
        try:
            with self.log_path.open('rb') as handle:
                handle.seek(self._offset)
                chunk = handle.read()
        except OSError:
            return
        if not chunk:
            return
        self._offset += len(chunk)
        data = self._pending + chunk
        lines = data.split(b'\n')
        self._pending = lines.pop()
        for raw_line in lines:
            text = raw_line.decode('utf-8', errors='replace').rstrip('\r')
            if text:
                print(f'[telemetry] {text}', flush=True)

    def _loop(self) -> None:
        while not self._stop.wait(self._poll_interval_s):
            self.drain()
            now = time.monotonic()
            if self._sample_interval_s > 0 and now - self._last_sample >= self._sample_interval_s:
                self._last_sample = now
                sample = ci_rustc_lock.sample_memory()
                if sample is not None:
                    print(ci_rustc_lock.format_memory_sample(sample), flush=True)

    def stop(self) -> None:
        self._stop.set()
        self._thread.join(timeout=5)
        self.drain()


def _poll_or_wait(process: subprocess.Popen, *, block: bool = False) -> tuple[bool, float]:
    """Check or wait for `process`, syncing `returncode` and returning `(done, peak_gib)`."""
    if sys.platform == 'win32' or not hasattr(os, 'wait4'):
        code = process.wait() if block else process.poll()
        return (code is not None, 0.0)
    if process.returncode is not None:
        return (True, 0.0)
    flags = 0 if block else os.WNOHANG
    try:
        pid, status, usage = os.wait4(process.pid, flags)
    except ChildProcessError:
        code = process.wait() if block else process.poll()
        return (code is not None, 0.0)
    if pid == 0:
        return (False, 0.0)
    process.returncode = os.waitstatus_to_exitcode(status)
    peak_gib = usage.ru_maxrss / (1 << 30) if sys.platform == 'darwin' else usage.ru_maxrss / (1 << 20)
    return (True, peak_gib)


# `run-tests` runs each test binary as one process with all its tests, so a
# `LazyLock` fixture is decoded once per binary, not once per test, and runs
# as many binaries at a time as the runner has cores. The time of a binary
# depends on what runs beside it, so a hang shows in the tests that finish:
# a binary in which no test finishes for this many seconds is killed. A
# binary can be silent for as long as its longest test, so this must stay
# well above the longest test on a runner with every core busy.
STALL_SECONDS = 900
# A test that runs this many seconds or more is listed with its time.
SLOW_SECONDS = 15
# `--report-time` prints each test's time. It is a stable toolchain's
# unstable libtest option, which `RUSTC_BOOTSTRAP` unlocks for the test
# process only; nothing is compiled under it.
REPORT_TIME = ['-Zunstable-options', '--report-time']
RESULT = re.compile(r'^test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)(?:.* <([0-9.]+)s>)?')
STILL_RUNNING = re.compile(r'^test (\S+) has been running for over 60 seconds$')


@dataclass
class Binary:
    name: str
    argv: list[str]
    cwd: str
    tests: int
    log: Path = Path()
    process: subprocess.Popen | None = None
    started: float = 0.0
    log_read: int = 0
    finished: int = 0
    progressed: float = 0.0
    seconds: float = 0.0
    outcome: str = ''
    lines: list[str] = field(default_factory=list)


def package_name(package_id: str) -> str:
    """Return the package name from a Cargo package ID specification."""
    fragment = package_id.rpartition('#')[2]
    if '@' in fragment:
        return fragment.partition('@')[0]
    return package_id.rpartition('#')[0].rstrip('/').rpartition('/')[2]


def test_binaries(messages: str) -> list[tuple[str, str, str]]:
    """Return (name, executable, package directory) for each built test binary."""
    found = []
    for line in messages.splitlines():
        if not line.startswith('{'):
            continue
        message = json.loads(line)
        if (message.get('reason') != 'compiler-artifact' or not message['profile']['test']
                or not message.get('executable')):
            continue
        package = package_name(message['package_id'])
        target = message['target']
        kind = target['kind'][0]
        name = (f"{package}::bin/{target['name']}" if kind == 'bin'
                else f"{package}::{target['name']}" if kind == 'test' else package)
        found.append((name, message['executable'], str(Path(message['manifest_path']).parent)))
    return found


def count_tests(executable: str, cwd: str) -> int:
    try:
        listed = subprocess.run([executable, '--list', '--format', 'terse'], cwd=cwd,
                                capture_output=True, text=True, check=True,
                                timeout=STALL_SECONDS).stdout
    except subprocess.TimeoutExpired:
        raise SystemExit(f'{executable} was killed: it did not list its tests in {STALL_SECONDS}s') from None
    return sum(1 for line in listed.splitlines() if line.endswith(': test'))


def plan(built: list[tuple[str, str, str]], threads: int) -> list[Binary]:
    """Return a process per binary with tests, FreeCAD first then most tests."""
    binaries = []
    for name, executable, cwd in built:
        if tests := count_tests(executable, cwd):
            binaries.append(Binary(name, [executable, f'--test-threads={threads}', *REPORT_TIME],
                                   cwd, tests))
    binaries.sort(key=lambda binary: (0 if binary.name == 'cadmpeg-codec-freecad' else 1, -binary.tests))
    return binaries


def note_progress(binary: Binary, now: float) -> None:
    """Count the tests whose result reached the log since the last call."""
    with binary.log.open('rb') as log:
        log.seek(binary.log_read)
        chunk = log.read()
    lines = chunk[:chunk.rfind(b'\n') + 1]
    binary.log_read += len(lines)
    if finished := sum(1 for line in lines.decode(errors='replace').splitlines() if RESULT.match(line)):
        binary.finished += finished
        binary.progressed = now


def finish(binary: Binary, now: float, limit: str, *, peak_gib: float = 0.0) -> None:
    """Report a binary that ended, or that was killed at `limit`."""
    binary.seconds = now - binary.started
    binary.lines = binary.log.read_text(errors='replace').splitlines()
    if limit:
        binary.outcome = 'TIMEOUT'
    else:
        binary.outcome = 'PASS' if binary.process.returncode == 0 else 'FAIL'
    rss = f' [peak {peak_gib:.2f} GiB]' if peak_gib > 0 else ''
    status = f'{binary.outcome:>7} [{binary.seconds:7.1f}s] {binary.name} ({binary.tests} tests){rss}'
    print(status, flush=True)
    if binary.outcome == 'PASS':
        return
    for line in binary.lines:
        if not RESULT.match(line) or ' ... FAILED' in line:
            print(f'    {line}')
    if limit:
        finished = {match.group(1) for line in binary.lines if (match := RESULT.match(line))}
        hung = [match.group(1) for line in binary.lines
                if (match := STILL_RUNNING.match(line)) and match.group(1) not in finished]
        last = 'the last test finished' if binary.finished else 'no test finished since the start'
        print(f'    killed at {limit}; {last} {now - binary.progressed:.1f}s ago, '
              f'{binary.finished} of {binary.tests} finished; '
              f'running for over 60s: {", ".join(hung) or "unknown"}')


def run(
    binaries: list[Binary],
    jobs: int,
    *,
    seconds: float = math.inf,
    log_path: Path | None = None,
    shard: str = 'workspace',
    ram_gib: int | None = None,
) -> int:
    """Run the binaries with at most `jobs` at a time; return the exit status.

    After `seconds`, the running binaries are killed and no other one starts.
    """
    if not binaries:
        print('No built binary has a test.')
        return 1
    env = {
        **os.environ,
        'RUSTC_BOOTSTRAP': '1',
        'CADMPEG_THREADS': os.environ.get('CADMPEG_THREADS') or '1',
    }
    pending = list(binaries)
    running: list[Binary] = []
    start = time.monotonic()
    last_sample = start
    runner_ram = str(ram_gib) if ram_gib is not None else ''
    with tempfile.TemporaryDirectory(prefix='cadmpeg-tests-') as logs:
        while pending or running:
            if pending and time.monotonic() - start >= seconds:
                print(f'the test time ended before {len(pending)} binaries started', flush=True)
                for binary in pending:
                    binary.outcome = 'NOT RUN'
                pending.clear()
            while pending and len(running) < jobs:
                binary = pending.pop(0)
                binary.log = Path(logs) / f'{len(pending)}.log'
                with binary.log.open('w') as log:
                    binary.process = subprocess.Popen(binary.argv, cwd=binary.cwd, stdout=log,
                                                      stderr=subprocess.STDOUT, env=env)
                binary.started = binary.progressed = time.monotonic()
                running.append(binary)
                if log_path is not None:
                    row = {
                        'event': 'start',
                        'crate': binary.name,
                        'kind': 'run-test',
                        'requested_gib': '0.00',
                        'granted_slots': 0,
                        'empty_harness': 'false',
                        'wait_s': '0.0',
                        'runner_ram_gib': runner_ram,
                        'shard': shard,
                    }
                    ci_rustc_lock.append_telemetry(log_path, row)
                    print('[telemetry] ' + '\t'.join(str(row.get(c, '')) for c in ci_rustc_lock.TELEMETRY_COLUMNS),
                          flush=True)
            time.sleep(0.1)
            now = time.monotonic()
            if log_path is not None and now - last_sample >= 30.0:
                last_sample = now
                sample = ci_rustc_lock.sample_memory()
                if sample is not None:
                    print(ci_rustc_lock.format_memory_sample(sample), flush=True)
            for binary in list(running):
                limit = ''
                done, peak_gib = _poll_or_wait(binary.process, block=False)
                if not done:
                    note_progress(binary, now)
                    if now - start >= seconds:
                        limit = f'the end of the test time, {seconds:.0f}s after the first binary started'
                    elif now - binary.progressed >= STALL_SECONDS:
                        limit = f'the progress limit, {STALL_SECONDS}s without a finished test'
                    else:
                        continue
                    binary.process.kill()
                    _, peak_gib = _poll_or_wait(binary.process, block=True)
                running.remove(binary)
                finish(binary, now, limit, peak_gib=peak_gib)
                if log_path is not None:
                    exit_status: object = 'timeout' if limit else binary.process.returncode
                    row = {
                        'event': 'finish',
                        'crate': binary.name,
                        'kind': 'run-test',
                        'requested_gib': '0.00',
                        'granted_slots': 0,
                        'ru_maxrss_gib': f'{peak_gib:.2f}',
                        'exit_status': exit_status,
                        'empty_harness': 'false',
                        'wait_s': '0.0',
                        'run_s': f'{binary.seconds:.1f}',
                        'runner_ram_gib': runner_ram,
                        'shard': shard,
                    }
                    ci_rustc_lock.append_telemetry(log_path, row)
                    print('[telemetry] ' + '\t'.join(str(row.get(c, '')) for c in ci_rustc_lock.TELEMETRY_COLUMNS),
                          flush=True)
    wall = time.monotonic() - start
    failed = [binary for binary in binaries if binary.outcome != 'PASS']
    started = [binary for binary in binaries if binary.outcome != 'NOT RUN']
    print(f'\n{sum(binary.tests for binary in started)} tests in {len(started)} binaries, '
          f'{wall:.1f}s wall; slowest binaries:')
    for binary in sorted(started, key=lambda binary: -binary.seconds)[:5]:
        print(f'  [{binary.seconds:7.1f}s] {binary.name}')
    slow = sorted(((float(match.group(3)), binary.name, match.group(1))
                   for binary in binaries for line in binary.lines
                   if (match := RESULT.match(line)) and match.group(3)
                   and float(match.group(3)) >= SLOW_SECONDS), reverse=True)
    if slow:
        print(f'tests that ran {SLOW_SECONDS}s or more:')
        for seconds, name, test in slow:
            print(f'  [{seconds:7.1f}s] {name} {test}')
    for binary in failed:
        print(f'{binary.outcome}: {binary.name}')
    return 1 if failed else 0


def run_tests(build: list[str], env: dict[str, str] | None) -> int:
    """Build the test binaries with `build` (a `cargo test --no-run` command), then run them."""
    active_env = env if env is not None else os.environ
    log_str = active_env.get('CI_RUSTC_LOG', '').strip()
    build_log = Path(log_str) if log_str else None
    tailer = None
    if build_log is not None:
        start_offset = build_log.stat().st_size if build_log.exists() else 0
        tailer = TelemetryTailer(build_log, start_offset=start_offset)
        tailer.start()
    try:
        built = subprocess.run([*build, '--message-format=json-render-diagnostics'], env=env,
                               stdout=subprocess.PIPE, text=True)
    finally:
        if tailer is not None:
            tailer.stop()
    if built.returncode != 0:
        return built.returncode
    # Proc-macro test binaries link the standard library dynamically; Cargo
    # puts the toolchain's library directory on the loader path for them.
    variable = {'win32': 'PATH', 'darwin': 'DYLD_FALLBACK_LIBRARY_PATH'}.get(
        sys.platform, 'LD_LIBRARY_PATH')
    libdir = subprocess.run(['rustc', '--print', 'target-libdir'], capture_output=True,
                            text=True, check=True).stdout.strip()
    os.environ[variable] = os.pathsep.join(filter(None, [libdir, os.environ.get(variable)]))
    cores = os.cpu_count() or 1
    binaries = plan(test_binaries(built.stdout), cores)
    print(f'running {len(binaries)} test binaries, {cores} at a time, {cores} threads each',
          flush=True)
    shard = active_env.get('CI_TEST_SHARD', 'workspace')
    ram_text = active_env.get('CI_RUNNER_RAM_GIB', '').strip()
    ram_gib = int(ram_text) if ram_text.isdigit() else ci_rustc_lock.sample_total_ram_gib()
    run_log = telemetry_log_path('run-tests', shard) if (ram_gib is not None or log_str) else None
    # The workflow sets the Unix time at which the tests must end for the job
    # to report them before its own timeout cancels it.
    end = active_env.get('CI_TESTS_END', '').strip()
    seconds = int(end) - time.time() if end else math.inf
    return run(binaries, cores, seconds=seconds, log_path=run_log, shard=shard, ram_gib=ram_gib)


def report_memory_budget(
    log: Path,
    *,
    start_offset: int = 0,
    ram_gib: int | None = None,
) -> None:
    """Print the budget's wait, heaviest units, in-flight starts, and Linux warnings."""
    try:
        with log.open('rb') as handle:
            handle.seek(start_offset)
            text = handle.read().decode('utf-8', errors='replace')
    except OSError:
        return
    rows = [row for line in text.splitlines() if (row := ci_rustc_lock.parse_telemetry_row(line)) is not None]
    if not rows:
        return
    starts = [row for row in rows if row['event'] == 'start' and row['kind'] != 'run-test']
    finishes = [row for row in rows if row['event'] == 'finish' and row['kind'] != 'run-test']
    waited = sum(float(row['wait_s'] or 0) for row in finishes)
    inflight = max(0, len(starts) - len(finishes))
    extra = f', {inflight} without finish row' if inflight else ''
    print(f'rustc memory budget: {len(finishes)} units, {waited:.0f} s waiting in total{extra}')
    print('\t'.join(ci_rustc_lock.TELEMETRY_COLUMNS))
    for row in sorted(
        finishes,
        key=lambda r: -max(float(r['requested_gib'] or 0), float(r['ru_maxrss_gib'] or 0)),
    )[:30]:
        print('\t'.join(row[col] for col in ci_rustc_lock.TELEMETRY_COLUMNS))
    for row in finishes:
        for warning in ci_rustc_lock.evaluate_warnings(row, ram_gib=ram_gib):
            print(warning, flush=True)


def main() -> int:
    arguments = sys.argv[1:]
    packages = json.loads(os.environ['CI_PACKAGES'])
    full = os.environ.get('CI_FULL') == 'true'
    # These packages have no library target. Cargo accepts them alongside
    # libraries, preserving any features they enable.
    if (not full and arguments[:1] == ['test'] and '--doc' in arguments
            and set(packages) <= {'cadmpeg', 'cadmpeg-layout-tables'}):
        print('No selected package has library documentation tests.')
        return 0
    if not full and is_wasm32_target(arguments) and set(packages) <= NON_WASM_PACKAGES:
        print('No selected package targets wasm32.')
        return 0
    codecs = json.loads(os.environ.get('CI_CODEC_FEATURES', '[]'))
    ram_text = os.environ.get('CI_RUNNER_RAM_GIB', '').strip()
    ram_gib = int(ram_text) if ram_text.isdigit() else None
    env: dict[str, str] | None = None
    lock_dir: str | None = None
    log_path: Path | None = None
    log_offset = 0
    tests = arguments[:1] == ['run-tests']
    # ci_scope.py's `test_shards`: `codec` runs the one selected codec's unit
    # tests, `CLI` runs every other test, `workspace` runs all of them.
    shard = os.environ.get('CI_TEST_SHARD', 'workspace') if tests else 'workspace'
    if shard != 'workspace':
        [codec] = codecs
    if tests:
        targets = ['--bins', '--tests']
        if shard == 'codec':
            # `cadmpeg` has no library, so it adds no test binary here. It
            # keeps the shared dependencies on the features the CLI enables.
            packages, targets = ['cadmpeg', *ci_codec_families.family_crates(codec)], ['--lib']
        arguments = ['test', '--no-run', *targets, *arguments[1:]]
    argv = command(arguments, packages, full=full, codecs=codecs)
    is_test_build = arguments[:2] == ['test', '--no-run']
    is_clippy = arguments[:2] == ['clippy', '--all-targets']
    if (is_test_build or is_clippy) and ram_gib is not None:
        env = os.environ.copy()
        if sys.platform == 'win32':
            if full and ram_gib <= BROAD_BUILD_CAP_RAM_GIB:
                current_jobs = int(env.get('CARGO_BUILD_JOBS', '2'))
                env['CARGO_BUILD_JOBS'] = str(min(current_jobs, 2))
        else:
            lock_dir = tempfile.mkdtemp(prefix='cadmpeg-rustc-lock-')
            log_shard = 'clippy' if is_clippy else shard
            log_path = telemetry_log_path('clippy' if is_clippy else 'compile', log_shard)
            log_path.parent.mkdir(parents=True, exist_ok=True)
            log_offset = log_path.stat().st_size if log_path.exists() else 0
            env['RUSTC_WRAPPER'] = str(low_ram_rustc_wrapper())
            env['CI_RUSTC_LOCK_FILE'] = str(Path(lock_dir) / 'budget')
            env['CI_RUSTC_MEMORY_GIB'] = str(ram_gib - RESERVED_RAM_GIB)
            env['CI_RUSTC_LOG'] = str(log_path)
            env['CI_TEST_SHARD'] = log_shard
            if shard == 'CLI':
                env['CI_RUSTC_EMPTY_HARNESS'] = ','.join(ci_codec_families.crate_identifiers(codec))
    tailer: TelemetryTailer | None = None
    try:
        if tests:
            return run_tests(argv, env)
        if env is not None:
            if log_path is not None:
                tailer = TelemetryTailer(log_path, start_offset=log_offset)
                tailer.start()
            return subprocess.run(argv, env=env).returncode
        return subprocess.run(argv).returncode
    finally:
        if tailer is not None:
            tailer.stop()
        if lock_dir is not None:
            if log_path is not None:
                report_memory_budget(log_path, start_offset=log_offset, ram_gib=ram_gib)
            shutil.rmtree(lock_dir, ignore_errors=True)


if __name__ == '__main__':
    raise SystemExit(main())
