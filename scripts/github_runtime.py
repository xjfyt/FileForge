"""Build the unsigned Nexora host archive in a native GitHub runner."""
import hashlib
import json
import os
import platform as host
from pathlib import Path
import shutil
import tempfile
import tomllib

import gitlab_build as native
from package_licenses import collect, feature_args
from release_archive import archive_format, make_archive, prepare_archiver


def main():
    platform = os.environ['FILEFORGE_PLATFORM']
    triple = native.TARGETS[platform]
    commit = os.environ['GITHUB_SHA']
    if native.run('git', 'rev-parse', 'HEAD', capture=True).strip() != commit:
        raise ValueError('checkout does not match the Actions commit')
    version = tomllib.loads((native.ROOT / 'Cargo.toml').read_text('utf-8'))['workspace']['package']['version']
    scope = f'github-runtime-v{version}'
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
    output = native.ROOT / 'dist' / 'runtime'
    output.mkdir(parents=True, exist_ok=False)
    native.run('cargo', 'fetch', '--locked', '--target', triple, timeout=360)
    common = ('--workspace', *feature_args(native.FLAVOR), '--release', '--locked', '--offline',
              '--target', triple)
    with tempfile.TemporaryDirectory(prefix='ff-') as temp:
        work = Path(temp)
        archive_type = archive_format(platform)
        archiver = prepare_archiver(work) if archive_type == '7z' else None
        link = native.build_candidate(common, triple, work)
        binary = build / triple / 'release' / ('fileforge.exe' if platform.startswith('win32-') else 'fileforge')
        native.audit_runtime(binary, triple, commit, output, work)
        with binary.open('rb') as stream:
            binary_hash = hashlib.file_digest(stream, 'sha256').hexdigest()
        if link:
            link.update(commit=commit, binary_sha256=binary_hash)
            (output / 'msvc-link.json').write_text(json.dumps(link, indent=2) + '\n', encoding='utf-8')
        licenses = work / 'licenses'
        blockers = collect(triple, native.FLAVOR, licenses, release_tag=scope, release_commit=commit)
        shutil.copyfile(licenses / 'license-audit.json', output / 'license-audit.json')
        if blockers:
            raise ValueError(f'FileForge runtime distribution blocked: {blockers}')
        name = native.archive_name(version, platform, 'unsigned')
        archive = output / name
        make_archive(archive, binary, native.ROOT / 'README.md', licenses, archiver)
        with archive.open('rb') as stream:
            digest = hashlib.file_digest(stream, 'sha256').hexdigest()
        receipt = dict(version=version, commit=commit, platform=platform, target=triple,
                       workflow_run=os.environ['GITHUB_RUN_ID'], signing='unsigned',
                       **native.build_profile(), runtime=mode, file=name, archive_format=archive_type,
                       sha256=digest, size=archive.stat().st_size, binary_sha256=binary_hash)
        (output / 'build.json').write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()
