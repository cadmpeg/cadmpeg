#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Keep a CI test build's concurrent rustc memory inside the runner's RAM.

Cargo invokes this wrapper as `RUSTC_WRAPPER <rustc> <args...>`. Each rustc
invocation first claims its expected peak memory from a budget shared by every
wrapper of the build, waits until that much is free, and only then runs. The
budget is a run of byte-range locks in one file, one byte per quarter GiB, so a
rustc that exits or crashes returns its share with its process.

Cargo's job count only bounds how many rustc run at once. The heaviest crates
peak above 4 GiB and most others below 1 GiB, so no single job count both fits
the 7 GiB macOS runner and keeps the 16 GiB runners' cores busy.

`CI_RUSTC_EMPTY_HARNESS` names a crate whose unit tests another job runs. Cargo
cannot leave one package's test harness out of a build without also changing the
features it unifies, so the wrapper compiles that harness from an empty source.
"""

from __future__ import annotations

import math
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if sys.platform == 'win32':
    import msvcrt
else:
    import fcntl
    import resource

SLOT_GIB = 0.25
WORKSPACE = Path(__file__).resolve().parent.parent

# Peak RSS in GiB of rustc and the linker it waits for, keyed by
# `(crate_name, is_test, is_clippy)`. Measured with `debug = 0` on the
# workspace's heaviest units; CI logs each unit's measured peak.
PEAK_GIB = {
    ('cadmpeg_codec_f3d', True, False): 10.00,
    ('cadmpeg_ir', True, False): 10.00,
    ('cadmpeg_ir', False, False): 7.50,
    ('cadmpeg_codec_f3d', False, False): 6.00,
    ('cadmpeg_ir', True, True): 5.75,
    ('cadmpeg', True, False): 5.50,
    ('cadmpeg', False, False): 5.50,
    ('cadmpeg_registry', True, False): 5.50,
    ('integration', True, False): 5.50,
    ('cadmpeg_codec_f3d', True, True): 5.50,
    ('cadmpeg_codec_sldprt', True, False): 4.75,
    ('cadmpeg_ir', False, True): 4.75,
    ('cadmpeg_codec_catia', True, False): 3.75,
    ('cadmpeg_f3d_native', True, False): 3.25,
    ('cadmpeg_codec_f3d', False, True): 3.25,
    ('cadmpeg_codec_sldprt', True, True): 3.25,
    ('cadmpeg_f3d_native', False, False): 3.00,
    ('cadmpeg_codec_nx', True, False): 3.00,
    ('cadmpeg_codec_sldprt', False, False): 3.00,
    ('cadmpeg_codec_inventor', True, False): 2.75,
    ('cadmpeg_codec_catia', False, False): 2.75,
    ('cadmpeg_codec_catia', True, True): 2.75,
    ('cadmpeg_codec_creo', True, False): 2.50,
    ('cadmpeg_codec_freecad', True, False): 2.50,
    ('cadmpeg_codec_nx', False, False): 2.25,
    ('cadmpeg_f3d_native', True, True): 2.25,
    ('cadmpeg_f3d_native', False, True): 2.25,
    ('cadmpeg_codec_sldprt', False, True): 2.25,
    ('cadmpeg_codec_nx', True, True): 2.25,
    ('cadmpeg_parasolid', True, False): 2.00,
    ('cadmpeg_codec_step', True, False): 2.00,
    ('cadmpeg_codec_iges', True, False): 2.00,
    ('cadmpeg_codec_catia', False, True): 2.00,
    ('cadmpeg_codec_inventor', True, True): 2.00,
    ('cadmpeg_parasolid', False, False): 1.75,
    ('cadmpeg_codec_creo', False, False): 1.75,
    ('cadmpeg_codec_freecad', False, False): 1.75,
    ('cadmpeg_codec_alibre', True, False): 1.75,
    ('cadmpeg_codec_solidcraft', True, False): 1.75,
    ('cadmpeg_codec_ironcad', True, False): 1.75,
    ('cadmpeg_codec_onshape', True, False): 1.75,
    ('cadmpeg_codec_inventor', False, False): 1.75,
    ('cadmpeg_codec_creo', True, True): 1.75,
    ('cadmpeg_codec_freecad', True, True): 1.75,
    ('cadmpeg_codec_rhino', True, False): 1.50,
    ('cadmpeg_codec_step', False, False): 1.50,
    ('cadmpeg_codec_iges', False, False): 1.50,
    ('cadmpeg_codec_solidedge', True, False): 1.50,
    ('cadmpeg_codec_usd', True, False): 1.50,
    ('cadmpeg', True, True): 1.25,
    ('cadmpeg', False, True): 1.00,
    ('cadmpeg_registry', True, True): 1.00,
    ('integration', True, True): 1.00,
}
WORKSPACE_TEST_GIB = 1.25
WORKSPACE_LIB_GIB = 1.0
DEPENDENCY_GIB = 0.5

TELEMETRY_COLUMNS = (
    'event',
    'crate',
    'kind',
    'requested_gib',
    'granted_slots',
    'ru_maxrss_gib',
    'exit_status',
    'empty_harness',
    'wait_s',
    'run_s',
    'runner_ram_gib',
    'shard',
)
LINUX_WARN_RAM_THRESHOLD_GIB = 14
LINUX_PEAK_CEILING_GIB = 10.5
LINUX_RAM_RESERVE_WARN_GIB = 4.0
DRIFT_WARN_GIB = 1.0
DRIFT_WARN_RATIO = 0.15

_SWAP_USED_RE = re.compile(r'used\s*=\s*([0-9.]+)\s*([KMGTP])', re.IGNORECASE)
_VM_PAGE_SIZE_RE = re.compile(r'page size of (\d+) bytes')
_VM_STAT_LINE_RE = re.compile(r'^(.+?):\s+(\d+)\.?$')
_SWAP_UNIT_MIB = {
    'K': 1.0 / 1024.0,
    'M': 1.0,
    'G': 1024.0,
    'T': 1024.0 * 1024.0,
    'P': 1024.0 * 1024.0 * 1024.0,
}


def is_clippy_driver(driver: str | None) -> bool:
    """Return True when the wrapped compiler executable is `clippy-driver`."""
    return bool(driver) and Path(driver).stem == 'clippy-driver'


def crate_name(argv: list[str]) -> str | None:
    """Return the `--crate-name` argument from a rustc command line, if any."""
    for index, arg in enumerate(argv):
        if arg == '--crate-name' and index + 1 < len(argv):
            return argv[index + 1]
        if arg.startswith('--crate-name='):
            return arg.split('=', 1)[1]
    return None


def is_workspace_crate(name: str | None, manifest_dir: str) -> bool:
    """Return True for workspace crates, including `cadmpeg_*` built in temp dirs."""
    if name is not None and (name == 'cadmpeg' or name.startswith('cadmpeg_')):
        return True
    return Path(manifest_dir or '/').resolve().is_relative_to(WORKSPACE)


def peak_gib(argv: list[str], manifest_dir: str, *, clippy: bool = False) -> float:
    """Return the expected peak GiB of one rustc or clippy-driver invocation."""
    name = crate_name(argv)
    test = '--test' in argv
    if (name, test, clippy) in PEAK_GIB:
        return PEAK_GIB[(name, test, clippy)]
    if clippy and (name, test, False) in PEAK_GIB:
        return PEAK_GIB[(name, test, False)]
    if is_workspace_crate(name, manifest_dir):
        return WORKSPACE_TEST_GIB if test else WORKSPACE_LIB_GIB
    return DEPENDENCY_GIB


def telemetry_log_path(namespace: str, shard: str | None = None) -> Path:
    """Return a persistent telemetry log path outside `target/` and `lock_dir`."""
    override = os.environ.get('CI_RUSTC_LOG', '').strip()
    if override:
        return Path(override)
    base = Path(os.environ.get('RUNNER_TEMP') or tempfile.gettempdir()) / 'cadmpeg-telemetry'
    if shard and shard != namespace:
        return base / f'{namespace}-{shard}.tsv'
    return base / f'{namespace}.tsv'


def append_telemetry(log_path: Path, row: dict[str, object]) -> None:
    """Append one complete TSV telemetry row atomically."""
    log_path.parent.mkdir(parents=True, exist_ok=True)
    line = ('\t'.join(str(row.get(col, '')) for col in TELEMETRY_COLUMNS) + '\n').encode('utf-8')
    flags = os.O_WRONLY | os.O_APPEND | os.O_CREAT
    fd = os.open(log_path, flags, 0o644)
    try:
        os.write(fd, line)
    finally:
        os.close(fd)


def parse_telemetry_row(line: str) -> dict[str, str] | None:
    """Parse one TSV telemetry row into a column dict, or None if malformed."""
    fields = line.rstrip('\r\n').split('\t')
    if len(fields) != len(TELEMETRY_COLUMNS):
        return None
    if fields[0] not in ('start', 'finish'):
        return None
    return dict(zip(TELEMETRY_COLUMNS, fields))


def _parse_float(value: str | None) -> float | None:
    if not value:
        return None
    try:
        return float(value)
    except ValueError:
        return None


def evaluate_warnings(
    row: dict[str, str],
    *,
    platform: str | None = None,
    ram_gib: int | None = None,
) -> list[str]:
    """Return Linux peak ceiling and `PEAK_GIB` drift warnings for one finish row."""
    if row.get('event') != 'finish' or row.get('empty_harness') == 'true':
        return []
    if row.get('kind') == 'run-test':
        return []
    plat = sys.platform if platform is None else platform
    if not plat.startswith('linux'):
        return []
    if ram_gib is None:
        raw_ram = row.get('runner_ram_gib', '').strip()
        ram_gib = int(raw_ram) if raw_ram.isdigit() else None
    if ram_gib is None or ram_gib < LINUX_WARN_RAM_THRESHOLD_GIB:
        return []
    peak = _parse_float(row.get('ru_maxrss_gib'))
    requested = _parse_float(row.get('requested_gib'))
    if peak is None:
        return []
    warnings: list[str] = []
    ceiling = min(LINUX_PEAK_CEILING_GIB, ram_gib - LINUX_RAM_RESERVE_WARN_GIB)
    crate = row.get('crate', '?')
    kind = row.get('kind', '?')
    if peak > ceiling:
        warnings.append(
            f'WARNING: {crate} ({kind}) peaked at {peak:.2f} GiB '
            f'(Linux ceiling {ceiling:.2f} GiB on {ram_gib} GiB runner)'
        )
    if requested is not None and requested > 0 and peak > requested:
        drift = peak - requested
        ratio = drift / requested
        if drift > DRIFT_WARN_GIB or (requested >= 1.0 and ratio > DRIFT_WARN_RATIO):
            warnings.append(
                f'WARNING: {crate} ({kind}) peaked at {peak:.2f} GiB vs '
                f'{requested:.2f} GiB reserved (+{drift:.2f} GiB, +{ratio * 100:.0f}%)'
            )
    return warnings


def sample_total_ram_gib(platform: str | None = None) -> int | None:
    """Return total physical RAM in whole GiB on Linux/macOS, or None on Windows/error."""
    plat = sys.platform if platform is None else platform
    if plat == 'win32':
        return None
    try:
        if plat == 'darwin':
            raw = subprocess.run(
                ['sysctl', '-n', 'hw.memsize'],
                capture_output=True, text=True, check=True, timeout=5,
            ).stdout.strip()
            return int(raw) // (1 << 30)
        for line in Path('/proc/meminfo').read_text(encoding='utf-8').splitlines():
            if line.startswith('MemTotal:'):
                return int(line.split()[1]) // (1 << 20)
    except (OSError, ValueError, IndexError, subprocess.SubprocessError):
        return None
    return None


def _sample_memory_linux() -> tuple[float, float] | None:
    try:
        values: dict[str, int] = {}
        for line in Path('/proc/meminfo').read_text(encoding='utf-8').splitlines():
            key, _, rest = line.partition(':')
            parts = rest.split()
            if parts and parts[0].isdigit():
                values[key] = int(parts[0])
        mem_total = values['MemTotal']
        if 'MemAvailable' in values:
            mem_avail = values['MemAvailable']
        else:
            mem_avail = values.get('MemFree', 0) + values.get('Buffers', 0) + values.get('Cached', 0)
        swap_total = values.get('SwapTotal', 0)
        swap_free = values.get('SwapFree', 0)
        return ((mem_total - mem_avail) / 1024.0, max(0, swap_total - swap_free) / 1024.0)
    except (OSError, KeyError, ValueError):
        return None


def _parse_swap_used_mib(text: str) -> float:
    match = _SWAP_USED_RE.search(text)
    if not match:
        return 0.0
    return float(match.group(1)) * _SWAP_UNIT_MIB[match.group(2).upper()]


def _parse_vm_stat_used_mib(text: str) -> float | None:
    page_match = _VM_PAGE_SIZE_RE.search(text)
    if not page_match:
        return None
    page_size = int(page_match.group(1))
    pages: dict[str, int] = {}
    for line in text.splitlines():
        match = _VM_STAT_LINE_RE.match(line.strip())
        if match:
            pages[match.group(1)] = int(match.group(2))
    used_pages = (
        pages.get('Pages active', 0)
        + pages.get('Pages wired down', 0)
        + pages.get('Pages occupied by compressor', 0)
    )
    return (used_pages * page_size) / (1024.0 * 1024.0)


def _sample_memory_macos() -> tuple[float, float] | None:
    try:
        vm_out = subprocess.run(
            ['vm_stat'], capture_output=True, text=True, check=True, timeout=5,
        ).stdout
        swap_out = subprocess.run(
            ['sysctl', '-n', 'vm.swapusage'], capture_output=True, text=True, check=True, timeout=5,
        ).stdout
        used_mib = _parse_vm_stat_used_mib(vm_out)
        if used_mib is None:
            return None
        return (used_mib, _parse_swap_used_mib(swap_out))
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


def sample_memory(platform: str | None = None) -> tuple[float, float] | None:
    """Return `(used_mib, swap_used_mib)` on Linux/macOS, or None on Windows/error."""
    plat = sys.platform if platform is None else platform
    if plat == 'win32':
        return None
    if plat == 'darwin':
        return _sample_memory_macos()
    return _sample_memory_linux()


def format_memory_sample(sample: tuple[float, float]) -> str:
    """Format a `(used_mib, swap_used_mib)` sample for live job output."""
    used_mib, swap_mib = sample
    return f'memory used {used_mib:.0f} MiB, swap used {swap_mib:.0f} MiB'


def empty_harness_crates(raw: str | None = None) -> frozenset[str]:
    """Return the crate names configured in `CI_RUSTC_EMPTY_HARNESS`."""
    value = os.environ.get('CI_RUSTC_EMPTY_HARNESS', '') if raw is None else raw
    return frozenset(part.strip() for part in value.split(',') if part.strip())


def empty_harness(argv: list[str]) -> list[str]:
    """Return a test harness's rustc command with an empty crate root."""
    return [*(os.devnull if arg.endswith('.rs') else arg for arg in argv), '--cap-lints', 'allow']


def slots(gib: float, budget_gib: float) -> int:
    """Return the quarter-GiB slots a unit claims, at most the whole budget."""
    return max(1, min(math.ceil(gib / SLOT_GIB), int(budget_gib / SLOT_GIB)))


def try_lock(handle, offset: int) -> bool:
    if sys.platform == 'win32':
        handle.seek(offset)
        try:
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        except OSError:
            return False
        return True
    try:
        fcntl.lockf(handle, fcntl.LOCK_EX | fcntl.LOCK_NB, 1, offset)
    except OSError:
        return False
    return True


def unlock(handle, offset: int) -> None:
    if sys.platform == 'win32':
        handle.seek(offset)
        msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
    else:
        fcntl.lockf(handle, fcntl.LOCK_UN, 1, offset)


def claim(handle, needed: int, total: int) -> None:
    """Hold `needed` of the `total` slot bytes (offsets 1..total).

    Byte 0 orders the claimants: the wrapper that holds it waits until enough
    slots are free, so a large claim is not starved by a stream of small ones.
    """
    while not try_lock(handle, 0):
        time.sleep(0.1)
    held: list[int] = []
    while True:
        for offset in range(1, total + 1):
            if len(held) == needed:
                break
            if offset not in held and try_lock(handle, offset):
                held.append(offset)
        if len(held) == needed:
            break
        time.sleep(0.1)
    unlock(handle, 0)


def _child_peak_gib() -> float:
    if sys.platform == 'win32':
        return 0.0
    usage = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    return usage / (1 << 30) if sys.platform == 'darwin' else usage / (1 << 20)


def main() -> int:
    if len(sys.argv) < 2:
        return 2
    rustc_argv = sys.argv[1:]
    name = crate_name(rustc_argv[1:])
    if name is None:
        return subprocess.run(rustc_argv, close_fds=False).returncode
    lock_path = os.environ.get('CI_RUSTC_LOCK_FILE')
    budget_gib = float(os.environ.get('CI_RUSTC_MEMORY_GIB') or 0)
    use_lock = bool(lock_path) and budget_gib > 0
    log_path_str = os.environ.get('CI_RUSTC_LOG', '').strip()
    log_path = Path(log_path_str) if log_path_str else None
    if not use_lock and log_path is None:
        return subprocess.run(rustc_argv, close_fds=False).returncode

    clippy = is_clippy_driver(rustc_argv[0])
    is_test = '--test' in rustc_argv
    kind = ('clippy-' if clippy else '') + ('test' if is_test else 'lib')
    is_empty = is_test and not clippy and name in empty_harness_crates()
    if is_empty:
        rustc_argv = empty_harness(rustc_argv)
        gib = DEPENDENCY_GIB
    else:
        gib = peak_gib(rustc_argv[1:], os.environ.get('CARGO_MANIFEST_DIR', ''), clippy=clippy)

    ram_env = os.environ.get('CI_RUNNER_RAM_GIB', '').strip()
    runner_ram_gib = ram_env if ram_env.isdigit() else (str(sample_total_ram_gib() or ''))
    shard = os.environ.get('CI_TEST_SHARD') or ('clippy' if clippy else 'workspace')
    base_row: dict[str, object] = {
        'crate': name,
        'kind': kind,
        'requested_gib': f'{gib:.2f}',
        'empty_harness': 'true' if is_empty else 'false',
        'runner_ram_gib': runner_ram_gib,
        'shard': shard,
    }

    if not use_lock:
        if log_path is not None:
            append_telemetry(log_path, {
                **base_row,
                'event': 'start',
                'granted_slots': 0,
                'wait_s': '0.0',
            })
        run_started = time.monotonic()
        code = subprocess.run(rustc_argv, close_fds=False).returncode
        ran = time.monotonic() - run_started
        if log_path is not None:
            append_telemetry(log_path, {
                **base_row,
                'event': 'finish',
                'granted_slots': 0,
                'ru_maxrss_gib': f'{_child_peak_gib():.2f}',
                'exit_status': code,
                'wait_s': '0.0',
                'run_s': f'{ran:.1f}',
            })
        return code

    needed = slots(gib, budget_gib)
    env = None
    if gib * 2 > budget_gib:
        # A unit that claims over half the budget runs beside small ones at
        # most. Without Cargo's jobserver its codegen uses every core instead
        # of only the tokens the waiting wrappers leave free.
        env = os.environ.copy()
        env.pop('CARGO_MAKEFLAGS', None)
        env.pop('MAKEFLAGS', None)
    assert lock_path is not None
    with open(lock_path, 'a+b') as handle:
        started = time.monotonic()
        claim(handle, needed, int(budget_gib / SLOT_GIB))
        waited = time.monotonic() - started
        if log_path is not None:
            append_telemetry(log_path, {
                **base_row,
                'event': 'start',
                'granted_slots': needed,
                'wait_s': f'{waited:.1f}',
            })
        run_started = time.monotonic()
        code = subprocess.run(rustc_argv, env=env, close_fds=False).returncode
        ran = time.monotonic() - run_started
    if log_path is not None:
        append_telemetry(log_path, {
            **base_row,
            'event': 'finish',
            'granted_slots': needed,
            'ru_maxrss_gib': f'{_child_peak_gib():.2f}',
            'exit_status': code,
            'wait_s': f'{waited:.1f}',
            'run_s': f'{ran:.1f}',
        })
    return code


if __name__ == '__main__':
    raise SystemExit(main())
