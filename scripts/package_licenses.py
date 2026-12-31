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
FULL_FEATURES = ('fileforge-cli/native-webp', 'fileforge-cli/mcp', 'fileforge-cli/pptx-render-native',
                 'fileforge-cli/word-render-native', 'fileforge-cli/runtime-notices')
FLAVOR_FEATURES = {
    'default': (),
    'mcp': ('fileforge-cli/mcp',),
    'full': FULL_FEATURES,
}
MAX_NOTICE_BYTES = 8 * 1024 * 1024


def feature_args(flavor: str) -> tuple[str, ...]:
    features = FLAVOR_FEATURES[flavor]
    return ('--features', ','.join(features)) if features else ()


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run(*args: str) -> str:
    return subprocess.check_output(args, cwd=ROOT, text=True, encoding='utf-8')


def is_release_policy_commit(source: str, release: str) -> bool:
    """Allow a single approval-record commit on top of the reviewed sources."""
    if not all(re.fullmatch(r'[0-9a-f]{40}', value) for value in (source, release)):
        return False
    try:
        git = ('git', '--no-replace-objects')
        parents = run(*git, 'rev-list', '--parents', '-n', '1', release).split()
        paths = run(*git, 'diff-tree', '--no-commit-id', '--name-only', '-r', '-z', source, release)
        run(*git, 'diff', '--quiet', release, '--')
    except (OSError, subprocess.CalledProcessError):
        return False
    return parents == [release, source] and paths == 'licenses/distribution-review.json\0'


def approved_review_deferral(policy, target, flavor, tag, commit, lock_bytes, rustc):
    if not tag or not commit or flavor != 'full':
        return {}
    compiler = re.search(r'(?m)^commit-hash: ([0-9a-f]{40})$', rustc)
    lock_digest = sha(lock_bytes.replace(b'\r\n', b'\n'))
    historical = policy.get('owner_review_deferral', {})
    rules = [(historical, False), *((rule, True) for rule in policy.get('release_review_deferrals', []))]
    for rule, scoped_release in rules:
        record = rule.get('approval_record')
        if (tag != rule.get('tag') or flavor != rule.get('flavor')
                or lock_digest != rule.get('cargo_lock_sha256')
                or not compiler or compiler[1] != rule.get('rust_commit')
                or not isinstance(record, str) or not record.strip()):
            continue
        source = rule.get('source_commit', '')
        if scoped_release:
            if target in rule.get('targets', ()) and is_release_policy_commit(source, commit):
                return rule
        elif commit == source:
            return rule
    return {}


def package_key(package: dict) -> tuple[str, str, str | None]:
    return package['name'], package['version'], package.get('source')


def keyed(packages: list[dict]) -> dict:
    records = {}
    for package in packages:
        key = package_key(package)
        if key in records:
            raise ValueError(f'Duplicate locked package or inventory entry: {key}')
        records[key] = package
    return records


def notice_path(relative: str) -> str:
    path = PurePosixPath(relative)
    if (not relative or relative == '.' or path.is_absolute()
            or '..' in path.parts or path.as_posix() != relative
            or any(char in relative for char in '\\:\0\r\n')):
        raise ValueError('Unsafe source notice path')
    return relative


def git_notice_reader(package: dict):
    source = package['source']
    url, separator, commit = source.removeprefix('git+').rpartition('#')
    if not separator or not re.fullmatch(r'[0-9a-f]{40}', commit):
        raise ValueError('Git source lacks a locked commit')
    repository = Path(run('git', '--no-replace-objects', '-C',
                          str(Path(package['manifest_path']).parent), 'rev-parse',
                          '--show-toplevel').strip())

    def read(relative):
        tree = run('git', '--no-replace-objects', '--literal-pathspecs', '-C', str(repository),
                   'ls-tree', '-z', commit, '--', notice_path(relative))
        header, _, name = tree.removesuffix('\0').partition('\t')
        if name != relative or not re.fullmatch(r'100(?:644|755) blob [0-9a-f]{40}', header):
            raise ValueError(f'Git notice is missing or non-regular: {relative}')
        blob = header.split()[-1]
        command = ('git', '--no-replace-objects', '-C', str(repository), 'cat-file')
        if not 0 < int(run(*command, '-s', blob).strip()) <= MAX_NOTICE_BYTES:
            raise ValueError(f'Git notice outside size limit: {relative}')
        return subprocess.check_output([*command, 'blob', blob], cwd=ROOT)

    return url.split('?', 1)[0].removesuffix('.git'), commit, read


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


def rust_supplements(rustc: str, output: Path) -> list[dict]:
    installed = re.search(r'(?m)^commit-hash: ([0-9a-f]{40})$', rustc)
    if not installed:
        raise ValueError('Rust runtime notices do not match the selected toolchain commit')
    inventory_path = ROOT / 'licenses/rust-runtime-inventory.json'
    inventory = json.loads(inventory_path.read_text(encoding='utf-8'))
    if installed[1] != inventory['rust_commit']:
        versioned = inventory_path.with_name(f'rust-runtime-inventory-{installed[1]}.json')
        if not versioned.is_file():
            raise ValueError('Rust runtime notices do not match the selected toolchain commit')
        inventory = json.loads(versioned.read_text(encoding='utf-8'))
    commit = inventory['rust_commit']
    notices = inventory['notices']
    if inventory['schema'] != 1 or installed[1] != commit:
        raise ValueError('Rust runtime notices do not match the selected toolchain commit')
    if not isinstance(notices, list) or not notices:
        raise ValueError('Missing Rust runtime notice entries')
    names = set()
    for notice in notices:
        relative, content = upstream_notice(notice)
        if not notice['source_url'].startswith(f'https://github.com/rust-lang/rust/blob/{commit}/'):
            raise ValueError('Rust runtime notice source does not match the selected toolchain commit')
        name = PurePosixPath(relative).name
        if name in names:
            raise ValueError(f'Duplicate Rust runtime notice: {name}')
        names.add(name)
        dest = output / 'rust' / 'upstream' / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(content)
    return notices


def collect(target: str, flavor: str, output: Path, *, release_tag: str | None = None,
            release_commit: str | None = None) -> list[str]:
    if output.exists():
        raise ValueError(f'Refusing stale or pre-existing output directory: {output}')
    output.mkdir(parents=True)
    errors: list[str] = []
    inventory = json.loads((ROOT / 'licenses/cargo-inventory.json').read_text())
    policy = json.loads((ROOT / 'licenses/distribution-review.json').read_text())
    lock_bytes = (ROOT / 'Cargo.lock').read_bytes()
    locked = tomllib.loads(lock_bytes.decode('utf-8'))
    checks = keyed(locked['package'])
    reviewed = keyed(inventory['packages'])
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
               b'This document alone is NOT distribution approval; see the CI license audit.\n']
    report_packages = []
    for p in packages:
        if p['id'] in metadata['workspace_members']:
            continue
        key = package_key(p)
        record = reviewed.get(key)
        if not record or not any(record.get(field) for field in
                                 ('files', 'inline_notices', 'upstream_notices')):
            errors.append(f'Missing source license inventory: {key}')
            continue
        locked_package = checks.get(key)
        if not locked_package or p['license'] != record['license']:
            errors.append(f'License/source/lock changed: {key}')
            continue
        def append_notices(read, provenance):
            entries = [(path, digest, None) for path, digest in record.get('files', {}).items()]
            entries += [(path, detail['sha256'], detail['lines'])
                        for path, detail in record.get('inline_notices', {}).items()]
            for relative, expected, lines in sorted(entries, key=lambda entry: entry[0]):
                content = read(notice_path(relative))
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
                          f'{provenance(relative)}\n\n')
                notices.extend((header.encode(), content))

        if p['source'].startswith('git+'):
            url, commit, read = git_notice_reader(p)
            if record.get('commit') != commit or 'archive_sha256' in record:
                errors.append(f'Git notice inventory does not match locked commit: {key}')
                continue
            append_notices(read, lambda relative: f'Source: {url}/blob/{commit}/{relative}')
        else:
            directory = Path(p['manifest_path']).parent
            archive = (directory.parent.parent.parent / 'cache' / directory.parent.name /
                       (directory.name + '.crate'))
            checksum = locked_package.get('checksum')
            if (not checksum or checksum != record.get('archive_sha256') or not archive.is_file()
                    or sha(archive.read_bytes()) != checksum):
                errors.append(f'Missing or checksum-mismatched registry archive: {key}')
                continue
            with tarfile.open(archive) as source:
                def read(relative):
                    member = source.getmember(directory.name + '/' + relative)
                    if not member.isfile() or not 0 < member.size <= MAX_NOTICE_BYTES:
                        raise ValueError(f'Non-regular or oversized notice in crate: {key} {relative}')
                    return source.extractfile(member).read(MAX_NOTICE_BYTES + 1)

                append_notices(read, lambda _: (f'Source: https://crates.io/crates/{p["name"]}/{p["version"]}\n'
                                               f'Crate SHA-256: {checksum}'))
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
    rustc = run('rustc', '-vV').strip()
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
    rust_upstream = []
    try:
        rust_upstream = rust_supplements(rustc, output)
    except (OSError, ValueError, KeyError, TypeError) as error:
        errors.append(f'Rust runtime supplemental notice verification failed: {error}')
    if policy.get('schema') != 2:
        errors.append('Unsupported project distribution policy schema')
    project = policy.get('project', {})
    mode = project.get('mode')
    if mode not in {'private-no-project-license', 'mit-source'}:
        errors.append('Unsupported project license policy')
    if mode == 'mit-source':
        license_path = ROOT / 'LICENSE'
        if not license_path.is_file() or license_path.read_bytes().splitlines()[:1] != [b'MIT License']:
            errors.append('Project MIT license file is missing or invalid')
        else:
            (output / 'FILEFORGE-LICENSE.txt').write_bytes(license_path.read_bytes())
    for package in metadata['packages']:
        if package['id'] not in metadata['workspace_members']:
            continue
        if mode == 'mit-source':
            if package.get('license') != 'MIT' or package.get('license_file'):
                errors.append(f'Expected MIT workspace license: {package["name"]}')
        elif package.get('license') or package.get('license_file'):
            errors.append(f'Unexpected project license declaration: {package["name"]}')
        if package.get('publish') != []:
            errors.append(f'Project crate publication must remain disabled: {package["name"]}')
    approval = project.get('distribution_approval', {})
    record = approval.get('approval_record')
    if (approval.get('approved') is not True
            or not isinstance(record, str) or not record.strip()):
        errors.append('Binary distribution has no recorded owner approval; a private repository is not distribution authorization')
    deferral = approved_review_deferral(policy, target, flavor, release_tag, release_commit, lock_bytes, rustc)
    deferred_reviews = []
    for scope, pending in (
        ('common', policy['unresolved_common']),
        ('native', policy['unresolved_targets'].get(target, ['Target distribution review missing'])),
    ):
        for issue in pending:
            if issue in deferral.get(scope, ()):
                deferred_reviews.append(dict(scope=scope, issue=issue, tag=release_tag, flavor=flavor,
                                             source_commit=release_commit,
                                             approved_source_commit=deferral['source_commit'],
                                             approval_record=deferral['approval_record']))
            else:
                errors.append(issue)
    report = dict(schema=2, target=target, flavor=flavor, project_policy=project,
                  cargo_features=FLAVOR_FEATURES[flavor],
                  cargo_lock_sha256=sha(lock_bytes),
                  rustc=rustc, rust_files=rust_inventory, rust_upstream_notices=rust_upstream,
                  packages=report_packages, distribution_allowed=not errors, blockers=errors,
                  deferred_reviews=deferred_reviews)
    (output / 'license-audit.json').write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
    return errors


def runtime_notices(directory: Path) -> bytes:
    """Combine original texts in a stable order. Keep internal audit data in CI only."""
    contents = {
        path.relative_to(directory).as_posix(): path.read_bytes()
        for path in directory.rglob('*') if path.is_file() and path != directory / 'license-audit.json'
    }
    if (not all(contents.get(name) for name in (
            'FILEFORGE-LICENSE.txt', 'THIRD-PARTY-NOTICES.txt', 'rust/COPYRIGHT-library.html'))
            or not any(name.startswith('rust/licenses/') for name in contents)
            or not any(name.startswith('rust/upstream/') for name in contents)):
        raise ValueError('Incomplete FileForge runtime notices')
    parts = [b'This software is based in part on the work of the Independent JPEG Group.\n']
    for name, data in sorted(contents.items()):
        if not data:
            raise ValueError(f'Empty notice: {name}')
        parts.extend((f'\n===== {name} =====\n'.encode(), data))
    return b''.join(parts)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', required=True, choices=sorted(TARGETS))
    parser.add_argument('--flavor', required=True, choices=FLAVOR_FEATURES)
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
