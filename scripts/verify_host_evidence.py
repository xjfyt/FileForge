"""Offline cross-check of six unsigned host artifacts and their Nexora copies.

Review evidence only. Never run the payload, change policy, or publish a file.
Requires a trusted local Git history, Python 3.11+, and an installed 7z.
"""
import argparse
import json
from pathlib import Path
import re
import subprocess
import tomllib
from zipfile import ZipFile

from gitlab_build import ROOT, TARGETS
from gitlab_registry import archive_name
from package_licenses import FULL_FEATURES, keyed, notice_path, sha


def expected_features(version):
    # Historical receipts predate the Word renderer. Keep their exact feature contract.
    if version in ('0.0.3', '0.0.4'):
        return ['fileforge-cli/native-webp', 'fileforge-cli/mcp', 'fileforge-cli/pptx-render-native',
                'fileforge-cli/runtime-notices']
    return list(FULL_FEATURES)


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def git(*args):
    return subprocess.check_output(['git', '--no-replace-objects', *args], cwd=ROOT, timeout=30)


def worker(path, entry, size):
    require(0 < size < 128 * 1024 * 1024, 'Unexpected worker size')
    if path.suffix == '.zip':
        with ZipFile(path) as archive:
            require(archive.namelist() == [entry] and archive.getinfo(entry).file_size == size,
                    'Unexpected ZIP contents')
            return archive.read(entry)
    listing = subprocess.check_output(['7z', 'l', '-ba', '-slt', str(path)], timeout=30).decode('utf-8')
    paths = [line[7:].replace('\\', '/') for line in listing.splitlines() if line.startswith('Path = ')]
    sizes = [line[7:] for line in listing.splitlines() if line.startswith('Size = ')]
    require(paths == [path.stem, entry] and sizes == ['0', str(size)], 'Unexpected 7z contents')
    return subprocess.check_output(['7z', 'x', '-so', str(path)], timeout=60)


def verify(directory, commit, run):
    require(re.fullmatch('[0-9a-f]{40}', commit) and re.fullmatch('[0-9]+', run), 'Invalid build identity')

    def blob(path):
        return git('cat-file', 'blob', f'{commit}:{notice_path(path)}')

    version = tomllib.loads(blob('Cargo.toml').decode())['workspace']['package']['version']
    compiler = tomllib.loads(blob('rust-toolchain.toml').decode())['toolchain']['channel']
    require(re.fullmatch(r'\d+\.\d+\.\d+', version), 'Invalid host version')
    policy = json.loads(blob('licenses/distribution-review.json'))
    tag = f'github-runtime-v{version}'
    rule, = [r for r in policy['release_review_deferrals'] if r['tag'] == tag]
    parent = git('rev-list', '--parents', '-n', '1', commit).decode().split()
    require(parent == [commit, rule['source_commit']] and
            git('diff-tree', '--no-commit-id', '--name-only', '-r', '-z', parent[1], commit)
            == b'licenses/distribution-review.json\0', 'Expected one policy-only commit')
    lock = blob('Cargo.lock').replace(b'\r\n', b'\n')
    require(rule['cargo_lock_sha256'] == sha(lock) and rule['flavor'] == 'full'
            and sorted(rule['targets']) == sorted(TARGETS.values()), 'Scope mismatch')
    locked = keyed(tomllib.loads(lock.decode())['package'])
    inventory = keyed(json.loads(blob('licenses/cargo-inventory.json'))['packages'])
    rust = json.loads(blob(f"licenses/rust-runtime-inventory-{rule['rust_commit']}.json"))
    copies = json.loads((directory / 'verified.json').read_bytes())
    require(len(copies) == len(TARGETS), 'Expected six verified Nexora records')
    checked = set()
    pairs = {}
    summary = {}
    for platform, target in TARGETS.items():
        system, arch = platform.split('-')
        windows = system == 'win32'
        name = archive_name(version, platform, 'unsigned')
        asset = directory / 'assets' / name
        copy, = [row for row in copies if row['file'] == name]
        expected = {'build.json', 'runtime-audit.json', 'license-audit.json', name}
        if windows:
            expected.add('msvc-link.json')
        with ZipFile(directory / f'fileforge-runtime-{platform}.zip') as bundle:
            require(sorted(bundle.namelist()) == sorted(expected) and all(
                0 < part.file_size <= (64 if part.filename == name else 8) * 1024**2
                for part in bundle.infolist()), f'{platform}: artifact membership')
            build, native, audit = [json.loads(bundle.read(f)) for f in
                                    ('build.json', 'runtime-audit.json', 'license-audit.json')]
            require(asset.stat().st_size == build['size'] == copy['size_bytes'] == bundle.getinfo(name).file_size
                    and sha(asset.read_bytes()) == sha(bundle.read(name)) == build['sha256'] == copy['sha256'],
                    f'{platform}: archive digest')
            if windows:
                link = json.loads(bundle.read('msvc-link.json'))
                require(link['diagnostic_only'] is True and link['commit'] == commit and link['target'] == target
                        and re.fullmatch('[0-9a-f]{64}', link['map_sha256'])
                        and link['binary_sha256'] == build['binary_sha256']
                        and set(link['archives']) == {'libcmt', 'libucrt', 'libvcruntime'}
                        and all(row['version'] and re.fullmatch('[0-9a-f]{64}', row['sha256'])
                                for row in link['archives'].values()), f'{platform}: MSVC link evidence')
        entry = asset.stem + ('/fileforge.exe' if windows else '/fileforge')
        require(copy['exe_rel_path'] == entry and copy['format'] == build['archive_format'] == asset.suffix[1:]
                and copy['os'] == {'win32': 'windows', 'darwin': 'macos', 'linux': 'linux'}[system]
                and copy['arch'] == {'x64': 'x86_64', 'arm64': 'aarch64'}[arch], f'{platform}: install identity')
        binary = worker(asset, entry, native['binary_size'])
        require(len(binary) == native['binary_size'] and
                sha(binary) == build['binary_sha256'] == native['binary_sha256'] == copy['worker'],
                f'{platform}: binary digest')
        require(build['version'] == version and build['file'] == name and build['platform'] == platform
                and build['workflow_run'] == run and build['commit'] == native['commit'] == commit
                and build['signing'] == 'unsigned' and build['notices_readback'] is True
                and build['runtime'] == ('glibc-2.28-container' if system == 'linux' else 'native')
                and re.fullmatch('[0-9a-f]{64}', build['notices_sha256'])
                and build['target'] == native['target'] == audit['target'] == target
                and build['flavor'] == native['flavor'] == audit['flavor'] == 'full'
                and build['cargo_features'] == audit['cargo_features'] == expected_features(version),
                f'{platform}: build identity')
        require(native['diagnostic_only'] is True and native['distribution_allowed'] is False
                and native['unrecognized_dependency_count'] == native['rpath_count'] == 0
                and native['delay_imports_present'] is False and native['direct_dependencies']
                and native['notice_coverage'] == native['static_object_provenance'] == 'not-established',
                f'{platform}: native review boundary')
        pending = [('common', policy['unresolved_common']), ('native', policy['unresolved_targets'][target])]
        reviews = [dict(scope=scope, issue=issue, tag=tag, flavor='full', source_commit=commit,
                        approved_source_commit=parent[1], approval_record=rule['approval_record'])
                   for scope, issues in pending for issue in issues]
        require(all(rule[scope] == issues for scope, issues in pending)
                and audit['deferred_reviews'] == reviews and audit['project_policy'] == policy['project']
                and audit['blockers'] == [] and audit['distribution_allowed'] is True
                and audit['cargo_lock_sha256'] == sha(lock), f'{platform}: scope or review mismatch')
        require(rust['rust_commit'] == rule['rust_commit'] == native['rust_commit']
                and build['rust_version'] == native['rust_version'] == compiler
                and audit['rustc'].startswith(f'rustc {compiler} (')
                and f"commit-hash: {rust['rust_commit']}" in audit['rustc'].splitlines()
                and audit['rust_upstream_notices'] == rust['notices']
                and 'COPYRIGHT-library.html' in audit['rust_files'], f'{platform}: Rust evidence')
        packages = keyed(audit['packages'])
        for key, row in packages.items():
            require(row == inventory[key] and key in locked and
                    (row['archive_sha256'] == locked[key]['checksum'] if 'archive_sha256' in row
                     else row['source'].endswith('#' + row['commit'])), f'{platform}: source {key}')
        for row in rust['notices'] + [n for p in packages.values() for n in p.get('upstream_notices', [])]:
            key = row['path'], row['sha256']
            if key not in checked:
                require(sha(blob('licenses/' + key[0])) == key[1], f'Changed notice: {key[0]}')
                checked.add(key)
        evidence = packages, audit['rust_files'], build['notices_sha256']
        require(packages and pairs.setdefault(system, evidence) == evidence, f'{system}: notice parity')
        summary[platform] = dict(packages=len(packages), notices=build['notices_sha256'],
                                 binary=build['binary_sha256'], asset=build['sha256'],
                                 deferred=len(reviews), direct_dependencies=len(native['direct_dependencies']))
    return summary


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--run', required=True)
    args = parser.parse_args()
    print(json.dumps(verify(args.directory.resolve(), args.commit, args.run), indent=2))
