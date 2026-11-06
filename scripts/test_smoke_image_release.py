import copy
import hashlib
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest
import zlib

from smoke_image_release import png_pixels, verify_collision, verify_publication


def chunk(kind, payload):
    return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload) & 0xffffffff)


def png(raw, color=6, width=2, height=2):
    header = struct.pack(">IIBBBBB", width, height, 8, color, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


class PixelOracleTests(unittest.TestCase):
    def test_all_five_rgb_and_rgba_filters_preserve_samples(self):
        expected = bytes([10, 20, 30, 0, 50, 60, 70, 255, 11, 22, 33, 44, 55, 66, 77, 88])
        # Fixed filtered rows calculated independently, not by the decoder.
        rows = [
            ([10, 20, 30, 0, 50, 60, 70, 255], [11, 22, 33, 44, 55, 66, 77, 88]),
            ([10, 20, 30, 0, 40, 40, 40, 255], [11, 22, 33, 44, 44, 44, 44, 44]),
            ([10, 20, 30, 0, 50, 60, 70, 255], [1, 2, 3, 44, 5, 6, 7, 89]),
            ([10, 20, 30, 0, 45, 50, 55, 255], [6, 12, 18, 44, 25, 25, 26, 195]),
            ([10, 20, 30, 0, 40, 40, 40, 255], [1, 2, 3, 44, 5, 6, 7, 89]),
        ]
        for filter_type, (first, second) in enumerate(rows):
            for color in (2, 6):
                with self.subTest(filter=filter_type, color=color):
                    want = bytearray(expected)
                    if color == 2:
                        first_row = first[:3] + first[4:7]
                        second_row = second[:3] + second[4:7]
                        want[3::4] = bytes([255] * 4)
                    else:
                        first_row, second_row = first, second
                    raw = bytes([filter_type, *first_row, filter_type, *second_row])
                    self.assertEqual(png_pixels(png(raw, color=color)), (2, 2, bytes(want)))

    def test_rgb_and_real_repository_fixture(self):
        self.assertEqual(png_pixels(png(bytes([0, 1, 2, 3, 4, 5, 6]), color=2, height=1)),
                         (2, 1, bytes([1, 2, 3, 255, 4, 5, 6, 255])))
        fixture = Path(__file__).resolve().parents[1] / "crates/fileforge-cli/tests/fixtures/png/rgba-2x3.png"
        self.assertEqual(png_pixels(fixture.read_bytes()), (2, 3, bytes([
            1, 2, 3, 0, 4, 5, 6, 128, 7, 8, 9, 255,
            10, 11, 12, 255, 13, 14, 15, 255, 16, 17, 18, 255])))

    def test_oracle_refuses_incomplete_or_unsupported_test_data(self):
        valid = png(bytes([0] + [0] * 8 + [0] + [0] * 8))
        cases = [valid[:-1], valid + b"extra", valid[:-5] + b"wrong",
                 png(bytes([5] + [0] * 8 + [0] + [0] * 8)),
                 png(bytes([0] * 19)), png(bytes([0] * 18), color=0)]
        for data in cases:
            with self.assertRaises(ValueError):
                png_pixels(data)


class PublicationTests(unittest.TestCase):
    def test_platform_contracts_and_real_file_receipts(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp).resolve() / "ordinary.png"
            data = png(bytes([0] + [0] * 8 + [0] + [0] * 8))
            path.write_bytes(data)
            digest = hashlib.sha256(data).hexdigest()
            for platform in ("linux", "darwin", "win32"):
                synced = platform == "linux"
                code = 0 if synced else 1
                report = {
                    "status": "success" if synced else "failed", "exit_code": code,
                    "outputs": [str(path)],
                    "diagnostics": [] if synced else [{"code": "output_published_not_durable"}],
                    "conversion": {"image": {"output_bytes": len(data), "output_sha256": digest}},
                    "publication": {
                        "state": "published" if synced else "published_not_durable", "published": True,
                        "file_sync_completed": True, "directory_sync_completed": synced, "overwrite": False,
                        "backend": {"linux": "linux_atomic_no_replace", "darwin": "macos_apfs_atomic_no_replace", "win32": "windows_ntfs_atomic_no_replace"}[platform],
                        "durability": "sync_completed_not_a_persistence_guarantee" if synced else "unconfirmed",
                        "requested_destination": str(path), "bytes_published": len(data), "sha256": digest,
                    },
                }
                result = subprocess.CompletedProcess([], code)
                self.assertEqual(verify_publication(result, report, path, platform), report["conversion"]["image"])
                for key, value in [("state", "not_published"), ("state", "publication_unknown"),
                                   ("published", False), ("directory_sync_completed", not synced),
                                   ("sha256", "wrong"), ("bytes_published", 0), ("backend", "wrong")]:
                    wrong = copy.deepcopy(report)
                    wrong["publication"][key] = value
                    with self.subTest(platform=platform, field=key), self.assertRaises(ValueError):
                        verify_publication(result, wrong, path, platform)
                wrong = copy.deepcopy(report)
                wrong["diagnostics"] = [{"code": "output_io_error"}]
                with self.assertRaises(ValueError):
                    verify_publication(result, wrong, path, platform)
                with self.assertRaises(ValueError):
                    verify_publication(subprocess.CompletedProcess([], 3), report, path, platform)
                path.write_bytes(b"different")
                with self.assertRaises(ValueError):
                    verify_publication(result, report, path, platform)
                path.unlink()
                with self.assertRaises(FileNotFoundError):
                    verify_publication(result, report, path, platform)
                path.write_bytes(data)


class CollisionTests(unittest.TestCase):
    def test_collision_requires_failed_unique_diagnostic_and_unchanged_bytes(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "existing.webp"
            saved = b"ordinary existing bytes"
            path.write_bytes(saved)
            result = subprocess.CompletedProcess([], 1)
            report = {
                "status": "failed", "exit_code": 1, "outputs": [],
                "diagnostics": [{"code": "output_exists"}],
                "publication": {"state": "not_published", "published": False, "bytes_published": 0},
            }
            verify_collision(result, report, path, saved)
            for key, value in [
                ("status", "success"), ("exit_code", 0), ("outputs", [str(path)]),
                ("diagnostics", []), ("diagnostics", [{"code": "output_io_error"}]),
                ("diagnostics", [{"code": "output_exists"}, {"code": "output_exists"}]),
                ("diagnostics", [{"code": "output_exists"}, {"code": "output_io_error"}]),
            ]:
                wrong = copy.deepcopy(report)
                wrong[key] = value
                with self.subTest(field=key, value=value), self.assertRaises(ValueError):
                    verify_collision(result, wrong, path, saved)
            for key, value in [("state", "published_not_durable"), ("state", "publication_unknown"),
                               ("published", True), ("published", None), ("bytes_published", 1)]:
                wrong = copy.deepcopy(report)
                wrong["publication"][key] = value
                with self.subTest(field=key, value=value), self.assertRaises(ValueError):
                    verify_collision(result, wrong, path, saved)
            with self.assertRaises(ValueError):
                verify_collision(subprocess.CompletedProcess([], 0), report, path, saved)
            path.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                verify_collision(result, report, path, saved)
            path.unlink()
            with self.assertRaises(FileNotFoundError):
                verify_collision(result, report, path, saved)


if __name__ == "__main__":
    unittest.main()
