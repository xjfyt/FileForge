#!/usr/bin/env python3
"""Read-only prerequisite diagnostics. No parser, launcher, or strict sandbox backend."""
from __future__ import annotations

import json
import platform
from pathlib import Path

MAX_PROC_BYTES = 1024 * 1024


def read_bounded(path: Path) -> str:
    with path.open('rb') as source:
        data = source.read(MAX_PROC_BYTES + 1)
    if len(data) > MAX_PROC_BYTES:
        raise ValueError('diagnostic source too large')
    return data.decode('utf-8', errors='strict')


def cgroup2_mounts(mountinfo: str) -> list[str]:
    """Diagnostic parser; returned paths are never used for authorization/writes."""
    result = []
    for line in mountinfo.splitlines():
        left, separator, right = line.partition(' - ')
        fields = left.split()
        fs = right.split()
        if separator and len(fields) >= 6 and fs and fs[0] == 'cgroup2':
            path = fields[4]
            # mountinfo escapes whitespace and backslashes with octal sequences.
            for escaped, char in [('\\040', ' '), ('\\011', '\t'),
                                  ('\\012', '\n'), ('\\134', '\\')]:
                path = path.replace(escaped, char)
            result.append(path)
    return result


def inspect(proc: Path = Path('/proc/self')) -> dict:
    """Read-only host observations, never a launch permit or capability proof."""
    report = {
        'platform': platform.system(),
        'architecture': platform.machine(),
        'strict_status': 'sandbox_unavailable',
        'backend': 'not_implemented_or_validated',
        'cgroup2_mounts': [],
        'namespace_setup': 'not_tested_by_this_probe',
        'resource_enforcement': 'not_verified',
        'filesystem_isolation': 'not_verified',
        'network_isolation': 'not_verified',
        'descendant_containment': 'not_verified',
        'observations': {},
        'blockers': [],
    }
    if platform.system() != 'Linux':
        report['blockers'].append('unsupported_platform')
        return report
    try:
        report['cgroup2_mounts'] = cgroup2_mounts(read_bounded(proc / 'mountinfo'))
        if not report['cgroup2_mounts']:
            report['blockers'].append('no_visible_cgroup2_mount_or_delegation')
        else:
            report['blockers'].append('per_job_cgroup_delegation_and_limits_unverified')
    except (OSError, UnicodeError, ValueError) as error:
        report['blockers'].append('mountinfo_unreadable:' + type(error).__name__)
    try:
        fields = dict(line.split(':', 1) for line in read_bounded(proc / 'status').splitlines()
                      if ':' in line)
        for key in ('NoNewPrivs', 'Seccomp', 'CapEff', 'CapPrm'):
            report['observations'][key] = fields.get(key, 'unknown').strip()
    except (OSError, UnicodeError, ValueError) as error:
        report['blockers'].append('status_unreadable:' + type(error).__name__)
    report['blockers'].append('strict_backend_not_implemented_or_validated')
    return report


if __name__ == '__main__':
    print(json.dumps(inspect(), indent=2))
    raise SystemExit(78)  # EX_CONFIG, never success while strict is unavailable
