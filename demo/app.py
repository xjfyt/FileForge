"""Streamlit workbench for FileForge's real extraction, conversion and render routes."""
import html
import io
import json
import os
import re
from pathlib import Path
import shlex
import zipfile

import pandas as pd
from PIL import Image
import streamlit as st

from fileforge_bridge import (
    DATA, FORMATS, convert, find_binary, infer_format, invoke,
    read_arguments, render_tools, report_text, route_catalog, store, temporary_name,
)

st.set_page_config(page_title='FileForge · 文档工作台', page_icon='📄', layout='wide', initial_sidebar_state='expanded')
st.html('<style>'+Path(__file__).with_name('style.css').read_text()+'</style>')


@st.cache_data(show_spinner=False)
def inspect(binary, source, binary_revision):
    """Cache detection against the selected source and binary revision."""
    return invoke(binary, Path(source), ['inspect', Path(source).name, '--sha256'])


def render_setup(binary, binary_revision):
    engine_settings = ('PATH', 'PATHEXT', 'ProgramFiles', 'ProgramFiles(x86)', 'FILEFORGE_SOFFICE',
                       'FILEFORGE_DECKCRAFT', 'FILEFORGE_POPPLER_BIN', 'FILEFORGE_WORDCRAFT')
    signature = (binary_revision, Path.home(),
                 tuple(os.environ.get(name) for name in engine_settings))
    cached = st.session_state.get('render-setup')
    if cached is None or cached[0] != signature:
        DATA.mkdir(parents=True, exist_ok=True)
        result = invoke(binary, DATA/'capabilities', ['capabilities'])
        caps = result['report']
        if result['exit_code'] != 0 or caps.get('status') == 'failed':
            raise RuntimeError(f"读取 FileForge 能力失败 {caps.get('diagnostics', [])}")
        try:
            tools, diagnostic = render_tools(binary, caps), None
        except (RuntimeError, OSError) as error:
            tools, diagnostic = {}, str(error)
        cached = (signature, caps, tools, diagnostic)
        st.session_state['render-setup'] = cached
    return cached[1:]


def refresh_render_setup():
    st.session_state.pop('render-setup', None)


def title(text, subtitle=''):
    st.html('<div class="ff-section-title">'+html.escape(text)+'</div>'+
            ('<div class="ff-subtle">'+html.escape(subtitle)+'</div>' if subtitle else ''))


def result_status(result):
    report = result['report']
    publication = report.get('publication') or {}
    published = publication.get('published') is True
    if published:
        detail = '目录持久性未确认，详见回执。' if publication.get('state') == 'published_not_durable' else ''
        st.success('文件已生成，可以下载。'+detail)
    elif result['exit_code'] == 0:
        suffix = f' · {len(result["files"])} 个产物' if result.get('files') else ''
        st.success(f'处理完成 · {result["duration_ms"]} ms'+suffix)
    elif result['exit_code'] == 5:
        st.warning('已返回部分可读页面，请查看失败页诊断。')
    else:
        for diag in report.get('diagnostics', []):
            st.error(f'{diag["code"]}：{diag["message"]}')
        if not report.get('diagnostics'):
            st.error(f'工具返回退出码 {result["exit_code"]}')
    notices = report.get('notices', [])
    if notices:
        with st.expander(f'能力说明（{len(notices)}）'):
            for item in notices:
                st.caption(item['code'])
                st.text(item['message'])
    warnings = report.get('warnings', []) + report.get('losses', [])
    if warnings:
        with st.expander(f'警告与损失说明（{len(warnings)}）'):
            for item in warnings:
                st.caption(item['code'])
                st.text(item['message'])


def diagnostics(result, key):
    with st.expander('技术详情 · JSON / 实际调用命令'):
        st.code(shlex.join(result['command']), language='bash')
        st.json(result['report'], expanded=False)
        if result.get('stderr'):
            st.text(result['stderr'])
        st.download_button('下载 JSON 报告', json.dumps(result['report'], ensure_ascii=False, indent=2), file_name=source.stem+'-report.json', mime='application/json', key='report-'+key)


def preview(source, fmt):
    try:
        if fmt == 'pdf':
            st.pdf(source.read_bytes(), height=650)
        elif fmt in {'png', 'jpeg', 'webp', 'gif'}:
            image = Image.open(source)
            if image.width * image.height > 32_000_000:
                st.info('图片像素过大，跳过预览。')
            else:
                st.image(image, caption=source.name, width='stretch')
        elif fmt in {'csv', 'tsv'}:
            encoding = st.selectbox('预览编码', ['utf-8', 'gbk', 'gb18030', 'utf-16le', 'utf-16be'], key='preview-encoding')
            frame = pd.read_csv(source, sep=',' if fmt == 'csv' else '\t', encoding=encoding, dtype=str, keep_default_na=False, nrows=200)
            st.dataframe(frame, width='stretch', hide_index=True)
            st.caption('前 200 行 · 不计算公式')
        elif fmt == 'xlsx':
            with pd.ExcelFile(source, engine='openpyxl') as book:
                name = st.selectbox('预览工作表', book.sheet_names, key='preview-sheet')
                st.dataframe(pd.read_excel(book, sheet_name=name, nrows=200, dtype=str).fillna(''), width='stretch', hide_index=True)
            st.caption('前 200 行已有值 · 不还原打印布局')
        elif fmt == 'text':
            with source.open('rb') as stream:
                text = stream.read(1024*1024).decode('utf-8-sig', errors='replace')
            if source.suffix.lower() == '.md':
                st.markdown(text, unsafe_allow_html=False)
            else:
                st.code(text, language=None)
        else:
            thumb = None
            if fmt in {'pptx', 'docx'}:
                with zipfile.ZipFile(source) as package:
                    for item in package.infolist():
                        if item.filename.lower() in {'docprops/thumbnail.jpeg', 'docprops/thumbnail.jpg', 'docprops/thumbnail.png'} and item.file_size <= 2*1024*1024:
                            with package.open(item) as stream:
                                thumb = stream.read(2*1024*1024+1)
                            break
            if thumb:
                image = Image.open(io.BytesIO(thumb))
                if image.width*image.height <= 4_000_000:
                    st.image(image, caption='文件内嵌缩略图 · 不代表完整逐页预览', width='content')
            st.info('完整逐页预览已跳过。可切换到「读取」「解析」，或在「转换」中导出 PNG / JPEG 页图。')
    except Exception as error:
        st.info(f'此文件无法直接预览，已跳过：{error}')


def structure(report):
    book = report.get('workbook')
    if book:
        sheets = book.get('sheets', [])
        st.caption(f'{len(sheets)} 张工作表 · {sum(len(s["cells"]) for s in sheets)} 个已存储单元格 · 不计算公式')
        for sheet in sheets:
            title(sheet['name'])
            rows = [{'行': c['row'], '列': c['column'], '值': (c.get('value') or {}).get('value'), '公式': c.get('formula'), '样式': c.get('style_index')} for c in sheet['cells'][:500]]
            st.dataframe(pd.DataFrame(rows), width='stretch', hide_index=True)
    elif report.get('table'):
        st.dataframe(pd.DataFrame(report['table']['rows'][:500]), width='stretch', hide_index=True)
    elif report.get('presentation'):
        presentation = report['presentation']
        st.caption(f'{len(presentation["slides"])} 张幻灯片 · 按源顺序提取本地存储内容')
        for slide in presentation['slides']:
            with st.expander(f'幻灯片 {slide["index"]}'+(' · 隐藏' if slide['hidden'] else ''), expanded=slide['index'] == 1):
                for block in slide['blocks']:
                    if block['kind'] == 'paragraph':
                        st.text(block.get('text', ''))
                    elif block['kind'] == 'picture':
                        st.caption('图片引用 · '+block.get('part', '')+'（不是整页渲染）')
                    else:
                        st.json(block, expanded=False)
    else:
        doc = report.get('document') or {}
        if doc.get('pages'):
            st.caption(f'总页数：{doc["page_count"]} · {doc["pdf_type"]}')
            for page in doc['pages']:
                with st.expander(f'第 {page["page"]} 页'):
                    st.text(page['text'])
        elif doc.get('blocks'):
            for block in doc['blocks']:
                if block.get('text'):
                    st.text(block['text'])
                else:
                    st.json(block, expanded=False)
        else:
            st.json(doc or report, expanded=False)


def output_view(result):
    st.html('<div class="ff-result-head">转换结果</div>')
    result_status(result)
    if 'artifact' not in result:
        return
    st.download_button(('打包下载全部页图' if len(result.get('files', [])) > 1 else '下载 '+result['name']),
                       result['artifact'], file_name=result['name'], mime=result['mime'], type='primary', icon=':material/download:')
    if result.get('files'):
        files = result['files']
        images = [v for v in files if Path(v['name']).suffix in {'.png', '.jpg', '.jpeg'}]
        if images:
            st.caption(f'已一次导出 {len(images)} 页；全部页图包含在上方下载中。')
            if len(images) > 1:
                with st.expander('页图总览'):
                    for offset in range(0, len(images), 4):
                        for column, item in zip(st.columns(4), images[offset:offset+4]):
                            column.image(item['path'], caption=f'第 {item["source_page"]} 页', width='stretch')
            selected = st.selectbox('查看生成页图', images, format_func=lambda v: f'第 {v["source_page"]} 页 · {v["width"]} × {v["height"]}', key='output-page')
            st.image(selected['path'], width='stretch')
            if len(files) > 1:
                st.download_button('下载当前页', Path(selected['path']).read_bytes(), file_name=source.stem+'-'+selected['name'], key='download-page')
        elif result['mime'] == 'application/pdf':
            st.pdf(result['artifact'], height=600)
    else:
        target = Path(result['name']).suffix
        if target == '.html':
            content = result['artifact'].decode('utf-8')
            body = re.search(r'<body[^>]*>([\s\S]*)</body>', content, re.I)
            st.html('<div class="ff-html-preview">'+(body.group(1) if body else html.escape(content))+'</div>')
        elif target == '.md':
            st.markdown(result['artifact'].decode('utf-8'), unsafe_allow_html=False)
        elif target in {'.txt', '.csv', '.tsv'}:
            st.code(result['artifact'].decode('utf-8'), language=None)
        elif target in {'.png', '.jpeg', '.webp'}:
            st.image(result['artifact'])
    with st.expander('产物摘要'):
        st.code(result['sha256'], language=None)


st.html('<div class="ff-topline"><span>FILEFORGE / PLAYGROUND</span><span class="ff-local">● 本机运行</span></div>')
st.title('文档工作台')
st.html('<div class="ff-page-description">预览、读取和转换本地文档。</div>')
try:
    binary = find_binary()
    info = binary.stat()
    binary_revision = (str(binary), info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)
    caps, tools, engine_diagnostic = render_setup(binary, binary_revision)
except Exception as error:
    st.error(str(error))
    st.code('./demo/start.sh', language='bash')
    st.stop()

with st.sidebar:
    st.html('<div class="ff-brand"><span class="ff-brand-mark">F</span><div><strong>FileForge</strong><small>DOCUMENT WORKSPACE</small></div></div>')
    method = st.radio('文件来源', ['测试数据', '上传文件'], horizontal=True)
    source, checksum = None, None
    try:
        if method == '测试数据':
            query = st.text_input('搜索文件名', placeholder='搜索名称或格式，例如 pptx')
            with st.expander('样本目录'):
                folder = Path(st.text_input('测试目录', os.environ.get('FILEFORGE_SAMPLES', '/Users/xjfyt/Desktop/Data/test_data'))).expanduser().resolve()
            samples = [p for p in sorted(folder.rglob('*')) if p.is_file() and not p.is_symlink() and p.resolve().is_relative_to(folder) and not temporary_name(p.name) and query.lower() in str(p.relative_to(folder)).lower()] if folder.is_dir() else []
            sample = st.selectbox('测试文件', samples, index=None, placeholder='选择文档开始体验', format_func=lambda p: str(p.relative_to(folder)))
            st.caption(f'{len(samples)} 个匹配样本 · 原文件保持不变')
            if sample:
                if sample.stat().st_size > 64*1024*1024:
                    raise ValueError('文件超过 64 MiB，跳过')
                source, checksum = store(sample.name, sample.read_bytes())
        else:
            uploaded = st.file_uploader('上传文档或图片', max_upload_size=64)
            if uploaded:
                source, checksum = store(uploaded.name, uploaded.getvalue())
    except Exception as error:
        st.error(str(error))
    st.divider()
    with st.expander('高级设置与能力'):
        compatibility = st.selectbox('OOXML 兼容策略', ['lossy', 'strict'], format_func=lambda v: '兼容模式（记录省略内容）' if v == 'lossy' else '严格模式（不支持即拒绝）')
        st.caption('FileForge 路径')
        st.code(str(binary), language=None)
        st.caption('已有渲染工具 · 仅在转换页图时调用')
        st.button('刷新渲染引擎', on_click=refresh_render_setup)
        if engine_diagnostic:
            st.warning(engine_diagnostic)
        st.json({k: bool(v) if k in {'office', 'deckcraft', 'poppler'} else v for k, v in tools.items()}, expanded=False)
        st.json(caps, expanded=False)
    st.caption('预览保持轻量；转换连接 FileForge 的实际能力。')

if source is None:
    with st.container(key='workspace'):
        st.html('<div class="ff-empty"><div class="ff-empty-symbol">↗</div><h2>从一份文件开始。</h2><p>从左侧选取测试样本，或上传自己的文档。<br>处理结果和生成文件都留在本机。</p></div>')
        cols = st.columns(4)
        for column, (label, copy) in zip(cols, [('基础预览', 'PDF、图片、文本与表格'), ('读取正文', '保留正文与源页码证据'), ('解析结构', '工作表、幻灯片与内容块'), ('格式转换', '文档表示与逐页图片导出')]):
            with column:
                st.html('<div class="ff-feature"><strong>'+label+'</strong><p>'+copy+'</p></div>')
    st.stop()

try:
    inspected = inspect(str(binary), str(source), binary_revision)
except Exception as error:
    st.error(str(error))
    st.stop()
fmt = infer_format(inspected['report'], source.name)
if fmt not in FORMATS and fmt != 'gif':
    fmt = 'unknown'
current_file = (str(source), binary_revision)
if st.session_state.get('current-file') != current_file:
    st.session_state['current-file'] = current_file
    for key in ['read-result', 'parse-result', 'convert-result', 'verify-result', 'output-page']:
        st.session_state.pop(key, None)
available = route_catalog(fmt, caps, tools)
with st.container(key='file-summary'):
    label = html.escape(fmt.upper())
    size = source.stat().st_size
    size_label = f'{size/1048576:.2f} MB' if size >= 1048576 else f'{size/1024:.1f} KB'
    st.html('<div class="ff-file-head"><span class="ff-file-icon '+html.escape(fmt)+'">'+label+'</span><div><div class="ff-file-name">'+html.escape(source.name)+'</div><div class="ff-file-meta">'+size_label+' &nbsp;·&nbsp; 内容识别 '+html.escape(inspected['report'].get('input', {}).get('detected_format', 'unknown'))+' &nbsp;·&nbsp; 本地工作副本</div></div></div>')
    badges = '<span class="ff-badge">'+('图片信息' if fmt in {'png', 'jpeg', 'webp'} else '存储内容读取')+'</span>' if fmt in FORMATS else ''
    if any(r['id'].startswith('render-') for r in available):
        ready = any(r['id'].startswith('render-') and r['available'] for r in available)
        badges += '<span class="ff-badge'+('' if ready else ' wait')+'">'+('页图转换可用' if ready else '页图转换需配置引擎')+'</span>'
    st.html('<div class="ff-badges">'+badges+'</div>')
    with st.expander('文件探测与 SHA-256'):
        st.code(checksum, language=None)
        st.json(inspected['report'], expanded=False)

with st.container(key='workspace'):
    preview_tab, read_tab, parse_tab, convert_tab = st.tabs(['预览', '读取', '解析', '转换'])
    with preview_tab:
        title('文件预览', '使用浏览器或 Python 展示已有内容；不为预览启动 Office 渲染。')
        preview(source, fmt)
    with read_tab:
        title('读取正文', '提取文件内已存储的文字；扫描页不自动执行 OCR。')
        read_pages = st.text_input('PDF 页码（选填）', placeholder='例如 1,3-5；留空读取全部', key='read-pages') if fmt == 'pdf' else ''
        partial = st.checkbox('允许 PDF 部分页读取', key='read-partial') if fmt == 'pdf' else False
        read_encoding = st.selectbox('文本编码', ['utf-8', 'gbk', 'gb18030', 'utf-16le', 'utf-16be'], key='read-encoding') if fmt in {'csv', 'tsv'} else 'utf-8'
        if st.button('读取正文', type='primary', icon=':material/subject:'):
            with st.spinner('正在读取…'):
                try:
                    st.session_state['read-result'] = invoke(binary, source, read_arguments(source, fmt, pages=read_pages, encoding=read_encoding, partial=partial), compatibility)
                except Exception as error:
                    st.error(str(error))
        if result := st.session_state.get('read-result'):
            result_status(result)
            if result['exit_code'] in {0, 5}:
                text = report_text(result['report'])
                st.text_area('正文结果', text, height=420)
                st.download_button('下载正文 TXT', text, file_name=source.stem+'.txt', mime='text/plain')
            diagnostics(result, 'read')
    with parse_tab:
        title('拆解文档结构', '查看工作表、单元格、幻灯片或正文块。')
        chosen = st.selectbox('解析格式', ['unknown', *FORMATS], index=(['unknown', *FORMATS].index(fmt) if fmt in FORMATS else 0))
        sheet = st.text_input('工作表名称（选填）', key='parse-sheet') if chosen == 'xlsx' else ''
        region = st.text_input('单元格范围（选填）', placeholder='A1:D8', key='parse-range') if chosen == 'xlsx' else ''
        pages = st.text_input('PDF 页码（选填）', key='parse-pages') if chosen == 'pdf' else ''
        parse_encoding = st.selectbox('文本编码', ['utf-8', 'gbk', 'gb18030', 'utf-16le', 'utf-16be'], key='parse-encoding') if chosen in {'csv', 'tsv'} else 'utf-8'
        if st.button('解析结构', type='primary', disabled=chosen == 'unknown', icon=':material/account_tree:'):
            with st.spinner('正在解析…'):
                try:
                    st.session_state['parse-result'] = invoke(binary, source, read_arguments(source, chosen, parse=True, pages=pages, sheet=sheet, region=region, encoding=parse_encoding), compatibility)
                except Exception as error:
                    st.error(str(error))
        if result := st.session_state.get('parse-result'):
            result_status(result)
            if result['exit_code'] in {0, 5}:
                structure(result['report'])
            diagnostics(result, 'parse')
    with convert_tab:
        title('转换成你需要的格式', '文字、表格与页图路线按当前文件开放，生成后即可下载。')
        if not available:
            st.info('当前文件没有已接入的转换路线，可继续读取或解析。')
        else:
            route = st.selectbox('目标格式', available, format_func=lambda v: v['label']+(' · 需配置引擎' if not v['available'] else ''))
            st.caption(route['engine'])
            rendering = route['id'].startswith('render-')
            if not route['available']:
                st.warning(route['reason']+'。这是本机引擎配置问题，不是文件格式不支持。')
            form_key = 'convert-options-' + route['id'] + '-' + route.get('backend', 'fileforge')
            with st.form(form_key, border=False):
                convert_sheet = st.text_input('工作表名称（留空按工作簿打印设置）' if rendering else '工作表名称（留空使用首表）', key='convert-sheet') if fmt == 'xlsx' else ''
                convert_range = st.text_input('单元格范围（选填）', placeholder='A1:D8；页图/PDF 区域导出需填写工作表名称', key='convert-range') if fmt == 'xlsx' else ''
                slides, max_side = '', 1600
                if rendering and route['target'] != 'pdf':
                    page_column, size_column = st.columns(2)
                    with page_column:
                        slides = st.text_input('导出页码（默认全部）', value='', placeholder='全部页面；也可填 1,3-5', key='render-pages')
                    with size_column:
                        max_side = st.select_slider('图片最长边', options=[800, 1200, 1600, 2400, 3200, 4096], value=1600)
                elif fmt == 'pptx' and not rendering:
                    slides = st.text_input('幻灯片序号（选填）', placeholder='例如 1,3-5', key='convert-slides')
                if rendering:
                    st.caption('默认一次导出全部页面。指定页码按导出 PDF 的页序；多页自动打包 ZIP，支持总览、逐页预览与下载。')
                preserve = st.checkbox('保留公式式文本（可能被电子表格软件解释为公式）', key='preserve') if fmt in {'csv', 'tsv'} or fmt == 'xlsx' and route['target'] == 'md' else False
                submitted = st.form_submit_button('开始转换', type='primary', disabled=not route['available'], icon=':material/swap_horiz:')
            if submitted:
                with st.spinner('正在生成页图，首次运行可能需要几秒钟…' if rendering else '正在转换…'):
                    try:
                        st.session_state['convert-result'] = convert(
                            binary, source, fmt, route, compatibility, convert_sheet, convert_range,
                            slides, preserve, max_side, tools=tools)
                        st.session_state.pop('verify-result', None)
                        st.session_state.pop('output-page', None)
                    except Exception as error:
                        st.error(str(error))
            if result := st.session_state.get('convert-result'):
                output_view(result)
                if result.get('verify_args') and st.button('核对转换字节'):
                    try:
                        st.session_state['verify-result'] = invoke(binary, source, result['verify_args'], compatibility)
                    except Exception as error:
                        st.error(str(error))
                diagnostics(result, 'convert')
            if checked := st.session_state.get('verify-result'):
                result_status(checked)
                diagnostics(checked, 'verify')

st.html('<div class="ff-footer"><span>FILEFORGE · LOCAL WORKSPACE</span><span>原始文件不变 · 警告与损失保留 · 产物可核对</span></div>')
