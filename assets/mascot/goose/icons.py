"""all icon sizes from i3d.png (3D face) and the two flat drawings; needs Chrome for the SVGs"""
import subprocess,io,struct,json
from PIL import Image,ImageDraw
K=2048
bg=Image.new('RGB',(1,K));[bg.putpixel((0,y),tuple(round(a+(b-a)*y/(K-1)) for a,b in zip((255,205,120),(255,150,60)))) for y in range(K)]
bg=bg.resize((K,K));i=Image.open('i3d.png').convert('RGBA').resize((K,K),Image.LANCZOS);bg.paste(i,(0,0),i)
def rounded(im,r):
    m=Image.new('L',im.size,0);ImageDraw.Draw(m).rounded_rectangle((0,0,im.width-1,im.height-1),im.width*r,fill=255);o=im.convert('RGBA');o.putalpha(m);return o
full=rounded(bg,.2266)
js='''const {chromium}=require('/opt/node22/lib/node_modules/playwright'),fs=require('fs');(async()=>{const b=await chromium.launch({executablePath:'/usr/bin/google-chrome'});const p=await b.newPage();
for(const [f,n,o] of JSON.parse(process.argv[2])){await p.setViewportSize({width:n,height:n});await p.setContent(`<body style="margin:0"><img style="display:block;width:${n}px" src="data:image/svg+xml;base64,${fs.readFileSync(f).toString('base64')}">`);await p.screenshot({path:o,omitBackground:true})}await b.close()})()'''
open('svg.js','w').write(js)
jobs=[('app-icon-tiny.svg',n,f'f/app-icon-{n}.png') for n in(16,24,32)]+[('app-icon-small.svg',n,f'f/app-icon-{n}.png') for n in(48,64)]
mac=[('app-icon-tiny.svg',n,f'm{n}.png') for n in(13,26)]+[('app-icon-small.svg',52,'m52.png')]
subprocess.run(['node','svg.js',json.dumps(jobs+mac)],check=True)
for n in(128,180,192,256,512,1024):full.resize((n,n),Image.LANCZOS).save(f'f/app-icon-{n}.png')
bg.resize((180,180),Image.LANCZOS).save('f/apple-touch-icon.png')      # square: iOS cuts the corners itself
def macos(n):                                                          # Apple's margin: 824 of 1024
    k={16:13,32:26,64:52}.get(n) or round(n*824/1024);im=Image.open(f'm{k}.png').convert('RGBA') if n<=64 else full.resize((k,k),Image.LANCZOS)
    o=Image.new('RGBA',(n,n));o.paste(im,((n-k)//2,(n-k)//2));return o
out=b''
for t,n in((b'icp4',16),(b'icp5',32),(b'ic11',32),(b'ic12',64),(b'ic07',128),(b'ic13',256),(b'ic08',256),(b'ic14',512),(b'ic09',512),(b'ic10',1024)):
    b=io.BytesIO();macos(n).save(b,'PNG');d=b.getvalue();out+=t+struct.pack('>I',len(d)+8)+d
open('f/HonkDB.icns','wb').write(b'icns'+struct.pack('>I',len(out)+8)+out)
Image.open('f/app-icon-32.png').save('f/favicon.ico',sizes=[(16,16),(32,32)],append_images=[Image.open('f/app-icon-16.png')])
