#!/usr/bin/env python3
"""Original, offline fixtures and black-box contracts; Python 3.9+ standard library."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
import zipfile

W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
S = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
R = 'http://schemas.openxmlformats.org/package/2006/relationships'
O = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
T = 'http://schemas.openxmlformats.org/package/2006/content-types'
M = 'application/vnd.openxmlformats-officedocument.'


def archive(parts, compressed=False):
    """Fix metadata/order; stored bytes are independent of zlib implementation."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, 'w') as z:
        for name, value in parts:
            info = zipfile.ZipInfo(name, (2000, 1, 1, 0, 0, 0))
            info.create_system = 0
            info.external_attr = 0x20
            info.compress_type = zipfile.ZIP_DEFLATED if compressed else zipfile.ZIP_STORED
            z.writestr(info, value.encode('utf-8') if isinstance(value, str) else value)
    return out.getvalue()


def docx(body, relationships=''):
    parts = [
        ('[Content_Types].xml', f'<Types xmlns="{T}"><Override PartName="/word/document.xml" ContentType="{M}wordprocessingml.document.main+xml"/></Types>'),
        ('_rels/.rels', f'<Relationships xmlns="{R}"><Relationship Id="doc" Type="{O}/officeDocument" Target="word/document.xml"/></Relationships>'),
        ('word/document.xml', f'<w:document xmlns:w="{W}" xmlns:r="{O}"><w:body>{body}</w:body></w:document>'),
    ]
    if relationships:
        parts.append(('word/_rels/document.xml.rels', f'<Relationships xmlns="{R}">{relationships}</Relationships>'))
    return parts


def xlsx(rows, tail=''):
    return [
        ('[Content_Types].xml', f'<Types xmlns="{T}"><Override PartName="/xl/workbook.xml" ContentType="{M}spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{M}spreadsheetml.worksheet+xml"/></Types>'),
        ('_rels/.rels', f'<Relationships xmlns="{R}"><Relationship Id="book" Type="{O}/officeDocument" Target="xl/workbook.xml"/></Relationships>'),
        ('xl/workbook.xml', f'<workbook xmlns="{S}" xmlns:r="{O}"><workbookPr date1904="1"/><sheets><sheet name="雪" sheetId="1" state="hidden" r:id="sheet"/></sheets></workbook>'),
        ('xl/_rels/workbook.xml.rels', f'<Relationships xmlns="{R}"><Relationship Id="sheet" Type="{O}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>'),
        ('xl/worksheets/sheet1.xml', f'<worksheet xmlns="{S}"><sheetData>{rows}</sheetData>{tail}</worksheet>'),
    ]


def fixture_cases():
    """Expectations are authored independently, never learned from CLI output."""
    cases = []

    def add(name, data, fmt, code=0, equals=None, extra=(), contains=None, excludes=None):
        expected = {'outputs': [], 'exit_code': code}
        expected.update(equals or {})
        if code:
            # Error envelopes may omit the payload, but cannot return a partial one.
            no_payload = ['table', 'workbook', 'document']
        else:
            no_payload = []
        cases.append({'id': name, 'file': name + '.bin', 'bytes': data,
                      'args': ['extract', name + '.bin', '--format', fmt, *extra],
                      'exit_code': code, 'equals': expected, 'absent_or_null': no_payload,
                      'contains': contains or {}, 'excludes': excludes or {}})

    for name, data, rows, fmt in [
        ('csv_unicode_bom', '\ufeffname,value\r\n雪,001\r\n😀,=SUM(A1:A2)\r\n'.encode(), [['name', 'value'], ['雪', '001'], ['😀', '=SUM(A1:A2)']], 'csv'),
        ('csv_quotes_ragged', b'a,"b,""c""\r\nnext"\r\nlast,\r\nsolo', [['a', 'b,"c"\r\nnext'], ['last', ''], ['solo']], 'csv'),
        ('csv_empty', b'', [], 'csv'),
        ('csv_bom_only', b'\xef\xbb\xbf', [], 'csv'),
        ('csv_blank_rows', b'\n\n', [[''], ['']], 'csv'),
        ('tsv_controls', '雪\t"a\tb"\n\x1b\t,\n'.encode(), [['雪', 'a\tb'], ['\x1b', ',']], 'tsv'),
        ('csv_explicit_dialect', b'a\tb,c', [['a\tb', 'c']], 'csv'),
    ]:
        add(name, data, fmt, equals={'table.rows': rows, 'table.row_count': len(rows)})
    for name, data, code in [('unterminated', b'ok\n"bad', 2), ('quote_tail', b'"x"z', 2), ('bare_cr', b'a\rb', 2), ('nul', b'a\0b', 2), ('invalid_utf8', b'\xff', 3), ('cell_over_limit', b'x' * 65537, 4), ('columns_over_limit', b',' * 256, 4), ('rows_over_limit', b'\n' * 10001, 4)]:
        add('csv_' + name, data, 'csv', code)
    add('csv_cell_at_limit', b'x' * 65536, 'csv', equals={'table.rows': [['x' * 65536]], 'table.row_count': 1, 'table.column_count': 1})
    add('csv_input_budget', b'a,b', 'csv', 4, extra=('--max-bytes', '2'))

    body = '<w:p><w:r><w:t># 雪 &amp; &lt;script&gt;</w:t><w:tab/><w:t>😀</w:t><w:br/><w:t>end</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>left</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>right</w:t></w:r></w:p></w:tc></w:tr></w:tbl>'
    for compressed in (False, True):
        add('docx_body_' + ('deflated' if compressed else 'stored'), archive(docx(body), compressed), 'docx', equals={'document.text': '# 雪 & <script>\t😀\nend\n\nleft\tright', 'fidelity': 'body_text_only'}, contains={'document.markdown': ['&lt;script&gt;']}, excludes={'document.markdown': ['<script>']})
    links = '<Relationship Id="link" Type="' + O + '/hyperlink" Target="https://example.invalid/original?x=1&amp;y=2" TargetMode="External"/>'
    add('docx_inert_hyperlink', archive(docx('<w:p><w:r><w:t>雪</w:t></w:r><w:hyperlink r:id="link"><w:r><w:t>click😀</w:t></w:r></w:hyperlink></w:p>', links)), 'docx', equals={'document.hyperlinks.0.start_byte': 3, 'document.hyperlinks.0.end_byte': 12, 'document.hyperlinks.0.target': 'https://example.invalid/original?x=1&y=2'}, excludes={'document.markdown': ['https://']})
    add('docx_drawing_unsupported', archive(docx('<w:p><w:r><w:t>NO_PARTIAL_DOCUMENT</w:t><w:drawing/></w:r></w:p>')), 'docx', 3, extra=('--ooxml-compatibility', 'strict'))
    add('docx_missing_relationship', archive(docx('<w:p><w:hyperlink r:id="missing"><w:r><w:t>NO_PARTIAL_DOCUMENT</w:t></w:r></w:hyperlink></w:p>')), 'docx', 2)
    dtd = docx('<w:p><w:r><w:t>&payload;</w:t></w:r></w:p>')
    dtd[2] = (dtd[2][0], '<!DOCTYPE document [<!ENTITY payload SYSTEM "file:///FILEFORGE_NONEXISTENT_SENTINEL">]>' + dtd[2][1])
    add('docx_external_entity_rejected', archive(dtd), 'docx', 3)
    malformed = docx('<w:p><w:r><w:t>broken</w:p>')
    add('docx_malformed_xml', archive(malformed), 'docx', 2)

    rows = '<row r="1"><c r="A1" t="inlineStr"><is><r><t>雪</t></r><r><t>😀</t></r></is></c><c r="B1"><f>1+1</f><v>2</v></c><c r="C1"><f>1+2</f></c><c r="D1" t="b"><v>1</v></c><c r="E1" t="e"><v>#DIV/0!</v></c></row><row r="1048576"><c r="XFD1048576"><v>001.00</v></c></row>'
    for compressed in (False, True):
        add('xlsx_types_' + ('deflated' if compressed else 'stored'), archive(xlsx(rows), compressed), 'xlsx', equals={'workbook.calculation_performed': False, 'workbook.cached_values_freshness': 'unknown', 'workbook.sheets.0.visibility': 'hidden', 'workbook.sheets.0.cells.0.value.value': '雪😀', 'workbook.sheets.0.cells.1.formula': '1+1', 'workbook.sheets.0.cells.1.value': {'type': 'number', 'value': '2'}, 'workbook.sheets.0.cells.3.value': {'type': 'boolean', 'value': True}, 'workbook.sheets.0.cells.4.value': {'type': 'error', 'value': '#DIV/0!'}, 'workbook.sheets.0.cells.2.value': None, 'workbook.sheets.0.cells.5.row': 1048576, 'workbook.sheets.0.cells.5.column': 16384, 'workbook.sheets.0.cells.5.value.value': '001.00'})
    formulas = '<row r="1"><c r="A1"><f t="shared" si="0" ref="A1:B1">C1+1</f><v>2</v></c><c r="B1"><f t="shared" si="0"/><v>3</v></c></row><row r="2"><c r="A2"><f t="array" ref="A2:B2">ROW(A2:B2)</f><v>1</v></c><c r="B2"><v>2</v></c></row>'
    add('xlsx_formula_metadata', archive(xlsx(formulas)), 'xlsx', equals={'workbook.sheets.0.cells.1.formula': None, 'workbook.sheets.0.cells.1.formula_metadata.kind': 'shared_follower', 'workbook.sheets.0.cells.3.formula_metadata.kind': 'array_member'})
    add('xlsx_selected_formula_context', archive(xlsx(formulas)), 'xlsx', extra=('--range', 'B1:B2'), equals={'workbook.selection.returned_cell_count': 2, 'workbook.selection.formula_anchor_count': 2, 'workbook.sheets.0.formula_anchors.0.outside_selected_range': True})
    merged = xlsx('<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>42</v></c></row>', '<mergeCells count="1"><mergeCell ref="A1:B2"/></mergeCells>')
    add('xlsx_merges_preserve_stored_cells', archive(merged), 'xlsx', equals={'workbook.sheets.0.cells.1.value.value': '42', 'workbook.sheets.0.merged_ranges.0.end_row': 2})
    styled = xlsx('<row r="1"><c r="A1" s="0"><v>001.20</v></c></row>')
    styled[0] = (styled[0][0], styled[0][1].replace('</Types>', f'<Override PartName="/xl/styles.xml" ContentType="{M}spreadsheetml.styles+xml"/></Types>'))
    styled[3] = (styled[3][0], styled[3][1].replace('</Relationships>', f'<Relationship Id="styles" Type="{O}/styles" Target="styles.xml"/></Relationships>'))
    styled.append(('xl/styles.xml', f'<styleSheet xmlns="{S}"><numFmts count="1"><numFmt numFmtId="164" formatCode="0.000"/></numFmts><cellXfs count="1"><xf numFmtId="164" applyNumberFormat="1"/></cellXfs></styleSheet>'))
    add('xlsx_number_formats', archive(styled), 'xlsx', equals={'workbook.number_format_metadata.custom_number_formats.0.code': '0.000', 'workbook.sheets.0.cells.0.value.value': '001.20'})
    shared = xlsx('<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row>')
    shared[0] = (shared[0][0], shared[0][1].replace('</Types>', f'<Override PartName="/xl/sharedStrings.xml" ContentType="{M}spreadsheetml.sharedStrings+xml"/></Types>'))
    shared[3] = (shared[3][0], shared[3][1].replace('</Relationships>', f'<Relationship Id="strings" Type="{O}/sharedStrings" Target="sharedStrings.xml"/></Relationships>'))
    shared.append(('xl/sharedStrings.xml', f'<sst xmlns="{S}"><si><r><t>雪</t></r><r><t>_x0041_</t></r></si><si><t></t></si></sst>'))
    add('xlsx_shared_rich_strings', archive(shared), 'xlsx', equals={'workbook.sheets.0.cells.0.value.value': '雪A', 'workbook.sheets.0.cells.1.value.value': ''})
    second = xlsx('<row r="1"><c r="A1"><v>11</v></c></row>')
    second[0] = (second[0][0], second[0][1].replace('</Types>', f'<Override PartName="/xl/worksheets/sheet2.xml" ContentType="{M}spreadsheetml.worksheet+xml"/></Types>'))
    second[2] = (second[2][0], second[2][1].replace('</sheets>', '<sheet name="Other" sheetId="2" r:id="second"/></sheets>'))
    second[3] = (second[3][0], second[3][1].replace('</Relationships>', f'<Relationship Id="second" Type="{O}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>'))
    second.append(('xl/worksheets/sheet2.xml', f'<worksheet xmlns="{S}"><sheetData><row r="1"><c r="A1"><v>22</v></c></row></sheetData></worksheet>'))
    add('xlsx_sheet_selection', archive(second), 'xlsx', extra=('--sheet', 'Other'), equals={'workbook.sheets.0.name': 'Other', 'workbook.sheets.0.cells.0.value.value': '22', 'workbook.selection.source_sheet_count': 2, 'workbook.selection.returned_sheet_count': 1})
    second[-1] = (second[-1][0], second[-1][1].replace('<v>22</v>', '<v>NaN</v>'))
    add('xlsx_unselected_sheet_still_validated', archive(second), 'xlsx', 2, extra=('--sheet-index', '1'))
    for name, cell, code in [('nan', '<v>NaN</v>', 2), ('data_table', '<f t="dataTable">A2</f>', 3), ('missing_shared_anchor', '<f t="shared" si="7"/>', 2)]:
        add('xlsx_' + name, archive(xlsx('<row r="1"><c r="A1">' + cell + '</c></row>')), 'xlsx', code)
    for name, parts in [('zip_traversal', docx('<w:p/>') + [('../escape.txt', 'NEVER_WRITE')]), ('zip_absolute', docx('<w:p/>') + [('/escape.txt', 'NEVER_WRITE')])]:
        add(name, archive(parts), 'docx', 4)
    clean = archive(docx('<w:p><w:r><w:t>CRC_SENTINEL</w:t></w:r></w:p>'))
    add('zip_crc_corruption', clean.replace(b'CRC_SENTINEL', b'CRC_SXNTINEL'), 'docx', 2)
    add('zip_truncated', clean[:-10], 'docx', 4)
    add('zip_expansion_budget', archive(docx('<w:p/>') + [('word/unused.xml', ' ' * (8 * 1024 * 1024 + 1))], True), 'docx', 4)
    for case in cases:
        case['sha256'] = hashlib.sha256(case['bytes']).hexdigest()
        case['size'] = len(case['bytes'])
    return cases


def manifest(cases):
    return {'schema_version': 1, 'origin': 'Original synthetic FileForge test data; no third-party assets',
            'cases': [{k: v for k, v in case.items() if k != 'bytes'} for case in cases]}


def generate(directory, cases):
    directory.mkdir(parents=True, exist_ok=True)
    if any(directory.iterdir()):
        raise ValueError('Refusing to overwrite a non-empty corpus directory')
    for case in cases:
        (directory / case['file']).write_bytes(case['bytes'])
    (directory / 'manifest.json').write_text(json.dumps(manifest(cases), ensure_ascii=False, indent=2) + '\n', encoding='utf-8')


def at(value, path):
    for key in path.split('.'):
        value = value[int(key)] if isinstance(value, list) else value[key]
    return value


def check(condition, message):
    if not condition:
        raise ValueError(message)


def validate(case, completed):
    check(completed.returncode == case['exit_code'], f"exit {completed.returncode}, expected {case['exit_code']}; {completed.stdout[:1200]!r}")
    check(not completed.stderr, f'unexpected stderr: {completed.stderr[:1000]!r}')
    check(len(completed.stdout) <= 16 * 1024 * 1024, 'JSON output budget exceeded')
    report = json.loads(completed.stdout.decode('utf-8'))
    for path, expected in case['equals'].items():
        actual = at(report, path)
        check(type(actual) is type(expected) and actual == expected, f'{path}: {actual!r} != {expected!r}')
    for key in case['absent_or_null']:
        check(report.get(key) is None, f'partial payload: {key}')
    for path, needles in case['contains'].items():
        for needle in needles:
            check(needle in at(report, path), f'{path}: missing {needle!r}')
    for path, needles in case['excludes'].items():
        for needle in needles:
            check(needle not in at(report, path), f'{path}: unsafe/unexpected {needle!r}')
    if case['exit_code']:
        check(b'NO_PARTIAL_DOCUMENT' not in completed.stdout, 'leaked partial text')


def snapshot(directory):
    result = {}
    for path in directory.rglob('*'):
        check(not path.is_symlink(), 'unexpected symlink in corpus tree')
        result[str(path.relative_to(directory))] = (hashlib.sha256(path.read_bytes()).hexdigest()
                                                  if path.is_file() else '<directory>')
    return result


def run(binary, cases, timeout):
    results = []
    with tempfile.TemporaryDirectory(prefix='fileforge-corpus-') as temp:
        root = Path(temp)
        generate(root / 'inputs', cases)
        before = snapshot(root)
        for case in cases:
            try:
                # Run in sandbox root so unexpected relative writes are detected too.
                completed = subprocess.run([str(binary), '--root', str(root / 'inputs'), '--json', *case['args']], cwd=root, capture_output=True, timeout=timeout, check=False)
                validate(case, completed)
                results.append({'id': case['id'], 'passed': True})
            except (ValueError, KeyError, IndexError, TypeError, OSError, subprocess.TimeoutExpired) as exc:
                results.append({'id': case['id'], 'passed': False, 'error': str(exc)})
            try:
                check(snapshot(root) == before, 'input changed or output file created')
            except (ValueError, OSError) as exc:
                result = results[-1]
                result['passed'] = False
                result['error'] = (result.get('error', '') + '; ' + str(exc)).lstrip('; ')
    return {'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
            'corpus_manifest_sha256': hashlib.sha256(json.dumps(manifest(cases), sort_keys=True).encode()).hexdigest(),
            'platform': platform.platform(), 'python': platform.python_version(),
            'passed': sum(item['passed'] for item in results), 'total': len(results), 'cases': results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument('--generate', type=Path, help='write fixtures and manifest into an empty directory')
    group.add_argument('--binary', type=Path, help='test an already built FileForge executable')
    parser.add_argument('--timeout', type=float, default=15, help='per-process deadline in seconds')
    parser.add_argument('--report', type=Path, help='write machine-readable run results')
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error('--timeout must be positive')
    cases = fixture_cases()
    if args.generate:
        generate(args.generate, cases)
        print(f'Generated {len(cases)} original fixture cases in {args.generate}')
        return 0
    report = run(args.binary.resolve(), cases, args.timeout)
    if args.report:
        args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    for case in report['cases']:
        print(('PASS ' if case['passed'] else 'FAIL ') + case['id'] + (': ' + case['error'] if not case['passed'] else ''))
    print(f"{report['passed']}/{report['total']} passed on {report['platform']}")
    return 0 if report['passed'] == report['total'] else 1


if __name__ == '__main__':
    sys.exit(main())
