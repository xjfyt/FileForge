# Synthetic DOCX fixture

`python-docx.docx` is a locally generated, synthetic python-docx producer sample,
not a third-party document. Its contents are a title (`FileForge POC`), one
English/Chinese marker paragraph, and a 2×2 Item/Count table (Apple, 42).
The package retains python-docx's default styles, numbering, custom XML and
relationships to exercise real producer compatibility. No document content or
metadata is fetched or executed during tests.

Generation recipe (python-docx, already available during the earlier POC):

```python
from docx import Document

d = Document()
d.add_heading('FileForge POC', 0)
d.add_paragraph('MARKER_DOCX_731 English and 中文测试.')
t = d.add_table(rows=2, cols=2)
t.cell(0, 0).text = 'Item'
t.cell(0, 1).text = 'Count'
t.cell(1, 0).text = 'Apple'
t.cell(1, 1).text = '42'
d.save('python-docx.docx')
```

## Hyperlink producer fixture

`python-docx-hyperlinks.docx` is generated locally with installed python-docx.
It contains a Unicode body paragraph, a one-cell table, and external HTTP/mailto
hyperlinks to reserved `.invalid` destinations. These addresses are inert test
values; fixture generation and extraction do not fetch them. Hyperlinks use
python-docx's `part.relate_to(..., RT.HYPERLINK, is_external=True)` and
`OxmlElement` for `w:hyperlink`/`w:r`/`w:t`, then `Document.save`. The expected
stored text is `雪 链接😀 after`, followed by table text `cell contact`.

## List declaration producer fixture

`python-docx-lists.docx` is locally generated with python-docx. It has two
paragraphs using the built-in `List Number` style and a third paragraph whose
`w:pPr/w:numPr/w:numId` explicitly declares 7. The default python-docx numbering
part declares that instance. Its stored text is `First item`, `Second item`,
`Direct item`; no numeric labels are stored or synthesized by FileForge.
Tests retain the style references and direct numbering separately and verify
that an absent direct level remains null.
