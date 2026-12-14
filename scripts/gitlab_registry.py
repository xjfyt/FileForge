"""Publish approved archives and release links to the current GitLab project."""
import hashlib
import json
import os
import re
import ssl
from urllib.error import HTTPError, URLError
from urllib.parse import quote, urlsplit
from urllib.request import HTTPSHandler, Request, build_opener

from release_archive import ARCHIVE_MIME, archive_format


def archive_name(tag, target, signing):
    return f'fileforge-{tag.removeprefix("v")}-{target}-{signing}.{archive_format(target)}'


class GitLab:
    def __init__(self):
        if os.environ.get('CI_COMMIT_REF_PROTECTED') != 'true':
            raise ValueError('binary publication requires a protected version tag')
        api = os.environ['CI_API_V4_URL'].rstrip('/')
        project = os.environ['CI_PROJECT_ID']
        parsed = urlsplit(api)
        if (parsed.scheme != 'https' or not parsed.hostname or parsed.username or parsed.password
                or parsed.query or parsed.fragment or not re.fullmatch(r'[0-9]+', project)):
            raise ValueError('invalid GitLab HTTPS API or project ID')
        self.base = f'{api}/projects/{project}'
        self.token = os.environ['CI_JOB_TOKEN']
        context = ssl.create_default_context()
        if ca := os.environ.get('CI_SERVER_TLS_CA_FILE'):
            context.load_verify_locations(cafile=ca)
        self.opener = build_opener(HTTPSHandler(context=context))

    def request(self, method, path, data=None, headers=None, missing=False):
        request = Request(self.base + path, data=data, headers=headers or {}, method=method)
        # The registry may redirect downloads to an object store. Never forward the job token.
        request.add_unredirected_header('JOB-TOKEN', self.token)
        try:
            return self.opener.open(request, timeout=180)
        except HTTPError as error:
            error.close()
            if missing and error.code == 404:
                return None
            raise ValueError(f'GitLab {method} failed with HTTP {error.code}') from None
        except URLError:
            raise ValueError(f'GitLab {method} network or TLS failure') from None

    @staticmethod
    def package_path(tag, name):
        version = quote(tag.removeprefix('v'), safe='')
        return f'/packages/generic/fileforge/{version}/{quote(name, safe="")}'

    def digest(self, path):
        response = self.request('GET', path, missing=True)
        if response is None:
            return None
        with response:
            return hashlib.file_digest(response, 'sha256').hexdigest()

    def publish(self, archive, tag, expected):
        mime = ARCHIVE_MIME.get(archive.suffix.removeprefix('.'))
        if mime is None:
            raise ValueError('FileForge distribution requires a ZIP or 7z archive')
        path = self.package_path(tag, archive.name)
        actual = self.digest(path)
        if actual is None:
            size = str(archive.stat().st_size)
            with archive.open('rb') as source, self.request(
                'PUT', path, source, {'Content-Length': size, 'Content-Type': mime}
            ) as response:
                if response.status != 201:
                    raise ValueError('GitLab did not create a package file')
            actual = self.digest(path)
        if actual != expected:
            raise ValueError('registry checksum differs for this immutable package version')

    def json(self, method, path, data=None, missing=False):
        payload = json.dumps(data).encode('utf-8') if data is not None else None
        response = self.request(method, path, payload, {'Content-Type': 'application/json'}, missing)
        if response is None:
            return None
        with response:
            return json.load(response)

    def verify_tag(self, tag, commit):
        ref = self.json('GET', '/repository/tags/' + quote(tag, safe=''))
        if ref['commit']['id'] != commit:
            raise ValueError('GitLab version tag no longer points to the built commit')

    def release(self, tag, commit, targets, published):
        path = '/releases/' + quote(tag, safe='')
        existing = self.json('GET', path, missing=True)
        if existing is not None and existing['commit']['id'] != commit:
            raise ValueError('existing GitLab Release points to a different commit')
        links = {} if existing is None else {link['name']: link for link in existing['assets']['links']}
        for _, name in published:
            link = {'name': name, 'url': self.base + self.package_path(tag, name), 'link_type': 'package',
                    'direct_asset_path': '/' + name}
            if name in links and links[name]['url'] != link['url']:
                raise ValueError('existing GitLab Release link points to a different package')
            links.setdefault(name, link)
        registry_packages = {name for name, link in links.items()
                             if link['url'] == self.base + self.package_path(tag, name)}
        available = {target for target in targets if any(
            archive_name(tag, target, mode) in registry_packages for mode in ('unsigned', 'signed'))}
        start = '<!-- fileforge-packages -->'
        end = '<!-- /fileforge-packages -->'
        summary = '## FileForge packages\n\n' + '\n'.join(
            f'- {target} — {"available" if target in available else "pending"}' for target in targets
        )
        block = f'{start}\n{summary}\n{end}'
        description = block
        if existing is None:
            self.json('POST', '/releases', dict(name=f'FileForge {tag}', tag_name=tag,
                      description=description, assets={'links': list(links.values())}))
            return
        existing_names = {link['name'] for link in existing['assets']['links']}
        for name in links.keys() - existing_names:
            self.json('POST', path + '/assets/links', links[name])
        previous = existing.get('description') or ''
        begin, marker, remainder = previous.partition(start)
        _, closing, after = remainder.partition(end)
        description = begin + block + after if marker and closing else (
            previous.rstrip() + '\n\n' + block if previous.strip() else block
        )
        if description != previous:
            self.json('PUT', path, {'description': description})
