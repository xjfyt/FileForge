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

import github_runtime
import gitlab_build as build
import release_archive
import verify_host_evidence
from gitlab_registry import GitLab


class PipelineTests(unittest.TestCase):
    def test_mach_o_uses_exact_deployment_no_unknowns_and_no_search_paths(self):
        target = 'aarch64-apple-darwin'
        system = '/System/Library/Frameworks/CoreText.framework/Versions/A/CoreText'
        good = dict(format='macho', rust_version=build.RUST_VERSION, deployment_version='12.0.0',
                    direct_dependencies=[system], unrecognized_dependency_count=0, rpath_count=0)
        with tempfile.TemporaryDirectory() as tmp, patch.object(build, 'run', return_value='rustc'), \
                patch.object(build.runtime_audit, 'collect') as collect, \
                patch.object(build.runtime_audit, 'write_report') as write:
            root = Path(tmp)
            collect.return_value = good
            build.audit_runtime(root / 'fileforge', target, 'a' * 40, root, root)
            write.assert_called_once()
            for key, value in [('deployment_version', '13.0.0'), ('unrecognized_dependency_count', 1),
                               ('rpath_count', 1)]:
                with self.subTest(key=key):
                    collect.return_value = {**good, key: value}
                    with self.assertRaises(ValueError) as caught:
                        build.audit_runtime(root / 'fileforge', target, 'a' * 40, root, root)
                    self.assertIn(f'{key}={value}', str(caught.exception))
                    self.assertNotIn(str(root), str(caught.exception))
            write.assert_called_once()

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
            '--features', 'fileforge-cli/native-webp,fileforge-cli/mcp,fileforge-cli/pptx-render-native,'
                          'fileforge-cli/word-render-native,fileforge-cli/runtime-notices',
        ))
        self.assertEqual(build.package_licenses.feature_args('default'), ())
        self.assertEqual(build.package_licenses.feature_args('mcp'), ('--features', 'fileforge-cli/mcp'))
        self.assertEqual(verify_host_evidence.expected_features('0.0.4'), [
            'fileforge-cli/native-webp', 'fileforge-cli/mcp', 'fileforge-cli/pptx-render-native',
            'fileforge-cli/runtime-notices'])
        self.assertEqual(verify_host_evidence.expected_features('0.0.5'), build.build_profile()['cargo_features'])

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

    @staticmethod
    def host_capabilities():
        route = dict(backend='native', **{'from': 'md'}, to='json', available=True)
        fonts = dict(scope='selected_slide_text_and_tables', max_missing_families=16,
                     max_family_chars=100, glyph_coverage_checked=False)
        view = dict(flag='--revision-view', values=['accepted', 'rejected'], default=False,
                    result_field='revision_view', writes_source=False, unsupported_revisions='fail_entire_extraction')
        word = dict(available=True, name='wordcraft-native', feature='word-render-native',
                    external_processes=False, required_flag='--trusted-input',
                    **{'from': ['doc', 'docx'], 'to': ['png', 'jpg', 'pdf']})
        render = dict(native_pdf=dict(available=True, backend='hayro', pdf_box_units_flag='--pdf-box-units',
                                      max_source_pages_flag='--max-source-pages'),
                      native_office=[dict(available=True, name='deckcraft-native',
                                          original_slide_flag='--original-slides', font_check=fonts), word])
        body = dict(flag='--docx-body', includes_source_sha256=True,
                    expected_source_sha256_flag='--expect-sha256', revision_view=view)
        return dict(document=dict(docx_body=body),
                    rendering=render, reformat=dict(default_backend='native', routes=[], optional_routes=[route]))

    def test_host_candidate_requires_native_markdown_json_as_default(self):
        capabilities = self.host_capabilities()
        route = capabilities['reformat']['optional_routes'][0]
        for backend, routes, succeeds in (('native', [route], True), ('pandoc', [route], False),
                                          ('native', [], False)):
            with self.subTest(backend=backend, routes=routes), patch.object(build, 'run', return_value=json.dumps({
                    **capabilities,
                    'reformat': {'default_backend': backend, 'routes': [], 'optional_routes': routes}})):
                if succeeds:
                    build.audit_conversion_capability(Path('fileforge.exe'))
                else:
                    with self.assertRaisesRegex(ValueError, 'missing native Markdown-to-JSON'):
                        build.audit_conversion_capability(Path('fileforge.exe'))
        for field, missing, issue in (('native_office', [], 'PPTX'), ('native_pdf', {}, 'PDF')):
            with self.subTest(field=field), patch.object(build, 'run', return_value=json.dumps({
                    **capabilities, 'rendering': {**capabilities['rendering'], field: missing}})):
                with self.assertRaisesRegex(ValueError, f'missing native {issue}'):
                    build.audit_conversion_capability(Path('fileforge.exe'))

    def test_host_candidate_requires_native_word_rendering(self):
        for field, value in [
                ('missing', None), ('duplicate', None), ('name', 'wordcraft'), ('available', False),
                ('available', 1), ('feature', 'pptx-render-native'), ('external_processes', True),
                ('external_processes', None), ('required_flag', '--other'), ('from', ['doc']),
                ('from', ['docx']), ('from', 'doc,docx'), ('to', ['png', 'jpg']),
                ('to', ['pdf']), ('to', 'png,jpg,pdf'), ('to', None)]:
            capabilities = self.host_capabilities()
            office = capabilities['rendering']['native_office']
            word = office[-1]
            if field == 'missing':
                capabilities['rendering']['backends'] = [office.pop()]
            elif field == 'duplicate':
                office.append(word.copy())
            elif value is None:
                del word[field]
            else:
                word[field] = value
            with self.subTest(field=field, value=value), patch.object(build, 'run', return_value=json.dumps(capabilities)):
                with self.assertRaisesRegex(ValueError, 'native Word'):
                    build.audit_conversion_capability(Path('fileforge.exe'))

    def test_host_candidate_word_pdf_checks_original_manifest_artifact_and_page_tree(self):
        def render(*args, **kwargs):
            root = Path(args[args.index('--root') + 1])
            digest = hashlib.sha256(b'%PDF-fixture').hexdigest()
            if 'document-info' in args:
                self.assertIn('--sha256', args)
                self.assertEqual(root / args[args.index('document-info') + 1], root / 'document.pdf')
                pagination = dict(count=2 if fault == 'pages' else 1,
                                  basis='estimate' if fault == 'estimate' else 'verified_page_tree')
                return json.dumps(dict(status='success', input=dict(sha256=digest),
                                       document_info=dict(format='pdf', pagination=pagination)))
            self.assertEqual(args[args.index('--backend') + 1], 'wordcraft-native')
            self.assertEqual(args[args.index('--to') + 1], 'pdf')
            self.assertIn('--trusted-input', args)
            source = root / args[args.index('render') + 1]
            with ZipFile(source) as doc:
                self.assertIn('word/document.xml', doc.namelist())
            original = hashlib.sha256(source.read_bytes()).hexdigest()
            self.assertEqual(args[args.index('--expect-sha256') + 1], original)
            job = root / 'rendered'
            job.mkdir()
            pdf = job / 'document.pdf'
            pdf.write_bytes(b'%PDF-changed' if fault == 'artifact' else b'%PDF-fixture')
            if fault == 'source':
                source.write_bytes(b'changed')
            result = dict(status='success', input=dict(sha256=original), engine='wordcraft-native',
                          output_format='pdf', output_dir=str(job), page_count=1,
                          outputs=[dict(path=str(pdf), size_bytes=pdf.stat().st_size, sha256=digest)])
            (job / 'manifest.json').write_text(json.dumps({} if fault == 'manifest' else result))
            return json.dumps(result)

        for fault in ('source', 'manifest', 'artifact', 'pages', 'estimate', None):
            with self.subTest(fault=fault), patch.object(build, 'run', side_effect=render) as command:
                if fault:
                    with self.assertRaisesRegex(ValueError, 'Word PDF'):
                        build.smoke_word_pdf(Path('fileforge.exe'))
                else:
                    build.smoke_word_pdf(Path('fileforge.exe'))
                    self.assertEqual(command.call_count, 2)

    def test_host_candidate_requires_font_evidence_and_read_only_docx_views(self):
        for scope, field, value in [
                ('PPTX', 'font_check', None), ('PPTX', 'scope', 'all_slides'),
                ('PPTX', 'glyph_coverage_checked', True), ('PPTX', 'max_missing_families', 17),
                ('PPTX', 'max_family_chars', 101), ('DOCX', 'revision_view', None),
                ('DOCX', 'values', ['accepted']), ('DOCX', 'default', True),
                ('DOCX', 'writes_source', True), ('DOCX', 'result_field', 'unknown'),
                ('DOCX', 'unsupported_revisions', 'ignore'), ('DOCX', 'flag', '--legacy'),
                ('DOCX', 'includes_source_sha256', False), ('DOCX', 'expected_source_sha256_flag', None)]:
            capabilities = self.host_capabilities()
            if scope == 'PPTX':
                parent, key = capabilities['rendering']['native_office'][0], 'font_check'
            else:
                parent, key = capabilities['document']['docx_body'], 'revision_view'
            if field == key:
                del parent[key]
            elif field in ('includes_source_sha256', 'expected_source_sha256_flag'):
                parent[field] = value
            else:
                parent[key][field] = value
            with self.subTest(scope=scope, field=field), patch.object(build, 'run', return_value=json.dumps(capabilities)):
                with self.assertRaisesRegex(ValueError, scope):
                    build.audit_conversion_capability(Path('fileforge.exe'))

    def test_host_candidate_requires_exact_ocr_flags(self):
        route = dict(backend='native', **{'from': 'md'}, to='json')
        pdf = dict(available=True, backend='hayro', pdf_box_units_flag='--pdf-box-units',
                   max_source_pages_flag='--max-source-pages')
        for key in ('pdf_box_units_flag', 'max_source_pages_flag'):
            for value in (None, '--other-flag'):
                reported = pdf.copy()
                if value is None:
                    del reported[key]
                else:
                    reported[key] = value
                capabilities = {
                    'reformat': {'default_backend': 'native', 'routes': [route], 'optional_routes': []},
                    'rendering': {'native_pdf': reported, 'native_office': [
                        dict(available=True, name='deckcraft-native', original_slide_flag='--original-slides')]},
                }
                with self.subTest(key=key, value=value), \
                        patch.object(build, 'run', return_value=json.dumps(capabilities)):
                    with self.assertRaisesRegex(ValueError, pdf[key]):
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

    def write_notices(self, output):
        for name in ('FILEFORGE-LICENSE.txt', 'THIRD-PARTY-NOTICES.txt', 'rust/COPYRIGHT-library.html',
                     'rust/licenses/license.txt', 'rust/upstream/original.txt'):
            path = output / name
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_bytes(name.encode() + b'\r\n\xe4\xb8\xad\r\n')
        (output / 'license-audit.json').write_text('{"distribution_allowed":false}', encoding='utf-8')

    def test_notices_preserve_original_bytes_and_omit_audit(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.write_notices(root)
            data = build.package_licenses.runtime_notices(root)
            self.assertIn(b'Independent JPEG Group.', data)
            self.assertNotIn(b'distribution_allowed', data)
            for path in root.rglob('*'):
                if path.is_file() and path.suffix != '.json':
                    self.assertIn(path.read_bytes(), data)
            (root / 'rust/upstream/original.txt').unlink()
            with self.assertRaisesRegex(ValueError, 'Incomplete'):
                build.package_licenses.runtime_notices(root)

    def test_runtime_notices_reject_changed_executable_output(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(subprocess, 'check_output') as read:
            bundle = Path(temp) / 'bundle'
            bundle.write_bytes(b'original\r\n')
            binary = Path('fileforge.exe')
            self.assertFalse(build.verify_runtime_notices(binary, bundle, 'compile-only')['notices_readback'])
            read.assert_not_called()
            read.return_value = bundle.read_bytes()
            self.assertTrue(build.verify_runtime_notices(binary, bundle, 'native')['notices_readback'])
            self.assertEqual(read.call_args.args[0], [str(binary), '--licenses'])
            read.return_value = b'original\n'
            with self.assertRaisesRegex(ValueError, 'notices changed'):
                build.verify_runtime_notices(binary, bundle, 'glibc-2.28-container')

    def test_host_candidate_unknown_operation_fails_before_build(self):
        with patch.dict(os.environ, {'FILEFORGE_HOST_OPERATION': 'other'}, clear=True), patch.object(build, 'run') as run:
            with self.assertRaisesRegex(ValueError, 'FILEFORGE_HOST_OPERATION'):
                github_runtime.main()
            run.assert_not_called()

    def test_host_candidate_validation_never_packages_even_if_review_clears(self):
        env = dict(FILEFORGE_PLATFORM='win32-x64', GITHUB_SHA='b' * 40, GITHUB_RUN_ID='123')
        triple = build.TARGETS[env['FILEFORGE_PLATFORM']]
        for operation, blockers in (({}, ['Missing source license inventory: fixture']),
                                    ({'FILEFORGE_HOST_OPERATION': 'validate'}, [])):
            with self.subTest(operation=operation), tempfile.TemporaryDirectory() as temp, \
                    patch.dict(os.environ, env | operation, clear=True):
                root = Path(temp)
                (root / 'Cargo.toml').write_text('[workspace.package]\nversion = "0.0.5"\n')
                binary = root / 'build' / triple / 'release/fileforge.exe'
                binary.parent.mkdir(parents=True)
                binary.write_bytes(b'host fixture')
                with patch.object(build, 'ROOT', root), patch.object(build, 'OUTPUT', root), \
                        patch.object(build, 'run', return_value=env['GITHUB_SHA']) as run, \
                        patch.object(build, 'runtime_mode', return_value='native'), \
                        patch.object(build, 'prepare_runtime_notices', return_value=(blockers, root / 'bundle')) as collect, \
                        patch.object(build, 'build_candidate') as compile_step, patch.object(build, 'audit_runtime') as audit, \
                        patch.object(build, 'audit_conversion_capability') as capabilities, \
                        patch.object(build, 'smoke_word_pdf') as smoke, \
                        patch.object(build, 'verify_runtime_notices', return_value={'notices_readback': True}) as read, \
                        patch.object(github_runtime, 'prepare_archiver') as archiver, \
                        patch.object(github_runtime, 'make_archive') as archive:
                    github_runtime.main()
                run.assert_any_call('cargo', 'fetch', '--locked', '--target', triple, timeout=360)
                self.assertIsNone(collect.call_args.args[3])
                self.assertEqual(compile_step.call_args.args[0], (
                    '--workspace', *build.package_licenses.feature_args('full'), '--release', '--locked',
                    '--offline', '--target', triple))
                audit.assert_called_once()
                capabilities.assert_called_once_with(binary)
                smoke.assert_called_once_with(binary)
                read.assert_called_once_with(binary, root / 'bundle', 'native')
                archiver.assert_not_called()
                archive.assert_not_called()
                self.assertFalse((root / 'dist').exists())

    def test_host_archive_requires_prepared_and_readable_notices(self):
        env = dict(FILEFORGE_PLATFORM='linux-x64', GITHUB_SHA='b' * 40, GITHUB_RUN_ID='123',
                   FILEFORGE_HOST_OPERATION='package')
        for state in ('blocked', 'stale-audit', 'mismatch', 'ok'):
            with self.subTest(state=state), tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, env):
                root = Path(temp)
                (root / 'Cargo.toml').write_text('[workspace.package]\nversion = "1.2.3"\n')
                (root / 'Cargo.lock').write_bytes(b'lock fixture')

                def collect(_triple, _flavor, directory, **kwargs):
                    self.assertEqual(kwargs['release_tag'], 'github-runtime-v1.2.3')
                    self.write_notices(directory)
                    if state not in ('blocked', 'stale-audit'):
                        audit = dict(distribution_allowed=True, blockers=[], target=_triple, flavor=_flavor,
                                     cargo_features=build.build_profile()['cargo_features'],
                                     cargo_lock_sha256=hashlib.sha256(b'lock fixture').hexdigest())
                        (directory / 'license-audit.json').write_text(json.dumps(audit), encoding='utf-8')
                    return ['blocked'] if state == 'blocked' else []

                def compile_worker(common, triple, work):
                    self.assertIn('fileforge-cli/runtime-notices', common[2])
                    self.assertIn('fileforge-cli/word-render-native', common[2])
                    self.assertTrue(Path(os.environ['FILEFORGE_NOTICES']).is_file())
                    binary = root / 'build' / triple / 'release/fileforge'
                    binary.parent.mkdir(parents=True)
                    binary.write_bytes(b'host fixture')

                def readback(*_args, **_kwargs):
                    return (b'incomplete' if state == 'mismatch'
                            else Path(os.environ['FILEFORGE_NOTICES']).read_bytes())

                output = root / 'dist/runtime'
                with patch.object(build, 'ROOT', root), patch.object(build, 'OUTPUT', root), \
                        patch.object(build, 'run', return_value=env['GITHUB_SHA']), \
                        patch.object(build, 'runtime_mode', return_value='glibc-2.28-container'), \
                        patch.object(build.package_licenses, 'collect', side_effect=collect), \
                        patch.object(build, 'build_candidate', side_effect=compile_worker) as compile_step, \
                        patch.object(build, 'audit_runtime'), patch.object(build, 'audit_host_candidate'), \
                        patch.object(subprocess, 'check_output', side_effect=readback):
                    if state != 'ok':
                        with self.assertRaisesRegex(ValueError, 'blocked|notices changed|audit does not match'):
                            github_runtime.main()
                        if state in ('blocked', 'stale-audit'):
                            compile_step.assert_not_called()
                        self.assertFalse(list(output.glob('*.zip')))
                        continue
                    github_runtime.main()
                self.assertTrue((output / 'license-audit.json').is_file())
                receipt = json.loads((output / 'build.json').read_text())
                self.assertTrue(receipt['notices_readback'])
                package = output / receipt['file']
                with ZipFile(package) as archive:
                    self.assertEqual(archive.namelist(), [f'{package.stem}/fileforge'])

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
            self.write_notices(output)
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

    def test_archive_verifies_only_one_executable_and_rejects_corruption(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binary = root / 'fileforge.exe'
            binary.write_bytes(b'example')
            name = build.archive_name('v0.0.1', 'win32-x64', 'unsigned')
            archive = root / name
            staging = None
            corrupt_binary = False

            def archiver(args, cwd, **_):
                nonlocal staging
                self.assertEqual(args[0], '7z-test')
                if args[1] == 'a':
                    self.assertIn('-mx=7', args)
                    self.assertIn('-m0=LZMA2:d=16m', args)
                    self.assertIn('-mf=off', args)
                    self.assertEqual(args[-1], archive.stem)
                    staging = cwd / archive.stem
                    self.assertEqual(list(staging.iterdir()), [staging / 'fileforge.exe'])
                else:
                    self.assertEqual(args[1], 'x')
                    destination = Path(next(arg[2:] for arg in args if arg.startswith('-o')))
                    shutil.copytree(staging, destination / staging.name)
                    if corrupt_binary:
                        (destination / staging.name / 'fileforge.exe').write_bytes(b'wrong')

            with patch.object(release_archive.subprocess, 'run', side_effect=archiver) as command:
                build.make_archive(archive, binary, '7z-test')
                self.assertEqual(command.call_count, 2)
                corrupt_binary = True
                with self.assertRaisesRegex(ValueError, 'archive changed fileforge.exe'):
                    build.make_archive(archive, binary, '7z-test')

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
            build.make_archive(archive, binary)
            with ZipFile(archive) as bundle:
                file = f'{archive.stem}/fileforge'
                self.assertEqual(bundle.namelist(), [file])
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
                for _ in range(150):
                    output.write(unrelated_symbols)
                output.write(b' LIBCMT:startup.obj\r\n libvcruntime:eh.obj\r\n libucrt:stdio.obj\r\n')
            self.assertGreater(link_map.stat().st_size, 135216748)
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
            with patch.object(build, 'MSVC_LINK_MAP_LIMIT', 128 * 1024 * 1024):
                with self.assertRaisesRegex(ValueError, 'Invalid MSVC link map size'):
                    build.msvc_link_report(link_map, repro, target, libraries)
            (repro / 'libucrt.lib').write_bytes(b'different archive')
            with self.assertRaisesRegex(ValueError, 'matching linked bytes for libucrt'):
                build.msvc_link_report(link_map, repro, target, libraries)
            # Reject an oversized final line even after all expected objects.
            link_map.write_bytes(b' LIBCMT:s.obj libvcruntime:e.obj libucrt:f.obj\n' + b'x' * (1024 * 1024 + 1))
            with self.assertRaisesRegex(ValueError, 'MSVC link map line'):
                build.msvc_link_report(link_map, repro, target, libraries)
            link_map.write_bytes(b' LIBCMT:s.obj libvcruntime:e.obj libucrt:f.obj\n')
            for delta in (-1, 1):
                with patch.object(build.os, 'fstat', return_value=Mock(st_size=link_map.stat().st_size + delta)):
                    with self.assertRaisesRegex(ValueError, 'MSVC link map size changed'):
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
