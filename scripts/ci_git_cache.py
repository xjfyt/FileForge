"""Prepare a checkout-local cache of the exact Git dependencies in Cargo.lock."""

from collections import defaultdict
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
from shutil import copyfileobj, copytree, which
import re
import subprocess
import tomllib
from zipfile import ZipFile

REPOSITORY = re.compile(r'[\w.-]+-[a-f0-9]{16}')
PACK = re.compile(r'objects/pack/pack-[a-f0-9]{40}\.(?:pack|idx|rev)')
MAX_CACHE_BYTES = 64 * 1024 * 1024


def prepare(lockfile, cargo_home, output):
    git = which('git')
    if not git:
        raise ValueError('Git is required to prepare the locked source cache')
    sources = defaultdict(set)
    for package in tomllib.loads(lockfile.read_text(encoding='utf-8'))['package']:
        source = package.get('source', '')
        if source.startswith('git+'):
            match = re.fullmatch(r'git\+https://github\.com/[\w.-]+/([\w.-]+)'
                                 r'(?:\?[^#]*)?#([a-f0-9]{40})', source)
            if not match:
                raise ValueError('Unsupported locked Git source in runner cache')
            repo, revision = match.groups()
            sources[repo.removesuffix('.git')].add(revision)

    output.mkdir(parents=True, exist_ok=False)
    database = cargo_home / 'git' / 'db'
    for name, revisions in sorted(sources.items()):
        candidates = sorted(database.glob(name + '-*'))
        if len(candidates) != 1:
            raise ValueError(f'Expected a single Cargo Git database for {name}')
        source = candidates[0].resolve()
        destination = output / source.name
        subprocess.run([git, 'init', '--bare', '--quiet', '--template=', str(destination)],
                       check=True, timeout=30)
        refs = [f'+{revision}:refs/commit/{revision}' for revision in sorted(revisions)]
        subprocess.run([git, '-C', str(destination), 'fetch', '--depth=1', '--no-tags',
                        source.as_uri(), *refs], check=True, timeout=120)
        subprocess.run([git, '-C', str(destination), 'gc', '--quiet'],
                       check=True, timeout=120)
        (destination / 'FETCH_HEAD').unlink(missing_ok=True)


def restore(cache, cargo_home):
    if not cache.is_dir():
        print('Prepared Git cache unavailable; Cargo will fetch from locked upstream sources.')
        return
    database = cargo_home / 'git' / 'db'
    for repo in sorted(cache.iterdir()):
        if not REPOSITORY.fullmatch(repo.name) or not repo.is_dir():
            raise ValueError('Unexpected prepared Git cache entry')
        copytree(repo, database / repo.name)


def unpack_seed(archive, output):
    with ZipFile(archive) as bundle:
        members = bundle.infolist()
        if (not members or len(members) > 512
                or len(set(member.filename for member in members)) != len(members)
                or sum(member.file_size for member in members) > MAX_CACHE_BYTES):
            raise ValueError('Invalid Git cache archive size or membership')
        for member in members:
            name = member.filename
            path = PurePosixPath(name)
            mode = (member.external_attr >> 16) & 0o170000
            relative = '/'.join(path.parts[1:])
            if (len(path.parts) < 2 or not REPOSITORY.fullmatch(path.parts[0])
                    or path.as_posix() != name or '..' in path.parts
                    or any(char in name for char in '\\:\0\r\n')
                    or (relative not in ('HEAD', 'config', 'packed-refs', 'shallow')
                        and not PACK.fullmatch(relative))
                    or member.is_dir() or mode not in (0, 0o100000)):
                raise ValueError('Unexpected path or type in Git cache archive')
        output.mkdir(parents=True, exist_ok=False)
        for member in members:
            destination = output.joinpath(*PurePosixPath(member.filename).parts)
            destination.parent.mkdir(parents=True, exist_ok=True)
            with bundle.open(member) as source, destination.open('xb') as target:
                copyfileobj(source, target)
        for repo in output.iterdir():
            (repo / 'refs').mkdir()


def pull_seed(root, output):
    manifest = root / '.gitlab' / 'ci' / 'git-cache.json'
    if not manifest.is_file():
        return False
    receipt = json.loads(manifest.read_text(encoding='utf-8'))
    lock_digest = hashlib.sha256((root / 'Cargo.lock').read_bytes().replace(b'\r\n', b'\n')).hexdigest()
    if receipt['lock_sha256'] != lock_digest:
        print('Prepared repository seed is for a different Cargo.lock; fetching upstream.')
        return False
    ref = 'refs/tags/fileforge-ci-sources-' + lock_digest[:16]
    revision = receipt['commit']
    if (not re.fullmatch(r'[a-f0-9]{40}', revision)
            or not re.fullmatch(r'[a-f0-9]{64}', receipt['archive_sha256'])):
        raise ValueError('Malformed Git cache seed receipt')
    git = ['git', '--no-replace-objects', '-C', str(root)]
    env = dict(os.environ)
    if env.get('CI_SERVER_TLS_CA_FILE'):
        env['GIT_SSL_CAINFO'] = env['CI_SERVER_TLS_CA_FILE']
    subprocess.run([*git, 'fetch', '--no-tags', 'origin', ref], env=env, check=True, timeout=90)
    fetched = subprocess.check_output([*git, 'rev-parse', 'FETCH_HEAD^{commit}'],
                                      text=True, timeout=20).strip()
    if fetched != revision:
        raise ValueError('Git cache seed tag points to a different commit')
    item = revision + ':git-cache.zip'
    size = int(subprocess.check_output([*git, 'cat-file', '-s', item], timeout=20))
    if not 0 < size <= MAX_CACHE_BYTES:
        raise ValueError('Git cache seed exceeds archive limit')
    raw = subprocess.check_output([*git, 'cat-file', 'blob', item], timeout=30)
    if len(raw) != size or hashlib.sha256(raw).hexdigest() != receipt['archive_sha256']:
        raise ValueError('Git cache seed does not match its pinned hash')
    unpack_seed(io.BytesIO(raw), output)
    print(f'Prepared locked Git cache from FileForge GitLab seed {revision[:12]}.')
    return True
