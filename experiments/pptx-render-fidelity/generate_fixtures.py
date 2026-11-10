"""Generate original synthetic render cases, without running a rendering engine."""
from pathlib import Path
import argparse, hashlib, json
from pptx import Presentation
from pptx.util import Inches, Pt
from pptx.dml.color import RGBColor
from pptx.enum.shapes import MSO_SHAPE
from pptx.oxml import parse_xml
from PIL import Image

HERE = Path(__file__).resolve().parent

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def textbox(slide, text, x, y, w, h, size=24):
    shape = slide.shapes.add_textbox(Inches(x), Inches(y), Inches(w), Inches(h))
    shape.text = text
    for p in shape.text_frame.paragraphs:
        for r in p.runs:
            r.font.size = Pt(size)
            r.font.name = 'Noto Sans CJK SC'
    return shape

def base():
    deck = Presentation()
    deck.slide_width, deck.slide_height = Inches(10), Inches(7.5)
    return deck, deck.slides.add_slide(deck.slide_layouts[6])

def generate(out):
    out.mkdir(parents=True, exist_ok=True)
    cases = []
    def save(name, deck, markers, manual, animated=False):
        path = out / (name + '.pptx')
        deck.save(path)
        cases.append({'id': name, 'source': path.name, 'source_sha256': sha(path),
            'pages': [{'size_points': [720,540], 'required_text':markers}],
            'reference': None, 'reference_status':'not_captured',
            'manual_checks':manual, 'animation_first_frame':animated})
    deck, slide = base()
    textbox(slide,'CJK_MIX_001 中文排版測試 English 123',.5,.5,9,1)
    textbox(slide,'第一段：中文、標點與 Latin spacing\n第二段：不得缺字或重疊',.6,2,8.5,2)
    save('mixed_cjk',deck,['CJK_MIX_001','中文排版測試','English 123','第二段'],
        ['Verify every CJK glyph visually, font substitution and line breaks; extracted Unicode alone is insufficient.'])
    deck, slide = base()
    textbox(slide,'CROP_CENTER_GREEN',.5,.4,8,1)
    image = Image.new('RGB',(600,200),'green')
    image.paste((255,0,0),(0,0,200,200));image.paste((0,255,0),(200,0,400,200));image.paste((0,0,255),(400,0,600,200))
    image.save(out/'crop_source.png')
    picture=slide.shapes.add_picture(str(out/'crop_source.png'),Inches(2),Inches(2),Inches(5),Inches(3))
    picture.crop_left=1/3;picture.crop_right=1/3
    save('image_crop',deck,['CROP_CENTER_GREEN'],
        ['Expected picture interior is green only, not red/blue side bands; compare crop, stretch, boundary and position.'])
    deck, slide = base()
    textbox(slide,'TABLE_LAYOUT_001',.5,.4,8,1)
    table=slide.shapes.add_table(3,3,Inches(.6),Inches(2),Inches(8.8),Inches(3)).table
    values=[['项目','数量','说明'],['苹果','42','中文和 English'],['TOTAL','49','TABLE_END_001']]
    for row, vals in enumerate(values):
        for col,text in enumerate(vals):table.cell(row,col).text=text
    save('table_layout',deck,['TABLE_LAYOUT_001','项目','苹果','42','49','TABLE_END_001'],
        ['Check row/column alignment, cell clipping, borders, fills and Chinese glyphs; string retention does not prove table layout.'])
    deck, slide = base()
    textbox(slide,'ANIMATION_FIRST_FRAME_001',.5,.5,9,1)
    textbox(slide,'Expected before first click: green box absent',.6,1.6,9,1,20)
    shape=slide.shapes.add_shape(MSO_SHAPE.RECTANGLE,Inches(3),Inches(3),Inches(4),Inches(2))
    shape.fill.solid();shape.fill.fore_color.rgb=RGBColor(0,200,0)
    shape.text='APPEAR_AFTER_CLICK'
    # Original minimal timing tree using ECMA PresentationML time-node/SetBehavior
    # concepts documented by Microsoft. No upstream executable or code is run.
    # Its actual playback interpretation remains a manual PowerPoint validation gate.
    timing=f'''<p:timing xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
      <p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst>
        <p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>
          <p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst>
            <p:par><p:cTn id="4" presetID="1" presetClass="entr" presetSubtype="0" fill="hold" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>
              <p:set><p:cBhvr><p:cTn id="5" dur="1" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="{shape.shape_id}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set>
            </p:childTnLst></p:cTn></p:par>
          </p:childTnLst></p:cTn></p:par>
        </p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq>
      </p:childTnLst></p:cTn></p:par></p:tnLst>
      <p:bldLst><p:bldP spid="{shape.shape_id}" grpId="0"/></p:bldLst></p:timing>'''
    slide._element.append(parse_xml(timing))
    save('animation_first_frame',deck,['ANIMATION_FIRST_FRAME_001'],
        ['Validate timing in actual PowerPoint slideshow; capture before first click with application/build/font provenance.',
         'Ordinary PDF print/export is not proof of first animation frame. No baseline currently exists.'],True)
    manifest={'schema_version':1,'scope':'original synthetic fixtures only; no rendering performed','cases':cases}
    (out/'manifest.json').write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + '\n', encoding='utf-8'
    )
    return manifest

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output',type=Path,default=HERE/'generated')
    args=parser.parse_args();generate(args.output)
    print(args.output/'manifest.json')
