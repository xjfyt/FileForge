#!/usr/bin/env python3
"""Collect exact, locked source notices; refuse distribution with incomplete review.

No network, dependency execution, license guessing, or automatic review approval.
Python 3.11+ and the already fetched Cargo/Rust toolchain are required.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {
    'x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu',
    'x86_64-apple-darwin', 'aarch64-apple-darwin',
    'x86_64-pc-windows-msvc', 'aarch64-pc-windows-msvc',
}
FLAVOR_FEATURES = {
    'default': (),
    'mcp': ('fileforge-cli/mcp',),
    'full': ('fileforge-cli/native-webp', 'fileforge-cli/mcp', 'fileforge-cli/pdf-render-native'),
}


def feature_args(flavor: str) -> tuple[str, ...]:
    features = FLAVOR_FEATURES[flavor]
    return ('--features', ','.join(features)) if features else ()


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run(*args: str) -> str:
    return subprocess.check_output(args, cwd=ROOT, text=True, encoding='utf-8')



def upstream_notice(record: dict) -> tuple[str, bytes]:
    """Validate a locally retained, immutable upstream notice without network I/O."""
    fields = {'path', 'sha256', 'git_blob_sha1', 'source_url'}
    if not isinstance(record, dict) or set(record) != fields:
        raise ValueError('Invalid upstream notice fields')
    if any(not isinstance(record[field], str) for field in fields):
        raise ValueError('Invalid upstream notice field type')
    relative = record['path']
    parts = PurePosixPath(relative).parts
    if (not re.fullmatch(r'upstream/[A-Za-z0-9._/-]+', relative)
            or '..' in parts or PurePosixPath(relative).as_posix() != relative):
        raise ValueError('Unsafe upstream notice path')
    source_parts = record['source_url'].split('/')
    if (any(part in {'.', '..'} for part in source_parts)
            or not re.fullmatch(r'[0-9a-f]{64}', record['sha256'])
            or not re.fullmatch(r'[0-9a-f]{40}', record['git_blob_sha1'])
            or not re.fullmatch(
                r'https://github\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/blob/'
                r'[0-9a-f]{40}/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*',
                record['source_url'])):
        raise ValueError('Invalid upstream notice digest or immutable source URL')
    path = ROOT / 'licenses'
    if path.is_symlink():
        raise ValueError('Symlinked upstream notice directory')
    for part in parts:
        path = path / part
        if path.is_symlink():
            raise ValueError('Symlinked upstream notice path')
    if not path.is_file() or path.stat().st_size > 8 * 1024 * 1024:
        raise ValueError('Missing or oversized upstream notice')
    with path.open('rb') as source:
        data = source.read(8 * 1024 * 1024 + 1)
    blob = hashlib.sha1(b'blob ' + str(len(data)).encode() + b'\0' + data).hexdigest()
    if len(data) > 8 * 1024 * 1024 or sha(data) != record['sha256'] or blob != record['git_blob_sha1']:
        raise ValueError('Upstream notice checksum mismatch')
    data.decode('utf-8')
    return relative, data


def collect(target: str, flavor: str, output: Path) -> list[str]:
    if output.exists():
        raise ValueError(f'Refusing stale or pre-existing output directory: {output}')
    output.mkdir(parents=True)
    errors: list[str] = []
    inventory = json.loads((ROOT / 'licenses/cargo-inventory.json').read_text())
    policy = json.loads((ROOT / 'licenses/distribution-review.json').read_text())
    locked = tomllib.loads((ROOT / 'Cargo.lock').read_text())
    checks = {(p['name'], p['version']): p.get('checksum') for p in locked['package']}
    reviewed = {(p['name'], p['version']): p for p in inventory['packages']}
    args = ['cargo', 'metadata', '--locked', '--offline', '--format-version', '1',
            '--filter-platform', target]
    args.extend(feature_args(flavor))
    metadata = json.loads(run(*args))
    resolved = {node['id'] for node in metadata['resolve']['nodes']}
    packages = sorted((p for p in metadata['packages'] if p['id'] in resolved),
                      key=lambda p: (p['name'], p['version']))
    notices = [b'FileForge third-party notices\n\n'
               b'Conservative target-filtered workspace coverage includes build and test dependencies.\n'
               b'License declarations are descriptive; original license texts below govern.\n'
               b'This document alone is NOT distribution approval; see license-audit.json.\n']
    report_packages = []
    for p in packages:
        if p['id'] in metadata['workspace_members']:
            continue
        key = p['name'], p['version']
        record = reviewed.get(key)
        if not record or not record['files']:
            errors.append(f'Missing source license inventory: {key}')
            continue
        if (p['license'], p['source'], checks.get(key)) != (
                record['license'], record['source'], record['archive_sha256']):
            errors.append(f'License/source/lock changed: {key}')
            continue
        directory = Path(p['manifest_path']).parent
        archive = (directory.parent.parent.parent / 'cache' / directory.parent.name /
                   (directory.name + '.crate'))
        if not archive.is_file() or sha(archive.read_bytes()) != record['archive_sha256']:
            errors.append(f'Missing or checksum-mismatched registry archive: {key}')
            continue
        # Verify original bytes against the locked crate, not just mutable extracted cache.
        with tarfile.open(archive) as source:
            entries = [(path, digest, None) for path, digest in record['files'].items()]
            entries += [(path, detail['sha256'], detail['lines'])
                        for path, detail in record.get('inline_notices', {}).items()]
            for relative, expected, lines in sorted(entries, key=lambda entry: entry[0]):
                member = source.getmember(directory.name + '/' + relative)
                if not member.isfile():
                    raise ValueError(f'Non-regular notice in crate: {key} {relative}')
                content = source.extractfile(member).read()
                if sha(content) != expected:
                    errors.append(f'Notice checksum mismatch: {key} {relative}')
                    continue
                content.decode('utf-8')  # Reject ambiguous encoding; preserve original bytes.
                if lines is not None:
                    start, end = lines
                    source_lines = content.splitlines(keepends=True)
                    if not (1 <= start <= end <= len(source_lines)):
                        raise ValueError(f'Invalid reviewed notice lines: {key} {relative}')
                    content = b''.join(source_lines[start - 1:end])
                header = (f'\n\n===== {p["name"]} {p["version"]}: {relative} =====\n'
                          f'Declared license: {p["license"]}\n'
                          f'Source: https://crates.io/crates/{p["name"]}/{p["version"]}\n'
                          f'Crate SHA-256: {record["archive_sha256"]}\n\n')
                notices += [header.encode(), content]
        supplements = record.get('upstream_notices', [])
        if not isinstance(supplements, list):
            raise ValueError('Invalid upstream notice list')
        for supplement in supplements:
            relative, content = upstream_notice(supplement)
            header = (f'\n\n===== {p["name"]} {p["version"]}: upstream {relative} =====\n'
                      f'Original upstream notice; not a replacement project or package license.\n'
                      f'Source: {supplement["source_url"]}\n'
                      f'SHA-256: {supplement["sha256"]}\n'
                      f'Git blob SHA-1: {supplement["git_blob_sha1"]}\n\n')
            notices += [header.encode(), content]
        report_packages.append(record)
    (output / 'THIRD-PARTY-NOTICES.txt').write_bytes(b''.join(notices))

    # Rust provides its own standard-library copyright report and referenced licenses.
    sysroot = Path(run('rustc', '--print', 'sysroot').strip())
    rust_docs = sysroot / 'share/doc/rust'
    rust_files = [rust_docs / 'COPYRIGHT-library.html', *sorted((rust_docs / 'licenses').glob('*'))]
    rust_inventory = {}
    if len(rust_files) < 2 or not rust_files[0].is_file():
        errors.append('Missing Rust standard-library copyright report or license texts')
    else:
        for path in rust_files:
            if not path.is_file():
                continue
            relative = path.relative_to(rust_docs)
            dest = output / 'rust' / relative
            dest.parent.mkdir(parents=True, exist_ok=True)
            data = path.read_bytes()
            dest.write_bytes(data)
            rust_inventory[relative.as_posix()] = sha(data)
    # The owner chose a private project without an open-source license. Do not
    # fabricate a project grant or require MIT/Apache files to clear this gate.
    if policy.get('schema') != 2:
        errors.append('Unsupported project distribution policy schema')
    project = policy.get('project', {})
    if project.get('mode') != 'private-no-project-license':
        errors.append('Project policy must reflect the private, no-project-license decision')
    for package in metadata['packages']:
        if package['id'] not in metadata['workspace_members']:
            continue
        if package.get('license') or package.get('license_file'):
            errors.append(f'Unexpected project license declaration: {package["name"]}')
        if package.get('publish') != []:
            errors.append(f'Project crate publication must remain disabled: {package["name"]}')
    approval = project.get('distribution_approval', {})
    record = approval.get('approval_record')
    if (approval.get('approved') is not True
            or not isinstance(record, str) or not record.strip()):
        errors.append('Binary distribution has no recorded owner approval; a private repository is not distribution authorization')
    errors.extend(policy['unresolved_common'])
    errors.extend(policy['unresolved_targets'].get(target, ['Target distribution review missing']))
    report = dict(schema=2, target=target, flavor=flavor, project_policy=project,
                  cargo_lock_sha256=sha((ROOT / 'Cargo.lock').read_bytes()),
                  rustc=run('rustc', '-vV').strip(), rust_files=rust_inventory,
                  packages=report_packages, distribution_allowed=not errors, blockers=errors)
    (output / 'license-audit.json').write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', required=True, choices=sorted(TARGETS))
    parser.add_argument('--flavor', required=True, choices=['default', 'mcp', 'full'])
    parser.add_argument('--output', required=True, type=Path)
    args = parser.parse_args()
    try:
        errors = collect(args.target, args.flavor, args.output)
    except (OSError, ValueError, KeyError, tarfile.TarError, subprocess.CalledProcessError) as error:
        print(f'License packaging blocked: {error}', file=sys.stderr)
        return 1
    if errors:
        print('License packaging blocked:\n- ' + '\n- '.join(errors), file=sys.stderr)
        return 1
    print(f'License packaging verified: {args.output}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
