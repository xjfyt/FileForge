#!/usr/bin/env python3
"""Offline regression tests for the distribution fail-closed gate."""
import importlib.util
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('package_licenses', Path(__file__).with_name('package_licenses.py'))
licenses = importlib.util.module_from_spec(spec)
spec.loader.exec_module(licenses)


class LicenseGateTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.output = self.root / 'out'
        self.crate = self.root / 'registry/src/test/example-1.0.0'
        self.crate.mkdir(parents=True)
        (self.crate / 'LICENSE').write_bytes(b'Exact fixture license\n')
        self.archive = self.root / 'registry/cache/test/example-1.0.0.crate'
        self.archive.parent.mkdir(parents=True)
        with tarfile.open(self.archive, 'w:gz') as archive:
            archive.add(self.crate, arcname=self.crate.name)
        digest = licenses.sha(self.archive.read_bytes())
        (self.root / 'Cargo.lock').write_text(f'[[package]]\nname="example"\nversion="1.0.0"\nchecksum="{digest}"\n')
        (self.root / 'licenses').mkdir()
        self.record = dict(name='example', version='1.0.0', license='MIT', source='registry+test',
                           archive_sha256=digest, files={'LICENSE': licenses.sha(b'Exact fixture license\n')})
        self.save_inventory()
        self.policy = dict(schema=2, project={
            'mode': 'private-no-project-license',
            'distribution_approval': {'approved': True, 'approval_record': 'synthetic-test-only'}},
            unresolved_common=[], unresolved_targets={'x86_64-unknown-linux-gnu': []})
        self.save_policy()
        docs = self.root / 'sysroot/share/doc/rust'
        (docs / 'licenses').mkdir(parents=True)
        (docs / 'COPYRIGHT-library.html').write_text('fixture library report')
        (docs / 'licenses/MIT.txt').write_text('fixture Rust license')
        self.metadata = dict(packages=[dict(id='example-id', name='example', version='1.0.0',
            license='MIT', source='registry+test', manifest_path=str(self.crate / 'Cargo.toml'))],
            resolve={'nodes': [{'id': 'example-id'}]}, workspace_members=[])
        self.root_patch = patch.object(licenses, 'ROOT', self.root)
        self.root_patch.start()
        self.addCleanup(self.root_patch.stop)
        def run(*args):
            if args[0] == 'cargo':
                return json.dumps(self.metadata)
            if '--print' in args:
                return str(self.root / 'sysroot')
            return 'rustc fixture'
        self.run_patch = patch.object(licenses, 'run', side_effect=run)
        self.run_patch.start()
        self.addCleanup(self.run_patch.stop)

    def save_inventory(self):
        (self.root / 'licenses/cargo-inventory.json').write_text(json.dumps({'packages': [self.record]}))

    def save_policy(self):
        (self.root / 'licenses/distribution-review.json').write_text(json.dumps(self.policy))

    def collect(self):
        return licenses.collect('x86_64-unknown-linux-gnu', 'mcp', self.output)

    def test_verified_fixture_and_original_bytes(self):
        self.assertEqual(self.collect(), [])
        self.assertIn(b'Exact fixture license\n', (self.output / 'THIRD-PARTY-NOTICES.txt').read_bytes())
        report = json.loads((self.output / 'license-audit.json').read_text())
        self.assertTrue(report['distribution_allowed'])

    def test_pinned_inline_notice_is_preserved(self):
        self.record['inline_notices'] = {'LICENSE': {
            'sha256': licenses.sha(b'Exact fixture license\n'), 'lines': [1, 1]}}
        self.save_inventory()
        self.assertEqual(self.collect(), [])
        self.assertEqual((self.output / 'THIRD-PARTY-NOTICES.txt').read_bytes().count(
            b'Exact fixture license\n'), 2)

    def add_upstream_fixture(self):
        import hashlib
        data = b'Original upstream copyright and grant.\r\n'
        path = self.root / 'licenses/upstream/example/LICENSE'
        path.parent.mkdir(parents=True)
        path.write_bytes(data)
        notice = dict(path='upstream/example/LICENSE', sha256=licenses.sha(data),
            git_blob_sha1=hashlib.sha1(b'blob ' + str(len(data)).encode() + b'\0' + data).hexdigest(),
            source_url='https://github.com/example/source/blob/' + 'a' * 40 + '/LICENSE')
        self.record['upstream_notices'] = [notice]
        self.save_inventory()
        return path, data, notice

    def test_upstream_notice_preserves_bytes_and_provenance(self):
        _, data, notice = self.add_upstream_fixture()
        self.assertEqual(self.collect(), [])
        self.assertIn(data, (self.output / 'THIRD-PARTY-NOTICES.txt').read_bytes())
        report = json.loads((self.output / 'license-audit.json').read_text())
        self.assertEqual(report['packages'][0]['upstream_notices'], [notice])

    def test_upstream_notice_does_not_clear_review_gates(self):
        self.add_upstream_fixture()
        self.policy['project']['distribution_approval']['approved'] = False
        self.policy['unresolved_common'] = ['Source review pending']
        self.policy['unresolved_targets']['x86_64-unknown-linux-gnu'] = ['Runtime review pending']
        self.save_policy()
        errors = self.collect()
        self.assertEqual(len(errors), 3)
        self.assertIn('Source review pending', errors)
        self.assertIn('Runtime review pending', errors)

    def test_upstream_notice_missing_or_tampered_is_rejected(self):
        path, _, _ = self.add_upstream_fixture()
        path.write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
            self.collect()
        path.unlink()
        with self.assertRaisesRegex(ValueError, 'Missing'):
            licenses.upstream_notice(self.record['upstream_notices'][0])

    def test_upstream_notice_path_and_source_are_validated(self):
        _, _, notice = self.add_upstream_fixture()
        for path in ['../secret', '/tmp/secret', 'upstream/../secret', 'upstream//LICENSE', 'upstream/./LICENSE']:
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, 'Unsafe'):
                licenses.upstream_notice(dict(notice, path=path))
        with self.assertRaisesRegex(ValueError, 'immutable'):
            licenses.upstream_notice(dict(notice, source_url='https://github.com/example/source/blob/main/LICENSE'))
        with self.assertRaisesRegex(ValueError, 'checksum'):
            licenses.upstream_notice(dict(notice, git_blob_sha1='0' * 40))
        with self.assertRaisesRegex(ValueError, 'fields'):
            licenses.upstream_notice(dict(notice, unexpected=True))

    def test_upstream_notice_source_dot_segments_are_rejected(self):
        _, data, notice = self.add_upstream_fixture()
        prefix = 'https://github.com/example/source/blob/' + 'a' * 40
        for url in [prefix + '/../main/LICENSE', prefix + '/./LICENSE',
                    prefix + '/nested/../../main/LICENSE',
                    'https://github.com/./source/blob/' + 'a' * 40 + '/LICENSE',
                    'https://github.com/example/../blob/' + 'a' * 40 + '/LICENSE']:
            with self.subTest(url=url), self.assertRaisesRegex(ValueError, 'immutable'):
                licenses.upstream_notice(dict(notice, source_url=url))
        self.assertEqual(licenses.upstream_notice(dict(notice,
            source_url=prefix + '/nested/LICENSE')), (notice['path'], data))

    def test_upstream_notice_non_utf8_and_size_are_rejected(self):
        import hashlib
        path, _, notice = self.add_upstream_fixture()
        data = b'\xff'
        path.write_bytes(data)
        notice['sha256'] = licenses.sha(data)
        notice['git_blob_sha1'] = hashlib.sha1(b'blob 1\0' + data).hexdigest()
        with self.assertRaises(UnicodeDecodeError):
            licenses.upstream_notice(notice)
        path.write_bytes(b'x' * (8 * 1024 * 1024 + 1))
        with self.assertRaisesRegex(ValueError, 'oversized'):
            licenses.upstream_notice(notice)

    def test_upstream_notice_symlink_is_rejected(self):
        path, data, notice = self.add_upstream_fixture()
        path.unlink()
        real = self.root / 'original'
        real.write_bytes(data)
        try:
            path.symlink_to(real)
        except (OSError, NotImplementedError):
            self.skipTest('Host does not permit test symlinks')
        with self.assertRaisesRegex(ValueError, 'Symlinked'):
            licenses.upstream_notice(notice)

    def test_invalid_inline_range_is_rejected(self):
        self.record['inline_notices'] = {'LICENSE': {
            'sha256': licenses.sha(b'Exact fixture license\n'), 'lines': [1, 99]}}
        self.save_inventory()
        with self.assertRaisesRegex(ValueError, 'Invalid reviewed notice lines'):
            self.collect()

    def test_unresolved_review_blocks(self):
        self.policy['unresolved_common'] = ['Pending human review']
        self.save_policy()
        self.assertIn('Pending human review', self.collect())
        self.assertFalse(json.loads((self.output / 'license-audit.json').read_text())['distribution_allowed'])

    def test_archive_tampering_blocks(self):
        self.archive.write_bytes(b'tampered')
        self.assertIn('checksum-mismatched', '\n'.join(self.collect()))

    def test_notice_tampering_blocks(self):
        self.record['files']['LICENSE'] = '0' * 64
        self.save_inventory()
        self.assertIn('Notice checksum mismatch', '\n'.join(self.collect()))

    def test_uninventoried_dependency_blocks(self):
        self.metadata['packages'][0]['version'] = '2.0.0'
        self.assertIn('Missing source license inventory', '\n'.join(self.collect()))

    def test_private_project_needs_no_invented_license_text(self):
        self.assertEqual(self.collect(), [])
        self.assertFalse((self.output / 'LICENSE-MIT').exists())
        self.assertFalse((self.output / 'LICENSE-APACHE').exists())

    def test_private_status_alone_never_authorizes_distribution(self):
        self.policy['project']['distribution_approval']['approved'] = False
        self.save_policy()
        self.assertIn('no recorded owner approval', '\n'.join(self.collect()))

    def test_missing_approval_evidence_blocks(self):
        self.policy['project']['distribution_approval']['approval_record'] = None
        self.save_policy()
        self.assertIn('no recorded owner approval', '\n'.join(self.collect()))

    def test_old_open_license_policy_is_rejected(self):
        self.policy['schema'] = 1
        self.save_policy()
        self.assertIn('Unsupported project distribution policy schema', self.collect())

    def test_project_license_declaration_blocks(self):
        self.metadata['workspace_members'] = ['example-id']
        self.metadata['packages'][0]['publish'] = []
        self.assertIn('Unexpected project license declaration', '\n'.join(self.collect()))

    def test_project_crate_publishing_must_stay_disabled(self):
        self.metadata['workspace_members'] = ['example-id']
        self.metadata['packages'][0]['license'] = None
        self.metadata['packages'][0]['publish'] = None
        self.assertIn('publication must remain disabled', '\n'.join(self.collect()))

    def test_missing_rust_notice_blocks(self):
        (self.root / 'sysroot/share/doc/rust/COPYRIGHT-library.html').unlink()
        self.assertIn('Missing Rust', '\n'.join(self.collect()))

    def test_missing_target_review_blocks(self):
        self.policy['unresolved_targets'] = {}
        self.save_policy()
        self.assertIn('Target distribution review missing', self.collect())

    def test_stale_output_is_rejected(self):
        self.output.mkdir()
        with self.assertRaisesRegex(ValueError, 'pre-existing'):
            self.collect()


if __name__ == '__main__':
    unittest.main()
