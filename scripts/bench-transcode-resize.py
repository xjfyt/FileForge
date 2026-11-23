#!/usr/bin/env python3
"""Ordinary synthetic JPEG/WebP only; three runs, wall time, child RSS, exact bytes.
Requires Pillow for fixture generation and cc for the Linux/macOS RSS helper.
Usage: python3 scripts/bench-transcode-resize.py /absolute/path/fileforge
"""
import json, pathlib, platform, subprocess, sys, tempfile, time
from PIL import Image
from smoke_image_release import verify_publication

def main():
    exe = str(pathlib.Path(sys.argv[1]).resolve())
    rows = []
    with tempfile.TemporaryDirectory(prefix='fileforge-cross-resize-') as temp:
        root = pathlib.Path(temp).resolve(strict=True)
        directory = str(root)
        helper = root / 'rss'
        subprocess.run(['cc', '-O2', str(pathlib.Path(__file__).with_name('bench-child-rss.c')), '-o', str(helper)], check=True)
        for label, size, source_format in [('jpeg-12mp', (4096,3072), 'jpeg'), ('webp-alpha-2mp',(1920,1080),'webp')]:
            w,h=size
            rgb = bytearray(w*h*(4 if source_format=='webp' else 3))
            channels = 4 if source_format=='webp' else 3
            for y in range(h):
                for x in range(w):
                    i=(y*w+x)*channels
                    rgb[i:i+3]=bytes(((x//8+y//4)%256,(x//4+y//8)%256,((x//16)^(y//16))%256))
                    if channels==4: rgb[i+3]=x*255//(w-1)
            img=Image.frombytes('RGBA' if channels==4 else 'RGB', size, bytes(rgb))
            source=root/(label+'.'+source_format)
            img.save(source, format=source_format.upper(), **({'quality':88,'subsampling':2} if channels==3 else {'lossless':True,'exact':True}))
            for algorithm in ['lanczos3','nearest']:
                for target in ['png','jpeg','webp']:
                    for repeat in range(3):
                        out=f'{label}-{algorithm}-{target}-{repeat}.{target}'
                        args=[exe,'--root',directory,'--json','image','transcode',source.name,'--format',source_format,'--to',target,'--max-width','1280','--max-height','1280','--resize-algorithm',algorithm,'--output-root',directory,'--output',out]
                        if target=='jpeg':
                            args+=['--quality','85','--sampling','s420']
                            if channels==4:args+=['--background','ffffff']
                        start=time.perf_counter()
                        p=subprocess.run([str(helper),*args],capture_output=True)
                        elapsed=time.perf_counter()-start
                        report=json.loads(p.stdout)
                        info=verify_publication(p, report, root/out, sys.platform)
                        rows.append(dict(case=label,algorithm=algorithm,target=target,repeat=repeat,wall_ms=round(elapsed*1000,3),peak_rss_kib=int(p.stderr.decode().strip().split('peak_rss_kib=')[-1]),input_bytes=source.stat().st_size,output_bytes=(root/out).stat().st_size,input_size=size,output_size=[info['width'],info['height']]))
    print(json.dumps(dict(platform=platform.platform(),binary_bytes=pathlib.Path(exe).stat().st_size,synthetic_only=True,hard_resource_bound=False,results=rows),indent=2))
if __name__=='__main__':main()
