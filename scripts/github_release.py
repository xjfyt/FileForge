#!/usr/bin/env python3
"""Authorize a GitHub tag build and collect one attempt's checked archives."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import tarfile
import tomllib
from zipfile import ZipFile


REPO = 'xjfyt/FileForge'
TAG = re.compile(r'v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-(alpha|beta|rc)\.(0|[1-9][0-9]*))?')
TARGETS = (
    'x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu',
    'x86_64-apple-darwin', 'aarch64-apple-darwin',
    'x86_64-pc-windows-msvc', 'aarch64-pc-windows-msvc',
)
FLAVORS = {'default': 'fileforge', 'mcp': 'fileforge-mcp'}


def release_requested(env, version):
    if env['GITHUB_EVENT_NAME'] != 'push' or env['GITHUB_REF_TYPE'] != 'tag' or env['GITHUB_REPOSITORY'] != REPO:
        return False
    tag = env['GITHUB_REF_NAME']
    match = TAG.fullmatch(tag)
    if match is None:
        return False
    if '.'.join(match.groups()[:3]) != version:
        raise ValueError(f'{tag} does not match workspace version {version}')
    return True


def digest(path):
    with path.open('rb') as source:
        return hashlib.file_digest(source, 'sha256').hexdigest()


def read_evidence(archive, root, required):
    if archive.suffix == '.zip':
        with ZipFile(archive) as package:
            members = package.namelist()
            if any(member.is_dir() or (member.external_attr >> 16) & 0o170000 == 0o120000 for member in package.infolist()):
                raise ValueError(f'Unexpected directory or link in {archive.name}')
            check_members(archive.name, root, members, required)
            return read_records(package.open, root, required[0])

    with tarfile.open(archive, 'r:gz') as package:
        entries = package.getmembers()
        if any(not (entry.isfile() or entry.isdir()) for entry in entries):
            raise ValueError(f'Unexpected archive member in {archive.name}')
        check_members(archive.name, root, [entry.name for entry in entries], required)
        return read_records(package.extractfile, root, required[0])


def check_members(name, root, members, required):
    if (len(members) != len(set(members))
            or any(PurePosixPath(member).parts[:1] != (root,) or '..' in PurePosixPath(member).parts
                   or '\\' in member or ':' in member for member in members)
            or not {f'{root}/{path}' for path in required}.issubset(members)):
        raise ValueError(f'Invalid archive contents: {name}')


def read_records(opener, root, binary):
    records = []
    for file in ('build-info.json', 'licenses/license-audit.json'):
        with opener(f'{root}/{file}') as source:
            data = source.read(2_000_001)
        if len(data) > 2_000_000:
            raise ValueError(f'Oversized build or license receipt: {file}')
        records.append(json.loads(data))
    with opener(f'{root}/{binary}') as source:
        binary_sha = hashlib.file_digest(source, 'sha256').hexdigest()
    with opener(f'{root}/SHA256SUMS') as source:
        if source.read(256) != f'{binary_sha}  {binary}\n'.encode():
            raise ValueError('Packaged executable checksum mismatch')
    return records


def assemble(downloads, output, env):
    identity = dict(commit=env['FILEFORGE_SOURCE_COMMIT'], tag=env['GITHUB_REF_NAME'],
                    run_id=env['GITHUB_RUN_ID'], run_attempt=env['GITHUB_RUN_ATTEMPT'])
    expected = {}
    for flavor, prefix in FLAVORS.items():
        for target in TARGETS:
            root = f'{prefix}-{target}'
            windows = target.endswith('windows-msvc')
            extension = '.zip' if windows else '.tar.gz'
            binary = 'fileforge.exe' if windows else 'fileforge'
            artifact = f"fileforge-candidate-{identity['run_id']}-{identity['run_attempt']}-{root}"
            expected[(artifact, root + extension)] = (flavor, target, root, binary)

    files = {(file.parent.name, file.name): file for file in downloads.glob('*/*') if file.is_file()}
    if files.keys() != expected.keys():
        raise ValueError('Current attempt did not provide exactly one archive for every target and flavor')
    output.mkdir()
    assets = []
    for key, (flavor, target, root, binary) in expected.items():
        source = files[key]
        info, audit = read_evidence(source, root, (binary, 'SHA256SUMS', 'build-info.json',
                                                   'licenses/FILEFORGE-LICENSE.txt', 'licenses/license-audit.json'))
        metadata = dict(identity, target=target, artifact_flavor=flavor)
        if any(info.get(k) != v for k, v in metadata.items()) or audit.get('target') != target or audit.get('flavor') != flavor:
            raise ValueError(f'Archive provenance mismatch: {source.name}')
        if (audit.get('distribution_allowed') is not True or audit.get('blockers') or audit.get('deferred_reviews')
                or info.get('cargo_lock_sha256') != digest(Path('Cargo.lock'))
                or audit.get('cargo_lock_sha256') != info.get('cargo_lock_sha256')):
            raise ValueError(f'Archive does not have GitHub distribution clearance: {source.name}')
        path = output / source.name
        shutil.copyfile(source, path)
        assets.append(dict(name=path.name, target=target, flavor=flavor, size=path.stat().st_size, sha256=digest(path)))

    manifest = output / 'release-manifest.json'
    manifest.write_text(json.dumps(dict(identity, assets=assets), indent=2) + '\n', encoding='utf-8')
    checksums = [(item['sha256'], item['name']) for item in assets] + [(digest(manifest), manifest.name)]
    (output / 'SHA256SUMS').write_text(''.join(f'{sha}  {name}\n' for sha, name in checksums), encoding='utf-8')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('plan')
    gather = commands.add_parser('assemble')
    gather.add_argument('downloads', type=Path)
    gather.add_argument('output', type=Path)
    args = parser.parse_args()
    version = tomllib.loads(Path('Cargo.toml').read_text(encoding='utf-8'))['workspace']['package']['version']
    publish = release_requested(os.environ, version)
    if args.command == 'plan':
        with Path(os.environ['GITHUB_OUTPUT']).open('a', encoding='utf-8') as output:
            output.write(f'publish={str(publish).lower()}\n')
    elif publish:
        assemble(args.downloads, args.output, os.environ)
    else:
        raise SystemExit('Only a version-matched tag push can assemble release assets')


if __name__ == '__main__':
    main()
