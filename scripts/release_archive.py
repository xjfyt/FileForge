"""Create and verify FileForge distribution archives."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from urllib.parse import urlsplit
from urllib.request import urlopen
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ARCHIVE_MIME = {'7z': 'application/x-7z-compressed', 'zip': 'application/zip'}
SEVEN_ZIP_VERSION = '26.06'
SEVEN_ZIP_BASE = f'https://github.com/ip7z/7zip/releases/download/{SEVEN_ZIP_VERSION}'
SEVEN_ZIP_ASSET = '7zr.exe'
SEVEN_ZIP_SHA256 = 'e80db2dad715a6c5adabe292d31ed54e11f4e9b99ca349827b50573b175891bc'
MAX_TOOL_BYTES = 1024 * 1024
ARCHIVER_TIMEOUT = 600


def archive_format(target):
    # Roll out the new container to Windows first. macOS and Linux continue
    # through their existing ZIP installation path.
    return '7z' if target.startswith('win32-') else 'zip'


def prepare_archiver(directory):
    """Keep Windows' pinned standalone archiver in the job's temporary directory."""
    base = os.environ.get('FILEFORGE_7Z_DOWNLOAD_BASE', SEVEN_ZIP_BASE).rstrip('/')
    parsed = urlsplit(base)
    if (parsed.scheme != 'https' or not parsed.hostname or parsed.username or parsed.password
            or parsed.query or parsed.fragment):
        raise ValueError('FileForge 7-Zip download base must use HTTPS')
    with urlopen(f'{base}/{SEVEN_ZIP_ASSET}', timeout=45) as source:
        data = source.read(MAX_TOOL_BYTES + 1)
    if len(data) > MAX_TOOL_BYTES or hashlib.sha256(data).hexdigest() != SEVEN_ZIP_SHA256:
        raise ValueError(f'FileForge 7-Zip artifact checksum mismatch for {SEVEN_ZIP_ASSET}')
    binary = directory / SEVEN_ZIP_ASSET
    with binary.open('xb') as output:
        output.write(data)
    return binary.resolve()


def make_archive(archive, binary, archiver=None):
    files = {binary.name: (binary, 0o755)}
    if archive.suffix == '.zip':
        make_zip_archive(archive, files)
        return
    if archive.suffix != '.7z' or archive.exists() or archiver is None:
        raise ValueError('Expected a new FileForge .7z archive')
    make_7z_archive(archive, files, archiver)


def make_zip_archive(archive, files):
    # Keep the existing root and executable mode for installed MiWork consumers.
    with ZipFile(archive, 'x', ZIP_DEFLATED) as output:
        for name, (source, mode) in files.items():
            entry = ZipInfo(f'{archive.stem}/{name}')
            entry.create_system = 3
            entry.external_attr = (0o100000 | mode) << 16
            output.writestr(entry, source.read_bytes(), compress_type=ZIP_DEFLATED, compresslevel=9)
    with ZipFile(archive) as output:
        if output.namelist() != [f'{archive.stem}/{name}' for name in files]:
            raise ValueError('FileForge ZIP membership differs after extraction')
        for name, (source, mode) in files.items():
            entry = output.getinfo(f'{archive.stem}/{name}')
            with source.open('rb') as expected, output.open(entry) as actual:
                if (entry.external_attr >> 16 != 0o100000 | mode or
                        hashlib.file_digest(expected, 'sha256').digest() != hashlib.file_digest(actual, 'sha256').digest()):
                    raise ValueError(f'FileForge ZIP changed {name}')


def make_7z_archive(archive, files, archiver):
    archive = archive.resolve()
    with tempfile.TemporaryDirectory(prefix='archive-', dir=archive.parent) as work:
        work = Path(work)
        staging, verification = work / 'staging', work / 'verification'
        verification.mkdir()
        prefix = staging / archive.stem
        for name, (source, _mode) in files.items():
            destination = prefix / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, destination)

        # Plain LZMA2 is available in MiWork on all targets. Avoid an executable
        # architecture filter and bound dictionary memory during installation.
        subprocess.run(
            (archiver, 'a', '-t7z', '-mx=7', '-m0=LZMA2:d=16m', '-mmt=1', '-ms=16m',
             '-mf=off', '-mtm=off', '-mta=off', '-mtc=off', '-bd', '-bb0', str(archive),
             '--', archive.stem),
            cwd=staging, check=True, timeout=ARCHIVER_TIMEOUT,
        )
        subprocess.run(
            (archiver, 'x', '-y', '-bd', '-bb0', f'-o{verification}', '--', str(archive)),
            cwd=work, check=True, timeout=ARCHIVER_TIMEOUT,
        )
        extracted = {path.relative_to(verification).as_posix(): path
                     for path in verification.rglob('*') if path.is_file()}
        if extracted.keys() != {f'{archive.stem}/{name}' for name in files}:
            raise ValueError('FileForge archive membership differs after extraction')
        for name, (source, _mode) in files.items():
            result = extracted[f'{archive.stem}/{name}']
            with source.open('rb') as expected, result.open('rb') as actual:
                if hashlib.file_digest(expected, 'sha256').digest() != hashlib.file_digest(actual, 'sha256').digest():
                    raise ValueError(f'FileForge archive changed {name}')
