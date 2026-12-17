#!/usr/bin/env python3
"""Exercise a built image CLI on tiny trusted fixtures, without distributing it.

Python standard library only. The PNG reader below is deliberately a tiny
RGB/RGBA8 smoke oracle, not a general PNG parser or hostile-input validator.
No packaging, dependency audit, minimum-OS or resource-limit claims are made.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import zlib


def require(condition, message):
    if not condition:
        raise ValueError(message)


def png_pixels(data):
    """Read only small, non-interlaced RGB/RGBA8 images; return exact RGBA."""
    require(len(data) <= 1024 * 1024 and data[:8] == b"\x89PNG\r\n\x1a\n", "not a small PNG")
    offset, header, compressed, ended = 8, None, bytearray(), False
    while offset < len(data):
        require(offset + 12 <= len(data), "truncated PNG chunk")
        length = struct.unpack_from(">I", data, offset)[0]
        end = offset + 12 + length
        require(end <= len(data), "truncated PNG payload")
        kind = data[offset + 4:offset + 8]
        payload = data[offset + 8:end - 4]
        require(zlib.crc32(kind + payload) & 0xffffffff == struct.unpack_from(">I", data, end - 4)[0], "PNG CRC mismatch")
        if kind == b"IHDR":
            require(header is None and offset == 8 and length == 13, "unexpected PNG header")
            header = struct.unpack(">IIBBBBB", payload)
        elif kind == b"IDAT":
            require(header is not None, "PNG data before header")
            compressed.extend(payload)
        elif kind == b"IEND":
            require(length == 0 and end == len(data), "invalid PNG end")
            ended = True
            break
        else:
            raise ValueError("smoke PNG must contain only IHDR/IDAT/IEND")
        offset = end
    require(ended and header is not None and compressed, "incomplete PNG")
    width, height, depth, color, compression, filtering, interlace = header
    require(1 <= width <= 64 and 1 <= height <= 64 and depth == 8 and color in (2, 6)
            and (compression, filtering, interlace) == (0, 0, 0), "unsupported smoke PNG layout")
    channels = 3 if color == 2 else 4
    stride = width * channels
    expected = height * (stride + 1)
    decoder = zlib.decompressobj()
    raw = decoder.decompress(compressed, expected + 1)
    require(len(raw) == expected and decoder.eof and not decoder.unused_data and not decoder.unconsumed_tail,
            "unexpected PNG decompressed length")
    rgba, previous = bytearray(), bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        filter_type = raw[start]
        require(filter_type <= 4, "unsupported PNG filter")
        row = bytearray(raw[start + 1:start + 1 + stride])
        for i in range(stride):
            left = row[i - channels] if i >= channels else 0
            up = previous[i]
            corner = previous[i - channels] if i >= channels else 0
            predictor = 0
            if filter_type == 1:
                predictor = left
            elif filter_type == 2:
                predictor = up
            elif filter_type == 3:
                predictor = (left + up) // 2
            elif filter_type == 4:
                p = left + up - corner
                distances = (abs(p - left), abs(p - up), abs(p - corner))
                predictor = (left, up, corner)[distances.index(min(distances))]
            row[i] = (row[i] + predictor) & 255
        for i in range(0, stride, channels):
            rgba.extend(row[i:i + 3])
            rgba.append(row[i + 3] if channels == 4 else 255)
        previous = row
    return width, height, bytes(rgba)


def verify_publication(result, report, destination, platform):
    require(platform in ("linux", "darwin", "win32"), "unsupported smoke host")
    synced = platform == "linux"
    code = 0 if synced else 1
    publication = report.get("publication", {})
    require(result.returncode == code and report.get("exit_code") == code
            and report.get("status") == ("success" if synced else "failed"), "unexpected publication exit/status")
    require(publication.get("state") == ("published" if synced else "published_not_durable")
            and publication.get("published") is True
            and publication.get("file_sync_completed") is True
            and publication.get("directory_sync_completed") is synced
            and publication.get("overwrite") is False, "unexpected publication receipt")
    require(publication.get("backend") == {"linux": "linux_atomic_no_replace", "darwin": "macos_apfs_atomic_no_replace",
            "win32": "windows_ntfs_atomic_no_replace"}[platform], "unexpected output backend")
    require(publication.get("durability") == ("sync_completed_not_a_persistence_guarantee" if synced else "unconfirmed"),
            "unexpected durability claim")
    diagnostics = report.get("diagnostics")
    require(diagnostics == [] if synced else isinstance(diagnostics, list) and len(diagnostics) == 1
            and diagnostics[0].get("code") == "output_published_not_durable", "unexpected publication diagnostic")
    require(report.get("outputs") == [str(destination)]
            and publication.get("requested_destination") == str(destination), "wrong output destination")
    data = destination.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    image = report.get("conversion", {}).get("image", {})
    require(data and publication.get("bytes_published") == len(data) and publication.get("sha256") == digest
            and image.get("output_bytes") == len(data) and image.get("output_sha256") == digest,
            "output bytes do not match receipts")
    return image



def verify_collision(result, report, destination, previous_bytes):
    publication = report.get("publication", {})
    diagnostics = report.get("diagnostics")
    require(result.returncode == 1 and report.get("exit_code") == 1
            and report.get("status") == "failed" and report.get("outputs") == []
            and publication.get("state") == "not_published" and publication.get("published") is False
            and publication.get("bytes_published") == 0
            and isinstance(diagnostics, list) and len(diagnostics) == 1
            and diagnostics[0].get("code") == "output_exists", "duplicate output was not refused")
    require(destination.read_bytes() == previous_bytes, "duplicate output changed existing bytes")


def run_smoke(binary, fixture, platform=None):
    platform = sys.platform if platform is None else platform
    original = fixture.read_bytes()
    pixels = png_pixels(original)
    require(pixels[:2] == (2, 3), "expected repository 2x3 fixture")
    calls = 0
    # Resolve macOS /var aliases before passing a root to the no-symlink API.
    # The platform's default temp filesystem must satisfy the existing contract;
    # refusal is a failed smoke, never a skipped test or a fallback publication.
    with tempfile.TemporaryDirectory(prefix="fileforge-release-smoke-") as temp:
        root = Path(temp).resolve(strict=True)
        (root / "source.png").write_bytes(original)

        def invoke(args):
            nonlocal calls
            calls += 1
            result = subprocess.run([str(binary), "--root", str(root), "--json", "image", "transcode", *args],
                                    capture_output=True, encoding="utf-8", timeout=30)
            return result, json.loads(result.stdout)

        def transcode(source, source_format, target, name, *options):
            args = [source, "--format", source_format, "--to", target,
                    "--output-root", str(root), "--output", name, *options]
            result, report = invoke(args)
            try:
                image = verify_publication(result, report, root / name, platform)
                require((image.get("width"), image.get("height")) == pixels[:2], "wrong image dimensions in receipt")
            except (ValueError, OSError) as error:
                raise ValueError(f"{source} -> {name}: {error}; exit={result.returncode}; diagnostics={report.get('diagnostics')}") from error
            return image, args

        pure, args = transcode("source.png", "png", "webp", "pure.webp")
        require(pure.get("lossy") is False and pure.get("encoding_backend", "").startswith("image-webp"), "wrong default WebP encoder")
        saved = (root / "pure.webp").read_bytes()
        collision, report = invoke(args)
        verify_collision(collision, report, root / "pure.webp", saved)
        transcode("pure.webp", "webp", "png", "pure-roundtrip.png")
        require(png_pixels((root / "pure-roundtrip.png").read_bytes()) == pixels, "default WebP roundtrip changed RGBA")
        native, _ = transcode("source.png", "png", "webp", "native.webp", "--webp-mode", "lossless", "--webp-effort", "4")
        require(native.get("lossy") is False and "libwebp" in native.get("encoding_backend", ""), "native encoder was not used")
        transcode("native.webp", "webp", "png", "native-roundtrip.png")
        require(png_pixels((root / "native-roundtrip.png").read_bytes()) == pixels, "native lossless roundtrip changed RGBA")
        jpeg, _ = transcode("source.png", "png", "jpeg", "ordinary.jpg", "--quality", "90", "--sampling", "s444", "--background", "ffffff")
        require(jpeg.get("lossy") is True and jpeg.get("alpha_composited") is True, "JPEG loss/compositing receipt missing")
        back, _ = transcode("ordinary.jpg", "jpeg", "png", "jpeg-roundtrip.png")
        require(back.get("source_lossy") is True and png_pixels((root / "jpeg-roundtrip.png").read_bytes())[:2] == pixels[:2],
                "JPEG roundtrip dimensions/receipt mismatch")
        require((root / "source.png").read_bytes() == original and fixture.read_bytes() == original, "source fixture changed")
    return calls


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    fixture = Path(__file__).resolve().parents[1] / "crates/fileforge-cli/tests/fixtures/png/rgba-2x3.png"
    calls = run_smoke(args.binary.resolve(strict=True), fixture)
    print(f"PASS: {calls} release CLI calls; real PNG/JPEG/WebP outputs, exact lossless RGBA, receipts and no-replace")
    print("Tiny trusted smoke only; no packaging, upload or distribution approval.")


if __name__ == "__main__":
    main()
