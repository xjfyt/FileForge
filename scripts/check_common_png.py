#!/usr/bin/env python3
"""Ordinary PNG fixtures, Pillow decoder and LittleCMS sRGB interoperability."""
import io, json, pathlib, struct, subprocess, sys, tempfile
from PIL import Image, ImageCms, PngImagePlugin, ImageChops
binary=str(pathlib.Path(sys.argv[1]).resolve())
results=[]
native='--native' in sys.argv[2:]
with tempfile.TemporaryDirectory() as tmp:
 root=pathlib.Path(tmp)
 def run(name,target='webp',common=True,expected=0,extra=()):
  output=f'{len(results)}.{target}'
  args=[binary,'--root',tmp,'--json','image','transcode',name,'--format','png','--to',target,'--output-root',tmp,'--output',output]
  if common: args+=['--png-common']
  if target=='jpeg':args+=['--quality','100','--sampling','s444']
  p=subprocess.run(args+list(extra),capture_output=True);report=json.loads(p.stdout)
  assert p.returncode==expected,(name,p.returncode,report,p.stderr)
  results.append({'case':name,'target':target,'opt_in':common,'exit':p.returncode})
  if expected:assert not (root/output).exists()
  return root/output,report
 tags=PngImagePlugin.PngInfo(); tags.add(b'sRGB',b'\0'); tags.add(b'gAMA',struct.pack('>I',45455));tags.add(b'cHRM',struct.pack('>8I',31270,32900,64000,33000,30000,60000,15000,6000));tags.add_text('Author','PRIVATE EXAMPLE')
 for mode in ('RGB','RGBA','L','LA','P','1'):
  im=Image.new(mode,(32,24))
  if mode=='P':
   im.putpalette([v for i in range(256) for v in (i,255-i,(i*3)%256)])
  for y in range(24):
   for x in range(32):
    v=(x*7+y*3)%256
    im.putpixel((x,y), {'RGB':(v,40,90),'RGBA':(v,40,90,(x*8)%256),'L':v,'LA':(v,(x*8)%256),'P':v,'1':255 if v>100 else 0}[mode])
  name=mode+'.png';kwargs={'transparency':bytes(range(256))} if mode=='P' else {}
  im.save(root/name,pnginfo=tags,dpi=(300,150),**kwargs)
  run(name,common=False,expected=3)
  out,report=run(name);actual=Image.open(out).convert('RGBA');expected=Image.open(root/name).convert('RGBA');assert actual.tobytes()==expected.tobytes(),mode
  assert b'PRIVATE EXAMPLE' not in out.read_bytes() and 'PRIVATE EXAMPLE' not in json.dumps(report)
  losses={d['code'] for d in report['losses']};assert {'png_text_removed','png_density_removed'}<=losses
  if mode in ('RGBA','LA','P'):run(name,'jpeg',expected=2)
  out,_=run(name,'jpeg',extra=('--background','ffffff') if mode in ('RGBA','LA','P') else ())
  jpeg=Image.open(out);profile=jpeg.info['icc_profile'];assert 'dpi' not in jpeg.info
  managed=ImageCms.profileToProfile(jpeg,ImageCms.ImageCmsProfile(io.BytesIO(profile)),ImageCms.createProfile('sRGB'),outputMode='RGB',renderingIntent=1)
  assert max(hi for lo,hi in ImageChops.difference(jpeg,managed).getextrema())<=1
  run(name,extra=('--max-width','8','--max-height','8'))
 # Optional native backend coverage uses ordinary alpha-rich RGBA and indexed+tRNS.
 if native:
  for name in ('RGBA.png','P.png'):
   expected=Image.open(root/name).convert('RGBA')
   for mode in ('lossless','lossy'):
    args=('--webp-mode',mode,'--webp-quality','83','--webp-effort','2')
    out,report=run(name,extra=args)
    actual=Image.open(out).convert('RGBA');meta=report['conversion']['image']
    assert actual.getchannel('A').tobytes()==expected.getchannel('A').tobytes()
    if mode=='lossless':assert actual.tobytes()==expected.tobytes()
    assert meta['options']['webp']=={'lossy':mode=='lossy','quality':83,'effort':2},meta
    assert meta['lossy']==(mode=='lossy') and meta['output_encoding']==mode+'_webp'
    assert meta['encoding_backend']=='webp-0.3.1/libwebp-sys-0.9.6'
    assert b'PRIVATE EXAMPLE' not in out.read_bytes() and 'PRIVATE EXAMPLE' not in json.dumps(report)
    assert not any(k in actual.info for k in ('icc_profile','exif','xmp'))
    before=out.read_bytes()
    repeat=[binary,'--root',tmp,'--json','image','transcode',name,'--format','png','--to','webp','--png-common','--output-root',tmp,'--output',out.name]+list(args)
    retry=subprocess.run(repeat,capture_output=True)
    assert retry.returncode==1,(retry.stdout,retry.stderr)
    assert out.read_bytes()==before
    results.append({'case':name,'native_mode':mode,'quality':83,'effort':2,'alpha_exact':True,'hidden_rgb_exact':mode=='lossless','repeat_no_replace':True})
 # Plain grayscale also needs explicit opt-in, while plain RGB retains old path.
 for mode in ('L','RGB'):
  name='plain-'+mode+'.png';Image.new(mode,(12,9),100 if mode=='L' else (100,50,25)).save(root/name)
  run(name,common=False,expected=3 if mode=='L' else 0);run(name)
 # Ordinary unsupported color declarations must not be treated as sRGB.
 for label,chunk,value in [('gamma',b'gAMA',struct.pack('>I',45455)),('chroma',b'cHRM',struct.pack('>8I',31270,32900,64000,33000,30000,60000,15000,6000)),('conflict',b'gAMA',struct.pack('>I',100000))]:
  t=PngImagePlugin.PngInfo();t.add(chunk,value)
  if label=='conflict':t.add(b'sRGB',b'\0')
  Image.new('RGB',(8,8)).save(root/(label+'.png'),pnginfo=t);run(label+'.png',expected=3)
 Image.new('RGB',(8,8)).save(root/'icc.png',icc_profile=ImageCms.ImageCmsProfile(ImageCms.createProfile('sRGB')).tobytes());run('icc.png',expected=3)
 Image.new('I;16',(8,8)).save(root/'16bit.png');run('16bit.png',expected=3)
 # Existing source pixel budget, even with a small requested output.
 Image.new('L',(2049,2048)).save(root/'over-pixels.png');run('over-pixels.png',expected=4,extra=('--max-width','8','--max-height','8'))
print(json.dumps({'pillow':Image.__version__,'littlecms':ImageCms.core.littlecms_version,'checks':len(results),'results':results},indent=2))
