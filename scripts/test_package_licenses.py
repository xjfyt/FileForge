#!/usr/bin/env python3
"""Offline regression tests for the distribution fail-closed gate."""
import importlib.util
import hashlib
import json
from pathlib import Path
import subprocess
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
        (self.root / 'Cargo.lock').write_text(f'[[package]]\nname="example"\nversion="1.0.0"\nsource="registry+test"\nchecksum="{digest}"\n')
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
        self.rust_commit = 'a' * 40
        self.rust_notice = b'Original Rust builtins fixture\n'
        self.rust_notice_path = self.root / 'licenses/upstream/fixture-rust/notice.txt'
        self.rust_notice_path.parent.mkdir(parents=True)
        self.rust_notice_path.write_bytes(self.rust_notice)
        blob = hashlib.sha1(b'blob ' + str(len(self.rust_notice)).encode() + b'\0' + self.rust_notice)
        self.rust_inventory = dict(schema=1, rust_commit=self.rust_commit, notices=[dict(
            path='upstream/fixture-rust/notice.txt', sha256=licenses.sha(self.rust_notice),
            git_blob_sha1=blob.hexdigest(),
            source_url=f'https://github.com/rust-lang/rust/blob/{self.rust_commit}/notice.txt')])
        self.save_rust_inventory()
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
            return f'rustc fixture\ncommit-hash: {self.rust_commit}\n'
        self.run_patch = patch.object(licenses, 'run', side_effect=run)
        self.run_patch.start()
        self.addCleanup(self.run_patch.stop)

    def save_inventory(self):
        (self.root / 'licenses/cargo-inventory.json').write_text(json.dumps({'packages': [self.record]}))

    def save_policy(self):
        (self.root / 'licenses/distribution-review.json').write_text(json.dumps(self.policy))

    def save_rust_inventory(self):
        (self.root / 'licenses/rust-runtime-inventory.json').write_text(json.dumps(self.rust_inventory))

    def collect(self, release_tag=None, flavor='mcp', release_commit=None):
        return licenses.collect('x86_64-unknown-linux-gnu', flavor, self.output,
                                release_tag=release_tag, release_commit=release_commit)

    def test_verified_fixture_and_original_bytes(self):
        self.assertEqual(self.collect(), [])
        self.assertIn(b'Exact fixture license\n', (self.output / 'THIRD-PARTY-NOTICES.txt').read_bytes())
        report = json.loads((self.output / 'license-audit.json').read_text())
        self.assertTrue(report['distribution_allowed'])
        self.assertEqual((self.output / 'rust/upstream/notice.txt').read_bytes(), self.rust_notice)
        self.assertEqual(report['rust_upstream_notices'], self.rust_inventory['notices'])

    def test_owner_deferral_only_applies_to_the_named_entries_and_release(self):
        source = 'Source review pending'
        runtime = 'Runtime review pending'
        self.policy['unresolved_common'] = [source, 'New review entry']
        self.policy['unresolved_targets']['x86_64-unknown-linux-gnu'] = [runtime]
        source_commit = '1' * 40
        lock_digest = licenses.sha((self.root / 'Cargo.lock').read_bytes().replace(b'\r\n', b'\n'))
        rule = dict(tag='v0.0.1', flavor='full', source_commit=source_commit, cargo_lock_sha256=lock_digest,
                    rust_commit=self.rust_commit, approval_record='docs/approval.md', common=[source], native=[runtime])
        cases = ((None, 'full', None, {}, False), ('v0.0.2', 'full', source_commit, {}, False),
                 ('v0.0.1', 'full', source_commit, {}, True), ('v0.0.1', 'mcp', source_commit, {}, False),
                 ('v0.0.1', 'full', '2' * 40, {}, False), ('v0.0.1', 'full', None, {}, False),
                 ('v0.0.1', 'full', source_commit, {'cargo_lock_sha256': '0' * 64}, False),
                 ('v0.0.1', 'full', source_commit, {'rust_commit': 'b' * 40}, False))
        for number, (tag, flavor, commit, override, deferred) in enumerate(cases):
            with self.subTest(tag=tag, flavor=flavor, commit=commit, override=override):
                self.output = self.root / f'review-{number}'
                self.policy['owner_review_deferral'] = dict(rule, **override)
                self.save_policy()
                errors = self.collect(tag, flavor, commit)
                report = json.loads((self.output / 'license-audit.json').read_text())
                self.assertFalse(report['distribution_allowed'])
                self.assertIn('New review entry', errors)
                if deferred:
                    self.assertEqual(errors, ['New review entry'])
                    self.assertEqual([r['issue'] for r in report['deferred_reviews']], [source, runtime])
                else:
                    self.assertEqual(errors, [source, 'New review entry', runtime])
                    self.assertEqual(report['deferred_reviews'], [])

    def test_new_source_notice_review_blocks_standard_package(self):
        pending = 'Embedded source and changed runtime pending'
        self.policy['unresolved_common'] = [pending]
        self.save_policy()
        for flavor in ('default', 'mcp', 'full'):
            with self.subTest(flavor=flavor):
                self.output = self.root / flavor
                self.assertEqual(self.collect('v0.0.1', flavor, 'c' * 40), [pending])
                report = json.loads((self.output / 'license-audit.json').read_text())
                self.assertEqual(report['cargo_features'], list(licenses.FLAVOR_FEATURES[flavor]))
                self.assertFalse(report['distribution_allowed'])

    def test_release_specific_deferral_is_bound_to_platform_tag_and_approval_commit(self):
        source = 'Embedded review pending'
        native = 'Native runtime pending'
        target = 'x86_64-unknown-linux-gnu'
        self.policy['unresolved_common'] = [source, 'Unapproved item']
        self.policy['unresolved_targets'][target] = [native]
        lock = (self.root / 'Cargo.lock').read_bytes()
        rule = dict(tag='v0.0.2', flavor='full', source_commit='1' * 40,
                    cargo_lock_sha256=licenses.sha(lock.replace(b'\r\n', b'\n')),
                    rust_commit=self.rust_commit, approval_record='docs/approval.md',
                    targets=[target], common=[source], native=[native])
        self.policy['release_review_deferrals'] = [rule]
        self.save_policy()
        release = '2' * 40
        with patch.object(licenses, 'is_release_policy_commit', return_value=True) as verify:
            self.assertEqual(self.collect('v0.0.2', 'full', release), ['Unapproved item'])
            verify.assert_called_once_with(rule['source_commit'], release)
            report = json.loads((self.output / 'license-audit.json').read_text())
            self.assertEqual([row['issue'] for row in report['deferred_reviews']], [source, native])
            self.assertEqual(report['deferred_reviews'][0]['approved_source_commit'], rule['source_commit'])
            compiler = f'commit-hash: {self.rust_commit}'
            for platform, tag in (('aarch64-unknown-linux-gnu', 'v0.0.2'),
                                  (target, 'v0.0.2-beta.1'), (target, 'v0.0.3')):
                self.assertEqual(licenses.approved_review_deferral(
                    self.policy, platform, 'full', tag, release, lock, compiler), {})
        with patch.object(licenses, 'is_release_policy_commit', return_value=False):
            self.output = self.root / 'changed-release'
            self.assertEqual(self.collect('v0.0.2', 'full', release), [source, 'Unapproved item', native])

    def test_approval_commit_cannot_include_changes_to_build_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            def git(*args):
                return subprocess.check_output(
                    ['git', '-c', 'user.name=FileForge test', '-c', 'user.email=fixture@example.invalid',
                     '-c', 'commit.gpgsign=false', *args],
                    cwd=root, text=True, stderr=subprocess.DEVNULL).strip()
            git('init', '-q')
            policy = root / 'licenses/distribution-review.json'
            policy.parent.mkdir()
            policy.write_text('{}')
            (root / 'input.txt').write_text('reviewed sources')
            git('add', '.')
            git('commit', '-qm', 'reviewed source')
            source = git('rev-parse', 'HEAD')
            policy.write_text('{"approved":true}')
            git('commit', '-qam', 'approval')
            release = git('rev-parse', 'HEAD')
            with patch.object(licenses, 'ROOT', root), patch.object(
                licenses, 'run', side_effect=lambda *args: subprocess.check_output(
                    args, cwd=root, text=True, encoding='utf-8')
            ):
                self.assertTrue(licenses.is_release_policy_commit(source, release))
                (root / 'input.txt').write_text('later source change')
                self.assertFalse(licenses.is_release_policy_commit(source, release))
                git('commit', '-qam', 'later source change')
                self.assertFalse(licenses.is_release_policy_commit(source, git('rev-parse', 'HEAD')))

    def test_rust_supplements_require_matching_toolchain_commit(self):
        self.rust_commit = 'b' * 40
        self.assertRegex(self.collect()[0], 'selected toolchain commit')

    def test_rust_supplements_require_matching_upstream_source(self):
        self.rust_inventory['notices'][0]['source_url'] = self.rust_inventory['notices'][0]['source_url'].replace(
            self.rust_commit, 'b' * 40)
        self.save_rust_inventory()
        self.assertRegex(self.collect()[0], 'notice source does not match')

    def test_rust_supplements_reject_tampered_original(self):
        self.rust_notice_path.write_bytes(b'changed')
        self.assertRegex(self.collect()[0], 'checksum mismatch')

    def test_locked_git_notice_uses_readonly_blob_instead_of_mutable_checkout(self):
        repo = self.root / 'git-checkout'
        repo.mkdir()
        git = ['git', '-C', str(repo)]
        subprocess.run([*git, 'init', '-q'], check=True)
        notice = repo / 'LICENSE'
        notice.write_bytes(b'Locked original notice\n')
        subprocess.run([*git, 'add', 'LICENSE'], check=True)
        subprocess.run([*git, '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                        'commit', '-qm', 'fixture'], check=True)
        revision = subprocess.check_output([*git, 'rev-parse', 'HEAD'], text=True).strip()
        notice.write_bytes(b'Uncommitted replacement\n')
        package = {
            'source': f'git+https://github.com/fixtures/license?rev={revision}#{revision}',
            'manifest_path': str(repo / 'Cargo.toml'),
        }
        with patch.object(licenses, 'run', side_effect=lambda *args:
                          subprocess.check_output(args, text=True, encoding='utf-8')):
            remote, locked, read = licenses.git_notice_reader(package)
            self.assertEqual((remote, locked), ('https://github.com/fixtures/license', revision))
            self.assertEqual(read('LICENSE'), b'Locked original notice\n')
            with self.assertRaisesRegex(ValueError, 'missing or non-regular'):
                read('missing.txt')

    def test_equal_package_version_from_two_commits_has_distinct_inventory_keys(self):
        base = {'name': 'same', 'version': '1.0.0'}
        entries = [dict(base, source='git+test#one'), dict(base, source='git+test#two')]
        self.assertEqual(len(licenses.keyed(entries)), 2)
        with self.assertRaisesRegex(ValueError, 'Duplicate'):
            licenses.keyed([entries[0], entries[0]])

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
