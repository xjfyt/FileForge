"""Offline regression evaluator for trusted ORIGINAL SYNTHETIC PDFs only.
Not a sandbox: never use on user/third-party PDFs. No conversion engine is run.
"""
from pathlib import Path
import argparse, hashlib, json, math, stat

MAX_FILE_BYTES = 16 * 1024 * 1024
MAX_PAGES = 16
DPI = 96
MAX_PIXELS = 16_000_000
MAX_TOTAL_PIXELS = 32_000_000
MAX_TEXT_BYTES = 1024 * 1024

def bounded_bytes(path, cap=MAX_FILE_BYTES):
    path=Path(path)
    if path.is_symlink() or not stat.S_ISREG(path.stat().st_mode):
        raise ValueError('Expected a regular non-symlink fixture/artifact')
    with path.open('rb') as f:
        value=f.read(cap+1)
    if len(value)>cap: raise ValueError('File exceeds experiment limit')
    return value

def digest(data): return hashlib.sha256(data).hexdigest()

def artifact(root, name):
    if not isinstance(name,str) or not name or Path(name).is_absolute() or '..' in Path(name).parts:
        raise ValueError('Manifest artifact must be a relative path without traversal')
    path=(root/name).resolve()
    if not path.is_relative_to(root.resolve()): raise ValueError('Manifest artifact escapes fixture root')
    return path

def inspect_pdf(data):
    # File-size/page/pixel limits are observation budgets, not parser containment.
    # PyMuPDF may allocate during open: callers must use original trusted fixtures.
    import fitz
    from PIL import Image
    pages=[]; images=[]; total_pixels=0
    with fitz.open(stream=data,filetype='pdf') as doc:
        if doc.is_encrypted: raise ValueError('Encrypted artifact unsupported')
        if not 1<=len(doc)<=MAX_PAGES: raise ValueError('Page count outside experiment limits')
        metadata=doc.metadata
        for page in doc:
            width,height=page.rect.width,page.rect.height
            if not all(math.isfinite(v) and 0<v<=14400 for v in [width,height]):
                raise ValueError('Invalid/oversized page geometry')
            pixels=math.ceil(width*DPI/72)*math.ceil(height*DPI/72)
            total_pixels+=pixels
            if pixels>MAX_PIXELS or total_pixels>MAX_TOTAL_PIXELS:
                raise ValueError('Page/total raster exceeds experiment pixel budget')
            text=page.get_text()
            if len(text.encode())>MAX_TEXT_BYTES:raise ValueError('Extracted text exceeds experiment budget')
            pix=page.get_pixmap(matrix=fitz.Matrix(DPI/72,DPI/72),colorspace=fitz.csRGB,alpha=False)
            images.append(Image.frombytes('RGB',(pix.width,pix.height),pix.samples))
            pages.append({'size_points':[width,height],'text':text})
    return {'pages':pages,'metadata':metadata,'observer':{'pymupdf':fitz.VersionBind,'dpi':DPI}},images

def checks(expected, observed):
    failures=[]
    if len(expected)!=len(observed):failures.append('page_count')
    for i,(want,got) in enumerate(zip(expected,observed),1):
        if any(abs(a-b)>.1 for a,b in zip(want['size_points'],got['size_points'])):
            failures.append(f'page_{i}:geometry')
        for marker in want.get('required_text',[]):
            if got.get('text') is not None and marker not in got['text']:failures.append(f'page_{i}:missing_text:{marker}')
    return failures

def pixel_difference(candidate,reference):
    from PIL import ImageChops,ImageStat
    if candidate.size!=reference.size:return {'comparable':False,'reason':'pixel_dimensions_differ'}
    diff=ImageChops.difference(candidate.convert('RGB'),reference.convert('RGB'))
    mean=sum(ImageStat.Stat(diff).mean)/(3*255)
    # Any channel differs by >32/255. No registration, resizing or alignment that
    # could hide a misplaced shape. Explicit thresholds are regression heuristics.
    mask=diff.point(lambda x:255 if x>32 else 0)
    bands=mask.split();mask=ImageChops.lighter(ImageChops.lighter(bands[0],bands[1]),bands[2])
    changed=mask.histogram()[255]/(candidate.width*candidate.height)
    return {'comparable':True,'mean_absolute_rgb_fraction':mean,'changed_pixel_fraction':changed}

def inspect_png(data):
    import io
    from PIL import Image
    with Image.open(io.BytesIO(data)) as original:
        if original.format!='PNG' or getattr(original,'n_frames',1)!=1:
            raise ValueError('Only one static PNG image is supported')
        width,height=original.size
        if width*height>MAX_PIXELS:raise ValueError('PNG exceeds pixel budget')
        # Converting to RGBA applies PNG tRNS for palette, RGB and grayscale
        # modes as well as explicit alpha. Inspecting getbands() alone misses
        # tRNS and would treat transparent dark pixels as visible dark content.
        rgba=original.convert('RGBA')
        image=Image.alpha_composite(Image.new('RGBA',original.size,(255,255,255,255)),rgba).convert('RGB')
    return {'pages':[{'size_points':[width*72/DPI,height*72/DPI],'text':None}],
            'observer':{'image_format':'PNG','dpi':DPI,'alpha_composite_background':'white','text_validation':'manual_required'}},[image]

def evaluate(manifest_path,case_id,candidate_path,declared_source_sha256,candidate_format='pdf'):
    manifest_path=Path(manifest_path)
    manifest=json.loads(bounded_bytes(manifest_path,1024*1024))
    if manifest.get('schema_version')!=1:raise ValueError('Unknown manifest schema')
    matches=[c for c in manifest['cases'] if c['id']==case_id]
    if len(matches)!=1:raise ValueError('Case must have one unique manifest entry')
    case=matches[0]; root=manifest_path.parent
    expected=case.get('pages')
    if not isinstance(expected,list) or not 1<=len(expected)<=MAX_PAGES:
        raise ValueError('Expected pages must be a bounded nonempty list')
    for page in expected:
        size=page.get('size_points')
        if not isinstance(size,list) or len(size)!=2 or not all(type(n) in (int,float) and math.isfinite(n) and 0<n<=14400 for n in size):
            raise ValueError('Expected dimensions must be two finite positive point values')
        markers=page.get('required_text',[])
        if not isinstance(markers,list) or len(markers)>100 or not all(isinstance(t,str) and 0<len(t)<=256 for t in markers):
            raise ValueError('Expected text markers must be bounded nonempty strings')
    source_hash=digest(bounded_bytes(artifact(root,case['source']),4*1024*1024))
    if source_hash!=case['source_sha256'] or declared_source_sha256!=source_hash:
        raise ValueError('Source identity mismatch; comparisons require the exact fixture bytes')
    candidate=bounded_bytes(candidate_path)
    if candidate_format not in ('pdf','png'):raise ValueError('Unsupported candidate format')
    observed,images=inspect_pdf(candidate) if candidate_format=='pdf' else inspect_png(candidate)
    failures=checks(case['pages'],observed['pages'])
    reference=case.get('reference');metrics=[];pending=[]
    if candidate_format=='png':pending.append('PNG contains no extractable text; CJK/text completeness requires manual verification (no OCR implemented)')
    if reference is None:
        pending.append('No independently sourced reference captured')
    else:
        if reference['source_sha256']!=source_hash:raise ValueError('Reference source identity mismatch')
        baseline=bounded_bytes(artifact(root,reference['path']))
        if digest(baseline)!=reference['sha256']:raise ValueError('Reference hash mismatch')
        baseline_observation,baseline_images=inspect_pdf(baseline)
        if checks(case['pages'],baseline_observation['pages']):raise ValueError('Reference contradicts fixture expectations')
        if len(images)!=len(baseline_images):failures.append('reference_page_count')
        for i,(image,baseline_image) in enumerate(zip(images,baseline_images),1):
            metric=pixel_difference(image,baseline_image);metrics.append({'page':i,**metric})
            if not metric['comparable'] or metric['mean_absolute_rgb_fraction']>.02 or metric['changed_pixel_fraction']>.05:
                failures.append(f'page_{i}:pixel_regression')
    if case.get('animation_first_frame') and (not reference or reference.get('animation_state')!='before_first_click_verified'):
        pending.append('Animation first-frame playback capture is not independently verified; PDF static export is insufficient')
    return {'schema_version':1,'case':case_id,'status':'fail' if failures else 'incomplete' if pending else 'regression_pass',
        'fidelity_certified':False,'source_sha256':source_hash,'candidate_sha256':digest(candidate),
        'candidate_source_binding':'operator-declared hash, not cryptographic proof of conversion',
        'reference':reference,'failures':failures,'pending':pending,
        'manual_checks':case.get('manual_checks',[]),'pages':observed['pages'],'observer':observed['observer'],
        'candidate_metadata':observed.get('metadata',{}),'pixel_metrics':metrics,'thresholds':{'mean_absolute_rgb_fraction':.02,'changed_pixel_fraction':.05},
        'limits':'Synthetic-fixture regression only, not production compatibility or parser sandbox'}

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--manifest',type=Path,required=True);parser.add_argument('--case',required=True)
    parser.add_argument('--candidate',type=Path,required=True);parser.add_argument('--source-sha256',required=True)
    parser.add_argument('--candidate-format',choices=['pdf','png'],default='pdf')
    parser.add_argument('--trusted-original-synthetic-only',action='store_true',required=True)
    args=parser.parse_args()
    try:
        report=evaluate(args.manifest,args.case,args.candidate,args.source_sha256,args.candidate_format)
        print(json.dumps(report,ensure_ascii=False,indent=2))
        raise SystemExit({'regression_pass':0,'fail':1,'incomplete':2}[report['status']])
    except Exception as error:
        print(json.dumps({'status':'evaluation_error','error':str(error)}));raise SystemExit(3)
