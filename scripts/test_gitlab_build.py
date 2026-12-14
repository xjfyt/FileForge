#!/usr/bin/env python3
import hashlib
import io
import json
import os
import shutil
import subprocess
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

import gitlab_build as build
import release_archive
from gitlab_registry import GitLab


class PipelineTests(unittest.TestCase):
    def test_locked_git_seed_accepts_only_bare_repository_data(self):
        repository = 'repo-' + 'a' * 16
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for member in ('HEAD', 'hooks/post-checkout', '../HEAD'):
                source = root / 'cache.zip'
                with ZipFile(source, 'w') as archive:
                    archive.writestr(f'{repository}/{member}', b'fixture')
                destination = root / 'cache'
                if member == 'HEAD':
                    build.ci_git_cache.unpack_seed(source, destination)
                    self.assertEqual((destination / repository / 'HEAD').read_bytes(), b'fixture')
                    self.assertTrue((destination / repository / 'refs').is_dir())
                else:
                    with self.assertRaisesRegex(ValueError, 'Unexpected path'):
                        build.ci_git_cache.unpack_seed(source, root / 'rejected')

    def test_full_distribution_keeps_the_desktop_feature_set(self):
        self.assertEqual(build.package_licenses.feature_args('full'), (
            '--features', 'fileforge-cli/native-webp,fileforge-cli/mcp,fileforge-cli/pptx-render-native',
        ))

    def test_standard_profile_prepares_pinned_rust_only_inside_the_ci_checkout(self):
        profile = build.build_profile()
        self.assertEqual(profile['rust_version'], '1.99.0')
        self.assertEqual(profile['cargo_features'], list(build.package_licenses.FULL_FEATURES))
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'libstd-test.rlib').touch()
            with patch.dict(os.environ, {'FILEFORGE_PREPARED_RUST': '1', 'RUSTUP_HOME': 'shared'}, clear=True), \
                    patch.object(build, 'OUTPUT', root), \
                    patch.object(build, 'pinned_rust_distribution', return_value='https://rsproxy.cn'), \
                    patch.object(build, 'run', side_effect=['1.98.1-x86_64-unknown-linux-gnu', None, str(root)]) as command:
                target = build.TARGETS['linux-x64']
                build.rust(target)
                self.assertEqual(os.environ['RUSTUP_HOME'], str(root / 'rustup'))
                self.assertEqual(os.environ['RUSTUP_TOOLCHAIN'], '1.99.0')
                self.assertEqual(os.environ['RUSTUP_DIST_SERVER'], 'https://rsproxy.cn')
                self.assertIn('--no-self-update', command.call_args_list[1].args)
                self.assertIn('rust-docs', command.call_args_list[1].args)
                self.assertIn(target, command.call_args_list[1].args)
                self.assertEqual(command.call_args_list[1].kwargs['timeout'], 480)

    def test_existing_rust_probe_failure_reaches_checkout_bootstrap(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'libstd-test.rlib').touch()
            failed = subprocess.CalledProcessError(1, ['rustup', 'run', '1.99.0-test', 'rustc'])
            with patch.dict(os.environ, {'FILEFORGE_PREPARED_RUST': '1', 'RUSTUP_HOME': 'shared'}, clear=True), \
                    patch.object(build, 'OUTPUT', root), \
                    patch.object(build, 'pinned_rust_distribution', return_value='https://rsproxy.cn'), \
                    patch.object(build, 'run', side_effect=['1.99.0-test', failed, None, str(root)]) as command:
                build.rust(build.TARGETS['darwin-arm64'])
                self.assertEqual(os.environ['RUSTUP_HOME'], str(root / 'rustup'))
                self.assertEqual(command.call_args_list[2].args[:4], ('rustup', 'toolchain', 'install', '1.99.0'))

    def test_checkout_rust_mirrors_must_match_the_official_channel_digest(self):
        test_bytes = b'Pinned Rust channel'
        wrong = Mock(read=Mock(return_value=b'Changed manifest'))
        good = Mock(read=Mock(return_value=test_bytes))
        import contextlib
        with patch.dict(build.RUST_CHANNEL_SHA256, {'1.99.0': build.hashlib.sha256(test_bytes).hexdigest()}), \
                patch.object(build, 'urlopen', side_effect=map(contextlib.nullcontext, (wrong, good))):
            self.assertEqual(build.pinned_rust_distribution('1.99.0'), 'https://static.rust-lang.org')

    def test_standard_package_requires_native_markdown_json_as_default(self):
        route = dict(backend='native', **{'from': 'md'}, to='json', available=True)
        for backend, routes, succeeds in (('native', [route], True), ('pandoc', [route], False),
                                          ('native', [], False)):
            with self.subTest(backend=backend, routes=routes), patch.object(build, 'run', return_value=json.dumps({
                    'reformat': {'default_backend': backend, 'routes': [], 'optional_routes': routes}})):
                if succeeds:
                    build.audit_conversion_capability(Path('fileforge.exe'))
                else:
                    with self.assertRaisesRegex(ValueError, 'missing native Markdown-to-JSON'):
                        build.audit_conversion_capability(Path('fileforge.exe'))

    def test_local_profile_receipt_has_pinned_features_and_no_publication(self):
        target = 'win32-x64'
        triple = build.TARGETS[target]
        with tempfile.TemporaryDirectory() as temp:
            output = Path(temp) / 'candidate'
            with patch.dict(os.environ, {}, clear=True), \
                    patch.object(build, 'rust') as rust, patch.object(build, 'GitLab') as registry, \
                    patch.object(build, 'run', side_effect=['rustc 1.99.0', None, 'a' * 40, '?? fixture']) as run:
                build.local_candidate(target, output, check_only=True)
            rust.assert_called_once_with(triple)
            self.assertEqual(run.call_args_list[1].args[5], ','.join(build.package_licenses.FULL_FEATURES))
            registry.assert_not_called()
            receipt = json.loads((output / 'build.json').read_text())
            self.assertEqual(receipt['flavor'], 'full')
            self.assertEqual(receipt['rust_version'], '1.99.0')
            self.assertTrue(receipt['source_dirty'])
            self.assertEqual(receipt['distribution'], 'local-only')

    def test_release_rejects_mislabeled_build_receipt(self):
        env = {'CI_COMMIT_TAG': 'v0.0.1', 'CI_COMMIT_SHA': 'a' * 40,
               'CI_COMMIT_REF_PROTECTED': 'true', 'CORE_BUILD_TARGET': 'linux-x64'}
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            entry = root / 'reports/linux-x64/build.json'
            entry.parent.mkdir(parents=True)
            profile = dict(build.build_profile(), rust_version='9.9.9')
            entry.write_text(json.dumps(dict(distribution='uploaded', tag=env['CI_COMMIT_TAG'],
                commit=env['CI_COMMIT_SHA'], platform='linux-x64', **profile,
                archive_format='zip',
                file=build.archive_name(env['CI_COMMIT_TAG'], 'linux-x64', 'unsigned'))),
                encoding='utf-8')
            with patch.dict(os.environ, env, clear=True), patch.object(build, 'OUTPUT', root), \
                    patch.object(build, 'GitLab') as registry:
                with self.assertRaisesRegex(ValueError, 'unexpected build profile'):
                    build.release()
                registry.assert_not_called()

    def test_release_accepts_mixed_current_formats_and_rejects_legacy_windows_zip(self):
        tag = 'v0.0.1'
        commit = 'a' * 40
        env = {'CI_COMMIT_TAG': tag, 'CI_COMMIT_SHA': commit, 'CORE_BUILD_TARGET': 'all'}
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, env, clear=True):
            root = Path(temp)
            windows = 'win32-x64'
            linux = 'linux-x64'
            base = dict(distribution='uploaded', tag=tag, commit=commit, **build.build_profile())
            win_name = build.archive_name(tag, windows, 'signed')
            linux_name = build.archive_name(tag, linux, 'unsigned')
            win_path = root / 'reports' / windows / 'build.json'
            linux_path = root / 'reports' / linux / 'build.json'
            for path in (win_path, linux_path):
                path.parent.mkdir(parents=True)
            linux_path.write_text(json.dumps(dict(base, platform=linux, file=linux_name)), encoding='utf-8')
            win_path.write_text(json.dumps(dict(base, platform=windows, file=win_name,
                                                archive_format='7z')), encoding='utf-8')
            with patch.object(build, 'OUTPUT', root), patch.object(build, 'GitLab') as gitlab:
                build.release()
                gitlab.return_value.release.assert_called_once_with(
                    tag, commit, tuple(build.TARGETS), [(linux, linux_name), (windows, win_name)])

                gitlab.reset_mock()
                win_path.write_text(json.dumps(dict(base, platform=windows,
                                                    file=Path(win_name).with_suffix('.zip').name)),
                                    encoding='utf-8')
                with self.assertRaisesRegex(ValueError, 'unexpected build receipt'):
                    build.release()
                gitlab.assert_not_called()

    def test_blocked_protected_package_keeps_receipt_without_uploading(self):
        tag = 'v0.0.1'
        target = 'linux-x64'
        triple = build.TARGETS[target]
        env = {'CI_COMMIT_TAG': tag, 'CI_COMMIT_SHA': 'a' * 40,
               'CI_COMMIT_REF_PROTECTED': 'true', 'CORE_BUILD_TARGET': target, 'FILEFORGE_PLATFORM': target}

        def license_review(_target, flavor, output, *, release_tag, release_commit):
            self.assertEqual(flavor, 'full')
            self.assertEqual(release_tag, tag)
            self.assertEqual(release_commit, env['CI_COMMIT_SHA'])
            output.mkdir()
            (output / 'license-audit.json').write_text('{"distribution_allowed":false}', encoding='utf-8')
            return ['Original distribution review pending']

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            artifact = root / 'build' / triple / 'release/fileforge'
            artifact.parent.mkdir(parents=True)
            artifact.write_bytes(b'fixture')
            with patch.dict(os.environ, env, clear=True), patch.object(build, 'OUTPUT', root), \
                    patch.object(build, 'GitLab') as registry, patch.object(build, 'run'), \
                    patch.object(build, 'rust'), patch.object(build, 'runtime_mode', return_value='compile-only'), \
                    patch.object(build, 'build_candidate', return_value=None), patch.object(build, 'audit_runtime'), \
                    patch.object(build, 'prepare_archiver') as prepare_archiver, \
                    patch.object(build.package_licenses, 'collect', side_effect=license_review):
                with self.assertRaisesRegex(ValueError, 'blocked by distribution checks'):
                    build.package()
                registry.assert_not_called()
                prepare_archiver.assert_not_called()
            receipt = json.loads((root / 'reports' / target / 'build.json').read_text())
            self.assertEqual(receipt['distribution'], 'blocked')
            self.assertEqual(receipt['rust_version'], '1.99.0')
            self.assertEqual(receipt['flavor'], 'full')
            self.assertEqual(receipt['file'], 'fileforge-0.0.1-linux-x64-unsigned.zip')
            self.assertEqual(receipt['archive_format'], 'zip')

    def test_tags(self):
        for tag in ('v1.2.3', '1.2.3-beta.4', 'v0.0.1-alpha.0'):
            self.assertIsNotNone(build.VERSION_TAG.fullmatch(tag))
        for tag in ('main', '01.2.3', 'v1.2.3.4', 'v1.2.3-ge', 'v1.2.3-beta.04', 'v1.2.3\n'):
            self.assertIsNone(build.VERSION_TAG.fullmatch(tag))

    def test_version_matches_core_release_convention(self):
        self.assertTrue(build.version_matches('v0.0.1-alpha.1', '0.0.1'))
        self.assertTrue(build.version_matches('0.0.1-beta.1', '0.0.1-beta.1'))
        self.assertFalse(build.version_matches('v0.0.2-beta.1', '0.0.1'))

    def test_matrix_selection(self):
        variables = {'CI_COMMIT_TAG': 'v0.0.1', 'CI_COMMIT_SHA': 'a' * 40}
        with patch.dict(os.environ, variables, clear=True):
            self.assertEqual(len(set(build.pipeline()[2])), 6)
            self.assertEqual(set(build.TARGETS.values()), set(build.runtime_audit.TARGETS))
            os.environ['CORE_BUILD_TARGET'] = 'm1'
            self.assertEqual(set(build.pipeline()[2]), {'darwin-arm64', 'darwin-x64'})
            for target in build.TARGETS:
                os.environ['CORE_BUILD_TARGET'] = target
                self.assertEqual(build.pipeline()[2], (target,))
            os.environ['CORE_BUILD_TARGET'] = 'unknown'
            with self.assertRaises(ValueError):
                build.pipeline()

    def test_signing_options(self):
        with patch.dict(os.environ, {'CORE_WINDOWS_SIGNING': 'unsigned'}, clear=True):
            self.assertEqual(build.signing_mode('win32-arm64'), 'unsigned')
            self.assertEqual(build.signing_mode('darwin-x64'), 'signed')
            self.assertEqual(build.signing_mode('linux-arm64'), 'unsigned')
            os.environ['CORE_SIGNING'] = 'unsigned'
            self.assertEqual(build.signing_mode('darwin-x64'), 'unsigned')

    def test_mac_identity_distinguishes_missing_unavailable_and_ambiguous(self):
        one, two = 'A' * 40, 'B' * 40
        name = 'Developer ID Application: Fixture (ABCDEFGHIJ)'
        output = f' 1) {one} "{name}"\n 2) {two} "{name}"\n'
        with self.assertRaisesRegex(ValueError, 'no valid Developer ID'):
            build.select_mac_identity('0 valid identities found', '')
        with self.assertRaisesRegex(ValueError, 'unavailable'):
            build.select_mac_identity(output, 'C' * 40)
        with self.assertRaisesRegex(ValueError, '2 valid Developer ID'):
            build.select_mac_identity(output, name)
        self.assertEqual(build.select_mac_identity(output, two.lower()), (two, name))
        self.assertEqual(build.select_mac_identity(output + f' 3) {one.lower()} "{name}"\n', one),
                         (one, name))

    def test_mac_signer_verifies_a_locally_compiled_probe(self):
        fingerprint = 'A' * 40
        identity = 'Developer ID Application: Fixture (ABCDEFGHIJ)'
        signed = []

        def command(tool, *args, **kwargs):
            if tool == '/usr/bin/security':
                return f'1) {fingerprint} "{identity}"'
            if tool == '/usr/bin/xcrun':
                self.assertEqual(args[:3], ('--sdk', 'macosx', 'clang'))
                self.assertEqual(Path(args[3]).read_text(encoding='utf-8'),
                                 'int main(void) { return 0; }\n')
                Path(args[-1]).write_bytes(b'compiled fixture')
            if tool == '/usr/bin/codesign' and '--force' in args:
                self.assertIn(fingerprint, args)
                self.assertEqual(Path(args[-1]).read_bytes(), b'compiled fixture')
                signed.append(args[-1])
            if tool == '/usr/bin/codesign' and '--display' in args:
                return f'Authority={identity}\nTimestamp=valid\nCodeDirectory flags=0x10000(runtime)\n'

        with patch.dict(os.environ, {'FILEFORGE_CODESIGN_IDENTITY': fingerprint}, clear=True):
            with patch.object(build, 'run', side_effect=command):
                build.mac_signer()
        self.assertEqual(len(signed), 1)
        self.assertFalse(Path(signed[0]).exists())

    def test_windows_signer_verifies_a_locally_compiled_probe(self):
        fingerprint = 'A' * 40
        commands = []
        verification = ('Signing Certificate Chain:\n'
                        f'    SHA1 hash: {"B" * 40}\n'
                        f'        SHA1 hash: {fingerprint}\n'
                        'The signature is timestamped: test fixture\n'
                        f'Timestamp Verified by:\n    SHA1 hash: {"C" * 40}\n')

        def command(tool, *args, **kwargs):
            commands.append((tool, *args))
            if tool == 'cl.exe':
                self.assertEqual(Path(args[-1]).read_text(encoding='utf-8'),
                                 'int main(void) { return 0; }\n')
                output = next(arg[3:] for arg in args if arg.startswith('/Fe'))
                Path(output).write_bytes(b'compiled fixture')
            if tool == 'test-signtool.exe' and args[0] == 'sign':
                self.assertEqual(Path(args[-1]).read_bytes(), b'compiled fixture')
                self.assertIn(fingerprint, args)
            if tool == 'test-signtool.exe' and args[0] == 'verify':
                return verification

        env = {'FILEFORGE_SIGNTOOL': 'test-signtool.exe',
               'FILEFORGE_WINDOWS_CERT_SHA1': fingerprint}
        with patch.dict(os.environ, env, clear=True):
            with patch.object(build, 'run', side_effect=command):
                build.windows_signer()
        self.assertEqual(commands[1][:2], ('test-signtool.exe', 'sign'))
        self.assertEqual(commands[2][:6], ('test-signtool.exe', 'verify', '/pa', '/all', '/tw', '/v'))
        self.assertEqual(len(commands), 3)
        for wrong_signer in ('B' * 40, 'C' * 40):
            with self.assertRaisesRegex(ValueError, 'signer or timestamp'):
                build.verify_windows_signer(verification, wrong_signer)
        with self.assertRaisesRegex(ValueError, 'signer or timestamp'):
            build.verify_windows_signer(verification.split('The signature is timestamped:')[0],
                                        fingerprint)
        with self.assertRaisesRegex(ValueError, 'single embedded'):
            build.verify_windows_signer(verification + verification, fingerprint)

    def test_archiver_download_checks_pinned_bytes_before_use(self):
        data = b'pinned executable'
        expected = hashlib.sha256(data).hexdigest()
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with patch.object(release_archive, 'SEVEN_ZIP_SHA256', expected), \
                    patch.dict(os.environ, {}, clear=True), \
                    patch.object(release_archive, 'urlopen', side_effect=[io.BytesIO(b'wrong'), io.BytesIO(data)]) as download:
                with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                    release_archive.prepare_archiver(root)
                self.assertFalse((root / '7zr.exe').exists())
                self.assertEqual(release_archive.prepare_archiver(root).read_bytes(), data)
                download.assert_called_with(f'{release_archive.SEVEN_ZIP_BASE}/7zr.exe', timeout=45)

    def test_archive_verifies_executable_and_nested_notices(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binary = root / 'fileforge.exe'
            binary.write_bytes(b'example')
            notices = root / 'licenses'
            (notices / 'rust/licenses').mkdir(parents=True)
            (notices / 'rust/licenses/notice.txt').write_bytes(b'license')
            name = build.archive_name('v0.0.1', 'win32-x64', 'unsigned')
            archive = root / name
            readme = root / 'README.md'
            readme.write_bytes(b'example README')
            staging = None
            corrupt_notice = False

            def archiver(args, cwd, **_):
                nonlocal staging
                self.assertEqual(args[0], '7z-test')
                if args[1] == 'a':
                    self.assertIn('-m0=LZMA2:d=16m', args)
                    self.assertIn('-mf=off', args)
                    self.assertEqual(args[-1], archive.stem)
                    staging = cwd / archive.stem
                    self.assertEqual((staging / 'README.md').read_bytes(), b'example README')
                    self.assertEqual((staging / 'licenses/rust/licenses/notice.txt').read_bytes(), b'license')
                else:
                    self.assertEqual(args[1], 'x')
                    destination = Path(next(arg[2:] for arg in args if arg.startswith('-o')))
                    shutil.copytree(staging, destination / staging.name)
                    if corrupt_notice:
                        (destination / staging.name / 'licenses/rust/licenses/notice.txt').write_bytes(b'wrong')

            with patch.object(release_archive.subprocess, 'run', side_effect=archiver) as command:
                build.make_archive(archive, binary, readme, notices, '7z-test')
                self.assertEqual(command.call_count, 2)
                corrupt_notice = True
                with self.assertRaisesRegex(ValueError, 'archive changed licenses'):
                    build.make_archive(archive, binary, readme, notices, '7z-test')

    def test_archive_format_is_7z_only_for_windows(self):
        for target in build.TARGETS:
            expected = '7z' if target in ('win32-x64', 'win32-arm64') else 'zip'
            with self.subTest(target=target):
                self.assertEqual(build.archive_name('v0.0.1', target, 'unsigned'),
                                 f'fileforge-0.0.1-{target}-unsigned.{expected}')

    def test_zip_preserves_legacy_layout_and_executable_mode(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binary = root / 'fileforge'
            binary.write_bytes(b'legacy')
            archive = root / build.archive_name('v0.0.1', 'darwin-x64', 'signed')
            build.make_archive(archive, binary, build.ROOT / 'README.md', root / 'empty-notices')
            with ZipFile(archive) as bundle:
                file = f'{archive.stem}/fileforge'
                self.assertEqual(bundle.read(file), b'legacy')
                self.assertEqual(bundle.getinfo(file).external_attr >> 16, 0o100755)

    def test_msvc_report_requires_linked_objects_and_target_archives(self):
        target = 'aarch64-pc-windows-msvc'
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            msvc = root / 'VS/VC/Tools/MSVC/14.44.35207/lib/arm64'
            sdk = root / 'Windows Kits/10/Lib/10.0.26100.0/ucrt/arm64'
            repro = root / 'link-repro'
            for directory in (msvc, sdk, repro):
                directory.mkdir(parents=True)
            for directory, name in ((msvc, 'libcmt.lib'), (msvc, 'libvcruntime.lib'), (sdk, 'libucrt.lib')):
                (directory / name).write_bytes(name.encode())
                (repro / name).write_bytes(name.encode())
            link_map = root / 'fixture.map'
            with link_map.open('wb') as output:
                unrelated_symbols = b' 0001:00012345 example_symbol 0000000140013345 rust.obj\r\n' * 16384
                for _ in range(80):
                    output.write(unrelated_symbols)
                output.write(b' LIBCMT:startup.obj\r\n libvcruntime:eh.obj\r\n libucrt:stdio.obj\r\n')
            self.assertGreater(link_map.stat().st_size, 64 * 1024 * 1024)
            libraries = [msvc, sdk]
            report = build.msvc_link_report(link_map, repro, target, libraries)
            with link_map.open('rb') as source:
                self.assertEqual(report['map_sha256'], hashlib.file_digest(source, 'sha256').hexdigest())
            self.assertEqual(report['archives']['libucrt'], {
                'version': '10.0.26100.0',
                'sha256': hashlib.sha256(b'libucrt.lib').hexdigest(),
            })
            self.assertNotIn('Windows Kits', str(report))
            with self.assertRaisesRegex(ValueError, 'Expected one installed x64 MSVC archive'):
                build.msvc_link_report(link_map, repro, 'x86_64-pc-windows-msvc', libraries)
            with patch.object(build, 'MSVC_LINK_MAP_LIMIT', 64 * 1024 * 1024):
                with self.assertRaisesRegex(ValueError, 'Invalid MSVC link map size'):
                    build.msvc_link_report(link_map, repro, target, libraries)
            (repro / 'libucrt.lib').write_bytes(b'different archive')
            with self.assertRaisesRegex(ValueError, 'matching linked bytes for libucrt'):
                build.msvc_link_report(link_map, repro, target, libraries)
            link_map.write_bytes(b' libcmt:startup.obj\n')
            with self.assertRaisesRegex(ValueError, 'Missing MSVC link-map evidence'):
                build.msvc_link_report(link_map, repro, target, libraries)

    def test_registry_rejects_conflicting_existing_bytes(self):
        registry = object.__new__(GitLab)
        registry.digest = Mock(return_value='different')
        registry.request = Mock()
        with self.assertRaisesRegex(ValueError, 'immutable'):
            registry.publish(Path('fileforge.7z'), 'v0.0.1', 'expected')
        registry.request.assert_not_called()

    def test_registry_uploads_7z_and_rechecks_digest(self):
        registry = object.__new__(GitLab)
        registry.digest = Mock(side_effect=[None, 'expected'])
        with tempfile.TemporaryDirectory() as temp:
            archive = Path(temp) / 'fileforge.7z'
            archive.write_bytes(b'archive')
            response = Mock(status=201)
            import contextlib
            registry.request = Mock(return_value=contextlib.nullcontext(response))
            registry.publish(archive, 'v0.0.1', 'expected')
            method, path, _, headers = registry.request.call_args.args
            self.assertEqual(method, 'PUT')
            self.assertEqual(path, '/packages/generic/fileforge/0.0.1/fileforge.7z')
            self.assertEqual(headers, {'Content-Length': '7', 'Content-Type': 'application/x-7z-compressed'})
            self.assertEqual(registry.digest.call_count, 2)

    def test_release_keeps_user_notes_and_links(self):
        registry = object.__new__(GitLab)
        registry.base = 'https://gitlab.example/api/v4/projects/1'
        registry.json = Mock(return_value={
            'commit': {'id': 'a' * 40}, 'description': 'Release notes from the maintainer.',
            'assets': {'links': []},
        })
        tag = 'v0.0.1'
        name = build.archive_name(tag, 'linux-x64', 'unsigned')
        registry.release(tag, 'a' * 40, ['linux-x64', 'win32-x64'], [('linux-x64', name)])
        request = registry.json.call_args_list
        self.assertIn(name, request[1].args[2]['url'])
        self.assertIn('Release notes from the maintainer.', request[2].args[2]['description'])
        self.assertIn('win32-x64 — pending', request[2].args[2]['description'])

    def test_release_requires_links_for_current_version_format_and_registry(self):
        registry = object.__new__(GitLab)
        registry.base = 'https://gitlab.example/api/v4/projects/1'
        tag = 'v0.0.1'
        current = build.archive_name(tag, 'linux-x64', 'unsigned')
        self.assertEqual(current, 'fileforge-0.0.1-linux-x64-unsigned.zip')
        older = build.archive_name('v0.0.0', 'win32-x64', 'signed')
        legacy = 'fileforge-0.0.1-win32-x64-unsigned.zip'
        manual = build.archive_name(tag, 'win32-x64', 'signed')
        available = build.archive_name(tag, 'win32-arm64', 'signed')
        registry.json = Mock(return_value={'commit': {'id': 'a' * 40}, 'description': '',
            'assets': {'links': [
                {'name': older, 'url': registry.base + registry.package_path('v0.0.0', older)},
                {'name': legacy, 'url': registry.base + registry.package_path(tag, legacy)},
                {'name': manual, 'url': 'https://gitlab.example/downloaded-by-hand.7z'},
                {'name': available, 'url': registry.base + registry.package_path(tag, available)},
            ]}})
        targets = ['linux-x64', 'win32-x64', 'win32-arm64']
        registry.release(tag, 'a' * 40, targets, [('linux-x64', current)])
        summary = registry.json.call_args_list[-1].args[2]['description']
        self.assertIn('linux-x64 — available', summary)
        self.assertIn('win32-x64 — pending', summary)
        self.assertIn('win32-arm64 — available', summary)
        for request in registry.json.call_args_list:
            self.assertNotEqual(request.args[0], 'DELETE')

    def test_distribution_requires_protected_ref(self):
        with patch.dict(os.environ, {}, clear=True):
            with self.assertRaisesRegex(ValueError, 'protected'):
                GitLab()


if __name__ == '__main__':
    unittest.main()
