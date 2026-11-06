#!/usr/bin/env python3
"""Ordinary synthetic 12Mi-pixel images; fresh-process wait4 RSS, not hard limits."""
import hashlib,json,pathlib,random,subprocess,sys,tempfile
from PIL import Image,ImageChops,ImageStat,ImageOps
binary=str(pathlib.Path(sys.argv[1]).resolve());results=[]
helper="import json,os,subprocess,sys,time; o=open(sys.argv[1],'w'); e=open(sys.argv[2],'w'); t=time.monotonic(); p=subprocess.Popen(sys.argv[3:],stdout=o,stderr=e); _,s,r=os.wait4(p.pid,0); p.returncode=os.waitstatus_to_exitcode(s); print(json.dumps([p.returncode,r.ru_maxrss,time.monotonic()-t]))"
with tempfile.TemporaryDirectory() as tmp:
 root=pathlib.Path(tmp)
 def run(name,mode,flags=[],source='jpeg',target='webp',expected=(0,4)):
  output=f'{name}-{mode}.{target}';cmd=[binary,'--root',tmp,'--max-bytes','8388608','--json','image','transcode',name,'--format',source,'--to',target,'--output-root',tmp,'--output',output]+flags
  m=subprocess.run([sys.executable,'-c',helper,str(root/'report'),str(root/'err')]+cmd,capture_output=True,check=True)
  code,rss,seconds=json.loads(m.stdout);report=json.loads((root/'report').read_text());assert code in expected,(cmd,code,report)
  row=dict(input=name,mode=mode,exit=code,peak_rss_kib=rss,seconds=round(seconds,3),input_bytes=(root/name).stat().st_size)
  if code==0:
   meta=report['conversion']['image'];assert meta['lossy']==('lossy' in flags) and not meta['sanitized'] and meta['output_decoded']
   assert [v['code'] for v in report['losses']]==(['lossy_webp_encoding'] if 'lossy' in flags else [])
   im=Image.open(root/output);im.load();ref=ImageOps.exif_transpose(Image.open(root/name)).convert('RGB');assert im.size==ref.size
   assert not im.getexif() and 'icc_profile' not in im.info
   row.update(output_bytes=(root/output).stat().st_size,pillow_mean_error=round(sum(ImageStat.Stat(ImageChops.difference(im.convert('RGB'),ref)).mean)/3,5),metadata=meta,losses=report['losses'])
  else:
   row['diagnostics']=report['diagnostics'];assert not (root/output).exists()
  results.append(row);print(json.dumps({k:v for k,v in row.items() if k!='metadata'}),file=sys.stderr,flush=True)
  return output,code,cmd
 gradient=Image.frombytes('RGB',(256,192),bytes(v for y in range(192) for x in range(256) for v in (x,y,(x+y)//2))).resize((4096,3072),Image.Resampling.BICUBIC)
 tile=Image.frombytes('RGB',(256,192),random.Random(37).randbytes(256*192*3));texture=tile.resize((1024,768),Image.Resampling.BICUBIC).resize((4096,3072),Image.Resampling.BICUBIC)
 for name,im,progressive in [('gradient',gradient,False),('texture',texture,True),('gray',texture.convert('L'),True)]:
  exif=Image.Exif();exif[274]=6;exif[315]='Ordinary private author';im.save(root/(name+'.jpg'),quality=85,subsampling=0 if name=='gray' else 2,progressive=progressive,exif=exif)
  for mode,flags in [('rust',[]),('lossless',['--webp-mode','lossless','--webp-quality','75','--webp-effort','4']),('lossy',['--webp-mode','lossy','--webp-quality','75','--webp-effort','4'])]:
   output,code,cmd=run(name+'.jpg',mode,flags)
   if code==0 and name=='gradient':
    digest=hashlib.sha256((root/output).read_bytes()).hexdigest();repeat=subprocess.run(cmd,capture_output=True);assert repeat.returncode!=0;assert hashlib.sha256((root/output).read_bytes()).hexdigest()==digest
    run(output,'png-boundary',source='webp',target='png',expected=(4,))
    assert subprocess.run([binary,'--root',tmp,'--json','image','info',output,'--format','webp'],capture_output=True).returncode==0
  run(name+'.jpg','effort-rejected',['--webp-mode','lossy','--webp-quality','75','--webp-effort','5'],expected=(4,))
 for mode in ['lossless','lossy']:
  run('texture.jpg',mode+'-q100',['--webp-mode',mode,'--webp-quality','100','--webp-effort','4'])
 rgba=Image.new('RGBA',(4096,3072),(20,80,120,0));rgba.paste((150,100,40,127),(0,0,2048,3072));rgba.paste((5,250,100,255),(2048,0,4096,1536));rgba.save(root/'alpha.webp',lossless=True,exact=True)
 for mode in ['lossless','lossy']:
  output,code,_=run('alpha.webp','alpha-'+mode,['--webp-mode',mode,'--webp-quality','75','--webp-effort','4'],source='webp',expected=(0,));out=Image.open(root/output).convert('RGBA');ref=Image.open(root/'alpha.webp').convert('RGBA');assert out.getchannel('A').tobytes()==ref.getchannel('A').tobytes()
  if mode=='lossless':assert out.tobytes()==ref.tobytes()
 gradient.save(root/'large.png');run('large.png','png-source-boundary',source='png',expected=(4,))
 gradient.save(root/'density.jpg',dpi=(72,72));run('density.jpg','density',expected=(3,))
print(json.dumps(dict(scope=__doc__,binary_sha256=hashlib.sha256(pathlib.Path(binary).read_bytes()).hexdigest(),results=results),indent=2))
