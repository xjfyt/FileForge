"""Validate the host on a native runner or explicitly package it after review."""
import hashlib
import json
import os
import platform as host
from pathlib import Path
import tempfile
import tomllib

import gitlab_build as native
from package_licenses import feature_args
from release_archive import archive_format, make_archive, prepare_archiver


def main():
    operation = native.option('FILEFORGE_HOST_OPERATION', 'validate', ('validate', 'package'))
    package = operation == 'package'
    platform = os.environ['FILEFORGE_PLATFORM']
    triple = native.TARGETS[platform]
    commit = os.environ['GITHUB_SHA']
    if native.run('git', 'rev-parse', 'HEAD', capture=True).strip() != commit:
        raise ValueError('checkout does not match the Actions commit')
    version = tomllib.loads((native.ROOT / 'Cargo.toml').read_text('utf-8'))['workspace']['package']['version']
    scope = f'github-runtime-v{version}' if package else None
    # The macos-15-intel runner does not expose hw.optional.arm64.
    # Verify the host and interpreter independently of the Apple Silicon probe.
    if platform == 'darwin-x64':
        if (host.system() != 'Darwin' or host.machine() != 'x86_64'
                or os.environ['RUNNER_ARCH'] != 'X64'
                or native.run('/usr/sbin/sysctl', '-n', 'machdep.cpu.vendor', capture=True).strip() != 'GenuineIntel'):
            raise ValueError('expected a native Intel macOS runner')
        mode = 'native'
    else:
        mode = native.runtime_mode(platform)
    if mode not in ('native', 'glibc-2.28-container'):
        raise ValueError('host archive requires a native runner')
    os.environ.pop('CRAFT_FONTS_DIR', None)
    os.environ.pop('CRAFT_FONTS_REQUIRED', None)
    build = native.OUTPUT / 'build'
    os.environ['CARGO_TARGET_DIR'] = str(build)
    native.run('cargo', 'fetch', '--locked', '--target', triple, timeout=360)
    common = ('--workspace', *feature_args(native.FLAVOR), '--release', '--locked', '--offline',
              '--target', triple)
    with tempfile.TemporaryDirectory(prefix='ff-') as temp:
        work = Path(temp)
        output = native.ROOT / 'dist' / 'runtime' if package else work / 'reports'
        output.mkdir(parents=True, exist_ok=False)
        blockers, bundle = native.prepare_runtime_notices(triple, work, output, scope, commit)
        if package and blockers:
            raise ValueError(f'FileForge runtime distribution blocked: {blockers}')
        if not package:
            missing = sum(issue.startswith('Missing source license inventory:') for issue in blockers)
            print(f'Validation only. Distribution disabled. Review blockers: {len(blockers)} '
                  f'(missing source inventories: {missing}).', flush=True)
        link = native.build_candidate(common, triple, work)
        binary = build / triple / 'release' / ('fileforge.exe' if platform.startswith('win32-') else 'fileforge')
        native.audit_runtime(binary, triple, commit, output, work)
        native.audit_host_candidate(binary)
        evidence = native.verify_runtime_notices(binary, bundle, mode)
        with binary.open('rb') as stream:
            binary_hash = hashlib.file_digest(stream, 'sha256').hexdigest()
        if not package:
            print(json.dumps(dict(operation=operation, distribution='disabled', blockers=len(blockers),
                                  commit=commit, target=triple, runtime=mode, binary_sha256=binary_hash,
                                  word_pdf_smoke=True, **native.build_profile(), **evidence)))
            return
        archive_type = archive_format(platform)
        archiver = prepare_archiver(work) if archive_type == '7z' else None
        if link:
            link.update(commit=commit, binary_sha256=binary_hash)
            (output / 'msvc-link.json').write_text(json.dumps(link, indent=2) + '\n', encoding='utf-8')
        name = native.archive_name(version, platform, 'unsigned')
        archive = output / name
        make_archive(archive, binary, archiver)
        with archive.open('rb') as stream:
            digest = hashlib.file_digest(stream, 'sha256').hexdigest()
        receipt = dict(version=version, commit=commit, platform=platform, target=triple,
                       workflow_run=os.environ['GITHUB_RUN_ID'], signing='unsigned',
                       **native.build_profile(), **evidence, runtime=mode, file=name, archive_format=archive_type,
                       sha256=digest, size=archive.stat().st_size, binary_sha256=binary_hash)
        (output / 'build.json').write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()
