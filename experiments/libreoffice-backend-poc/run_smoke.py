"""Synthetic-only external LibreOffice POC. NOT a security sandbox."""
from pathlib import Path
import tempfile, subprocess, os, signal, shutil, json, time, argparse
import fitz
from pptx import Presentation
from pptx.util import Inches
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--soffice', required=True, type=Path, help='Explicit absolute path to an already installed trusted engine; nothing is downloaded')
parser.add_argument('--output', type=Path, default=Path(__file__).resolve().parent/'generated')
args=parser.parse_args()
if os.name != 'posix': parser.error('This experimental process-group runner is POSIX only')
ENGINE=args.soffice
if not ENGINE.is_absolute() or not ENGINE.is_file(): parser.error('--soffice must be an existing absolute executable path')
output_root=args.output.resolve(); output_root.mkdir(parents=True, exist_ok=True)
OUT=Path(tempfile.mkdtemp(prefix='run-',dir=output_root))

def run_process(command, cwd, timeout):
    process=subprocess.Popen(command,cwd=cwd,stdout=subprocess.PIPE,stderr=subprocess.PIPE,start_new_session=True)
    timed_out=False
    try: stdout,stderr=process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out=True
        try: os.killpg(process.pid,signal.SIGKILL)
        except ProcessLookupError: pass
        stdout,stderr=process.communicate(timeout=5)
    except BaseException:
        try: os.killpg(process.pid,signal.SIGKILL)
        except ProcessLookupError: pass
        process.communicate(timeout=5)
        raise
    return process.returncode,timed_out,stdout,stderr
results=[]
with tempfile.TemporaryDirectory(prefix='fileforge-lo-') as temp:
    root=Path(temp)
    version_job=root/'version'; version_job.mkdir(mode=0o700)
    version_profile=version_job/'profile'; version_profile.mkdir()
    version_code,version_timeout,version_stdout,version_stderr=run_process(
        [str(ENGINE),'-env:UserInstallation='+version_profile.as_uri(),'--version'],version_job,10)
    if version_code != 0 or version_timeout:
        raise RuntimeError('Engine version probe failed or timed out; no successful report is published')
    engine_version=version_stdout.decode(errors='replace').strip()
    for name in ['standard','wide','broken','forced_broken','forced_valid','timeout']:
        job=root/name; job.mkdir(mode=0o700)
        profile=job/'profile'; profile.mkdir(); dest=job/'output'; dest.mkdir()
        source=job/'input.pptx'
        if name in ('standard','forced_valid','timeout'):
            deck=Presentation(); slide=deck.slides.add_slide(deck.slide_layouts[1])
            slide.shapes.title.text='FileForge POC'; slide.placeholders[1].text='MARKER_PPTX_731\nEnglish and 中文测试'
            deck.save(source)
        elif name=='wide':
            deck=Presentation(); deck.slide_width=Inches(13.333333); deck.slide_height=Inches(7.5)
            for n in range(2):
                slide=deck.slides.add_slide(deck.slide_layouts[1]); slide.shapes.title.text=f'WIDE_PAGE_{n+1}'
                slide.placeholders[1].text=f'BODY_{n+1}\nEnglish and 中文测试\nThird line retained'
            deck.save(source)
        else: source.write_bytes(b'PK invalid synthetic PPTX')
        command=[str(ENGINE),'-env:UserInstallation='+profile.as_uri(),'--headless','--nologo','--nodefault','--norestore','--convert-to','pdf:impress_pdf_Export','--outdir',str(dest),str(source)]
        if name in ('forced_broken','forced_valid','timeout'): command.insert(6,'--infilter=Impress MS PowerPoint 2007 XML')
        start=time.monotonic()
        returncode,timed_out,stdout,stderr=run_process(command,job,0.001 if name=='timeout' else 30)
        record={'case':name,'command_template':'ENGINE -env:UserInstallation=PROFILE_URI --headless --nologo --nodefault --norestore [--infilter=Impress MS PowerPoint 2007 XML] --convert-to pdf:impress_pdf_Export --outdir OUTPUT INPUT','returncode':returncode,'timed_out':timed_out,'elapsed_seconds':round(time.monotonic()-start,3),'stdout':stdout.decode(errors='replace').replace(str(root),'$TEMP'),'stderr':stderr.decode(errors='replace').replace(str(root),'$TEMP')}
        pdf=dest/'input.pdf'; record['pdf_exists']=pdf.exists()
        if pdf.exists():
            record['bytes']=pdf.stat().st_size
            with fitz.open(pdf) as doc:
                record['pages']=[{'size_points':[p.rect.width,p.rect.height],'text':p.get_text()} for p in doc]
                for i,page in enumerate(doc): page.get_pixmap(matrix=fitz.Matrix(1,1)).save(OUT/f'{name}-{i+1}.png')
            shutil.copyfile(pdf,OUT/f'{name}.pdf')
        results.append(record)
    tmp_path=str(root)
report={'engine_version':engine_version,'scope':'Original synthetic fixtures only; unique profile/workdir and process-group timeout, NOT sandboxed; no network or filesystem isolation claimed','temporary_directory_cleaned':not Path(tmp_path).exists(),'results':results}
def require(condition, message):
    if not condition:
        raise RuntimeError(message)

by_case={r['case']:r for r in results}
require(report['temporary_directory_cleaned'], 'Temporary directory cleanup failed')
for name, count in [('standard',1),('forced_valid',1),('wide',2)]:
    r=by_case[name]
    require(r['returncode']==0 and not r['timed_out'] and len(r.get('pages',[]))==count, f'{name}: conversion or page count failed')
    for i,page in enumerate(r['pages'],1):
        require('中文测试' in page['text'], f'{name}: CJK text missing')
        if name=='wide': require(f'WIDE_PAGE_{i}' in page['text'] and f'BODY_{i}' in page['text'], f'{name}: page markers missing')
        expected_width=960 if name=='wide' else 720
        require(abs(page['size_points'][0]-expected_width)<0.1 and abs(page['size_points'][1]-540)<0.1, f'{name}: page dimensions differ')
        require(('Third line retained' if name=='wide' else 'MARKER_PPTX_731') in page['text'], f'{name}: expected paragraph missing')
require(by_case['forced_broken']['returncode']!=0 and not by_case['forced_broken']['pdf_exists'], 'Forced malformed input was not rejected')
require(by_case['timeout']['timed_out'] and by_case['timeout']['returncode'] == -signal.SIGKILL and not by_case['timeout']['pdf_exists'], 'Timeout did not reap killed leader without output')
report['validation_passed']=True
(OUT/'results.json').write_text(json.dumps(report,ensure_ascii=False,indent=2))
print(json.dumps(report,ensure_ascii=False,indent=2))
print(f'Evidence directory: {OUT}')
