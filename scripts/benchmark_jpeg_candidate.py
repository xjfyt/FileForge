#!/usr/bin/env python3
"""Ordinary, deterministic synthetic image benchmark; needs development-only Pillow.
No network, unusual containers, malformed inputs or production-image private data.
Use an existing binary. Files live only in a temporary directory. JSON on stdout.
"""
import argparse
import json
import math
from pathlib import Path
import statistics
import subprocess
import tempfile
import time
from PIL import Image, ImageDraw, ImageCms


def psnr(a, b):
    diff = sum((x-y)**2 for x,y in zip(a.tobytes(),b.convert('RGB').tobytes()))
    mse=diff/len(a.tobytes())
    return None if mse==0 else round(10*math.log10(255**2/mse),3)


def main():
    p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--runs',type=int,default=3);args=p.parse_args()
    binary=args.binary.resolve();results=[];checks={}
    with tempfile.TemporaryDirectory(prefix='fileforge-jpeg-bench-') as tmp:
        root=Path(tmp)
        def invoke(params):
            start=time.perf_counter()
            out=subprocess.run([str(binary),'--root',tmp,'--json','image',*params],capture_output=True,check=False)
            elapsed=(time.perf_counter()-start)*1000
            return out,elapsed
        for name in ['gradient','chart','texture']:
            im=Image.new('RGB',(768,512));pix=im.load()
            for y in range(512):
                for x in range(768):
                    if name=='texture':
                        noise=((x*73856093)^(y*19349663))%37-18
                        pix[x,y]=tuple(max(0,min(255,v+noise)) for v in (40+x*150//768,40+y*150//512,80+int(50*math.sin(x/19)*math.cos(y/27))))
                    else:pix[x,y]=(x*255//767,y*255//511,(x+y)*255//1278)
            if name=='chart':
                d=ImageDraw.Draw(im);d.rectangle((0,0,767,511),fill='white')
                for i,c in enumerate(['red','green','blue','orange','purple']):d.rectangle((40+i*140,500-(i+1)*75,120+i*140,490),fill=c)
                d.text((20,10),'FileForge: ordinary chart / JPEG quality check',fill='black')
            source=root/f'{name}.png';im.save(source)
            for quality in [60,85,95]:
                for sampling in ['s444','s420']:
                    elapsed=[];dst=None
                    for run in range(args.runs):
                        dst=root/f'{name}-{quality}-{sampling}-{run}.jpg'
                        out,ms=invoke(['transcode',source.name,'--format','png','--to','jpeg','--quality',str(quality),'--sampling',sampling,'--output-root',tmp,'--output',dst.name])
                        if out.returncode:raise RuntimeError(out.stdout.decode()+out.stderr.decode())
                        elapsed.append(ms)
                    with Image.open(dst) as decoded:
                        decoded.load();assert decoded.size==im.size
                        score=psnr(im,decoded)
                    results.append(dict(image=name,input_bytes=source.stat().st_size,quality=quality,sampling=sampling,output_bytes=dst.stat().st_size,psnr_db=score,median_cli_ms=round(statistics.median(elapsed),2)))
            # Independent ordinary libjpeg-produced input tests.
            baseline=root/f'{name}-pillow.jpg';im.save(baseline,quality=90,subsampling=0)
            out,_=invoke(['info',baseline.name,'--format','jpeg']);assert out.returncode==0,out.stdout
        exif=Image.Exif();exif[274]=6
        im.save(root/'orientation.jpg',exif=exif)
        profile=ImageCms.ImageCmsProfile(ImageCms.createProfile('sRGB')).tobytes()
        im.save(root/'profile.jpg',icc_profile=profile)
        for name in ['orientation.jpg','profile.jpg']:
            out,_=invoke(['info',name,'--format','jpeg']);v=json.loads(out.stdout)
            assert out.returncode==(0 if name == "orientation.jpg" else 3),(name,out.stdout)
            checks[name]=v
    print(json.dumps(dict(binary_bytes=binary.stat().st_size,runs=args.runs,scope='768x512 deterministic synthetic RGB only; no real-camera corpus or perceptual guarantee; PSNR measured with independent Pillow decoder; includes process startup, decode verification and publication',results=results,metadata_checks=checks),indent=2))


if __name__=='__main__':main()
