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
