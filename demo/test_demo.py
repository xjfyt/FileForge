"""End-to-end checks against the actual CLI and Streamlit application."""
import hashlib
import io
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch
import zipfile

from fileforge_bridge import REPO, convert, find_binary, infer_format, invoke, read_arguments, render_tools, route_catalog, routes, store


class BridgeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.binary = find_binary()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.folder = Path(self.tmp.name).resolve()

    def tearDown(self):
        self.tmp.cleanup()

    def test_csv_html_roundtrip_and_exact_verification(self):
        path, original = store('中文 # 费用.csv', '项目,金额\n开发,12\n'.encode(), self.folder)
        result = convert(self.binary, path, 'csv', routes('csv')[0])
        self.assertEqual(result['exit_code'], 0)
        self.assertIn('开发', result['artifact'].decode())
        self.assertEqual(hashlib.sha256(result['artifact']).hexdigest(), result['sha256'])
        checked = invoke(self.binary, path, result['verify_args'])
        self.assertEqual(checked['exit_code'], 0, checked['report'])
        self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), original)
        self.assertEqual(Path(result['command'][0]), self.binary)

    def test_csv_binary_xlsx_receipt_and_exact_text_cells(self):
        path, _ = store('table.csv', b'name,value\nalpha,001\n', self.folder)
        route = next(r for r in routes('csv') if r['target'] == 'xlsx')
        result = convert(self.binary, path, 'csv', route)
        self.assertIn('artifact', result, result['report'])
        self.assertIn(result['exit_code'], [0, 1])
        with zipfile.ZipFile(io.BytesIO(result['artifact'])) as archive:
            self.assertIsNone(archive.testzip())
            self.assertIn(b'001', archive.read('xl/worksheets/sheet1.xml'))
        if result['exit_code'] == 1:
            self.assertTrue(result['report']['publication']['published'])
            self.assertEqual(result['report']['publication']['state'], 'published_not_durable')

    def test_same_name_different_uploads_do_not_overwrite(self):
        first, _ = store('notes.md', b'FIRST', self.folder)
        second, _ = store('notes.md', b'SECOND', self.folder)
        self.assertNotEqual(first, second)
        self.assertEqual(first.read_bytes(), b'FIRST')
        result = invoke(self.binary, second, read_arguments(second, 'text'))
        self.assertEqual(result['report']['text'], 'SECOND')

    def test_unknown_xlsx_is_not_claimed_as_standard_workbook(self):
        path, _ = store('unknown.xlsx', b'\x89\x7d\x1c\xd3not-a-workbook', self.folder)
        result = invoke(self.binary, path, ['inspect', path.name])
        self.assertEqual(infer_format(result['report'], path.name), 'unknown')
        self.assertEqual(routes('unknown'), [])

    def test_explicit_invalid_binary_does_not_fall_back_to_stale_build(self):
        with patch.dict(os.environ, {'FILEFORGE_BIN': str(self.folder/'missing')}):
            with self.assertRaises(FileNotFoundError):
                find_binary()

    def test_render_range_requires_sheet_instead_of_silently_exporting_whole_book(self):
        source, _ = store('book.xlsx', b'test', self.folder)
        route = {'id': 'render-pdf', 'target': 'pdf', 'backend': 'libreoffice', 'available': True}
        with self.assertRaisesRegex(ValueError, '工作表名称'):
            convert(self.binary, source, 'xlsx', route, region='A1:D8')

    def test_native_routes_remain_engine_free(self):
        for fmt in ['pdf', 'doc', 'ppt', 'xls', 'odt', 'rtf']:
            self.assertEqual(routes(fmt), [])
        for fmt in ['text', 'csv', 'xlsx', 'docx', 'pptx']:
            self.assertTrue(all(r['id'].startswith(('convert-', 'extract-')) for r in routes(fmt)))

    def test_pptx_render_support_is_visible_when_dependencies_are_missing(self):
        path, _ = store('capabilities.txt', b'hello', self.folder)
        caps = invoke(self.binary, path, ['capabilities'])['report']
        catalog = route_catalog('pptx', caps, {'office': None, 'deckcraft': None, 'poppler': None,
                                              'pdfinfo': False, 'pdftoppm': False})
        png = next(r for r in catalog if r['id'] == 'render-png')
        self.assertFalse(png['available'])
        self.assertIn('pdfinfo', png['reason'])
        self.assertTrue(next(r for r in catalog if r['id'] == 'convert-html')['available'])

    def test_render_catalog_uses_cli_preflight_dependencies(self):
        root = self.folder/'预检 引擎'
        root.mkdir()
        suffix = '.exe' if os.name == 'nt' else ''
        deck = root/f'deckcraft-cli{suffix}'
        for executable in [deck, root/f'pdfinfo{suffix}']:
            executable.write_bytes(b'filesystem preflight must not execute this')
            executable.chmod(0o700)
        caps = invoke(self.binary, deck, ['capabilities'])['report']
        with patch.dict(os.environ, {'FILEFORGE_DECKCRAFT': str(deck), 'FILEFORGE_POPPLER_BIN': str(root)}):
            tools = render_tools(self.binary, caps)
        self.assertEqual(tools['deckcraft'], str(deck))
        self.assertTrue(any((r['backend'], r['from'], r['to']) == ('deckcraft', 'pptx', 'pdf')
                            for r in tools['routes']))
        catalog = route_catalog('pptx', caps, tools)
        pdf = next(r for r in catalog if r['id'] == 'render-pdf')
        png = next(r for r in catalog if r['id'] == 'render-png')
        self.assertEqual(pdf['backend'], 'deckcraft')
        self.assertTrue(pdf['available'])
        self.assertFalse(png['available'])
        self.assertIn('pdftoppm', png['reason'])
        if any(route.get('name') == 'deckcraft-native' and route['available']
               for route in caps['rendering'].get('native_office', [])):
            self.assertEqual(catalog[0]['id'], 'render-deckcraft-native-png')

    def test_native_pdf_selected_pages_without_poppler(self):
        fixture = REPO/'contracts/cli-consumer-v1/fixtures/selected.pdf'
        source, checksum = store(fixture.name, fixture.read_bytes(), self.folder)
        caps = invoke(self.binary, source, ['capabilities'])['report']
        catalog = route_catalog('pdf', caps, {'pdfinfo': False, 'pdftoppm': False})
        if not caps['rendering'].get('native_pdf', {}).get('available'):
            self.assertFalse(any(route.get('backend') == 'hayro' for route in catalog))
            self.skipTest('当前二进制未启用原生 PDF 渲染')
        self.assertEqual(catalog[0]['id'], 'render-hayro-png')
        self.assertFalse(next(route for route in catalog if route['id'] == 'render-png')['available'])
        with patch('fileforge_bridge.render_tools', side_effect=AssertionError('native render must not preflight')):
            result = convert(self.binary, source, 'pdf', catalog[0], slides='4,1', max_side=800)
        self.assertEqual(result['exit_code'], 0, result['report'])
        self.assertEqual(result['report']['pages_selected'], [1, 4])
        self.assertEqual(result['mime'], 'application/zip')
        self.assertNotIn('--poppler-bin', result['command'])
        self.assertNotIn('--trusted-input', result['command'])
        with zipfile.ZipFile(io.BytesIO(result['artifact'])) as package:
            self.assertIsNone(package.testzip())
            for item in result['files']:
                self.assertEqual(hashlib.sha256(package.read(item['name'])).hexdigest(), item['sha256'])
        self.assertEqual(hashlib.sha256(source.read_bytes()).hexdigest(), checksum)

    def test_native_pptx_renders_without_external_engines(self):
        fixture = REPO/'crates/fileforge-cli/tests/fixtures/native-office-visible-slides.pptx'
        source, checksum = store(fixture.name, fixture.read_bytes(), self.folder)
        caps = invoke(self.binary, source, ['capabilities'])['report']
        catalog = route_catalog('pptx', caps, {'office': None, 'deckcraft': None, 'pdfinfo': False, 'pdftoppm': False})
        if not any(route.get('name') == 'deckcraft-native' and route['available']
                   for route in caps['rendering'].get('native_office', [])):
            self.assertFalse(any(route.get('backend') == 'deckcraft-native' for route in catalog))
            self.skipTest('当前二进制未启用原生 PPTX 渲染')
        self.assertEqual(catalog[0]['id'], 'render-deckcraft-native-png')
        jpeg_route = next(route for route in catalog if route['id'] == 'render-deckcraft-native-jpg')
        pdf_route = next(route for route in catalog if route['id'] == 'render-deckcraft-native-pdf')
        with patch('fileforge_bridge.render_tools', side_effect=AssertionError('native render must not preflight')):
            jpeg = convert(self.binary, source, 'pptx', jpeg_route, slides='2', max_side=800)
            pdf = convert(self.binary, source, 'pptx', pdf_route)
        for result in (jpeg, pdf):
            self.assertEqual(result['exit_code'], 0, result['report'])
            self.assertIn('--trusted-input', result['command'])
            self.assertNotIn('--office-exe', result['command'])
            self.assertNotIn('--poppler-bin', result['command'])
            self.assertEqual(hashlib.sha256(result['artifact']).hexdigest(), result['sha256'])
        self.assertEqual([item['source_page'] for item in jpeg['files']], [2])
        self.assertTrue(jpeg['artifact'].startswith(b'\xff\xd8'))
        self.assertTrue(pdf['artifact'].startswith(b'%PDF-'))
        self.assertEqual(hashlib.sha256(source.read_bytes()).hexdigest(), checksum)


class RenderTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ.get('FILEFORGE_SAMPLES', '/Users/xjfyt/Desktop/Data/test_data')).resolve()
        cls.sample = root/'pptx/云栖大会介绍-重点2026.pptx'
        tools = render_tools()
        if not cls.sample.is_file() or not tools['office'] or not tools['pdftoppm']:
            raise unittest.SkipTest('真实 PPTX 或本机渲染工具不可用')
        cls.binary = find_binary()

    def test_real_pptx_png_zip_jpeg_and_rejection_use_fileforge_render(self):
        from PIL import Image
        with tempfile.TemporaryDirectory() as directory:
            source, checksum = store(self.sample.name, self.sample.read_bytes(), Path(directory).resolve())
            caps = invoke(self.binary, source, ['capabilities'])['report']
            catalog = route_catalog('pptx', caps)
            png = next(r for r in catalog if r['id'] == 'render-png')
            whole = convert(self.binary, source, 'pptx', png, max_side=800)
            self.assertEqual(whole['exit_code'], 0, whole['report'])
            count = whole['report']['page_count']
            self.assertGreater(count, 3)
            self.assertEqual(whole['report']['pages_selected'], list(range(1, count+1)))
            self.assertEqual([v['source_page'] for v in whole['files']], list(range(1, count+1)))
            self.assertNotIn('--pages', whole['command'])
            with zipfile.ZipFile(io.BytesIO(whole['artifact'])) as archive:
                self.assertEqual(len(archive.namelist()), count+1)
            result = convert(self.binary, source, 'pptx', png, slides='3,1', max_side=800)
            self.assertEqual(result['exit_code'], 0, result['report'])
            self.assertIn('render', result['command'])
            self.assertEqual([v['source_page'] for v in result['files']], [1, 3])
            self.assertEqual(result['mime'], 'application/zip')
            with zipfile.ZipFile(io.BytesIO(result['artifact'])) as archive:
                self.assertEqual(set(archive.namelist()), {'page-0001.png', 'page-0003.png', 'manifest.json'})
                for name in ['page-0001.png', 'page-0003.png']:
                    image = Image.open(io.BytesIO(archive.read(name)))
                    image.load()
                    self.assertEqual(max(image.size), 800)
            jpg = next(r for r in catalog if r['id'] == 'render-jpg')
            jpeg = convert(self.binary, source, 'pptx', jpg, slides='2', max_side=800)
            self.assertEqual(jpeg['exit_code'], 0, jpeg['report'])
            self.assertEqual(Image.open(io.BytesIO(jpeg['artifact'])).format, 'JPEG')
            rejected = convert(self.binary, source, 'pptx', png, slides='1,1')
            self.assertNotEqual(rejected['exit_code'], 0)
            self.assertNotIn('artifact', rejected)
            self.assertEqual(hashlib.sha256(source.read_bytes()).hexdigest(), checksum)


class StreamlitTests(unittest.TestCase):
    def test_engine_preflight_is_cached_and_refreshes(self):
        from streamlit.testing.v1 import AppTest
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {'FILEFORGE_SAMPLES': directory}):
            with patch('fileforge_bridge.render_tools', wraps=render_tools) as preflight:
                at = AppTest.from_file(str(Path(__file__).with_name('app.py')), default_timeout=20).run()
                self.assertEqual(len(at.exception), 0)
                at.run()
                self.assertEqual(preflight.call_count, 1)
                next(button for button in at.button if button.label == '刷新渲染引擎').click().run()
                self.assertEqual(len(at.exception), 0)
                self.assertEqual(preflight.call_count, 2)
                with patch.dict(os.environ, {'FILEFORGE_POPPLER_BIN': str(Path(directory)/'new-env')}):
                    at.run()
                    self.assertEqual(len(at.exception), 0)
                    self.assertEqual(preflight.call_count, 3)

    def test_native_pdf_remains_convertible_after_external_preflight_failure(self):
        from streamlit.testing.v1 import AppTest
        fixture = REPO/'contracts/cli-consumer-v1/fixtures/selected.pdf'
        caps = invoke(find_binary(), fixture, ['capabilities'])['report']
        if not caps['rendering'].get('native_pdf', {}).get('available'):
            self.skipTest('当前二进制未启用原生 PDF 渲染')
        with tempfile.TemporaryDirectory() as directory:
            sample = Path(directory).resolve()/fixture.name
            sample.write_bytes(fixture.read_bytes())
            with patch.dict(os.environ, {'FILEFORGE_SAMPLES': str(sample.parent)}):
                with patch('fileforge_bridge.render_tools', side_effect=RuntimeError('预检超时')) as preflight:
                    at = AppTest.from_file(str(Path(__file__).with_name('app.py')), default_timeout=20).run()
                    next(option for option in at.selectbox if option.label == '测试文件').select(sample).run()
                    route = next(option for option in at.selectbox if option.label == '目标格式')
                    self.assertEqual(route.value['id'], 'render-hayro-png')
                    self.assertIn('预检超时', [warning.value for warning in at.warning])
                    next(button for button in at.button if button.label == '开始转换').click().run()
                    self.assertEqual(len(at.exception), 0)
                    self.assertEqual(preflight.call_count, 1)
                    result = at.session_state['convert-result']
                    self.assertEqual(result['exit_code'], 0, result['report'])
                    self.assertEqual(result['report']['pages_selected'], [1, 2, 3, 4])
                    self.assertEqual(result['mime'], 'application/zip')

    def test_render_submission_does_not_switch_backends_on_environment_change(self):
        from streamlit.testing.v1 import AppTest
        fixture = REPO/'contracts/cli-consumer-v1/fixtures/selected.pdf'
        caps = invoke(find_binary(), fixture, ['capabilities'])['report']
        if not caps['rendering'].get('native_pdf', {}).get('available'):
            self.skipTest('当前二进制未启用原生 PDF 渲染')
        tools_ready = {'poppler': 'poppler', 'pdfinfo': True, 'pdftoppm': True}
        with tempfile.TemporaryDirectory() as directory:
            sample = Path(directory).resolve()/fixture.name
            sample.write_bytes(fixture.read_bytes())
            with patch.dict(os.environ, {'FILEFORGE_SAMPLES': str(sample.parent)}):
                with patch('fileforge_bridge.render_tools', side_effect=[tools_ready, {}]):
                    at = AppTest.from_file(str(Path(__file__).with_name('app.py')), default_timeout=20).run()
                    next(option for option in at.selectbox if option.label == '测试文件').select(sample).run()
                    route = next(option for option in at.selectbox if option.label == '目标格式')
                    self.assertEqual(route.value['backend'], 'poppler')
                    with patch.dict(os.environ, {'FILEFORGE_POPPLER_BIN': str(sample.parent/'removed')}):
                        next(button for button in at.button if button.label == '开始转换').click().run()
                    self.assertEqual(len(at.exception), 0)
                    self.assertNotIn('convert-result', at.session_state)

    def test_same_path_binary_change_refreshes_inspection_and_clears_results(self):
        from streamlit.testing.v1 import AppTest
        executable = find_binary()
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory).resolve()
            binary = folder/executable.name
            shutil.copy2(executable, binary)
            samples = folder/'samples'
            samples.mkdir()
            sample = samples/'table.csv'
            sample.write_text('name,value\nhello,42\n')
            with patch.dict(os.environ, {'FILEFORGE_BIN': str(binary), 'FILEFORGE_SAMPLES': str(samples)}):
                with patch('fileforge_bridge.invoke', wraps=invoke) as cli:
                    at = AppTest.from_file(str(Path(__file__).with_name('app.py')), default_timeout=20).run()
                    next(option for option in at.selectbox if option.label == '测试文件').select(sample).run()
                    next(button for button in at.button if button.label == '开始转换').click().run()
                    self.assertEqual(at.session_state['convert-result']['exit_code'], 0)
                    info = binary.stat()
                    os.utime(binary, ns=(info.st_atime_ns, info.st_mtime_ns + 2_000_000_000))
                    at.run()
                    self.assertEqual(len(at.exception), 0)
                    self.assertNotIn('convert-result', at.session_state)
                    commands = [call.args[2][0] for call in cli.call_args_list]
                    for command in ('capabilities', 'engine-preflight', 'inspect'):
                        self.assertEqual(commands.count(command), 2)

    def test_select_read_convert_verify_and_skip_office_preview(self):
        from streamlit.testing.v1 import AppTest
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory).resolve()
            (folder/'table.csv').write_text('name,value\nhello,42\n')
            with patch.dict(os.environ, {'FILEFORGE_SAMPLES': str(folder)}):
                at = AppTest.from_file(str(Path(__file__).with_name('app.py')), default_timeout=20).run()
                self.assertEqual(len(at.exception), 0)
                next(v for v in at.selectbox if v.label == '测试文件').select(folder/'table.csv').run()
                self.assertEqual(len(at.exception), 0)
                self.assertGreater(len(at.dataframe), 0)
                next(v for v in at.button if v.label == '读取正文').click().run()
                self.assertEqual(len(at.exception), 0)
                self.assertIn('hello', next(v for v in at.text_area if v.label == '正文结果').value)
                next(v for v in at.button if v.label == '解析结构').click().run()
                self.assertEqual(len(at.exception), 0)
                next(v for v in at.button if v.label == '开始转换').click().run()
                self.assertEqual(len(at.exception), 0)
                self.assertIn('artifact', at.session_state['convert-result'])
                next(v for v in at.button if v.label == '核对转换字节').click().run()
                self.assertEqual(at.session_state['verify-result']['exit_code'], 0)

    def test_real_office_skip_and_pdf_preview_no_app_exception(self):
        from streamlit.testing.v1 import AppTest
        root = Path(os.environ.get('FILEFORGE_SAMPLES', '/Users/xjfyt/Desktop/Data/test_data')).resolve()
        if not root.exists():
            self.skipTest('本机真实语料不可用')
        with patch.dict(os.environ, {'FILEFORGE_SAMPLES': str(root)}):
            at = AppTest.from_file(str(Path(__file__).with_name('app.py')), default_timeout=20).run()
            next(v for v in at.selectbox if v.label == '测试文件').select(root/'docx/云栖大会介绍.docx').run()
            self.assertEqual(len(at.exception), 0)
            self.assertTrue(any('已跳过' in v.value for v in at.info))
            next(v for v in at.button if v.label == '读取正文').click().run()
            self.assertEqual(at.session_state['read-result']['exit_code'], 0)
            next(v for v in at.selectbox if v.label == '测试文件').select(root/'pdf/知识库策略.pdf').run()
            self.assertEqual(len(at.exception), 0)
            self.assertFalse(any('无法直接预览' in v.value for v in at.info), [v.value for v in at.info])
            next(v for v in at.selectbox if v.label == '测试文件').select(root/'pptx/云栖大会介绍-重点2026.pptx').run()
            self.assertEqual(len(at.exception), 0)
            self.assertEqual(next(v for v in at.text_input if v.label == '导出页码（默认全部）').value, '')



if __name__ == '__main__':
    unittest.main()
