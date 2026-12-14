#!/usr/bin/env python3
"""Offline notice-candidate search, not a completeness or distribution approval."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import tarfile
import tomllib

MAX_TEXT_BYTES = 8 * 1024 * 1024
NAMED = re.compile(r'(^|/)(?:licen[cs]e|notice|copying|copyright|authors)(?:[._-]|$)', re.I)
MARKER = re.compile(r'copyright|permission is hereby granted|redistribution and use|all rights reserved|derived from|copied from|port(?:ed)? (?:of|from)|SPDX-License-Identifier|licensed under', re.I)


def archive_sha256(archive):
    digest = hashlib.sha256()
    with archive.open('rb') as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def select_archive(registry_cache, package, checksum):
    # Cargo may cache identical bytes through crates.io and its sparse mirror.
    pattern = f"*/{package['name']}-{package['version']}.crate"
    for archive in sorted(registry_cache.glob(pattern)):
        if archive_sha256(archive) == checksum:
            return archive
    raise ValueError(f"No checksum-matching cached archive: {package['name']} {package['version']}")


def scan_archive(package, archive, lock_checksum):
    """Read original tar members without extraction or executing package code."""
    if archive_sha256(archive) != lock_checksum or lock_checksum != package['archive_sha256']:
        raise ValueError('archive/lock/inventory checksum mismatch')
    prefix = f"{package['name']}-{package['version']}/"
    result = {'name': package['name'], 'version': package['version'],
              'archive_sha256': lock_checksum, 'regular_files': 0,
              'scanned_text_files': 0, 'unlisted_named': [], 'hits': [], 'skipped': []}
    required = set(package['files']) | set(package.get('inline_notices', {}))
    seen = set()
    with tarfile.open(archive, 'r|*') as bundle:
        for member in bundle:
            if not member.name.startswith(prefix):
                raise ValueError('unexpected archive prefix')
            relative = member.name[len(prefix):]
            if not relative and member.isdir():
                continue
            if not relative or relative.startswith('/') or '..' in PurePosixPath(relative).parts or '\\' in relative:
                raise ValueError('unsafe archive member')
            if relative in seen:
                raise ValueError('duplicate archive member')
            seen.add(relative)
            if not member.isfile():
                if relative in required:
                    raise ValueError('required notice/source is not regular')
                result['skipped'].append({'path': relative, 'reason': 'non_regular'})
                continue
            result['regular_files'] += 1
            if NAMED.search(relative) and relative not in package['files']:
                result['unlisted_named'].append(relative)
            if member.size > MAX_TEXT_BYTES:
                if relative in required:
                    raise ValueError('required notice/source exceeds text limit')
                result['skipped'].append({'path': relative, 'reason': 'size'})
                continue
            source = bundle.extractfile(member)
            if source is None:
                raise ValueError('unreadable regular member')
            with source:
                raw = source.read(MAX_TEXT_BYTES + 1)
            if len(raw) != member.size:
                raise ValueError('member size mismatch')
            file_hash = hashlib.sha256(raw).hexdigest()
            if relative in package['files'] and file_hash != package['files'][relative]:
                raise ValueError('notice checksum mismatch')
            inline = package.get('inline_notices', {}).get(relative)
            if inline and file_hash != inline['sha256']:
                raise ValueError('inline source checksum mismatch')
            try:
                lines = [line.decode('utf-8') for line in raw.splitlines()]
            except UnicodeError:
                if relative in required:
                    raise ValueError('required notice/source is not UTF-8')
                result['skipped'].append({'path': relative, 'reason': 'non_utf8'})
                continue
            if inline:
                start, end = inline['lines']
                if not 1 <= start <= end <= len(lines):
                    raise ValueError('invalid inline range')
            result['scanned_text_files'] += 1
            if relative in package['files']:
                continue
            for number, line in enumerate(lines, 1):
                if MARKER.search(line):
                    result['hits'].append({'path': relative, 'line': number,
                                          'text': line[:500],
                                          'covered_by_inline': bool(inline and start <= number <= end)})
    if not required <= seen:
        raise ValueError('listed notice/source missing from archive')
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--registry-cache', type=Path, required=True)
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    inventory = json.loads((args.root / 'licenses/cargo-inventory.json').read_text())['packages']
    lock = tomllib.loads((args.root / 'Cargo.lock').read_text())['package']
    checksums = {(p['name'], p['version'], p.get('source')): p['checksum'] for p in lock if 'checksum' in p}
    results = []
    git_sources = set()
    for package in inventory:
        if package['source'].startswith('git+'):
            git_sources.add(package['source'])
            continue
        checksum = checksums[(package['name'], package['version'], package['source'])]
        archive = select_archive(args.registry_cache, package, checksum)
        results.append(scan_archive(package, archive, checksum))
    print(json.dumps({'schema': 1, 'candidate_scan_only': True,
                      'distribution_approval': False, 'text_limit_bytes': MAX_TEXT_BYTES,
                      'git_sources_outside_registry_scan': sorted(git_sources),
                      'packages': results}, indent=2))


if __name__ == '__main__':
    main()
