#!/usr/bin/env python3
"""Exercise the GitHub release gate without uploading anything."""

import hashlib
from io import BytesIO
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from zipfile import ZipFile

import github_release as release


EVENT = {
    'GITHUB_EVENT_NAME': 'push',
    'GITHUB_REF_TYPE': 'tag',
    'GITHUB_REF_NAME': 'v0.0.2',
    'GITHUB_REPOSITORY': 'xjfyt/FileForge',
    'FILEFORGE_SOURCE_COMMIT': 'a' * 40,
    'GITHUB_RUN_ID': '1123',
    'GITHUB_RUN_ATTEMPT': '1',
}
FIRST_TARGET = 'x86_64-unknown-linux-gnu'
CONTENTS = b'fixture executable\n'


class ReleasePlanTests(unittest.TestCase):
    def test_manual_branch_and_foreign_repository_do_not_release(self):
        for override in (
            {'GITHUB_EVENT_NAME': 'workflow_dispatch'},
            {'GITHUB_REF_TYPE': 'branch'},
            {'GITHUB_REPOSITORY': 'somewhere/FileForge'},
        ):
            with self.subTest(override=override):
                self.assertFalse(release.release_requested(EVENT | override, '0.0.2'))

    def test_tag_requires_strict_format_and_workspace_version(self):
        for name in ('v0.0.2', 'v0.0.2-alpha.0', 'v0.0.2-beta.5', 'v0.0.2-rc.1'):
            with self.subTest(name=name):
                self.assertTrue(release.release_requested(EVENT | {'GITHUB_REF_NAME': name}, '0.0.2'))
        for name in ('0.0.2', 'v0.00.2', 'v0.0.2-rc.01', 'v0.0.2-draft.1', 'v0.0.2+test'):
            with self.subTest(name=name):
                self.assertFalse(release.release_requested(EVENT | {'GITHUB_REF_NAME': name}, '0.0.2'))
        with self.assertRaisesRegex(ValueError, 'does not match workspace version'):
            release.release_requested(EVENT | {'GITHUB_REF_NAME': 'v0.0.3-beta.1'}, '0.0.2')


class ReleaseArchiveTests(unittest.TestCase):
    def make_artifacts(self, downloads, *, corrupt=None):
        lock = release.digest(Path('Cargo.lock'))
        archives = []
        for flavor, prefix in release.FLAVORS.items():
            for target in release.TARGETS:
                root = f'{prefix}-{target}'
                folder = downloads / f'fileforge-candidate-1123-1-{root}'
                folder.mkdir(parents=True)
                windows = target.endswith('windows-msvc')
                binary = 'fileforge.exe' if windows else 'fileforge'
                suffix = '.zip' if windows else '.tar.gz'
                info = dict(commit='a' * 40, tag='v0.0.2', run_id='1123', run_attempt='1',
                            target=target, artifact_flavor=flavor, cargo_lock_sha256=lock)
                audit = dict(target=target, flavor=flavor, cargo_lock_sha256=lock,
                             distribution_allowed=True, blockers=[], deferred_reviews=[])
                if flavor == 'default' and target == FIRST_TARGET:
                    if corrupt == 'provenance':
                        info['commit'] = 'b' * 40
                    elif corrupt == 'attempt':
                        info['run_attempt'] = '2'
                    elif corrupt == 'license':
                        audit['deferred_reviews'] = ['GitLab-only review']
                sha = hashlib.sha256(CONTENTS).hexdigest()
                if corrupt == 'binary' and flavor == 'mcp' and windows:
                    sha = '0' * 64
                members = {
                    binary: CONTENTS,
                    'SHA256SUMS': f'{sha}  {binary}\n'.encode(),
                    'build-info.json': json.dumps(info).encode(),
                    'licenses/license-audit.json': json.dumps(audit).encode(),
                    'licenses/FILEFORGE-LICENSE.txt': b'MIT notice fixture',
                }
                if corrupt == 'traversal' and flavor == 'default' and windows:
                    members['../extra.txt'] = b'unexpected entry'
                archive = folder / (root + suffix)
                if windows:
                    with ZipFile(archive, 'w') as package:
                        for name, data in members.items():
                            package.writestr(f'{root}/{name}', data)
                else:
                    with tarfile.open(archive, 'w:gz') as package:
                        for name, data in members.items():
                            entry = tarfile.TarInfo(f'{root}/{name}')
                            entry.size = len(data)
                            package.addfile(entry, BytesIO(data))
                archives.append(archive)
        return archives

    def test_complete_matrix_produces_manifest_and_checksums(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archives = self.make_artifacts(root / 'downloads')
            output = root / 'release'
            release.assemble(root / 'downloads', output, EVENT)
            manifest_path = output / 'release-manifest.json'
            manifest = json.loads(manifest_path.read_text(encoding='utf-8'))
            self.assertEqual((manifest['tag'], manifest['commit']), ('v0.0.2', 'a' * 40))
            self.assertEqual(len(manifest['assets']), 12)
            self.assertEqual({item['name']: item['sha256'] for item in manifest['assets']},
                             {archive.name: release.digest(archive) for archive in archives})
            self.assertIn(f'{release.digest(manifest_path)}  {manifest_path.name}',
                          (output / 'SHA256SUMS').read_text(encoding='utf-8').splitlines())

    def test_missing_or_extra_archive_stops_assembly(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            downloads = root / 'downloads'
            archives = self.make_artifacts(downloads)
            output = root / 'release'
            extra = archives[0].with_name('unrecognized.zip')
            extra.touch()
            with self.assertRaisesRegex(ValueError, 'exactly one archive'):
                release.assemble(downloads, output, EVENT)
            extra.unlink()
            archives[0].unlink()
            with self.assertRaisesRegex(ValueError, 'exactly one archive'):
                release.assemble(downloads, output, EVENT)
            self.assertFalse(output.exists())

    def test_rejects_archive_content_and_provenance_failures(self):
        for corruption, expected in (
            ('provenance', 'Archive provenance mismatch'),
            ('attempt', 'Archive provenance mismatch'),
            ('license', 'does not have GitHub distribution clearance'),
            ('binary', 'Packaged executable checksum mismatch'),
            ('traversal', 'Invalid archive contents'),
        ):
            with self.subTest(corruption=corruption), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                downloads = root / 'downloads'
                self.make_artifacts(downloads, corrupt=corruption)
                with self.assertRaisesRegex(ValueError, expected):
                    release.assemble(downloads, root / 'release', EVENT)


if __name__ == '__main__':
    unittest.main()
