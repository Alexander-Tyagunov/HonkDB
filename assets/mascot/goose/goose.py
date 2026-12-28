import bpy, bmesh, math, sys, numpy as np, time
from mathutils import Vector, Matrix
from mathutils.bvhtree import BVHTree
ICON=globals().get('ICON',False)        # icon.py sets it: angle of the viewer, upper and lower beak; straight head, eyes on the viewer
bpy.ops.wm.read_factory_settings(use_empty=True)
sc=bpy.context.scene
def lin(h):
    v=[int(h[i:i+2],16)/255 for i in(1,3,5)]
    return tuple(x/12.92 if x<=.04045 else ((x+.055)/1.055)**2.4 for x in v)+(1,)
COL=dict(black='#262b42',cheek='#fff4e0',brown='#9c6b43',brown2='#6f4a33',tan='#e3c29a',white='#fff4e0',beak='#59628a',mouth='#e8392b',tongue='#ff7a62',
 blue='#3f70f2',cream='#ffe9bd',red='#ff4b2e',eye='#fffaf0',pupil='#14121f',leg='#59628a',deep='#7a1622')
def mat(name,col,rough=.95,spec=.08):
    m=bpy.data.materials.new(name);m.use_nodes=True;b=m.node_tree.nodes['Principled BSDF']
    b.inputs['Base Color'].default_value=lin(COL.get(col,col));b.inputs['Roughness'].default_value=rough
    b.inputs['Specular IOR Level'].default_value=spec;b.inputs['Sheen Weight'].default_value=.12;b.inputs['Sheen Roughness'].default_value=.7
    return m
M={k:mat(k,k) for k in COL}
M['eye']=mat('eyew','eye');M['pupil']=mat('pup','pupil');M['tongue']=mat('ton','tongue');M['beak']=mat('bk','beak')
MASKS={}            # material -> (base colour, layers), read by export.py
def masked(name,base,layers):
    """layers: (attribute, colour): colour where attribute<0, crisp edge"""
    m=mat(name,base);nt=m.node_tree;N=nt.nodes;L=nt.links;b=N['Principled BSDF']
    prev=None
    for a,c in layers:
        at=N.new('ShaderNodeAttribute');at.attribute_name=a
        mr=N.new('ShaderNodeMapRange');mr.inputs['From Min'].default_value=.006;mr.inputs['From Max'].default_value=-.006
        L.new(at.outputs['Fac'],mr.inputs['Value'])
        mx=N.new('ShaderNodeMix');mx.data_type='RGBA'
        ci=[i for i in mx.inputs if i.type=='RGBA'];co=[o for o in mx.outputs if o.type=='RGBA'][0]
        L.new(mr.outputs['Result'],mx.inputs[0])
        if prev: L.new(prev,ci[0])
        else: ci[0].default_value=lin(COL[base])
        ci[1].default_value=lin(COL[c]);prev=co
    L.new(prev,b.inputs['Base Color']);MASKS[name]=(base,layers);return m
PART='body'          # which moving part the next objects belong to
def obj(name,v,f,m,smooth=True,subs=0):
    me=bpy.data.meshes.new(name);me.from_pydata([tuple(map(float,x)) for x in v],[],[tuple(map(int,q)) for q in f]);me.update();me.validate();bm_=bmesh.new();bm_.from_mesh(me);bmesh.ops.recalc_face_normals(bm_,faces=bm_.faces);bm_.to_mesh(me);bm_.free()
    o=bpy.data.objects.new(name,me);sc.collection.objects.link(o);o['part']=PART
    if m:me.materials.append(m)
    if smooth:me.polygons.foreach_set('use_smooth',[True]*len(me.polygons))
    if subs:s=o.modifiers.new('s','SUBSURF');s.levels=s.render_levels=subs
    return o
def attr(o,name,vals):
    a=o.data.attributes.new(name,'FLOAT','POINT');a.data.foreach_set('value',np.asarray(vals,dtype=np.float32))
def spline(P,n):
    P=np.array(P,float);P=np.vstack([2*P[0]-P[1],P,2*P[-1]-P[-2]]);out=[]
    for t in np.linspace(0,len(P)-3-1e-6,n):
        i=int(t);u=t-i;a,b,c,d=P[i:i+4]
        out.append(.5*((2*b)+(c-a)*u+(2*a-5*b+4*c-d)*u*u+(3*b-a-3*c+d)*u**3))
    return np.array(out)
def nz(v):v=np.asarray(v,float);return v/np.linalg.norm(v)
def grid(n,k,closed=True):
    f=[]
    for i in range(n-1):
        for j in range(k if closed else k-1):
            a=i*k+j;b=i*k+(j+1)%k;f.append((a,b,b+k,a+k))
    return f
def loft(name,P,up,W,HU,HD,m,k=28,n=40,pw=1.0,caps=True):
    """swept body. P path, up vector, W half width, HU/HD height above and below the path"""
    q=spline(np.hstack([np.array(P,float),np.array([W,HU,HD],float).T]),n);C=q[:,:3];w,hu,hd=np.maximum(q[:,3:].T,.004)
    T=np.gradient(C,axis=0);V=[]
    for i in range(n):
        t=nz(T[i]);s=nz(np.cross(t,up));u=np.cross(s,t)
        for j in range(k):
            a=2*math.pi*j/k;c,si=math.cos(a),math.sin(a)
            c=math.copysign(abs(c)**pw,c);si=math.copysign(abs(si)**pw,si)
            V.append(C[i]+s*w[i]*c+u*(hu[i] if si>0 else hd[i])*si)
    F=grid(n,k)
    if caps:
        V+= [C[0],C[-1]];z=n*k
        F+=[(z,(j+1)%k,j) for j in range(k)]+[(z+1,(n-1)*k+j,(n-1)*k+(j+1)%k) for j in range(k)]
    return obj(name,V,F,m)
def ball(name,c,r,m,rot=None,seg=48):
    V=[];F=[]
    n=seg//2
    for i in range(n+1):
        for j in range(seg):
            a=math.pi*i/n;b=2*math.pi*j/seg;V.append((math.sin(a)*math.cos(b)*r[0],math.sin(a)*math.sin(b)*r[1],math.cos(a)*r[2]))
    V=np.array(V)
    if rot is not None:V=V@np.array(rot).T
    return obj(name,V+np.array(c),grid(n+1,seg),m)
# ---------------------------------------------------------------- body + neck + head
HEAD=np.array([-2.62,0,1.98])
parts=[loft('b',[(1.95,0,1.92),(1.5,0,1.78),(.95,0,1.62),(.35,0,1.55),(-.2,0,1.62),(-.55,0,1.78)],(0,0,1),[.12,.5,.8,.86,.68,.3],[.08,.32,.55,.66,.52,.28],[.08,.38,.68,.74,.58,.3],None,48,60),
 loft('n',[(.1,0,1.65),(-.42,0,1.85),(-.90,0,2.14),(-1.42,0,2.20),(-2.0,0,2.02),(-2.5,0,1.93)],(0,0,1),[.6,.44,.30,.25,.25,.3],[.55,.42,.30,.25,.25,.28],[.55,.42,.30,.25,.25,.28],None,40,60),
 ball('h',HEAD,(.52,.43,.44),None),ball('h2',HEAD+[-.22,0,-.1],(.36,.36,.32),None)]
bpy.ops.object.select_all(action='DESELECT')
for o in parts:o.select_set(True)
bpy.context.view_layer.objects.active=parts[0];bpy.ops.object.join();body=parts[0];body.name='body'
r=body.modifiers.new('r','REMESH');r.mode='VOXEL';r.voxel_size=.022
s=body.modifiers.new('m','SMOOTH');s.factor=.5;s.iterations=22
dg=bpy.context.evaluated_depsgraph_get();me=bpy.data.meshes.new_from_object(body.evaluated_get(dg));body.modifiers.clear();body.data=me
me.polygons.foreach_set('use_smooth',[True]*len(me.polygons))
co=np.empty(len(me.vertices)*3,np.float32);me.vertices.foreach_get('co',co);co=co.reshape(-1,3);X,Y,Z=co.T
bvh=BVHTree.FromObject(body,dg) if False else BVHTree.FromPolygons([tuple(map(float,v)) for v in co],[tuple(p.vertices) for p in me.polygons])
attr(body,'neck',(X+.80)+.30*(Z-1.9))                           # black: neck and head
el=lambda c,r:np.sqrt((((co-np.array(c))/np.array(r))**2).sum(1))-1
attr(body,'cheek',.3*np.minimum(el((-2.60,-.42,1.76),(.29,.34,.34)),el((-2.60,.42,1.76),(.29,.34,.34))))
attr(body,'rump',.5*(1.62+.10*np.sin(X*9)*0-Z+ (X-1.2)*.55)*-1 if False else np.maximum(1.05-X+.25*np.abs(Y),(Z-1.62-.22*(X-1.0))))
attr(body,'chest',(X-.18)+.75*(Z-1.35)+.05*np.sin(np.arctan2(Y,Z-1.55)*9))
attr(body,'tailb',1.62-X-.3*(Z-1.8))
body.data.materials.clear();body.data.materials.append(masked('skin','brown',[('chest','tan'),('rump','white'),('neck','black'),('cheek','cheek')]))
def hit(o,d,far=9.):
    h=bvh.ray_cast(Vector(np.asarray(o,float)+np.asarray(d)*far),Vector(-np.asarray(d)),far);return np.array(h[0]) if h[0] else None
# ---------------------------------------------------------------- beak, wide open
PART='head'
def rot(v,a):c,s=math.cos(a),math.sin(a);v=np.array(v,float);return np.array([v[0]*c+v[2]*s,v[1],-v[0]*s+v[2]*c])
J=HEAD+[-.34,0,-.10]
def jawpts(a,L,rise):return [J+rot((-x*L,0,rise*math.sin(x*math.pi)),a) for x in(-.12,.12,.35,.6,.84,.97,1.0)]
aU,aL=(math.radians(ICON[1]),math.radians(ICON[2])) if ICON else (math.radians(17),math.radians(-27))
U=nz(rot((0,0,1),aU));D=nz(rot((0,0,1),aL))
loft('beakU',jawpts(aU,.92,-.05),U,[.35,.35,.31,.28,.255,.16,.02],[.27,.25,.175,.125,.105,.07,.01],[.02,.03,.03,.03,.035,.03,.01],M['beak'],36,60,.8)
loft('roof',[p-U*.035 for p in jawpts(aU,.84,-.05)],U,[.29,.29,.25,.215,.18,.1,.02],[.02]*7,[.03]*7,M['mouth'],28,40)
PART='jaw'
loft('beakL',jawpts(aL,.80,.05),D,[.3,.3,.265,.225,.19,.11,.02],[.03,.03,.03,.03,.03,.025,.01],[.16,.15,.12,.09,.07,.04,.01],M['beak'],36,60,.8)
loft('floor',[p+D*.03 for p in jawpts(aL,.73,.05)],D,[.26,.26,.225,.19,.15,.08,.02],[.02]*7,[.03]*7,M['mouth'],28,40)
PART='head';ball('throat',J+[-.05,0,.0],(.16,.27,.25),M['deep'])
PART='jaw'
tb=[J+rot((-x,0,z),aL) for x,z in((0,.06),(.2,.11),(.38,.17),(.54,.26),(.64,.37),(.67,.42))]
loft('tongue',tb,D,[.13,.15,.16,.15,.10,.02],[.05,.06,.06,.05,.04,.01],[.05]*5+[.01],M['tongue'],28,40)
PART='head'
def cone(p,d,r,h,m):
    d=nz(d);loft('t',[p-d*.03,p+d*h*.35,p+d*h*.8,p+d*h],(1,.01,0),[r,r*.75,r*.3,.004],[r,r*.75,r*.3,.004],[r,r*.75,r*.3,.004],m,12,12)
for sgn in(-1,1):
    for i,x in enumerate((.42,.56,.70)):
        w=np.interp(x,[.12,.35,.6,.84],[.285,.26,.225,.19])
        cone(J+rot((-x*.92,sgn*w,-.05*math.sin(x*math.pi)-.02),aU),-U,.042,.085,M['cheek'])
    for x in():
        w=np.interp(x,[.12,.35,.6,.84],[.28,.25,.21,.17])
        cone(J+rot((-x*.98,sgn*w,.05*math.sin(x*math.pi)+.02),aL),D,.04,.10,M['cheek'])
    p=J+rot((-.36,sgn*.15,.125),aU);ball('nostril',p,(.09,.03,.035),M['pupil'],rot=Matrix.Rotation(aU,3,'Y'),seg=20)
# ---------------------------------------------------------------- eye (near side, -Y), brow, patch (+Y)
bm=mat('brow','#454d74')
for sg in(-1,1):
    ed=nz((-.60,.60*sg,.56));ep=hit(HEAD,ed)-ed*.045;q=Vector(ed).to_track_quat('Z','Y').to_matrix()
    eb=ball('eye',ep,(.215,.235,.13),M['eye'],rot=q)
    side=nz(np.cross((0,0,1),ed));side=side if side[0]<0 else -side;upv=np.cross(ed,side);upv=upv if upv[2]>0 else -upv   # side points to the beak
    for v in eb.data.vertices:              # cut the white off along the brow
        d=np.array(v.co)-ep;over=d@upv-(.105-(d@side-.06)*.52)
        if over>0:v.co=Vector(np.array(v.co)-upv*over)
    look=np.array([.055,-.015])
    if ICON:                                # each pupil sits where the eye faces the viewer
        th=math.radians(ICON[0]);c_=nz((-math.cos(th),-math.sin(th),.1));look=np.array([c_@side*.17,min(c_@upv*.17,.0)-.012])
    pd=ep+ed*.085+side*look[0]+upv*look[1]
    ball('pupil',pd,(.095,.11,.05),M['pupil'],rot=Vector(nz(ed+side*.25)).to_track_quat('Z','Y').to_matrix())
    ball('glint',pd+ed*.045+upv*.045-side*.02,(.026,.026,.015),M['eye'],rot=q,seg=20)
    pts=[ep+ed*.07+side*a+upv*c for a,c in((-.20,.215),(-.10,.175),(.06,.105),(.21,.02),(.27,-.03))]
    loft('brow',pts,ed,[.03,.075,.09,.08,.03],[.05,.10,.11,.09,.03],[.05,.10,.11,.09,.03],bm,24,30)
# ---------------------------------------------------------------- bandana
PART='body'
A0=np.array([-.93,0,2.12]);ax=nz((1,0,-.62));sd=np.array([0,1,0.]);dn=nz(np.cross(sd,ax)); dn=dn if dn[2]<0 else -dn
def clothm():
    return masked('cloth','blue',[('dots','cream')])
cm=clothm();n,k=90,140;V=[];dots=[]
for i in range(n):
    s=i/(n-1)
    for j in range(k):
        ph=(j/(k-1)*2-1)*2.35;w=1-abs(ph)/2.35;L=.12+1.0*w**.85
        o=A0+ax*(s*L);d=nz(dn*math.cos(ph)+sd*math.sin(ph))
        h=hit(o,d,2.);h=h if h is not None else o+d*.3
        fold=.022*math.sin(ph*7+s*3)*(1-s)+.02*math.sin(s*9)*w
        V.append(h+d*(.07+fold))
        u,v=ph*.42/.21,s*L/.21;row=round(v);uu=u-(row%2)*.5
        dots.append((math.hypot((uu-round(uu)),(v-row))*.21-.047) if .02<s else 1)
b=obj('bandana',V,grid(n,k,False),cm);attr(b,'dots',dots);sm=b.modifiers.new('so','SOLIDIFY');sm.thickness=.045;sm.offset=0
V=[];n=90;k=16      # rolled collar
for i in range(n):
    a=2*math.pi*i/n;d=nz(dn*math.cos(a)+sd*math.sin(a));h=hit(A0,d,2.);r0=.085+.018*math.sin(a*6+1)
    for j in range(k):
        b_=2*math.pi*j/k;V.append(h+d*(.04+r0*math.cos(b_))+ax*(r0*1.15*math.sin(b_)))
F=[(i*k+j,i*k+(j+1)%k,((i+1)%n)*k+(j+1)%k,((i+1)%n)*k+j) for i in range(n) for j in range(k)]
obj('collar',V,F,M['blue'])
kn=hit(A0,nz(-dn*.9-sd*.55),2.)+np.array([0,-.06,.10]);ball('knot',kn,(.15,.13,.13),M['blue'])
PART='tails'
for (tip,wd,ph) in (((.95,-.35,.62),.17,0),((1.0,-.62,.12),.15,1.6)):
    n,k=60,24;V=[];dt=[];T=np.array(tip);wv=nz(np.cross(T,(0,1,.35)))
    for i in range(n):
        s=i/(n-1);c=kn+T*s+np.array([0,-.10,.09])*math.sin(s*6.5+ph)*s**.7;w=(.05+wd*min(1,s*1.8)**.8)
        for j in range(k):
            t=j/(k-1)*2-1;e=(-.16*(1-abs(t)))*s**6
            V.append(c+wv*w*t+T*e+np.array([0,-1,0])*.03*math.cos(t*4+s*5));u,v=t*w/.2,s*1.1/.2;row=round(v);uu=u-(row%2)*.5
            dt.append(math.hypot(uu-round(uu),v-row)*.2-.045)
    o=obj('tail',V,grid(n,k,False),cm);attr(o,'dots',dt);sm=o.modifiers.new('so','SOLIDIFY');sm.thickness=.045;sm.offset=0
# ---------------------------------------------------------------- feathers
def feather(p,d,nrm,L,w,m,bend=0.,t=.045):
    p=np.array(p,float);d=nz(d);nrm=nz(nrm);sv=nz(np.cross(d,nrm));xs=(0,.2,.5,.8,.95,1.)
    loft('f',[p+d*L*x+nrm*bend*x*x+sv*0 for x in xs],nrm,[w*.45,w*.8,w,w*.85,w*.45,.01],[t,t,t,t*.8,t*.5,.004],[t,t,t,t*.8,t*.5,.004],m,20,26)
f1=mat('f1','#6b4630');f2=mat('f2','#93643f');f3=mat('f3','#bd8c5c');ft=mat('ft','black')
for sg in(-1,1):
    PART='wing_left' if sg<0 else 'wing_right'
    S=np.array([-.05,sg*.55,2.02]);E_=np.array([.12,sg*1.02,2.72]);W=np.array([-.12,sg*1.42,3.35])
    arm=nz(W-S);back=nz((1,sg*.18,.05));N=nz(np.cross(arm,back));N=N if N[1]*sg<0 else -N   # N to the inner side
    for i in range(8):      # primaries
        a=i/7;d=nz(arm*(1-a)*1.0+back*(.25+a*1.0)+np.array([0,sg*.12,.25*(1-a)]))
        feather(W-arm*.10*i+N*.012*i,d,N,1.42-.05*i,.165,f1,.18)
    for i in range(7):      # secondaries
        a=i/6;p=W*(1-a)+S*a-arm*.55*(1-a)+arm*.12*a
        feather(p+N*(-.02),nz(back+arm*(.22-.45*a)),N,1.15-.12*a,.17,f1,.10)
    for i in range(10):
        a=i/9;p=W*(1-a)+S*a;d=nz(back+arm*(1.0-1.25*min(1,a*1.6)))
        for q_ in(-1,1):feather(p+N*.055*q_,d,N,.78,.15,f2,.05,.04)
    for i in range(9):
        a=i/8;p=W*(1-a)+S*a;d=nz(back+arm*(.9-1.15*min(1,a*1.6)))
        for q_ in(-1,1):feather(p+N*.10*q_,d,N,.43,.13,f3,.02,.04)
    feather(S*.55+W*.45-back*.02,back,N,.75,.62,f2,.03,.05)
    loft('arm',[S+[.1,-sg*.2,-.25],S,E_+(-.12,0,0),W,W+arm*.14+back*.05],N,[.25,.24,.17,.14,.03],[.2,.17,.13,.11,.03],[.2,.17,.13,.11,.03],f3,28,40)
PART='body'
for i,a in enumerate(np.linspace(-1,1,7)):      # tail
    feather((1.55,a*.24,1.86+.03*(3-abs(i-3))),(1,a*.55,.24-.05*abs(a)),(0,0,1),.95-.12*abs(a),.15,ft,.05,.05)
# ---------------------------------------------------------------- legs, mid run
def leg(sg,K,An,yaw,pitch,hip):
    hip=np.array(hip);K=np.array(K);An=np.array(An)
    loft('thigh',[hip,(hip+K)/2+[.02,0,.02],K],(1,0,.1),[.36,.24,.09],[.36,.24,.09],[.36,.24,.09],f2 if sg<0 else M['brown'],28,30)
    loft('shin',[K+[0,0,.05],(K+An)/2,An],(1,0,.1),[.085,.07,.075],[.085,.07,.075],[.085,.07,.075],M['leg'],20,24);ball('kn',K,(.11,.11,.11),M['leg'],seg=24)
    R=np.array(Matrix.Rotation(yaw,3,'Z')@Matrix.Rotation(pitch,3,'Y'))
    V=[];n,k=20,61
    for i in range(n+1):
        for j in range(k):
            t=j/(k-1)*2-1;a=t*.62;L=.66+.10*math.cos(t*2*math.pi)-.05*abs(t);rr=i/n
            th=.045+.05*(1-rr)+.028*math.cos(t*2*math.pi)
            V.append(R@np.array([-math.cos(a)*L*rr+.04,math.sin(a)*L*rr*1.05,0])+An);  # web
    o=obj('web',V,grid(n+1,k,False),M['leg']);sm=o.modifiers.new('so','SOLIDIFY');sm.thickness=.05;sm.offset=0
    for a in(-.62,0,.62):
        L=.76 if a==0 else .71;d=R@np.array([-math.cos(a),math.sin(a)*1.05,0]);u=R@np.array([0,0,1.])
        loft('toe',[An+u*.02,An+d*L*.5+u*.03,An+d*L*.93+u*.01,An+d*L*1.02],u,[.075,.065,.07,.01],[.07,.06,.055,.01],[.05,.045,.045,.01],M['leg'],16,24)
    ball('ankle',An,(.1,.1,.1),M['leg'],seg=24)
leg(-1,(-.10,-.46,.72),(-.62,-.50,.44),0,math.radians(-30),(.32,-.36,1.2))
leg(1,(1.12,.36,.66),(1.62,.36,.22),0,math.radians(38),(.80,.34,1.2))
BP=np.array([-1.95,0,2.0])
def bend_points(c,yaw=0 if ICON else 30,roll=0 if ICON else -8,scale=1.27):
    """turn and enlarge the head; the neck bends smoothly, everything on it follows"""
    c=np.asarray(c,float).reshape(-1,3);t=np.clip((-1.25-c[:,0])/1.0,0,1);w=t*t*(3-2*t)
    x,y,z=((c-BP)*(1+(scale-1)*w)[:,None]).T
    a=np.radians(roll)*w;y,z=y*np.cos(a)-z*np.sin(a),y*np.sin(a)+z*np.cos(a)
    a=np.radians(yaw)*w;x,y=x*np.cos(a)-y*np.sin(a),x*np.sin(a)+y*np.cos(a)
    return np.stack([x,y,z],1)+BP
def bend():
    for o in sc.objects:
        if o.type!='MESH':continue
        if o.modifiers:
            m2=bpy.data.meshes.new_from_object(o.evaluated_get(bpy.context.evaluated_depsgraph_get()));o.modifiers.clear();o.data=m2
        me=o.data;c=np.empty(len(me.vertices)*3,np.float32);me.vertices.foreach_get('co',c)
        me.vertices.foreach_set('co',bend_points(c).astype(np.float32).ravel());me.update()
bend()
# ---------------------------------------------------------------- camera, light
def cam(az,el,dist,tgt,ortho=None):
    c=bpy.data.cameras.new('c');o=bpy.data.objects.new('c',c);sc.collection.objects.link(o);t=Vector(tgt)
    d=Vector((-math.sin(az)*math.cos(el),-math.cos(az)*math.cos(el),math.sin(el)));o.location=t+d*dist;o.rotation_euler=(-d).to_track_quat('-Z','Y').to_euler();c.lens=60;sc.camera=o;return o
def area(loc,tgt,size,pw,col):
    l=bpy.data.lights.new('l','AREA');l.size=size;l.energy=pw;l.color=lin(col)[:3];o=bpy.data.objects.new('l',l);sc.collection.objects.link(o);o.location=loc;o.rotation_euler=(Vector(tgt)-Vector(loc)).to_track_quat('-Z','Y').to_euler()
T0=(-.3,0,1.9)
area((-4,-6,7),T0,7,760,'#fff3e2');area((-7,-2,2),T0,6,230,'#dfe8ff');area((3,5,5),T0,5,520,'#b9ccff');area((-3,6,3),T0,5,260,'#ffd9bd');area((2,-6,-1),T0,5,120,'#ffe6cc')
w=bpy.data.worlds.new('w');sc.world=w;w.use_nodes=True;w.node_tree.nodes['Background'].inputs[0].default_value=lin('#c8d2ea');w.node_tree.nodes['Background'].inputs[1].default_value=.5
def render(path,res=(900,800),spp=24,az=38,el=9,dist=12.2,tgt=(-.75,0,2.05)):
    cam(math.radians(az),math.radians(el),dist,tgt)
    sc.render.engine='CYCLES';sc.cycles.samples=spp;sc.cycles.use_denoising=True;sc.cycles.device='CPU';sc.render.film_transparent=True
    sc.render.resolution_x,sc.render.resolution_y=res;sc.view_settings.view_transform='Standard';sc.render.image_settings.file_format='PNG';sc.render.image_settings.color_mode='RGBA';sc.render.filepath=path
    t=time.time();bpy.ops.render.render(write_still=True);print('rendered',path,round(time.time()-t,1),'s')
