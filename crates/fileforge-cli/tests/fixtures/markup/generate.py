# -*- coding: utf-8 -*-
"""Build representative ODF / RTF / EPUB inputs for the stored-text tests."""
import zipfile, os, io

OUT = os.path.dirname(os.path.abspath(__file__))

ODF_NS = '''xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
 xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 office:version="1.2"'''

def odf(name, mimetype, body):
    content = ('<?xml version="1.0" encoding="UTF-8"?>\n'
               '<office:document-content %s><office:body>%s</office:body></office:document-content>' % (ODF_NS, body))
    manifest = ('<?xml version="1.0" encoding="UTF-8"?>\n'
                '<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">'
                '<manifest:file-entry manifest:full-path="/" manifest:media-type="%s"/>'
                '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>'
                '</manifest:manifest>' % mimetype)
    with zipfile.ZipFile(os.path.join(OUT, name), 'w') as z:
        z.writestr(zipfile.ZipInfo('mimetype'), mimetype, zipfile.ZIP_STORED)
        z.writestr('content.xml', content, zipfile.ZIP_DEFLATED)
        z.writestr('styles.xml', '<?xml version="1.0"?><office:document-styles %s/>' % ODF_NS, zipfile.ZIP_DEFLATED)
        z.writestr('META-INF/manifest.xml', manifest, zipfile.ZIP_DEFLATED)

odf('report.odt', 'application/vnd.oasis.opendocument.text', '''
 <office:text>
  <text:h text:outline-level="1">FileForge 本地文档读取测试报告</text:h>
  <text:p>本报告验证 <text:span>OpenDocument</text:span> 正文文本的读取能力，包括标题、段落、行内样式与表格。<text:s text:c="2"/>空两格继续。</text:p>
  <text:p>第二段包含<text:a xlink:href="https://example.invalid">一个链接</text:a>与<text:tab/>制表符。</text:p>
  <text:h text:outline-level="2">一、样本统计</text:h>
  <table:table table:name="样本">
   <table:table-row>
    <table:table-cell><text:p>格式</text:p></table:table-cell>
    <table:table-cell><text:p>数量</text:p></table:table-cell>
    <table:table-cell><text:p>状态</text:p></table:table-cell>
   </table:table-row>
   <table:table-row>
    <table:table-cell><text:p>PDF</text:p></table:table-cell>
    <table:table-cell><text:p>83</text:p></table:table-cell>
    <table:table-cell><text:p>success</text:p></table:table-cell>
   </table:table-row>
   <table:table-row>
    <table:table-cell><text:p>DOC</text:p></table:table-cell>
    <table:table-cell><text:p>2</text:p></table:table-cell>
    <table:table-cell><text:p>success</text:p></table:table-cell>
   </table:table-row>
  </table:table>
  <text:p>结论：纯本地解析，不依赖任何云端服务。</text:p>
  <office:annotation><text:p>这是批注，不应进入正文。</text:p></office:annotation>
 </office:text>''')

odf('budget.ods', 'application/vnd.oasis.opendocument.spreadsheet', '''
 <office:spreadsheet>
  <table:table table:name="汇总">
   <table:table-row>
    <table:table-cell><text:p>项目</text:p></table:table-cell>
    <table:table-cell><text:p>预算（元）</text:p></table:table-cell>
    <table:table-cell><text:p>占比</text:p></table:table-cell>
   </table:table-row>
   <table:table-row>
    <table:table-cell><text:p>文档读取</text:p></table:table-cell>
    <table:table-cell><text:p>120000</text:p></table:table-cell>
    <table:table-cell><text:p>0.4</text:p></table:table-cell>
   </table:table-row>
   <table:table-row>
    <table:table-cell><text:p>图片处理</text:p></table:table-cell>
    <table:table-cell table:number-columns-repeated="2"><text:p>90000</text:p></table:table-cell>
   </table:table-row>
  </table:table>
  <table:table table:name="明细">
   <table:table-row><table:table-cell><text:p>备注</text:p></table:table-cell></table:table-row>
   <table:table-row><table:table-cell><text:p>全部为本地算力</text:p></table:table-cell></table:table-row>
  </table:table>
 </office:spreadsheet>''')

odf('deck.odp', 'application/vnd.oasis.opendocument.presentation', '''
 <office:presentation>
  <draw:page draw:name="page1"><draw:frame><draw:text-box>
   <text:p>FileForge 能力边界</text:p><text:p>本地解析 · 无渲染 · 无云端兜底</text:p>
  </draw:text-box></draw:frame></draw:page>
  <draw:page draw:name="page2"><draw:frame><draw:text-box>
   <text:p>支持格式</text:p><text:p>PDF / DOCX / XLSX / PPTX / DOC / XLS / PPT / ODT / ODS / ODP / RTF / EPUB</text:p>
  </draw:text-box></draw:frame></draw:page>
 </office:presentation>''')

# ---- RTF -------------------------------------------------------------
def u(text):
    out = []
    for ch in text:
        code = ord(ch)
        if code < 128:
            out.append(ch.replace('\\', r'\\').replace('{', r'\{').replace('}', r'\}'))
        else:
            out.append('\\u%d?' % (code if code < 32768 else code - 65536))
    return ''.join(out)

rtf = r'''{\rtf1\ansi\ansicpg936\deff0\deflang2052
{\fonttbl{\f0\fnil\fcharset134 SimSun;}{\f1\fnil\fcharset0 Arial;}}
{\colortbl;\red0\green0\blue0;}
{\*\generator FileForge fixture;}
\paperw11906\paperh16838\margl1440
\pard\f1\fs24 FileForge RTF fixture\par
\pard\f0\fs21 ''' + u('这是一个用于验证 RTF 正文提取的样本文件。') + r'''\par
\pard ''' + u('第一段：包含中文、English mixed text 与数字 20251231。') + r'''\par
{\field{\*\fldinst HYPERLINK "https://example.invalid"}{\fldrslt ''' + u('一个超链接') + r'''}}\par
\pard\qc ''' + u('居中段落：制表符\t分隔\t三列') + r'''\par
''' + u('特殊字符：') + r'''\'e9\'e8 \emdash \endash \bullet\par
\pard{\*\bkmkstart mark}{\*\bkmkend mark}''' + u('书签组的文字不应被读出。') + r'''\par
\pard ''' + u('最后一段。') + r'''\par
}'''
open(os.path.join(OUT, 'letter.rtf'), 'w', encoding='ascii').write(rtf)

# ---- EPUB ------------------------------------------------------------
def chapter(title, body):
    return ('<?xml version="1.0" encoding="UTF-8"?>\n'
            '<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">\n'
            '<html xmlns="http://www.w3.org/1999/xhtml"><head><title>%s</title>'
            '<style type="text/css">p{margin:0}</style></head><body>%s</body></html>' % (title, body))

container = ('<?xml version="1.0" encoding="UTF-8"?>\n'
             '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
             '<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>'
             '</rootfiles></container>')

opf = ('<?xml version="1.0" encoding="UTF-8"?>\n'
       '<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">'
       '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>本地文档读取手册</dc:title>'
       '<dc:language>zh-CN</dc:language></metadata>'
       '<manifest>'
       '<item id="c1" href="text/ch01.xhtml" media-type="application/xhtml+xml"/>'
       '<item id="c2" href="text/ch02.xhtml" media-type="application/xhtml+xml"/>'
       '<item id="c3" href="text/ch03.xhtml" media-type="application/xhtml+xml"/>'
       '<item id="css" href="styles/main.css" media-type="text/css"/>'
       '</manifest>'
       '<spine><itemref idref="c2"/><itemref idref="c1"/><itemref idref="c3"/></spine>'
       '</package>')

ch1 = chapter('第一章 能力范围', '<h1>第一章 能力范围</h1>'
              '<p>FileForge 只做<em>本地</em>解析，不做云端兜底。</p>'
              '<p>支持段落、<strong>强调</strong>、换行<br/>与列表：</p>'
              '<ul><li>PDF 文本层</li><li>旧版 Office</li><li>OpenDocument</li></ul>')
ch2 = chapter('第二章 调用方式', '<h1>第二章 调用方式</h1>'
              '<p>命令形如 <code>fileforge extract --format odt</code>。</p>'
              '<table><tr><th>参数</th><th>含义</th></tr>'
              '<tr><td>--format</td><td>显式指定格式</td></tr></table>'
              '<script type="text/javascript">var hidden = "不该出现";</script>')
ch3 = chapter('第三章 限制', '<h1>第三章 限制</h1>'
              '<p>不渲染版面，不计算页数，不执行宏。</p>'
              '<p>&nbsp;</p><p>文档结束。</p>')

with zipfile.ZipFile(os.path.join(OUT, 'book.epub'), 'w') as z:
    z.writestr(zipfile.ZipInfo('mimetype'), 'application/epub+zip', zipfile.ZIP_STORED)
    z.writestr('META-INF/container.xml', container, zipfile.ZIP_DEFLATED)
    z.writestr('OEBPS/content.opf', opf, zipfile.ZIP_DEFLATED)
    z.writestr('OEBPS/text/ch01.xhtml', ch1, zipfile.ZIP_DEFLATED)
    z.writestr('OEBPS/text/ch02.xhtml', ch2, zipfile.ZIP_DEFLATED)
    z.writestr('OEBPS/text/ch03.xhtml', ch3, zipfile.ZIP_DEFLATED)
    z.writestr('OEBPS/styles/main.css', 'p{margin:0}', zipfile.ZIP_DEFLATED)

print('wrote', sorted(os.listdir(OUT)))
