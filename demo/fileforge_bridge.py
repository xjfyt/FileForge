"""Small, shell-free bridge to FileForge's extraction, conversion and render APIs."""
from __future__ import annotations

from contextlib import nullcontext
import hashlib
import io
import json
import mimetypes
import os
from pathlib import Path
import shutil
import signal
import subprocess
import time
import uuid
import zipfile

REPO = Path(__file__).resolve().parent.parent
DATA = (REPO / 'target/demo-data').resolve()
FORMATS = ['text', 'csv', 'tsv', 'docx', 'xlsx', 'pptx', 'pdf', 'doc', 'xls', 'ppt', 'odt', 'ods', 'odp', 'rtf', 'epub', 'png', 'jpeg', 'webp']
RENDER_TARGETS = {'png': 'PNG · 逐页图片', 'jpg': 'JPEG · 逐页图片', 'pdf': 'PDF · 文档'}
NATIVE_RENDERERS = {'hayro': 'Hayro', 'deckcraft-native': 'DeckCraft', 'wordcraft-native': 'WordCraft'}


def render_tools(binary=None, capabilities=None):
    """Use CLI filesystem preflight and keep paths ready for explicit render calls."""
    binary = find_binary() if binary is None else Path(binary)
    if capabilities is None:
        capabilities = invoke(binary, binary, ['capabilities'])['report']
    if not capabilities.get('engine_preflight', {}).get('available'):
        return legacy_render_tools()
    env = dict(os.environ)
    runtime = Path.home()/'.cache/codex-runtimes/codex-primary-runtime/dependencies/bin/override'
    if runtime.is_dir():
        env['PATH'] = os.pathsep.join([env.get('PATH', ''), str(runtime)])
    result = invoke(binary, binary, ['engine-preflight'], timeout=10, env=env)
    report = result['report']
    if result['exit_code'] != 0:
        raise RuntimeError(f"FileForge 引擎预检失败 {report.get('diagnostics', [])}")
    engines = {engine['name']: engine for engine in report['engines']}
    def path(name):
        entry = engines.get(name, {})
        return entry.get('path') if entry.get('ready') else None
    return {'office': path('libreoffice'), 'deckcraft': path('deckcraft'),
            'poppler': report['poppler_bin'], 'pdfinfo': bool(path('pdfinfo')),
            'pdftoppm': bool(path('pdftoppm')),
            'routes': [route for route in report['routes'] if route['command'] == 'render']}


def legacy_render_tools():
    """Support a caller-supplied binary built before the preflight command."""
    runtime = Path.home()/'.cache/codex-runtimes/codex-primary-runtime/dependencies/bin/override'
    def executable(name, configured=None, candidates=()):
        for value in [configured, shutil.which(name), runtime/name, *candidates]:
            if value and Path(value).is_file() and os.access(value, os.X_OK):
                return str(Path(value).absolute())
        return None
    office = executable('soffice', os.environ.get('FILEFORGE_SOFFICE'), [Path('/Applications/LibreOffice.app/Contents/MacOS/soffice')])
    deck = executable('deckcraft-cli', os.environ.get('FILEFORGE_DECKCRAFT'))
    poppler = os.environ.get('FILEFORGE_POPPLER_BIN')
    info = executable('pdfinfo')
    if not poppler and info:
        poppler = str(Path(info).parent)
    suffix = '.exe' if os.name == 'nt' else ''
    def exists(name):
        return bool(poppler and (Path(poppler)/(name+suffix)).is_file())
    return {'office': office, 'deckcraft': deck, 'poppler': poppler,
            'pdfinfo': exists('pdfinfo'), 'pdftoppm': exists('pdftoppm')}


def route_catalog(fmt, capabilities, tools=None):
    """Keep advertised render routes visible even when local tools are missing."""
    tools = render_tools() if tools is None else tools
    native = [{**r, 'available': True, 'engine': 'FileForge', 'reason': ''} for r in routes(fmt, capabilities)]
    rendering = capabilities.get('rendering', {})
    built_in = []
    native_pdf = rendering.get('native_pdf', {})
    for engine in (native_pdf, *rendering.get('native_office', [])):
        name = engine.get('backend') or engine.get('name')
        if name not in NATIVE_RENDERERS or not engine.get('available') or fmt not in engine.get('from', []):
            continue
        for target, label in RENDER_TARGETS.items():
            if target in engine.get('to', []):
                built_in.append({'id': f'render-{name}-{target}', 'target': target, 'backend': name,
                                 'label': f'{label} · 内置 {NATIVE_RENDERERS[name]}',
                                 'engine': f'FileForge render / {name}', 'available': True, 'reason': ''})
    backends = [b for b in rendering.get('backends', []) if fmt in b.get('from', [])]
    ready = {'poppler': True, 'deckcraft': bool(tools.get('deckcraft')), 'libreoffice': bool(tools.get('office'))}
    backend = next((b for name in (['poppler'] if fmt == 'pdf' else ['deckcraft', 'libreoffice'])
                    for b in backends if b['name'] == name and ready[name]), None)
    if backend is None:
        backend = next((b for b in backends if b['name'] in {'deckcraft', 'libreoffice', 'poppler'}), None)
    if not rendering.get('available') or backend is None:
        return built_in + native
    visual = []
    preflight_routes = {route['to']: route for route in tools.get('routes', [])
                        if route['from'] == fmt and route['backend'] == backend['name']}
    for target, label in RENDER_TARGETS.items():
        if target not in backend['to']:
            continue
        preflight = preflight_routes.get(target)
        if preflight is not None:
            if not preflight['supported']:
                continue
            missing = [{'libreoffice': 'LibreOffice', 'deckcraft': 'DeckCraft'}.get(name, name)
                       for name in preflight['unready_engines']]
            available = preflight['dependencies_ready']
        else:
            required = {'libreoffice': ('office', 'LibreOffice'), 'deckcraft': ('deckcraft', 'DeckCraft')}
            checks = [('pdfinfo', 'pdfinfo')]
            if backend['name'] in required:
                checks.insert(0, required[backend['name']])
            if target != 'pdf':
                checks.append(('pdftoppm', 'pdftoppm'))
            missing = [label for key, label in checks if not tools.get(key)]
            available = not missing
        visual.append({'id': 'render-'+target, 'target': target,
                       'label': label,
                       'engine': 'FileForge render / '+backend['name'], 'backend': backend['name'],
                       'available': available, 'reason': '本机尚未配置：'+', '.join(missing) if missing else ''})
    if built_in:
        ready_visual = [route for target in RENDER_TARGETS for route in visual + built_in
                        if route['target'] == target and route['available']]
        return ready_visual + [route for route in visual if not route['available']] + native
    return visual + native


def render_environment(source):
    """Use a physical temporary path; native FileForge owns font policy."""
    env = dict(os.environ)
    folder = Path(source).parent/'.render-runtime'
    folder.mkdir(mode=0o700, exist_ok=True)
    env['TMPDIR'] = str(folder.resolve())
    return env


def find_binary():
    configured = os.environ.get('FILEFORGE_BIN')
    candidates = [configured] if configured else [REPO/'target/demo-build/debug/fileforge', shutil.which('fileforge')]
    for value in candidates:
        if value and Path(value).expanduser().is_file() and os.access(Path(value).expanduser(), os.X_OK):
            return Path(value).expanduser().resolve()
    raise FileNotFoundError('没有找到可执行的 FileForge，请通过 demo/start.sh 构建并启动，或检查 FILEFORGE_BIN。')


def temporary_name(name):
    return name.startswith(('~$', '.~', '.DS_Store')) or name.lower() in {'desktop.ini', 'thumbs.db'} or name.endswith(('.tmp', '.part', '.swp'))


def store(name, data, directory=DATA):
    if len(data) > 64 * 1024 * 1024:
        raise ValueError('文件不能超过 64 MiB')
    name = Path(name.replace('\\', '/')).name
    if not name or name in {'.', '..'} or temporary_name(name):
        raise ValueError('请选择原始文档，而不是临时或锁文件')
    if any(ord(c) < 32 for c in name):
        raise ValueError('文件名含控制字符')
    checksum = hashlib.sha256(data).hexdigest()
    folder = Path(directory).resolve() / 'inputs' / hashlib.sha256(name.encode()+b'\0'+data).hexdigest()[:24]
    folder.mkdir(parents=True, mode=0o700, exist_ok=True)
    path = folder / name
    if not path.exists():
        path.write_bytes(data)
    return path, checksum


def invoke(binary, source, arguments, compatibility='lossy', timeout=60, env=None):
    if compatibility not in {'lossy', 'strict'}:
        raise ValueError('兼容策略无效')
    source = Path(source).resolve()
    command = [str(binary), '--root', str(source.parent), '--json', '--ooxml-compatibility', compatibility, *map(str, arguments)]
    started = time.monotonic()
    kwargs = {'start_new_session': True} if os.name != 'nt' else {}
    child = subprocess.Popen(command, cwd=source.parent, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **kwargs)
    try:
        output, errors = child.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        if os.name != 'nt':
            os.killpg(child.pid, signal.SIGKILL)
        else:
            child.kill()
        child.communicate()
        raise RuntimeError(f'FileForge 超过 {timeout} 秒未完成，本次调用已结束') from None
    try:
        report = json.loads(output)
    except ValueError:
        report = {'status': 'failed', 'exit_code': child.returncode, 'diagnostics': [{'code': 'cli_error', 'message': errors.decode('utf-8', errors='replace') or output.decode('utf-8', errors='replace')}]}
    return {'report': report, 'exit_code': child.returncode, 'duration_ms': round((time.monotonic()-started)*1000), 'command': command, 'stderr': errors.decode('utf-8', errors='replace')}


def infer_format(report, name):
    detected = report.get('input', {}).get('detected_format', 'unknown')
    mapped = {'ooxml_word': 'docx', 'ooxml_spreadsheet': 'xlsx', 'ooxml_presentation': 'pptx', 'legacy_word': 'doc', 'legacy_spreadsheet': 'xls', 'legacy_presentation': 'ppt', 'utf8_text': 'text', 'utf8_text_candidate': 'text'}.get(detected, detected)
    ext = Path(name).suffix.lower().lstrip('.')
    if mapped == 'text' and ext in {'csv', 'tsv'}:
        return ext
    if mapped == 'ole2' and ext in {'doc', 'xls', 'ppt'}:
        return ext
    if mapped == 'odf' and ext in {'odt', 'ods', 'odp'}:
        return ext
    return mapped


def read_arguments(path, fmt, parse=False, pages='', sheet='', region='', encoding='utf-8', partial=False):
    args = ['extract', path.name, '--format', fmt] if parse or fmt in {'csv', 'tsv'} else ['document', path.name]
    if fmt == 'pdf':
        if pages.strip():
            args += ['--pages', pages.strip()]
        if partial:
            args += ['--allow-partial-pdf-pages']
    if fmt == 'xlsx' and parse:
        if sheet.strip():
            args += ['--sheet', sheet.strip()]
        if region.strip():
            args += ['--range', region.strip()]
    if fmt in {'csv', 'tsv'}:
        args += ['--encoding', encoding]
    if fmt in {'png', 'jpeg', 'webp'}:
        args = ['image', 'info', path.name, '--format', fmt]
    return args


def routes(fmt, capabilities=None):
    result = []
    def add(key, target, label):
        result.append({'id': key, 'target': target, 'label': label})
    targets = {'text': ['html', 'md'], 'csv': ['html', 'md', 'tsv', 'xlsx'], 'tsv': ['html', 'md', 'csv', 'xlsx'], 'xlsx': ['csv', 'tsv', 'html', 'md'], 'docx': ['html'], 'pptx': ['html', 'md']}
    for target in targets.get(fmt, []):
        add('convert-'+target, target, target.upper())
    if fmt == 'docx':
        add('extract-text', 'txt', 'TXT 正文')
        add('extract-md', 'md', 'Markdown 正文')
    if fmt == 'pptx':
        add('extract-text', 'txt', 'TXT 正文')
    if fmt in {'png', 'jpeg', 'webp'} and (capabilities or {}).get('image_transcode_resize', {}).get('available'):
        for target in ['png', 'jpeg', 'webp']:
            if target != fmt:
                add('image-'+target, target, target.upper())
    return result


def render_document(binary, source, route, folder, compatibility, pages='', sheet='', region='', max_side=1600, tools=None):
    if region.strip() and not sheet.strip():
        raise ValueError('按区域渲染 XLSX 时请填写工作表名称，避免忽略区域而导出整个工作簿。')
    if not route.get('available', False):
        raise ValueError(route.get('reason') or '当前渲染路线不可用')
    target, backend = route['target'], route['backend']
    args = ['render', source.name, '--backend', backend,
            '--output-dir', folder, '--to', target, '--timeout-secs', '90']
    if backend != 'hayro':
        args.append('--trusted-input')
    if backend not in NATIVE_RENDERERS:
        tools = render_tools(binary) if tools is None else tools
        args += ['--poppler-bin', tools['poppler']]
        if backend != 'poppler':
            args += ['--office-exe', tools['deckcraft'] if backend == 'deckcraft' else tools['office']]
    if target != 'pdf':
        args += ['--max-side', str(max_side)]
        if pages.strip():
            args += ['--pages', pages.strip()]
    if sheet.strip():
        args += ['--sheet', sheet.strip()]
        if region.strip():
            args += ['--range', region.strip()]
    result = invoke(binary, source, args, compatibility, timeout=120, env=render_environment(source))
    if result['exit_code'] != 0:
        return result
    report = result['report']
    job = Path(report['output_dir']).resolve()
    if not job.is_relative_to(folder.resolve()):
        raise RuntimeError('渲染产物目录越界')
    if json.loads((job/'manifest.json').read_bytes()) != report:
        raise RuntimeError('渲染清单与回执不一致')
    outputs = report['outputs']
    if not outputs:
        raise RuntimeError('渲染未生成文件')
    archive = io.BytesIO() if len(outputs) > 1 else None
    files = []
    with (zipfile.ZipFile(archive, 'w', zipfile.ZIP_STORED) if archive is not None else nullcontext()) as package:
        for item in outputs:
            reported_path = Path(item['path'])
            path = reported_path.resolve()
            if path.parent != job or reported_path.is_symlink():
                raise RuntimeError('渲染产物路径无效')
            payload = path.read_bytes()
            if len(payload) != item['size_bytes'] or hashlib.sha256(payload).hexdigest() != item['sha256']:
                raise RuntimeError('页图的字节数或 SHA-256 不一致')
            files.append({**item, 'path': str(path), 'name': path.name})
            if package is not None:
                package.writestr(zipfile.ZipInfo.from_file(path, path.name), payload)
        if package is not None:
            package.writestr('manifest.json', json.dumps({'source': source.name,
                              'page_count': report['page_count'], 'outputs': [{k: v for k, v in item.items() if k != 'path'} for item in files]}, ensure_ascii=False, indent=2))
    if archive is None:
        name = source.stem+('-page-'+str(files[0]['source_page']).zfill(3) if files[0]['source_page'] else '')+'.'+target
        mime = mimetypes.guess_type(name)[0] or 'application/octet-stream'
    else:
        payload, name, mime = archive.getvalue(), source.stem+'-pages.zip', 'application/zip'
    result.update(artifact=payload, name=name, sha256=hashlib.sha256(payload).hexdigest(), mime=mime, files=files)
    return result


def convert(binary, source, fmt, route, compatibility='lossy', sheet='', region='', slides='', preserve=False, max_side=1600, *, tools=None):
    source = Path(source).resolve()
    target = route['target']
    folder = source.parent / 'outputs' / uuid.uuid4().hex
    folder.mkdir(parents=True, mode=0o700)
    output = folder / ('result.'+target)
    if route['id'].startswith('render-'):
        return render_document(binary, source, route, folder, compatibility, pages=slides,
                               sheet=sheet if fmt == 'xlsx' else '', region=region, max_side=max_side, tools=tools)
    if route['id'].startswith('extract-'):
        args = ['extract', source.name, '--format', fmt, '--to', 'text' if target == 'txt' else target]
    elif route['id'].startswith('image-'):
        args = ['image', 'transcode', source.name, '--format', fmt, '--to', target, '--output-root', folder, '--output', output.name]
        if target == 'jpeg':
            args += ['--quality', '85', '--sampling', 's444', '--background', 'ffffff']
        if fmt == 'png':
            args += ['--png-common']
    else:
        args = ['convert', source.name, '--format', fmt, '--to', target]
        if fmt == 'xlsx':
            args += ['--sheet', sheet.strip()] if sheet.strip() else ['--sheet-index', '1']
            if region.strip():
                args += ['--range', region.strip()]
        if preserve and (fmt in {'csv', 'tsv'} and target != 'xlsx' or fmt == 'xlsx' and target == 'md'):
            args += ['--value-policy', 'preserve']
        if target == 'xlsx':
            args += ['--output-root', folder, '--output', output.name]
    if fmt == 'pptx' and slides.strip():
        args += ['--slides', slides.strip()]
    result = invoke(binary, source, args, compatibility)
    report = result['report']
    if result['exit_code'] == 0:
        content = (report.get('conversion') or {}).get('content')
        if content is None:
            content = report.get({'html': 'html', 'md': 'markdown', 'csv': 'text', 'tsv': 'text'}.get(target, 'content'))
        if route['id'].startswith('extract-'):
            content = report.get('markdown') if target == 'md' else report.get('text')
        if isinstance(content, str):
            output.write_bytes(content.encode('utf-8'))
    publication = report.get('publication') or {}
    published = publication.get('published') is True
    if output.is_file() and (result['exit_code'] == 0 or published):
        payload = output.read_bytes()
        checksum = hashlib.sha256(payload).hexdigest()
        expected = publication.get('sha256') or report.get('output_sha256')
        if expected and expected != checksum:
            raise RuntimeError('产物 SHA-256 与 FileForge 回执不一致')
        result.update(artifact=payload, name=source.stem+'.'+target, sha256=checksum, mime=mimetypes.guess_type(output.name)[0] or 'application/octet-stream')
        if route['id'].startswith('convert-') and target != 'xlsx':
            result['verify_args'] = ['verify', *args[1:], '--against', str(output.relative_to(source.parent))]
    return result


def report_text(report):
    if isinstance(report.get('text'), str):
        return report['text']
    document = report.get('document') or {}
    if isinstance(document.get('text'), str):
        return document['text']
    if report.get('table'):
        return '\n'.join('\t'.join(row) for row in report['table']['rows'])
    return json.dumps(report, ensure_ascii=False, indent=2)
