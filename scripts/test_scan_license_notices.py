#!/usr/bin/env python3
"""Synthetic, network-free tests for the notice candidate scanner."""
import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import scan_license_notices as scan


class ScannerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.archive = Path(self.temp.name) / 'sample.crate'

    def make(self, members):
        with tarfile.open(self.archive, 'w:gz') as bundle:
            for path, data in members:
                info = tarfile.TarInfo('sample-1.0.0/' + path)
                info.size = len(data)
                bundle.addfile(info, io.BytesIO(data))
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.package = {'name': 'sample', 'version': '1.0.0', 'archive_sha256': digest, 'files': {}}
        return digest

    def test_nested_and_inline_candidates_and_non_utf8(self):
        digest = self.make([('nested/NOTICE.txt', b'Original\n'), ('src/lib.rs', b'// Copyright A\n// derived from B\n'), ('binary', b'\xff')])
        self.package['inline_notices'] = {'src/lib.rs': {'sha256': hashlib.sha256(b'// Copyright A\n// derived from B\n').hexdigest(), 'lines': [1, 1]}}
        result = scan.scan_archive(self.package, self.archive, digest)
        self.assertEqual(result['unlisted_named'], ['nested/NOTICE.txt'])
        self.assertEqual([h['covered_by_inline'] for h in result['hits']], [True, False])
        self.assertEqual(result['skipped'], [{'path': 'binary', 'reason': 'non_utf8'}])

    def test_unicode_separators_use_collector_byte_lines(self):
        raw = '// Copyright A\u0085Permission is hereby granted\u2028Copyright B\n// Copyright C\n'.encode('utf-8')
        digest = self.make([('source.rs', raw)])
        self.package['inline_notices'] = {'source.rs': {'sha256': hashlib.sha256(raw).hexdigest(), 'lines': [1, 1]}}
        result = scan.scan_archive(self.package, self.archive, digest)
        self.assertEqual([hit['line'] for hit in result['hits']], [1, 2])
        self.assertEqual([hit['covered_by_inline'] for hit in result['hits']], [True, False])
        self.package['inline_notices']['source.rs']['lines'] = [1, 3]
        with self.assertRaises(ValueError):
            scan.scan_archive(self.package, self.archive, digest)

    def test_archive_tamper(self):
        digest = self.make([('LICENSE', b'x')])
        with self.archive.open('ab') as output:
            output.write(b'x')
        with self.assertRaises(ValueError):
            scan.scan_archive(self.package, self.archive, digest)

    def test_multiple_registry_caches_select_bytes_from_the_lock(self):
        digest = self.make([('LICENSE', b'original text\n')])
        root = Path(self.temp.name)
        mirror = root / 'mirror' / 'sample-1.0.0.crate'
        original = root / 'upstream' / 'sample-1.0.0.crate'
        for candidate in (mirror, original):
            candidate.parent.mkdir()
            candidate.write_bytes(self.archive.read_bytes())
        self.assertEqual(scan.select_archive(root, self.package, digest), mirror)
        mirror.write_bytes(b'invalid')
        self.assertEqual(scan.select_archive(root, self.package, digest), original)
        original.write_bytes(b'invalid')
        with self.assertRaisesRegex(ValueError, 'No checksum-matching cached archive'):
            scan.select_archive(root, self.package, digest)

    def test_lock_mismatch(self):
        self.make([('LICENSE', b'x')])
        with self.assertRaises(ValueError):
            scan.scan_archive(self.package, self.archive, '0' * 64)

    def test_notice_hash_and_missing_file(self):
        digest = self.make([('LICENSE', b'x')])
        for files in ({'LICENSE': '0' * 64}, {'NOTICE': '0' * 64}):
            with self.subTest(files=files), self.assertRaises(ValueError):
                self.package['files'] = files
                scan.scan_archive(self.package, self.archive, digest)

    def test_inline_hash_and_range(self):
        digest = self.make([('src.rs', b'// Copyright A\n')])
        for notice in ({'sha256': '0' * 64, 'lines': [1, 1]}, {'sha256': hashlib.sha256(b'// Copyright A\n').hexdigest(), 'lines': [1, 2]}):
            with self.subTest(notice=notice), self.assertRaises(ValueError):
                self.package['inline_notices'] = {'src.rs': notice}
                scan.scan_archive(self.package, self.archive, digest)

    def test_unsafe_and_duplicate_members(self):
        for members in ([('../escape', b'x')], [('same', b'x'), ('same', b'y')]):
            with self.subTest(members=members), self.assertRaises(ValueError):
                digest = self.make(members)
                scan.scan_archive(self.package, self.archive, digest)

    def test_required_non_regular_rejected(self):
        self.make([])
        with tarfile.open(self.archive, 'w:gz') as bundle:
            info = tarfile.TarInfo('sample-1.0.0/NOTICE')
            info.type = tarfile.SYMTYPE
            info.linkname = 'elsewhere'
            bundle.addfile(info)
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.package['archive_sha256'] = digest
        for kind in ('file', 'inline'):
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                self.package['files'] = {'NOTICE': '0' * 64} if kind == 'file' else {}
                self.package['inline_notices'] = {'NOTICE': {'sha256': '0' * 64, 'lines': [1, 1]}} if kind == 'inline' else {}
                scan.scan_archive(self.package, self.archive, digest)
        self.package['files'] = {}
        self.package['inline_notices'] = {}
        result = scan.scan_archive(self.package, self.archive, digest)
        self.assertEqual(result['skipped'], [{'path': 'NOTICE', 'reason': 'non_regular'}])

    def test_required_size_and_encoding_rejected(self):
        for content, limit in ((b'abc', 2), (b'\xff', 8)):
            for kind in ('file', 'inline'):
                with self.subTest(content=content, kind=kind), self.assertRaises(ValueError):
                    digest = self.make([('NOTICE', content)])
                    pinned = hashlib.sha256(content).hexdigest()
                    if kind == 'file':
                        self.package['files'] = {'NOTICE': pinned}
                    else:
                        self.package['inline_notices'] = {'NOTICE': {'sha256': pinned, 'lines': [1, 1]}}
                    with patch.object(scan, 'MAX_TEXT_BYTES', limit):
                        scan.scan_archive(self.package, self.archive, digest)

    def test_size_skip_is_explicit(self):
        digest = self.make([('large', b'abc')])
        with patch.object(scan, 'MAX_TEXT_BYTES', 2):
            result = scan.scan_archive(self.package, self.archive, digest)
        self.assertEqual(result['skipped'], [{'path': 'large', 'reason': 'size'}])
        self.assertEqual(result['scanned_text_files'], 0)


if __name__ == '__main__':
    unittest.main()
