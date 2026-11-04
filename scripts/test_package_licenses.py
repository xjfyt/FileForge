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
