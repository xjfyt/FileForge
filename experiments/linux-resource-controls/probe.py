#!/usr/bin/env python3
"""Synthetic Linux resource-control observations, never a document sandbox.

Runs only fixed, locally authored Python snippets through an installed interpreter.
No parser/engine/namespace/network/mount/cgroup operations or arbitrary commands.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import tempfile
import time

CHILD_PYTHON = '/usr/bin/python3'
ADDRESS_LIMIT = 64 * 1024 * 1024
FILE_LIMIT = 4096
LOG_LIMIT = 8192
READ_CHUNK = 4096


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def child(code: str, limits: list[tuple[int, int]] | None = None) -> subprocess.CompletedProcess:
    # This script is single-threaded. Do not copy preexec_fn into a threaded service.
    import resource

    def setup() -> None:
        for kind, value in limits or []:
            resource.setrlimit(kind, (value, value))

    # capture_output is acceptable ONLY for these fixed, tiny, trusted snippets.
    # Untrusted parsers require concurrent, bounded I/O instead.
    return subprocess.run(
        [CHILD_PYTHON, '-I', '-c', code],
        env={'PATH': '/usr/bin', 'LANG': 'C.UTF-8'}, close_fds=True,
        capture_output=True, text=True, preexec_fn=setup, timeout=3,
    )


def stop_owned_group(process: subprocess.Popen) -> None:
    """Reap our synthetic leader; this is NOT hostile-descendant containment."""
    if process.poll() is None:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait(timeout=2)


def close_pipes(process: subprocess.Popen) -> None:
    for stream in (process.stdout, process.stderr):
        if stream is not None:
            stream.close()


def observe_deadline() -> dict:
    process = subprocess.Popen(
        [CHILD_PYTHON, '-I', '-c', 'import time; time.sleep(10)'],
        env={}, close_fds=True, start_new_session=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    start = time.monotonic()
    timed_out = False
    try:
        try:
            process.wait(timeout=0.2)
        except subprocess.TimeoutExpired:
            timed_out = True
            stop_owned_group(process)
        require(timed_out and process.returncode == -signal.SIGKILL,
                'Synthetic deadline did not kill and reap its leader')
        return {
            'deadline_seconds': 0.2,
            'observed_seconds': round(time.monotonic() - start, 3),
            'leader_reaped': True,
            'scope': 'Owned synthetic leader/process group only; no escaped-descendant or parent-death proof',
        }
    finally:
        stop_owned_group(process)
        close_pipes(process)


def observe_log_budget() -> dict:
    # Finite synthetic payload, not a runaway process or real parser.
    code = "import os,time; os.write(1,b'x'*65536); time.sleep(2)"
    process = subprocess.Popen(
        [CHILD_PYTHON, '-I', '-c', code], env={}, close_fds=True,
        start_new_session=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    selector = None
    try:
        # Protect all setup after Popen, including allocation/FD exhaustion.
        selector = selectors.DefaultSelector()
        for stream in (process.stdout, process.stderr):
            selector.register(stream, selectors.EVENT_READ)
        observed = 0
        retained = bytearray()
        exceeded = False
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline and not exceeded and selector.get_map():
            for key, _ in selector.select(0.1):
                data = os.read(key.fileobj.fileno(), READ_CHUNK)
                if not data:
                    selector.unregister(key.fileobj)
                    continue
                observed += len(data)
                retained.extend(data[:max(0, LOG_LIMIT - len(retained))])
                if observed > LOG_LIMIT:
                    exceeded = True
                    break
        stop_owned_group(process)
        require(exceeded, 'Finite synthetic logging did not trigger the budget')
        require(LOG_LIMIT < observed <= LOG_LIMIT + READ_CHUNK,
                'Observed log budget exceeded one read-chunk overshoot')
        require(len(retained) <= LOG_LIMIT, 'Stored log bytes exceeded the budget')
        require(process.returncode == -signal.SIGKILL, 'Logging leader was not killed/reaped')
        return {
            'retained_limit_bytes': LOG_LIMIT, 'retained_bytes': len(retained),
            'observed_bytes_before_kill': observed, 'read_chunk_bytes': READ_CHUNK,
            'leader_reaped': True,
            'scope': 'Supervisor byte storage only; kernel pipe buffering and descendant resources are not bounded here',
        }
    finally:
        try:
            stop_owned_group(process)
        finally:
            try:
                if selector is not None:
                    selector.close()
            finally:
                close_pipes(process)


def observe() -> dict:
    require(sys.platform == 'linux', 'This experiment supports Linux only')
    require(Path(CHILD_PYTHON).is_file(), 'Required installed /usr/bin/python3 is absent')
    import resource

    report = {
        'schema': 1, 'strict_status': 'sandbox_unavailable',
        'untrusted_documents_allowed': False, 'parser_executed': False,
        'namespace_setup_attempted': False, 'network_probe_attempted': False,
        'cgroup_setup_attempted': False,
        'scope': 'Fixed original synthetic Python snippets only; NOT a production launcher',
        'observations': {},
        'limitations': [
            'RLIMIT_AS is per-process virtual address space, not aggregate memory/RSS/swap control',
            'RLIMIT_FSIZE is per regular file, not total disk/tmpfs/inode control',
            'Process-group termination cannot contain setsid/double-fork escapes or prove parent-death cleanup',
            'No filesystem or network isolation, seccomp profile, cgroup delegation, or malicious-process testing',
            'Synthetic host sentinel remains readable; untrusted documents MUST NOT be processed',
        ],
    }
    observations = report['observations']
    result = child(
        "try:\n x=bytearray(128*1024*1024)\n print('unexpected')\n"
        "except MemoryError: print('bounded_memory_error')", [(resource.RLIMIT_AS, ADDRESS_LIMIT)])
    require(result.returncode == 0 and result.stdout.strip() == 'bounded_memory_error',
            'Address-space limit was not observed')
    observations['address_space'] = {'limit_bytes': ADDRESS_LIMIT,
                                     'allocation_bytes': 128 * 1024 * 1024,
                                     'result': 'MemoryError'}
    with tempfile.TemporaryDirectory(prefix='fileforge-resource-synthetic-') as temporary:
        path = Path(temporary) / 'bounded'
        code = ("import signal; signal.signal(signal.SIGXFSZ,signal.SIG_IGN)\n"
                f"f=open({str(path)!r},'wb',buffering=0)\n"
                "try:\n f.write(b'x'*8192)\n f.write(b'x')\n"
                "except OSError as error: print(error.errno)")
        result = child(code, [(resource.RLIMIT_FSIZE, FILE_LIMIT)])
        require(result.returncode == 0 and path.stat().st_size == FILE_LIMIT
                and result.stdout.strip() == '27', 'Single-file size limit was not observed')
        observations['single_file'] = {'limit_bytes': FILE_LIMIT,
                                       'observed_size_bytes': path.stat().st_size,
                                       'error': 'EFBIG'}
        sentinel = Path(temporary) / 'host-sentinel'
        sentinel.write_text('original-synthetic-marker', encoding='utf-8')
        result = child(f'import pathlib; print(pathlib.Path({str(sentinel)!r}).read_text())',
                       [(resource.RLIMIT_AS, ADDRESS_LIMIT), (resource.RLIMIT_FSIZE, FILE_LIMIT)])
        require(result.returncode == 0 and result.stdout.strip() == 'original-synthetic-marker',
                'Expected negative control changed; investigate rather than claiming containment')
        observations['filesystem_negative_control'] = {
            'host_sentinel_readable': True, 'filesystem_isolation': False,
            'meaning': 'Limits and environment cleanup do not restrict host paths',
        }
    read_fd, write_fd = os.pipe()
    try:
        os.set_inheritable(write_fd, True)
        stat = os.fstat(write_fd)
        code = (f'import os\ntry:\n s=os.fstat({write_fd})\n'
                f" print('leaked' if (s.st_dev,s.st_ino)=={(stat.st_dev, stat.st_ino)!r} else 'not_leaked')\n"
                "except OSError: print('not_leaked')")
        result = child(code)
        require(result.returncode == 0 and result.stdout.strip() == 'not_leaked',
                'Synthetic inherited descriptor leaked')
        observations['descriptor_cleanup'] = {'synthetic_inheritable_pipe_leaked': False}
    finally:
        os.close(read_fd)
        os.close(write_fd)
    result = child('import json,os; print(json.dumps(sorted(os.environ)))')
    require(result.returncode == 0 and json.loads(result.stdout) == ['LANG', 'PATH'],
            'Unexpected environment passed to synthetic child')
    observations['environment_keys'] = ['LANG', 'PATH']
    observations['wall_deadline'] = observe_deadline()
    observations['log_budget'] = observe_log_budget()
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run-original-synthetic-only', action='store_true', required=True,
                        help='Acknowledge this runs fixed original snippets, never documents')
    parser.parse_args()
    try:
        report = observe()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(json.dumps({'strict_status': 'sandbox_unavailable',
                          'untrusted_documents_allowed': False,
                          'probe_status': 'error', 'error_type': type(error).__name__}, indent=2))
        return 1
    print(json.dumps(report, indent=2))
    # EX_CONFIG: successful diagnostic observations NEVER authorize strict launch.
    return 78


if __name__ == '__main__':
    raise SystemExit(main())
