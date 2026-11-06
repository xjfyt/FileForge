#!/usr/bin/env python3
"""Ordinary Pillow fixtures; independent pixel oracle and complete-file timings."""
import argparse, json, subprocess, tempfile, time
from pathlib import Path
from PIL import Image
p=argparse.ArgumentParser(); p.add_argument('binary'); p.add_argument('--native', action='store_true'); args=p.parse_args(); binary=str(Path(args.binary).resolve())
root=Path(tempfile.mkdtemp(prefix='fileforge-geometry-')); rows=[]; counter=0
rgb=Image.new('RGB',(96,64)); rgb.putdata([((x*11+y*7)%256,(x*3+y*13)%256,(x*17+y*5)%256) for y in range(64) for x in range(96)])
rgba=rgb.convert('RGBA'); rgba.putalpha(Image.frombytes('L',rgb.size,bytes((x*7+y*11)%256 for y in range(64) for x in range(96))))
rgb.save(root/'rgb.png'); rgba.save(root/'rgba.png'); rgba.save(root/'rgba.webp',lossless=True,exact=True)
for o in range(1,9):
    exif=Image.Exif(); exif[274]=o
    rgb.save(root/f'jpeg{o}.jpg',quality=93,subsampling=0,exif=exif)
def run(name,fmt,to='png',extra=(),ok=True,out=None):
    global counter
    counter+=1; out=out or f'out{counter}.{dict(jpeg="jpg").get(to,to)}'
    cmd=[binary,'--root',str(root),'--json','image','transcode',name,'--format',fmt,'--to',to,'--output-root',str(root),'--output',out,*extra]
    if to=='jpeg': cmd += ['--quality','90','--sampling','s444']
    t=time.perf_counter(); r=subprocess.run(cmd,capture_output=True); ms=(time.perf_counter()-t)*1000
    if ok:
        assert r.returncode==0,(cmd,r.stdout,r.stderr)
        j=json.loads(r.stdout); rows.append(dict(source=name,target=to,args=list(extra),ms=round(ms,2),bytes=(root/out).stat().st_size))
        return Image.open(root/out).copy(),j,out
    assert r.returncode!=0,(cmd,r.stdout); return r
for name,fmt in [('rgb.png','png'),('rgba.png','png'),('rgba.webp','webp')]+[(f'jpeg{o}.jpg','jpeg') for o in range(1,9)]:
    baseline,_,_=run(name,fmt)
    for degrees,flip in [('90','horizontal'),('180','vertical'),('270','horizontal')]:
        expected=baseline.crop((3,5,23,35)).transpose({'90':Image.Transpose.ROTATE_270,'180':Image.Transpose.ROTATE_180,'270':Image.Transpose.ROTATE_90}[degrees]).transpose(Image.Transpose.FLIP_LEFT_RIGHT if flip=='horizontal' else Image.Transpose.FLIP_TOP_BOTTOM)
        for target in ['png','webp']:
            result,j,_=run(name,fmt,target,['--crop','3,5,20,30','--rotate',degrees,'--flip',flip])
            assert result.mode==expected.mode and result.size==expected.size and result.tobytes()==expected.tobytes(),(name,degrees,flip,target)
            assert j['conversion']['image']['geometry']['discarded_pixels']==baseline.width*baseline.height-600
            assert any(x['code']=='crop_discarded_pixels' for x in j['losses'])
    result,j,out=run(name,fmt,extra=['--crop',f'0,0,{baseline.width},{baseline.height}'])
    assert result.tobytes()==baseline.tobytes() and not any(x['code']=='crop_discarded_pixels' for x in j['losses'])
    saved=(root/out).read_bytes(); run(name,fmt,extra=['--rotate','90'],ok=False,out=out); assert (root/out).read_bytes()==saved
    result,j,_=run(name,fmt,extra=['--crop','0,0,40,20','--rotate','90','--max-width','10','--max-height','10','--resize-algorithm','nearest'])
    assert result.size==(5,10)
# Alpha must never be silently flattened; explicit background remains required.
run('rgba.png','png','jpeg',['--rotate','90'],ok=False)
result,j,_=run('rgba.png','png','jpeg',['--rotate','90','--background','ffffff']); assert result.size==(64,96) and j['conversion']['image']['alpha_composited']
for options in [['--crop','0,0,0,1'],['--crop','4294967295,0,2,2'],['--rotate','45'],['--flip','both'],['--rotate','90','--target-bytes','10000','--min-quality','10']]:
    run('rgb.png','png','jpeg',options,ok=False)
# Native modes retain alpha; lossless must also retain every hidden RGB sample.
if args.native:
    baseline,_,_=run('rgba.png','png')
    expected=baseline.crop((3,5,23,35)).transpose(Image.Transpose.ROTATE_270)
    for mode in ['lossless','lossy']:
        result,j,_=run('rgba.png','png','webp',['--crop','3,5,20,30','--rotate','90','--webp-mode',mode,'--webp-quality','85','--webp-effort','2'])
        assert result.getchannel('A').tobytes()==expected.getchannel('A').tobytes()
        if mode=='lossless': assert result.tobytes()==expected.tobytes()
        assert j['conversion']['image']['lossy']==(mode=='lossy')
# Geometry intermediates use a 4MP budget, even if a later resize is requested.
large_source=rgb.resize((2200,2000)); large_source.save(root/'over4mp.jpg',quality=85)
run('over4mp.jpg','jpeg',extra=['--rotate','90','--max-width','100','--max-height','100'],ok=False)
result,j,_=run('over4mp.jpg','jpeg',extra=['--crop','0,0,20,30','--rotate','90'])
assert result.size==(30,20)
# Moderate ordinary benchmark: identical encoder, with and without geometry.
large=rgb.resize((1600,1200)); large.save(root/'large.jpg',quality=92)
for options in [[],['--rotate','90'],['--flip','horizontal'],['--crop','100,100,1200,900']]:
    for _ in range(3): run('large.jpg','jpeg','jpeg',options)
print(json.dumps(dict(status='passed',successful_runs=len(rows),artifacts=str(root),measurements=rows),indent=2))
