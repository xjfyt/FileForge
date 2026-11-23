#!/usr/bin/env python3
"""Ordinary deterministic PNGs only; Linux/macOS child RSS, wall time, exact output bytes.
Usage: python3 scripts/bench-png-resize.py /absolute/path/fileforge
"""
import json, math, pathlib, platform, struct, subprocess, sys, tempfile, time, zlib
from smoke_image_release import verify_publication

def chunk(kind, data):
    return struct.pack('>I', len(data))+kind+data+struct.pack('>I', zlib.crc32(kind+data))
def fixture(path, w, h, rgba):
    data = bytearray()
    for y in range(h):
        data.append(0)
        for x in range(w):
            data.extend((((x//4)*7//5+(y//4)//3)%256,((y//4)*5//7+(x//4)//8)%256, int((math.sin((x//4)/23)+math.cos((y//4)/31)+2)*63)))
            if rgba:
                data.append(((x//4)*255)//max(w//4-1,1))
    path.write_bytes(b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',w,h,8,6 if rgba else 2,0,0,0))+chunk(b'IDAT',zlib.compress(data,1))+chunk(b'IEND',b''))

def main():
    exe = str(pathlib.Path(sys.argv[1]).resolve())
    results = []
    with tempfile.TemporaryDirectory(prefix='fileforge-resize-bench-') as temp:
        root = pathlib.Path(temp).resolve(strict=True)
        directory = str(root)
        helper = root / 'measure-child'
        subprocess.run(['cc', '-O2', str(pathlib.Path(__file__).with_name('bench-child-rss.c')), '-o', str(helper)], check=True)
        for label,w,h,rgba,bound,upscale in [('gradient-rgb',1920,1080,False,640,False),('gradient-rgba',2048,2048,True,512,False),('small-alpha',256,256,True,512,True)]:
            source=root/(label+'.png'); fixture(source,w,h,rgba)
            for algorithm in ['lanczos3','nearest']:
                for repeat in range(3):
                    output=f'{label}-{algorithm}-{repeat}.png'
                    args=[exe,'--root',directory,'--json','image','resize',source.name,'--format','png','--max-width',str(bound),'--max-height',str(bound),'--algorithm',algorithm,'--output-root',directory,'--output',output]
                    if upscale: args.append('--allow-upscale')
                    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
                        start=time.perf_counter(); p=subprocess.Popen([str(helper), *args],stdout=stdout,stderr=stderr)
                        p.wait()
                        elapsed=time.perf_counter()-start
                        stdout.seek(0); report=json.load(stdout)
                        stderr.seek(0); rss=int(stderr.read().decode().strip().split("peak_rss_kib=")[-1])
                    image=verify_publication(p, report, root/output, sys.platform)
                    results.append(dict(case=label,algorithm=algorithm,repeat=repeat,wall_ms=round(elapsed*1000,3),peak_rss_kib=rss,input_bytes=source.stat().st_size,output_bytes=(root/output).stat().st_size,input_size=[w,h],output_size=[image['output_width'],image['output_height']],core_duration_ms=report['duration_ms']))
    print(json.dumps(dict(platform=platform.platform(),binary_bytes=pathlib.Path(exe).stat().st_size,synthetic_only=True,results=results),indent=2))
if __name__=='__main__':main()
