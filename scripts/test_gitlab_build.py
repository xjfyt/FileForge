#!/usr/bin/env python3
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

import gitlab_build as build
from gitlab_registry import GitLab


class PipelineTests(unittest.TestCase):
    def test_full_distribution_keeps_the_desktop_feature_set(self):
        self.assertEqual(build.package_licenses.feature_args(build.FLAVOR), (
            '--features', 'fileforge-cli/native-webp,fileforge-cli/mcp,fileforge-cli/pdf-render-native',
        ))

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

    def test_archive_includes_executable_and_nested_notices(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binary = root / 'fileforge'
            binary.write_bytes(b'example')
            notices = root / 'licenses'
            (notices / 'rust/licenses').mkdir(parents=True)
            (notices / 'rust/licenses/notice.txt').write_bytes(b'license')
            name = build.archive_name('v0.0.1', 'linux-x64', 'unsigned')
            archive = root / name
            build.make_archive(archive, binary, notices)
            prefix = archive.stem
            with ZipFile(archive) as bundle:
                self.assertEqual(bundle.read(prefix + '/fileforge'), b'example')
                self.assertEqual(bundle.getinfo(prefix + '/fileforge').external_attr >> 16, 0o100755)
                self.assertEqual(bundle.read(prefix + '/licenses/rust/licenses/notice.txt'), b'license')

    def test_registry_rejects_conflicting_existing_bytes(self):
        registry = object.__new__(GitLab)
        registry.digest = Mock(return_value='different')
        registry.request = Mock()
        with self.assertRaisesRegex(ValueError, 'immutable'):
            registry.publish(Path('fileforge.zip'), 'v0.0.1', 'expected')
        registry.request.assert_not_called()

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

    def test_distribution_requires_protected_ref(self):
        with patch.dict(os.environ, {}, clear=True):
            with self.assertRaisesRegex(ValueError, 'protected'):
                GitLab()


if __name__ == '__main__':
    unittest.main()
