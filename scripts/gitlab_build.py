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
from urllib.request import urlopen
from zipfile import ZipFile

import package_licenses
import runtime_audit
import ci_git_cache
from gitlab_registry import GitLab, archive_name
from release_archive import archive_format, make_archive, prepare_archiver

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
RUST_VERSION = tomllib.loads((ROOT / 'rust-toolchain.toml').read_text(encoding='utf-8'))['toolchain']['channel']
RUST_CHANNEL_SHA256 = {
    '1.99.0': 'ce6dddc886364f8d786514771212cebe9b731ba82d6b859951c6b0ccc516b6a2',
}
RUST_DISTRIBUTIONS = ('https://rsproxy.cn', 'https://static.rust-lang.org')


def run(*args, capture=False, timeout=None, errors=None):
    result = subprocess.run(args, cwd=ROOT, text=True, encoding='utf-8',
                            errors=errors,
                            stdout=subprocess.PIPE if capture else None,
                            stderr=subprocess.STDOUT if capture else None,
                            check=True, timeout=timeout)
    return result.stdout if capture else None


def option(name, default, choices):
    value = os.environ.get(name, default)
    if value not in choices:
        raise ValueError(f'invalid {name}')
    return value


def build_profile():
    return dict(flavor=FLAVOR, rust_version=RUST_VERSION,
                cargo_features=list(package_licenses.FLAVOR_FEATURES[FLAVOR]))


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


def pinned_rust_distribution(version):
    expected = RUST_CHANNEL_SHA256.get(version)
    if not expected:
        raise ValueError(f'Missing pinned channel manifest for Rust {version}')
    for server in RUST_DISTRIBUTIONS:
        try:
            with urlopen(f'{server}/dist/channel-rust-{version}.toml', timeout=20) as response:
                channel = response.read(2 * 1024 * 1024 + 1)
            if hashlib.sha256(channel).hexdigest() == expected:
                return server
            print(f'Rust channel checksum mismatch at {server}.', flush=True)
        except OSError:
            print(f'Rust channel is unavailable at {server}.', flush=True)
    raise ValueError(f'No reachable Rust {version} distribution matches the pinned channel')


def rust(target):
    version = RUST_VERSION
    ci_checkout = os.environ.get('FILEFORGE_PREPARED_RUST') == '1'
    toolchains = run('rustup', 'toolchain', 'list', '--quiet', capture=True, timeout=25).splitlines()
    selected = next((name for name in toolchains if name.startswith(f'{version}-')), None)
    if selected:
        try:
            compiler = ('rustup', 'run', selected, 'rustc')
            libdir = Path(run(*compiler, '--print', 'target-libdir', '--target', target,
                              capture=True, timeout=25).strip())
            docs = Path(run(*compiler, '--print', 'sysroot', capture=True, timeout=25).strip())
            has_notices = (docs / 'share/doc/rust/COPYRIGHT-library.html').is_file()
            if any(libdir.glob('libstd-*.rlib')) and (not ci_checkout or has_notices):
                os.environ['RUSTUP_TOOLCHAIN'] = selected
                return
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            print(f'Existing Rust {version} could not be queried for {target}.', flush=True)
    extra = ()
    if ci_checkout:
        os.environ['RUSTUP_HOME'] = str(OUTPUT / 'rustup')
        server = pinned_rust_distribution(version)
        os.environ['RUSTUP_DIST_SERVER'] = server
        print(f'Preparing pinned Rust {version} with {target} and rust-docs in FileForge checkout.',
              flush=True)
        print(f'Rust channel digest verified at {server}.', flush=True)
        extra = ('--component', 'rust-docs')
    run('rustup', 'toolchain', 'install', version, '--profile', 'minimal', '--target', target,
        *extra, '--no-self-update', timeout=480)
    os.environ['RUSTUP_TOOLCHAIN'] = version
    libdir = Path(run('rustc', '--print', 'target-libdir', '--target', target,
                      capture=True, timeout=25).strip())
    if not libdir.is_dir() or not any(libdir.glob('libstd-*.rlib')):
        raise ValueError(f'FileForge Rust {version} target {target} lacks its standard library')


def version_matches(tag, version):
    tagged = tag.removeprefix('v')
    return version in (tagged, tagged.split('-', 1)[0])


def preflight_target():
    return TARGETS['darwin-arm64' if sys.platform == 'darwin' else 'linux-x64']


def check():
    tag, commit, targets = pipeline()
    for target in targets:
        signing_mode(target)
    option('CORE_CREATE_GITLAB_RELEASE', 'true', ('true', 'false'))
    manifest = tomllib.loads((ROOT / 'Cargo.toml').read_text(encoding='utf-8'))
    if not version_matches(tag, manifest['workspace']['package']['version']):
        raise ValueError('version tag must match the Cargo workspace version')
    if '-' not in tag:
        GitLab().verify_tag(tag, commit)
    rust(preflight_target())
    run(sys.executable, '-B', 'scripts/check_docs.py')
    run(sys.executable, '-B', 'scripts/test_gitlab_build.py')
    run(sys.executable, '-B', 'scripts/test_package_licenses.py')
    run(sys.executable, '-B', 'scripts/test_runtime_audit.py')
    run('cargo', 'metadata', *package_licenses.feature_args(FLAVOR),
        '--locked', '--offline', '--no-deps', '--format-version', '1',
        capture=True)


def prepare_cargo_home():
    cargo_home = Path(os.environ['CARGO_HOME']).resolve()
    if cargo_home != OUTPUT / 'cargo':
        raise ValueError('shared runner Cargo directory must be inside the FileForge checkout')
    cargo_home.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / '.gitlab/ci/cargo-config.toml', cargo_home / 'config.toml')
    return cargo_home


def prepare_sources():
    if ci_git_cache.pull_seed(ROOT, OUTPUT / 'git-cache'):
        return
    cargo_home = prepare_cargo_home()
    rust(preflight_target())
    os.environ['CARGO_NET_GIT_FETCH_WITH_CLI'] = 'true'
    run('cargo', 'fetch', '--locked', timeout=420)
    ci_git_cache.prepare(ROOT / 'Cargo.lock', cargo_home, OUTPUT / 'git-cache')


def select_mac_identity(output, requested):
    identities = {key.upper(): name for key, name in re.findall(
        r'([A-Fa-f0-9]{40})\s+"(Developer ID Application:[^"]+)"', output)}
    if not identities:
        raise ValueError('the runner account has no valid Developer ID Application identity')
    matches = [(key, name) for key, name in identities.items()
               if not requested or requested.upper() == key or requested == name]
    if requested and not matches:
        raise ValueError('the configured macOS signing identity is unavailable to the runner account')
    if len(matches) != 1:
        raise ValueError(f'{len(matches)} valid Developer ID Application identities match; '
                         'set FILEFORGE_CODESIGN_IDENTITY to one certificate SHA-1')
    return matches[0]


def mac_signer():
    output = run('/usr/bin/security', 'find-identity', '-v', '-p', 'codesigning',
                 capture=True, timeout=30)
    requested = (os.environ.get('FILEFORGE_CODESIGN_IDENTITY')
                 or os.environ.get('MIWORK_CODESIGN_IDENTITY') or '').strip()
    key, name = select_mac_identity(output, requested)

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
        source = probe.with_suffix('.c')
        source.write_text('int main(void) { return 0; }\n', encoding='utf-8')
        run('/usr/bin/xcrun', '--sdk', 'macosx', 'clang', str(source),
            '-o', str(probe), timeout=30)
        sign(probe)
        print('Developer ID signature, timestamp and hardened runtime probe verified', flush=True)
    return sign


def verify_windows_signer(report, fingerprint):
    if report.count('Signing Certificate Chain:') != 1:
        raise ValueError('Expected a single embedded Authenticode signature')
    _, _, chain = report.partition('Signing Certificate Chain:')
    certificates, timestamp, _ = chain.partition('The signature is timestamped:')
    hashes = re.findall(r'(?im)^[ \t]*SHA1 hash:[ \t]*([a-f0-9]{40})[ \t]*$', certificates)
    if not timestamp or not hashes or hashes[-1].upper() != fingerprint:
        raise ValueError('Embedded Authenticode signer or timestamp did not match the release policy')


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
    def sign(binary):
        run(tool, 'sign', '/fd', 'SHA256', '/tr', timestamp, '/td', 'SHA256',
            *store, '/s', 'My', '/sha1', fingerprint, str(binary), timeout=120)
        try:
            report = run(tool, 'verify', '/pa', '/all', '/tw', '/v', str(binary),
                         capture=True, timeout=60, errors='replace')
        except subprocess.CalledProcessError as error:
            for line in (error.output or '').splitlines():
                if line.startswith(('SignTool Error:', 'SignTool Warning:')):
                    print(line, file=sys.stderr)
            raise
        verify_windows_signer(report, fingerprint)
        print('Authenticode embedded signature, timestamp and signer verified', flush=True)

    with tempfile.TemporaryDirectory(prefix='fileforge-sign-') as temp:
        probe = Path(temp) / 'probe.exe'
        source = probe.with_suffix('.c')
        source.write_text('int main(void) { return 0; }\n', encoding='utf-8')
        run('cl.exe', '/nologo', '/O1', '/MT', f'/Fo{probe.with_suffix(".obj")}',
            f'/Fe{probe}', str(source), timeout=30)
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
    report = runtime_audit.collect(binary, target, FLAVOR, commit, work,
                                   check_windows_baseline=True)
    if report['rust_version'] != RUST_VERSION:
        raise ValueError('Unexpected Rust compiler version for FileForge')
    if report['format'] == 'elf':
        versions = run('readelf', '--version-info', str(binary), capture=True)
        if (report['build_glibc_version'] != '2.28'
                or tuple(map(int, report['max_glibc_version'].split('.'))) > (2, 28)
                or 'GLIBC_PRIVATE' in versions or report['unrecognized_dependency_count']):
            raise ValueError('ELF glibc 2.28 or library baseline failed')
    if report['format'] == 'macho' and (report['deployment_version'] != '12.0.0'
                                        or report['unrecognized_dependency_count'] or report['rpath_count']):
        # Report only aggregate facts. Unknown load paths may include a developer's home directory.
        fields = ('deployment_version', 'unrecognized_dependency_count', 'rpath_count')
        facts = ', '.join(f'{key}={report[key]}' for key in fields)
        raise ValueError(f'Mach-O macOS 12.0 or system-only library baseline failed ({facts})')
    if report['format'] == 'pe':
        if (report['unrecognized_dependency_count'] or report['delay_imports_present']
                or any(re.match(r'^(?:vcruntime|msvcp|concrt)', item)
                       for item in report['direct_dependencies'])):
            raise ValueError('PE must use Windows system libraries and a static MSVC runtime')
    runtime_audit.write_report(report, reports / 'runtime-audit.json')


MSVC_STATIC_CRT = {'libcmt', 'libvcruntime', 'libucrt'}
MSVC_LINK_MAP_LIMIT = 256 * 1024 * 1024
MSVC_MAP_LINE_LIMIT = 1024 * 1024
MSVC_MAP_OBJECT = re.compile(rb'(?i)\b(libcmt|libvcruntime|libucrt):[^\r\n ]+')


def msvc_link_report(link_map, repro, target, library_dirs):
    if not link_map.is_file():
        raise ValueError('Missing MSVC link map')
    map_digest = hashlib.sha256()
    linked_archives = set()
    with link_map.open('rb') as source:
        map_size = os.fstat(source.fileno()).st_size
        if not 0 < map_size <= MSVC_LINK_MAP_LIMIT:
            raise ValueError(f'Invalid MSVC link map size: {map_size} bytes (limit {MSVC_LINK_MAP_LIMIT})')
        seen = 0
        while line := source.readline(MSVC_MAP_LINE_LIMIT + 1):
            if len(line) > MSVC_MAP_LINE_LIMIT:
                raise ValueError('MSVC link map line exceeds the diagnostic input limit')
            seen += len(line)
            if seen > map_size:
                raise ValueError('MSVC link map size changed while reading')
            map_digest.update(line)
            if linked_archives != MSVC_STATIC_CRT and b'lib' in line.lower():
                linked_archives.update(match[1].decode('ascii').lower()
                                       for match in MSVC_MAP_OBJECT.finditer(line))
        if seen != map_size or os.fstat(source.fileno()).st_size != map_size:
            raise ValueError('MSVC link map size changed while reading')
    if linked_archives != MSVC_STATIC_CRT:
        raise ValueError('Missing MSVC link-map evidence for the static CRT')
    architecture = 'arm64' if target == 'aarch64-pc-windows-msvc' else 'x64'
    archives = {}
    for name in sorted(MSVC_STATIC_CRT):
        copied = repro / f'{name}.lib'
        if not copied.is_file():
            raise ValueError(f'MSVC link reproduction did not capture {name}')
        with copied.open('rb') as source:
            digest = hashlib.file_digest(source, 'sha256').hexdigest()
        expected = (rf'(?i)\\lib\\(\d+\.\d+\.\d+\.\d+)\\ucrt\\{architecture}\\libucrt\.lib$'
                    if name == 'libucrt' else
                    rf'(?i)\\MSVC\\(\d+\.\d+\.\d+)\\lib\\{architecture}\\{name}\.lib$')
        matches = {}
        for directory in library_dirs:
            path = directory / copied.name
            version = re.search(expected, str(path).replace('/', '\\'))
            if version and path.is_file():
                with path.open('rb') as source:
                    if hashlib.file_digest(source, 'sha256').hexdigest() == digest:
                        matches[path.resolve()] = version[1]
        if len(matches) != 1:
            raise ValueError(f'Expected one installed {architecture} MSVC archive matching linked bytes for {name}')
        archives[name] = {'version': next(iter(matches.values())), 'sha256': digest}
    return dict(schema=1, diagnostic_only=True, target=target,
                map_sha256=map_digest.hexdigest(), archives=archives)


def build_candidate(common, triple, work):
    if not triple.endswith('windows-msvc'):
        run('cargo', 'build', *common)
        return None
    link_map = work / 'fileforge.map'
    library_dirs = [Path(path) for path in os.environ.get('LIB', '').split(';') if path]
    if not library_dirs:
        raise ValueError('The Visual Studio developer environment must supply MSVC library directories')
    repro = work / 'link-repro'
    repro.mkdir()
    features = common[1:]  # Use the same feature/target/profile flags as the workspace build.
    print(f'Building {triple} and collecting linker evidence', flush=True)
    try:
        # Successful linker stdout is not guaranteed to be forwarded by rustc.
        run('cargo', 'rustc', '-p', 'fileforge-cli', '--bin', 'fileforge', *features,
            '--', '-C', f'link-arg=/MAP:{link_map}', '-C', f'link-arg=/LINKREPRO:{repro}', capture=True)
    except subprocess.CalledProcessError as error:
        diagnostics = [line for line in (error.output or '').splitlines()
                       if line.startswith(('error', '   Compiling'))][-8:]
        for line in diagnostics:
            print(line, file=sys.stderr)
        raise
    result = msvc_link_report(link_map, repro, triple, library_dirs)
    print(f'Collected {len(result["archives"])} matching static CRT archives for {triple}', flush=True)
    return result


def audit_conversion_capability(binary):
    """Check the full host candidate, independently of installed worker compatibility."""
    capabilities = json.loads(run(str(binary), 'capabilities', '--json', capture=True, timeout=10))
    reformat = capabilities['reformat']
    routes = [*reformat['routes'], *reformat['optional_routes']]
    md_json = any(route.get('backend') == 'native' and route.get('from') == 'md' and route.get('to') == 'json'
                  and route.get('available', True) is True for route in routes)
    if reformat.get('default_backend') != 'native' or not md_json:
        raise ValueError('FileForge package is missing native Markdown-to-JSON capability')
    rendering = capabilities['rendering']
    pdf = rendering['native_pdf']
    if pdf.get('available') is not True or pdf.get('backend') != 'hayro':
        raise ValueError('FileForge package is missing native PDF rendering')
    for field, flag in (('pdf_box_units_flag', '--pdf-box-units'),
                        ('max_source_pages_flag', '--max-source-pages')):
        if pdf.get(field) != flag:
            raise ValueError(f'FileForge host package is missing the PDF OCR option {flag}')
    deck = next((route for route in rendering['native_office']
                 if route.get('available') is True and route.get('name') == 'deckcraft-native'
                 and route.get('original_slide_flag') == '--original-slides'), None)
    if deck is None:
        raise ValueError('FileForge package is missing native PPTX rendering')
    fonts = deck.get('font_check')
    if (not isinstance(fonts, dict) or fonts.get('scope') != 'selected_slide_text_and_tables'
            or fonts.get('max_missing_families') != 16 or fonts.get('max_family_chars') != 100
            or fonts.get('glyph_coverage_checked') is not False):
        raise ValueError('FileForge host package is missing bounded PPTX font diagnostics')
    matches = [route for route in rendering['native_office'] if route.get('name') == 'wordcraft-native']
    word = matches[0] if len(matches) == 1 else {}
    if (word.get('available') is not True or word.get('feature') != 'word-render-native'
            or word.get('external_processes') is not False or word.get('required_flag') != '--trusted-input'
            or not isinstance(word.get('from'), list) or not all(f in word['from'] for f in ('doc', 'docx'))
            or not isinstance(word.get('to'), list) or not all(f in word['to'] for f in ('pdf', 'png', 'jpg'))):
        raise ValueError('FileForge host package is missing native Word rendering (wordcraft-native)')
    document = capabilities.get('document')
    body = document.get('docx_body') if isinstance(document, dict) else None
    if (not isinstance(body, dict) or body.get('flag') != '--docx-body'
            or body.get('includes_source_sha256') is not True
            or body.get('expected_source_sha256_flag') != '--expect-sha256'):
        raise ValueError('FileForge host package is missing source-bound DOCX body extraction')
    view = body.get('revision_view')
    if (not isinstance(view, dict) or view.get('flag') != '--revision-view'
            or not isinstance(view.get('values'), list)
            or not all(name in view['values'] for name in ('accepted', 'rejected'))
            or view.get('default') is not False
            or view.get('result_field') != 'revision_view' or view.get('writes_source') is not False
            or view.get('unsupported_revisions') != 'fail_entire_extraction'):
        raise ValueError('FileForge host package is missing read-only DOCX revision views')


def smoke_word_pdf(binary):
    """Exercise a single blank paragraph without depending on a named font or external Office."""
    with tempfile.TemporaryDirectory(prefix='ff-word-') as tmp:
        root = Path(tmp).resolve()
        source = root / 'smoke.docx'
        with ZipFile(source, 'w') as doc:
            doc.writestr('[Content_Types].xml',
                         '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
                         '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
                         '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-'
                         'officedocument.wordprocessingml.document.main+xml"/></Types>')
            doc.writestr('_rels/.rels',
                         '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                         '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/'
                         'relationships/officeDocument" Target="word/document.xml"/></Relationships>')
            doc.writestr('word/document.xml',
                         '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                         '<w:body><w:p/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>')
        digest = package_licenses.sha(source.read_bytes())
        report = json.loads(run(str(binary), '--json', '--root', str(root), 'render', source.name,
                                '--backend', 'wordcraft-native', '--trusted-input', '--to', 'pdf',
                                '--expect-sha256', digest, '--output-dir', str(root), capture=True, timeout=60))
        job = Path(report['output_dir']).resolve()
        if (job.parent != root or report['status'] != 'success' or report['engine'] != 'wordcraft-native'
                or report['input']['sha256'] != digest or package_licenses.sha(source.read_bytes()) != digest
                or report['output_format'] != 'pdf' or report['page_count'] != 1 or len(report['outputs']) != 1
                or json.loads((job / 'manifest.json').read_bytes()) != report):
            raise ValueError('Unexpected Word PDF render receipt or manifest')
        artifact = report['outputs'][0]
        pdf = job / 'document.pdf'
        if (Path(artifact['path']) != pdf or pdf.is_symlink() or pdf.stat().st_size != artifact['size_bytes']
                or package_licenses.sha(pdf.read_bytes()) != artifact['sha256']):
            raise ValueError('Unexpected Word PDF artifact')
        info = json.loads(run(str(binary), '--json', '--root', str(job), 'document-info', pdf.name,
                              '--sha256', capture=True, timeout=15))
        pagination = info['document_info']['pagination']
        if (info['status'] != 'success' or info['input']['sha256'] != artifact['sha256']
                or info['document_info']['format'] != 'pdf' or pagination['basis'] != 'verified_page_tree'
                or pagination['count'] != 1):
            raise ValueError('Unexpected Word PDF page tree or digest')


def audit_host_candidate(binary):
    audit_conversion_capability(binary)
    smoke_word_pdf(binary)


def prepare_runtime_notices(triple, work, reports, release_tag, commit):
    directory = work / 'licenses'
    blockers = package_licenses.collect(triple, FLAVOR, directory, release_tag=release_tag,
                                        release_commit=commit if release_tag else None)
    shutil.copyfile(directory / 'license-audit.json', reports / 'license-audit.json')
    audit = json.loads((reports / 'license-audit.json').read_text(encoding='utf-8'))
    if not blockers and (audit.get('distribution_allowed') is not True or audit.get('blockers') != []
                         or audit.get('target') != triple or audit.get('flavor') != FLAVOR
                         or audit.get('cargo_features') != build_profile()['cargo_features']
                         or audit.get('cargo_lock_sha256') != package_licenses.sha((ROOT / 'Cargo.lock').read_bytes())):
        raise ValueError('Runtime audit does not match package inputs')
    bundle = work / 'runtime-notices.txt'
    bundle.write_bytes(package_licenses.runtime_notices(directory))
    os.environ['FILEFORGE_NOTICES'] = str(bundle.resolve())
    return blockers, bundle


def verify_runtime_notices(binary, bundle, mode):
    expected = package_licenses.sha(bundle.read_bytes())
    if mode != 'compile-only':
        # Binary I/O keeps CRLF and Unicode bytes exactly as the collector saw them.
        actual = subprocess.check_output([str(binary), '--licenses'], cwd=ROOT, timeout=30)
        if package_licenses.sha(actual) != expected:
            raise ValueError('Embedded FileForge notices changed')
    return dict(notices_sha256=expected, notices_readback=mode != 'compile-only')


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
    # Release notices cover committed Cargo sources. Do not implicitly embed
    # an optional font checkout from the shared runner's environment.
    os.environ.pop('CRAFT_FONTS_DIR', None)
    os.environ.pop('CRAFT_FONTS_REQUIRED', None)
    if os.environ.get('FILEFORGE_PREPARED_RUST') == '1':
        cache = OUTPUT / 'git-cache'
        cargo_home = prepare_cargo_home()
        if not cache.is_dir():
            try:
                ci_git_cache.pull_seed(ROOT, cache)
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
                print('GitLab could not provide the locked seed; Cargo will fetch upstream.', flush=True)
        ci_git_cache.restore(cache, cargo_home)
    rust(triple)
    run('cargo', 'fetch', '--locked', '--target', triple, timeout=180)
    common = ('--workspace', *package_licenses.feature_args(FLAVOR),
              '--release', '--locked', '--offline', '--target', triple)

    with tempfile.TemporaryDirectory(prefix='fileforge-package-') as temp:
        work = Path(temp)
        file_format = archive_format(target)
        archiver = prepare_archiver(work) if file_format == '7z' else None
        release_tag = tag if os.environ.get('CI_COMMIT_REF_PROTECTED') == 'true' else None
        blockers, bundle = prepare_runtime_notices(triple, work, reports, release_tag, commit)
        link_report = build_candidate(common, triple, work)
        name = 'fileforge.exe' if target.startswith('win32') else 'fileforge'
        binary = work / name
        shutil.copy2(OUTPUT / 'build' / triple / 'release' / name, binary)
        run('cargo', 'test', *common, *(['--no-run'] if mode == 'compile-only' else []))
        if sign:
            sign(binary)
        audit_runtime(binary, triple, commit, reports, work)
        if link_report:
            with binary.open('rb') as source:
                link_report['binary_sha256'] = hashlib.file_digest(source, 'sha256').hexdigest()
            link_report['commit'] = commit
            (reports / 'msvc-link.json').write_text(json.dumps(link_report, indent=2) + '\n',
                                                     encoding='utf-8')
        if mode != 'compile-only':
            audit_host_candidate(binary)
            for script in ('scripts/check_image_release.py', 'scripts/smoke_image_release.py'):
                run(sys.executable, '-B', script, '--binary', str(binary))
            run(sys.executable, '-B', 'tests/corpus/corpus.py', '--binary', str(binary),
                '--timeout', '15', '--report', str(reports / 'corpus.json'))

        evidence = verify_runtime_notices(binary, bundle, mode)
        archive = work / archive_name(tag, target, signing)
        make_archive(archive, binary, archiver)
        with archive.open('rb') as source:
            digest = hashlib.file_digest(source, 'sha256').hexdigest()
        receipt = dict(tag=tag, commit=commit, platform=target, target=triple, signing=signing,
                       **build_profile(), **evidence,
                       runtime=mode, file=archive.name, archive_format=file_format,
                       sha256=digest, size=archive.stat().st_size,
                       distribution='blocked' if blockers else 'pending-upload')
        receipt_path = reports / 'build.json'
        receipt_path.write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
        if blockers:
            if '-' not in tag:
                raise ValueError('Release archive blocked by distribution checks; see license-audit.json')
            print('Binary upload blocked by recorded distribution review')
        else:
            registry = GitLab()
            registry.verify_tag(tag, commit)
            registry.publish(archive, tag, digest)
            receipt['distribution'] = 'uploaded'
            receipt_path.write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
        print(f'{target}: {archive.name} ({receipt["size"]} bytes), {receipt["distribution"]}')


def release():
    tag, commit, targets = pipeline()
    profile = build_profile()
    published = []
    for target in targets:
        path = OUTPUT / 'reports' / target / 'build.json'
        if not path.is_file():
            continue
        receipt = json.loads(path.read_text(encoding='utf-8'))
        if receipt['distribution'] == 'uploaded':
            name = archive_name(tag, target, signing_mode(target))
            if (receipt['tag'], receipt['commit'], receipt['platform'], receipt['file'],
                    receipt.get('archive_format', 'zip')) != (tag, commit, target, name, archive_format(target)):
                raise ValueError(f'unexpected build receipt for {target}')
            if any(receipt.get(key) != value for key, value in profile.items()):
                raise ValueError(f'unexpected build profile in receipt for {target}')
            published.append((target, name))
    if published:
        registry = GitLab()
        registry.verify_tag(tag, commit)
        registry.release(tag, commit, targets, published)
    else:
        print('No approved packages were uploaded; GitLab Release skipped')


def local_candidate(target, output, check_only, target_dir=None):
    triple = TARGETS[target]
    rust(triple)
    compiler = run('rustc', '-vV', capture=True)
    output.mkdir(parents=True, exist_ok=False)
    build_root = target_dir if target_dir is not None else OUTPUT / 'local'
    command = 'check' if check_only else 'build'
    run('cargo', command, '--package', 'fileforge-cli', *package_licenses.feature_args(FLAVOR),
        '--release', '--locked', '--offline', '--target', triple, '--target-dir', str(build_root))
    receipt = dict(**build_profile(), platform=target, target=triple,
                   commit=run('git', 'rev-parse', 'HEAD', capture=True).strip(),
                   source_dirty=bool(run('git', 'status', '--porcelain', capture=True).strip()),
                   cargo_lock_sha256=package_licenses.sha((ROOT / 'Cargo.lock').read_bytes()),
                   rustc=compiler, distribution='local-only', runtime='compile-only')
    if not check_only:
        name = 'fileforge.exe' if target.startswith('win32') else 'fileforge'
        binary = output / name
        shutil.copy2(build_root / triple / 'release' / name, binary)
        with binary.open('rb') as source:
            receipt.update(file=name, size=binary.stat().st_size,
                           sha256=hashlib.file_digest(source, 'sha256').hexdigest())
        if f'host: {triple}' in compiler.splitlines():
            audit_host_candidate(binary)
            receipt['runtime'] = 'native-capability-smoke'
    (output / 'build.json').write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
    print(f'FileForge {target} {command}: {output / "build.json"}')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('task', choices=('check', 'prepare', 'package', 'release', 'profile', 'candidate'))
    cli.add_argument('--target', choices=TARGETS)
    cli.add_argument('--output', type=Path)
    cli.add_argument('--check-only', action='store_true')
    cli.add_argument('--target-dir', type=Path, help='reuse an existing local Cargo target directory')
    args = cli.parse_args()
    if args.task == 'candidate' and (not args.target or not args.output):
        cli.error('candidate requires --target and --output')
    if args.task != 'candidate' and (args.target or args.output or args.check_only or args.target_dir):
        cli.error('candidate options are only accepted for candidate')
    try:
        if args.task == 'profile':
            print(json.dumps(dict(**build_profile(), targets=TARGETS), indent=2))
        elif args.task == 'candidate':
            target_dir = args.target_dir.resolve() if args.target_dir else None
            local_candidate(args.target, args.output.resolve(), args.check_only, target_dir)
        else:
            {'check': check, 'prepare': prepare_sources, 'package': package, 'release': release}[args.task]()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        sys.exit(str(error))
