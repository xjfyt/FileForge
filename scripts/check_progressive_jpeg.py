#!/usr/bin/env python3
"""Ordinary generated JPEGs, per-CLI RSS, independent Pillow output checks. No hostile corpus."""
import argparse, hashlib, json, pathlib, platform, random, subprocess, sys, tempfile, time
from PIL import Image, ImageCms, ImageChops, ImageStat, ImageOps
p=argparse.ArgumentParser();p.add_argument('binary');p.add_argument('--build',default='release');args=p.parse_args()
binary=str(pathlib.Path(args.binary).resolve()); results=[]
with tempfile.TemporaryDirectory() as tmp:
 root=pathlib.Path(tmp)
 def run(name,target=None,expected=0):
  output=f'{name}.{target}';cmd=[binary,'--root',tmp,'--max-bytes','8388608','--json','image','transcode' if target else 'info',name,'--format','jpeg']
  if target:
   cmd+=['--to',target,'--output-root',tmp,'--output',output]
   if target=='jpeg':cmd+=['--quality','85','--sampling','s420']
  helper="import json,os,subprocess,sys,time; o=open(sys.argv[1],'w'); e=open(sys.argv[2],'w'); t=time.monotonic(); p=subprocess.Popen(sys.argv[3:],stdout=o,stderr=e); _,s,r=os.wait4(p.pid,0); p.returncode=os.waitstatus_to_exitcode(s); print(json.dumps([p.returncode,r.ru_maxrss,(time.monotonic()-t)*1000,r.ru_utime,r.ru_stime]))"
  measure=subprocess.run([sys.executable,'-c',helper,str(root/'out.json'),str(root/'err.txt')]+cmd,capture_output=True,check=True)
  code,rss,ms,user,system=json.loads(measure.stdout);report=json.loads((root/'out.json').read_text());assert code in (expected if isinstance(expected,tuple) else (expected,)),(name,target,code,report)
  row=dict(input=name,target=target,exit=code,input_bytes=(root/name).stat().st_size,peak_rss_kib=rss,cli_wall_ms=round(ms,2),user_seconds=user,system_seconds=system)
  if target and code==4:
   assert report['diagnostics'][0]['message'].startswith('WebP output supports at most' if target=='webp' else 'Image output budget exceeded'),report
   assert not (root/output).exists()
   row['refusal_reason']='4MP WebP output limit; no pixel decode/publication' if target=='webp' else '8 MiB encoded output budget; no publication'
  if not target and code==0:
   for k in ['coding','scans','coefficient_storage_bytes','scan_coefficient_work','estimated_working_bytes']:row[k]=report['image'][k]
  if target and code==0:
   out=Image.open(root/output);out.load();source=Image.open(root/name);expected_image=ImageOps.exif_transpose(source).convert('RGB')
   assert out.size==expected_image.size and out.mode=='RGB',(out.size,expected_image.size)
   diff=ImageStat.Stat(ImageChops.difference(out,expected_image));row['pillow_mean_abs_error']=round(sum(diff.mean)/3,5)
   assert row['pillow_mean_abs_error'] < (1.5 if target=='png' else 16),row
   assert not out.getexif() and 'icc_profile' not in out.info
   row['output_bytes']=(root/output).stat().st_size
  results.append(row);return row
 small=Image.new('RGB',(96,64));small.putdata([(x*2,y*3,x^y) for y in range(64) for x in range(96)])
 for sampling in [0,1,2]:
  for o in range(1,9):
   exif=Image.Exif();exif[274]=o;exif[315]='Private author';exif[34665]={40961:1}
   name=f'small-s{sampling}-o{o}.jpg';small.save(root/name,quality=90,subsampling=sampling,progressive=True,exif=exif)
   run(name,'png')
 # Deterministic moderate texture, large enough to exercise coefficient storage but
 # comfortably inside encoded 8 MiB. No claim of representative camera content.
 rng=random.Random(37);tile=Image.frombytes('RGB',(256,192),rng.randbytes(256*192*3))
 texture=tile.resize((1008,756),Image.Resampling.BICUBIC).resize((4032,3024),Image.Resampling.BICUBIC)
 gradient=small.resize((4000,3000),Image.Resampling.BICUBIC)
 cases=[('gradient-12mp-baseline',gradient,False,2),('gradient-12mp-progressive',gradient,True,2),('texture-12mp-progressive-444',texture,True,0),('texture-12mp-progressive-422',texture,True,1),('texture-12mp-progressive-420',texture,True,2),('gray-12mp-progressive',texture.convert('L'),True,0)]
 for label,im,progressive,sampling in cases:
  name=label+'.jpg';exif=Image.Exif();exif[274]=6;exif[315]='Private ordinary author'
  im.save(root/name,quality=85,subsampling=sampling,progressive=progressive,exif=exif)
  run(name);run(name,'jpeg');run(name,'png',expected=(0,4) if 'gradient' not in label else 0);run(name,'webp',expected=4)
 # Common valid files outside supported scope, not malformed streams.
 small.save(root/'icc-progressive.jpg',progressive=True,icc_profile=ImageCms.ImageCmsProfile(ImageCms.createProfile('sRGB')).tobytes());run('icc-progressive.jpg',expected=3)
 small.resize((4096,4096)).save(root/'16mp.jpg',progressive=True);run('16mp.jpg',expected=4)
 # A JPEG-produced 12MP PNG does not silently expand the existing PNG command limits.
 cmd=[binary,'--root',tmp,'--max-bytes','8388608','--json','image','info','gradient-12mp-progressive.jpg.png','--format','png']
 reject=subprocess.run(cmd,capture_output=True);assert reject.returncode==4,reject.stdout
print(json.dumps(dict(scope='Ordinary synthetic Pillow samples, not actual phone photos or adversarial coverage. Linux wait4 ru_maxrss via fresh lightweight launcher (~10 MiB floor), not a hard memory bound.',build=args.build,platform=platform.platform(),pillow=Image.__version__,binary_sha256=hashlib.sha256(pathlib.Path(binary).read_bytes()).hexdigest(),results=results),indent=2))
