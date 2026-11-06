#!/usr/bin/env python3
"""Ordinary Pillow fixtures only; per-child Linux ru_maxrss (KiB), no adversarial inputs."""
import argparse, json, os, pathlib, subprocess, tempfile, time, sys
from PIL import Image, ImageCms, ImageOps
p = argparse.ArgumentParser(); p.add_argument('binary'); p.add_argument('--build', default='unspecified'); args = p.parse_args()
binary = str(pathlib.Path(args.binary).resolve())
results = []
with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp)
    def run(name, target=None, expect=0):
        cmd = [binary, '--root', tmp, '--max-bytes', '8388608', '--json', 'image']
        cmd += ['transcode' if target else 'info', name, '--format', 'jpeg']
        if target:
            cmd += ['--to', target, '--output-root', tmp, '--output', name+'.'+target]
            if target == 'jpeg': cmd += ['--quality','85','--sampling','s420']
        # Use a fresh lightweight launcher so Pillow's large source buffers do not
        # contaminate the child's inherited pre-exec RSS high-water mark.
        stdout = root/'stdout.json'; stderr = root/'stderr.txt'
        helper = "import json,os,subprocess,sys; out=open(sys.argv[1],'w'); err=open(sys.argv[2],'w'); p=subprocess.Popen(sys.argv[3:],stdout=out,stderr=err); _,s,r=os.wait4(p.pid,0); p.returncode=os.waitstatus_to_exitcode(s); print(json.dumps([p.returncode,r.ru_maxrss]))"
        begin = time.monotonic()
        measured = subprocess.run([sys.executable,'-c',helper,str(stdout),str(stderr)]+cmd,capture_output=True,check=True)
        code, rss = json.loads(measured.stdout); report = json.loads(stdout.read_text())
        assert code == expect, (name, code, report)
        results.append(dict(input=name,target=target,exit=code,peak_rss_kib=rss,elapsed_ms=round((time.monotonic()-begin)*1000,1),input_bytes=(root/name).stat().st_size))
        return root/(name+'.'+str(target))
    im = Image.new('RGB',(96,64))
    im.putdata([(x*2,y*3,x^y) for y in range(64) for x in range(96)])
    im.save(root/'baseline.jpg',quality=90,subsampling=0)
    baseline = Image.open(run('baseline.jpg','png')); baseline.load()
    for orientation in range(1,9):
        exif = Image.Exif(); exif[274] = orientation; exif[315] = 'Ordinary private author'; exif[34665] = {40961:1}
        name = f'orientation-{orientation}.jpg'; im.save(root/name,quality=90,subsampling=0,exif=exif)
        out = Image.open(run(name,'png')); out.load()
        transforms = {2:Image.Transpose.FLIP_LEFT_RIGHT,3:Image.Transpose.ROTATE_180,4:Image.Transpose.FLIP_TOP_BOTTOM,5:Image.Transpose.TRANSPOSE,6:Image.Transpose.ROTATE_270,7:Image.Transpose.TRANSVERSE,8:Image.Transpose.ROTATE_90}
        expected = baseline.transpose(transforms[orientation]) if orientation != 1 else baseline
        assert out.size == expected.size and out.tobytes() == expected.tobytes()
        encoded = run(name,'jpeg'); assert b'Ordinary private author' not in encoded.read_bytes() and b'Exif\0\0' not in encoded.read_bytes()
    data = (root/'orientation-6.jpg').read_bytes(); assert data[2:6] == b'\xff\xe0\x00\x10'
    (root/'non-jfif-srgb.jpg').write_bytes(data[:2]+data[20:]); run('non-jfif-srgb.jpg','png')
    im.save(root/'progressive.jpg',progressive=True); run('progressive.jpg')
    im.save(root/'profile.jpg',icc_profile=ImageCms.ImageCmsProfile(ImageCms.createProfile('sRGB')).tobytes()); run('profile.jpg',expect=3)
    for size, name, expect in [((2048,2048),'4mp.jpg',0),((4000,3000),'12mp.jpg',0)]:
        large = im.resize(size); exif = Image.Exif(); exif[274]=6
        large.save(root/name,quality=90,exif=exif)
        run(name,'jpeg',expect)
print(json.dumps(dict(build=args.build,scope='Linux binary; ordinary synthetic Pillow 13.0 JPEGs, not actual phone photos; peak process RSS measured with lightweight launcher (~10 MiB measurement floor), not bounded; elapsed includes launcher startup',results=results),indent=2))
