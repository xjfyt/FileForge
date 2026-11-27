#!/usr/bin/env python3
"""Build, verify and package one FileForge CLI per GitLab target."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

import package_licenses
import runtime_audit
from gitlab_registry import GitLab

TARGETS = {
    'linux-x64': 'x86_64-unknown-linux-gnu',
    'linux-arm64': 'aarch64-unknown-linux-gnu',
    'darwin-x64': 'x86_64-apple-darwin',
    'darwin-arm64': 'aarch64-apple-darwin',
    'win32-x64': 'x86_64-pc-windows-msvc',
    'win32-arm64': 'aarch64-pc-windows-msvc',
}
ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / 'target/gitlab-ci'
VERSION_TAG = re.compile(r'v?(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}(-(alpha|beta)\.(0|[1-9][0-9]*))?')
FLAVOR = 'full'


def run(*args, capture=False, timeout=None):
    result = subprocess.run(args, cwd=ROOT, text=True, encoding='utf-8',
                            stdout=subprocess.PIPE if capture else None,
                            stderr=subprocess.STDOUT if capture else None,
                            check=True, timeout=timeout)
    return result.stdout if capture else None


def option(name, default, choices):
    value = os.environ.get(name, default)
    if value not in choices:
        raise ValueError(f'invalid {name}')
    return value


def pipeline():
    tag = os.environ['CI_COMMIT_TAG']
    commit = os.environ['CI_COMMIT_SHA']
    if not VERSION_TAG.fullmatch(tag) or not re.fullmatch(r'[0-9a-f]{40}', commit):
        raise ValueError('invalid version tag or commit')
    selected = option('CORE_BUILD_TARGET', 'all', {'all', 'm1', *TARGETS})
    if selected == 'all':
        targets = tuple(TARGETS)
    elif selected == 'm1':
        targets = ('darwin-arm64', 'darwin-x64')
    else:
        targets = (selected,)
    return tag, commit, targets


def signing_mode(target):
    mode = option('CORE_SIGNING', 'signed', ('signed', 'unsigned'))
    windows = option('CORE_WINDOWS_SIGNING', 'inherit', ('inherit', 'unsigned'))
    if target.startswith('linux') or (target.startswith('win32') and windows == 'unsigned'):
        return 'unsigned'
    return mode


def rust(target):
    version = os.environ['FILEFORGE_RUST_VERSION']
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', version):
        raise ValueError('Rust version must be pinned')
    installed = subprocess.run(
        ['rustup', 'target', 'list', '--installed', '--toolchain', version],
        cwd=ROOT, text=True, capture_output=True,
    )
    if installed.returncode != 0 or target not in installed.stdout.splitlines():
        if os.environ.get('FILEFORGE_PREPARED_RUST') == '1':
            raise ValueError(f'prepared runner missing Rust {version} target {target}')
        run('rustup', 'toolchain', 'install', version, '--profile', 'minimal', '--target', target,
            '--no-self-update')
    os.environ['RUSTUP_TOOLCHAIN'] = version


def version_matches(tag, version):
    tagged = tag.removeprefix('v')
    return version in (tagged, tagged.split('-', 1)[0])


def check():
    tag, _, targets = pipeline()
    for target in targets:
        signing_mode(target)
    option('CORE_CREATE_GITLAB_RELEASE', 'true', ('true', 'false'))
    manifest = tomllib.loads((ROOT / 'Cargo.toml').read_text(encoding='utf-8'))
    if not version_matches(tag, manifest['workspace']['package']['version']):
        raise ValueError('version tag must match the Cargo workspace version')
    rust(TARGETS['linux-x64'])
    run(sys.executable, '-B', 'scripts/check_docs.py')
    run(sys.executable, '-B', 'scripts/test_gitlab_build.py')
    run('cargo', 'metadata', '--locked', '--offline', '--no-deps', '--format-version', '1',
        capture=True)


def mac_signer():
    identities = dict(re.findall(r'([A-Fa-f0-9]{40})\s+"(Developer ID Application:[^"]+)"',
                                 run('/usr/bin/security', 'find-identity', '-v', '-p',
                                     'codesigning', capture=True, timeout=30)))
    requested = os.environ.get('FILEFORGE_CODESIGN_IDENTITY')
    matches = [(key, name) for key, name in identities.items()
               if requested is None or requested.upper() == key.upper() or requested == name]
    if len(matches) != 1:
        raise ValueError('the runner needs one selected Developer ID Application identity')
    key, name = matches[0]

    def sign(binary):
        run('/usr/bin/codesign', '--force', '--sign', key, '--options', 'runtime',
            '--timestamp', str(binary), timeout=60)
        run('/usr/bin/codesign', '--verify', '--strict', str(binary), timeout=60)
        details = run('/usr/bin/codesign', '--display', '--verbose=4', str(binary),
                      capture=True, timeout=30)
        if (f'Authority={name}' not in details.splitlines()
                or not re.search(r'^Timestamp=(?!none|not set).+', details, re.M)
                or not re.search(r'^CodeDirectory[^\n]*\bruntime\b', details, re.M)):
            raise ValueError('Developer ID identity, timestamp or hardened runtime check failed')

    with tempfile.TemporaryDirectory(prefix='fileforge-sign-') as temp:
        probe = Path(temp) / 'probe'
        shutil.copy2('/usr/bin/true', probe)
        sign(probe)
    return sign


def windows_signer():
    # Reuse the prepared runner's Windows SDK, with a FileForge-specific identity.
    tool = os.environ.get('FILEFORGE_SIGNTOOL') or shutil.which('signtool.exe')
    if not tool:
        kits = Path(os.environ['ProgramFiles(x86)']) / 'Windows Kits/10/bin'
        tools = sorted(kits.glob('10.*/x64/signtool.exe'), key=lambda path:
                       tuple(map(int, path.parent.parent.name.split('.'))), reverse=True)
        tool = str(tools[0]) if tools else None
    fingerprint = os.environ.get('FILEFORGE_WINDOWS_CERT_SHA1', '').upper()
    if not tool or not re.fullmatch(r'[0-9A-F]{40}', fingerprint):
        raise ValueError('set FILEFORGE_WINDOWS_CERT_SHA1 and install the Windows SDK SignTool')
    timestamp = os.environ.get('FILEFORGE_SIGN_TIMESTAMP_URL', 'http://timestamp.digicert.com')
    store = ['/sm'] if os.environ.get('FILEFORGE_WINDOWS_CERT_STORE') == 'LocalMachine' else []
    powershell = shutil.which('pwsh.exe') or 'powershell.exe'

    def sign(binary):
        run(tool, 'sign', '/fd', 'SHA256', '/tr', timestamp, '/td', 'SHA256',
            *store, '/s', 'My', '/sha1', fingerprint, str(binary), timeout=120)
        run(tool, 'verify', '/pa', '/tw', str(binary), timeout=60)
        # Use environment values so paths never become PowerShell source code.
        os.environ['FILEFORGE_SIGNED_FILE'] = str(binary)
        run(powershell, '-NoProfile', '-NonInteractive', '-Command',
            "$s = Get-AuthenticodeSignature -LiteralPath $env:FILEFORGE_SIGNED_FILE; "
            "if ($s.Status -ne 'Valid' -or -not $s.TimeStamperCertificate -or "
            "$s.SignerCertificate.Thumbprint -ne $env:FILEFORGE_WINDOWS_CERT_SHA1) { exit 1 }",
            timeout=60)

    with tempfile.TemporaryDirectory(prefix='fileforge-sign-') as temp:
        probe = Path(temp) / 'probe.exe'
        shutil.copy2(Path(os.environ['SystemRoot']) / 'System32/whoami.exe', probe)
        sign(probe)
    return sign


def runtime_mode(target):
    machine = platform.machine().lower()
    system = platform.system()
    if target.startswith('linux'):
        expected = 'aarch64' if target.endswith('arm64') else 'x86_64'
        if system == 'Linux' and machine == expected:
            return 'glibc-2.28-container'
    elif target.startswith('darwin') and system == 'Darwin':
        if target.endswith('arm64') and machine == 'arm64':
            return 'native'
        if target.endswith('x64'):
            run('/usr/bin/arch', '-x86_64', '/usr/bin/true')
            return 'rosetta' if run('/usr/sbin/sysctl', '-n', 'hw.optional.arm64',
                                    capture=True).strip() == '1' else 'native'
    elif target.startswith('win32') and system == 'Windows':
        host_arm = os.environ.get('PROCESSOR_ARCHITEW6432', machine).lower() in ('arm64', 'aarch64')
        if target.endswith('arm64'):
            return 'native' if host_arm else 'compile-only'
        if not host_arm:
            return 'native'
    raise ValueError(f'unexpected runner for {target}: {system} {machine}')


def audit_runtime(binary, target, commit, reports, work):
    (work / 'rustc.txt').write_text(run('rustc', '-vV', capture=True), encoding='utf-8')
    if target.endswith('linux-gnu'):
        (work / 'build-container.json').write_text(
            json.dumps([os.environ['FILEFORGE_LINUX_IMAGE'] + '@' + os.environ['FILEFORGE_LINUX_IMAGE_ID']]), encoding='utf-8')
    report = runtime_audit.collect(binary, target, FLAVOR, commit, work)
    if report['format'] == 'elf':
        versions = run('readelf', '--version-info', str(binary), capture=True)
        if (report['build_glibc_version'] != '2.28'
                or tuple(map(int, report['max_glibc_version'].split('.'))) > (2, 28)
                or 'GLIBC_PRIVATE' in versions or report['unrecognized_dependency_count']):
            raise ValueError('ELF glibc 2.28 or library baseline failed')
    if report['format'] == 'macho' and report['deployment_version'] != '12.0.0':
        raise ValueError('Mach-O macOS 12.0 baseline failed')
    if report['format'] == 'pe' and any(re.match(r'^(?:vcruntime|msvcp|concrt)', item)
                                        for item in report['direct_dependencies']):
        raise ValueError('the executable must not require a separately installed MSVC runtime')
    runtime_audit.write_report(report, reports / 'runtime-audit.json')


def archive_name(tag, target, signing):
    return f'fileforge-{tag.removeprefix("v")}-{target}-{signing}.zip'


def make_archive(archive, binary, notices):
    prefix = archive.stem
    files = [(binary, binary.name), (ROOT / 'README.md', 'README.md')]
    files += [(path, 'licenses/' + path.relative_to(notices).as_posix())
              for path in sorted(notices.rglob('*')) if path.is_file()]
    # Fixed ZIP metadata and permissions keep packaging repeatable for identical inputs.
    with ZipFile(archive, 'x', ZIP_DEFLATED) as output:
        for path, name in files:
            entry = ZipInfo(f'{prefix}/{name}')
            entry.create_system = 3
            entry.external_attr = (0o100755 if path == binary else 0o100644) << 16
            output.writestr(entry, path.read_bytes(), compress_type=ZIP_DEFLATED)
    with ZipFile(archive) as output:
        if output.testzip() is not None:
            raise ValueError('ZIP verification failed')


def package():
    tag, commit, selected = pipeline()
    target = os.environ['FILEFORGE_PLATFORM']
    if target not in selected:
        raise ValueError('job target is not selected')
    triple = TARGETS[target]
    mode = runtime_mode(target)
    signing = signing_mode(target)
    sign = None
    if signing == 'signed':
        sign = windows_signer() if target.startswith('win32') else mac_signer()

    reports = OUTPUT / 'reports' / target
    reports.mkdir(parents=True, exist_ok=False)
    os.environ['CARGO_TARGET_DIR'] = str(OUTPUT / 'build')
    if os.environ.get('FILEFORGE_PREPARED_RUST') == '1':
        cargo_home = Path(os.environ['CARGO_HOME']).resolve()
        if cargo_home != OUTPUT / 'cargo':
            raise ValueError('shared runner Cargo directory must be inside the FileForge checkout')
        cargo_home.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / '.gitlab/ci/cargo-config.toml', cargo_home / 'config.toml')
    rust(triple)
    run('cargo', 'fetch', '--locked', '--target', triple, timeout=180)
    common = ('--workspace', *package_licenses.feature_args(FLAVOR),
              '--release', '--locked', '--offline', '--target', triple)
    run('cargo', 'build', *common)
    run('cargo', 'test', *common, *(['--no-run'] if mode == 'compile-only' else []))

    with tempfile.TemporaryDirectory(prefix='fileforge-package-') as temp:
        work = Path(temp)
        name = 'fileforge.exe' if target.startswith('win32') else 'fileforge'
        binary = work / name
        shutil.copy2(OUTPUT / 'build' / triple / 'release' / name, binary)
        if sign:
            sign(binary)
        audit_runtime(binary, triple, commit, reports, work)
        if mode != 'compile-only':
            for script in ('scripts/check_image_release.py', 'scripts/smoke_image_release.py'):
                run(sys.executable, '-B', script, '--binary', str(binary))
            run(sys.executable, '-B', 'tests/corpus/corpus.py', '--binary', str(binary),
                '--timeout', '15', '--report', str(reports / 'corpus.json'))

        notices = work / 'licenses'
        blockers = package_licenses.collect(triple, FLAVOR, notices)
        shutil.copyfile(notices / 'license-audit.json', reports / 'license-audit.json')
        archive = work / archive_name(tag, target, signing)
        make_archive(archive, binary, notices)
        with archive.open('rb') as source:
            digest = hashlib.file_digest(source, 'sha256').hexdigest()
        receipt = dict(tag=tag, commit=commit, platform=target, target=triple, signing=signing,
                       runtime=mode, file=archive.name, sha256=digest, size=archive.stat().st_size,
                       distribution='blocked' if blockers else 'uploaded')
        if blockers:
            print('Binary upload blocked by recorded distribution review')
        else:
            registry = GitLab()
            registry.verify_tag(tag, commit)
            registry.publish(archive, tag, digest)
        (reports / 'build.json').write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
        print(f'{target}: {archive.name} ({receipt["size"]} bytes), {receipt["distribution"]}')


def release():
    tag, commit, targets = pipeline()
    published = []
    for target in targets:
        path = OUTPUT / 'reports' / target / 'build.json'
        if not path.is_file():
            continue
        receipt = json.loads(path.read_text(encoding='utf-8'))
        if receipt['distribution'] == 'uploaded':
            name = archive_name(tag, target, signing_mode(target))
            if (receipt['tag'], receipt['commit'], receipt['platform'], receipt['file']) != (tag, commit, target, name):
                raise ValueError(f'unexpected build receipt for {target}')
            published.append((target, name))
    if published:
        registry = GitLab()
        registry.verify_tag(tag, commit)
        registry.release(tag, commit, targets, published)
    else:
        print('No approved packages were uploaded; GitLab Release skipped')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('task', choices=('check', 'package', 'release'))
    task = cli.parse_args().task
    try:
        {'check': check, 'package': package, 'release': release}[task]()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        sys.exit(str(error))
