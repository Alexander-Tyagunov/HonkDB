"""the app icon: python3 icon.py OUT.png [size]"""
import os,sys
ICON=tuple(float(v) for v in sys.argv[3].split(',')) if len(sys.argv)>3 else (42,0,-9)
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'goose.py')).read())
for o in list(sc.objects):
    if o.type=='MESH' and (o['part'] in('wing_left','wing_right','jaw_') or o.name.startswith(('thigh','shin','kn.','web','toe','ankle','t.')) or o.name in('t','kn')):bpy.data.objects.remove(o)
for o in sc.objects:
    if o.type=='LIGHT':bpy.data.objects.remove(o)
T1=(-2.9,0,2)
area((-8,-3.5,6.5),T1,5,620,'#fff3e2');area((-7,5,2),T1,6,170,'#dfe8ff');area((1,3,6),T1,4,300,'#b9ccff')
if ICON[1]<5:
    for o in list(sc.objects):
        if o.name.startswith('tongue'):bpy.data.objects.remove(o)
n=int(sys.argv[2]) if len(sys.argv)>2 else 1024
render(sys.argv[1],(n,n),32,az=90-ICON[0],el=6,dist=4.05,tgt=(-2.95,.37,1.99))
