#!/usr/bin/env python3
"""Ordinary legal ICC color patches; independent Pillow/lcms2 reference."""
import ctypes as c, io, json, pathlib, subprocess, sys, tempfile, time
from PIL import Image, ImageCms, ImageChops, ImageStat
binary = str(pathlib.Path(sys.argv[1]).resolve())
class xyY(c.Structure): _fields_ = [('x',c.c_double),('y',c.c_double),('Y',c.c_double)]
class Primaries(c.Structure): _fields_ = [('r',xyY),('g',xyY),('b',xyY)]
lcms=c.CDLL('liblcms2.so.2')
lcms.cmsBuildParametricToneCurve.argtypes=[c.c_void_p,c.c_int,c.POINTER(c.c_double)];lcms.cmsBuildParametricToneCurve.restype=c.c_void_p
lcms.cmsCreateRGBProfile.argtypes=[c.POINTER(xyY),c.POINTER(Primaries),c.POINTER(c.c_void_p)];lcms.cmsCreateRGBProfile.restype=c.c_void_p
lcms.cmsSaveProfileToMem.argtypes=[c.c_void_p,c.c_void_p,c.POINTER(c.c_uint32)]
lcms.cmsCloseProfile.argtypes=[c.c_void_p];lcms.cmsFreeToneCurve.argtypes=[c.c_void_p]
def p3():
    curve=lcms.cmsBuildParametricToneCurve(None,4,(c.c_double*5)(2.4,1/1.055,.055/1.055,1/12.92,.04045))
    p=lcms.cmsCreateRGBProfile(c.byref(xyY(.3127,.329,1)),c.byref(Primaries(xyY(.68,.32,1),xyY(.265,.69,1),xyY(.15,.06,1))),(c.c_void_p*3)(curve,curve,curve))
    n=c.c_uint32();assert lcms.cmsSaveProfileToMem(p,None,c.byref(n));b=c.create_string_buffer(n.value);assert lcms.cmsSaveProfileToMem(p,b,c.byref(n));lcms.cmsCloseProfile(p);lcms.cmsFreeToneCurve(curve);return b.raw
profiles={'srgb':ImageCms.ImageCmsProfile(ImageCms.createProfile('sRGB')).tobytes(),'display-p3':p3(),'adobe-rgb':pathlib.Path('/usr/share/color/icc/compatibleWithAdobeRGB1998.icc').read_bytes()}
results=[]
with tempfile.TemporaryDirectory() as tmp:
    root=pathlib.Path(tmp)
    def run(name,target='png',expect=0):
        cmd=[binary,'--root',tmp,'--max-bytes','8388608','--json','image','transcode',name,'--format','jpeg','--to',target,'--output-root',tmp,'--output',name+'.'+target]
        if target=='jpeg':cmd+=['--quality','95','--sampling','s444']
        helper="import json,os,subprocess,sys; p=subprocess.Popen(sys.argv[3:],stdout=open(sys.argv[1],'w'),stderr=open(sys.argv[2],'w')); _,s,r=os.wait4(p.pid,0); p.returncode=os.waitstatus_to_exitcode(s); print(json.dumps([p.returncode,r.ru_maxrss]))"
        begin=time.monotonic();r=subprocess.run([sys.executable,'-c',helper,str(root/'stdout'),str(root/'stderr')]+cmd,capture_output=True,check=True);code,rss=json.loads(r.stdout);report=json.loads((root/'stdout').read_text());assert code==expect,(name,report)
        result={'input':name,'target':target,'exit':code,'elapsed_ms':round(1000*(time.monotonic()-begin),1),'peak_rss_kib':rss}
        if code==0:result['output_bytes']=(root/(name+'.'+target)).stat().st_size
        results.append(result);return root/(name+'.'+target),result
    # 216 ordinary uniform color patches, 16x16 each, including neutral and saturated colors.
    im=Image.new('RGB',(96,576));px=im.load()
    colors=[(r,g,b) for r in range(0,256,51) for g in range(0,256,51) for b in range(0,256,51)]
    for k,color in enumerate(colors):
        for y in range((k//6)*16,(k//6+1)*16):
            for x in range((k%6)*16,(k%6+1)*16):px[x,y]=color
    for name,profile in profiles.items():
        file=name+'.jpg';im.save(root/file,quality=100,subsampling=0,icc_profile=profile)
        # First export the same JPEG without ICC, to isolate CMS error from JPEG decoder differences.
        data=(root/file).read_bytes();p=2;plain=data[:2]
        while data[p:p+2]!=b'\xff\xda':
            length=int.from_bytes(data[p+2:p+4],'big');segment=data[p:p+length+2]
            if not(segment[:2]==b'\xff\xe2' and segment[4:].startswith(b'ICC_PROFILE\0')):plain+=segment
            p+=length+2
        (root/(name+'-untagged.jpg')).write_bytes(plain+data[p:]);baseline,_=run(name+'-untagged.jpg')
        out,metric=run(file);decoded=Image.open(baseline)
        expected=ImageCms.profileToProfile(decoded,ImageCms.ImageCmsProfile(io.BytesIO(profile)),ImageCms.createProfile('sRGB'),renderingIntent=1,outputMode='RGB')
        got=Image.open(out);diff=ImageChops.difference(expected,got);metric['cms_max_channel_error']=max(v[1] for v in diff.getextrema());metric['cms_mean_channel_error']=sum(ImageStat.Stat(diff).mean)/3
        assert metric['cms_max_channel_error']<=2,metric
        independent=ImageCms.profileToProfile(Image.open(root/file),ImageCms.ImageCmsProfile(io.BytesIO(profile)),ImageCms.createProfile('sRGB'),renderingIntent=1,outputMode='RGB');metric['pillow_end_to_end_max_error']=max(v[1] for v in ImageChops.difference(independent,got).getextrema())
        assert metric['pillow_end_to_end_max_error']<=2,metric
        jpeg,_=run(file,'jpeg');assert Image.open(jpeg).info.get('icc_profile');run(jpeg.name,'png');run(file,'webp')
    # Ordinary grayscale remains supported untagged. A legal grayscale profile
    # is outside this RGB-only feature; RGB-tagged grayscale is a model mismatch.
    gray=im.convert('L')
    gray.save(root/'gray-untagged.jpg',quality=90);run('gray-untagged.jpg')
    gray_profile=pathlib.Path('/usr/share/color/icc/Gray.icc').read_bytes()
    gray.save(root/'gray-profile.jpg',quality=90,icc_profile=gray_profile);run('gray-profile.jpg',expect=3)
    for progressive in (False,True):
        name=f'gray-rgb-profile-{progressive}.jpg'
        gray.save(root/name,quality=90,progressive=progressive,icc_profile=profiles['srgb'])
        for target in ('jpeg','png','webp'):
            out,_=run(name,target,expect=3);assert not out.exists()
    # Photo-sized budget and orientation/privacy verification, no adversarial inputs.
    photo=im.resize((4000,3000));exif=Image.Exif();exif[274]=6;exif[315]='Ordinary private author';exif[34665]={40961:65535}
    photo.save(root/'12mp-p3.jpg',quality=90,icc_profile=profiles['display-p3'],exif=exif)
    for target in ('jpeg','png','webp'):
        out,_=run('12mp-p3.jpg',target);assert Image.open(out).size==(3000,4000);assert b'Ordinary private author' not in out.read_bytes();assert bool(Image.open(out).info.get('icc_profile'))==(target=='jpeg')
    # Existing outputs must not be replaced.
    out=root/'12mp-p3.jpg.png';before=out.read_bytes();run('12mp-p3.jpg','png',expect=1);assert out.read_bytes()==before
print(json.dumps({'binary_bytes':pathlib.Path(binary).stat().st_size,'pillow_lcms':ImageCms.core.littlecms_version,'results':results},indent=2))
