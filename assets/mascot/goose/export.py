"""Points and a coarse depth mesh for the website: python3 export.py OUT_FOLDER"""
import os,sys,json,time,collections
HERE=os.path.dirname(os.path.abspath(__file__));exec(open(os.path.join(HERE,'goose.py')).read())
from scipy.spatial import cKDTree
OUT=sys.argv[1] if len(sys.argv)>1 else '.'
NPTS,NTRI,CAND=11800,3000,150000
AZ,EL=36,9;TGT=np.array([-.75,0,2.05])                  # the main view
rng=np.random.default_rng(1)
PAL=dict(black='#262b42',cheek='#fff4e0',brown='#9c6b43',tan='#e3c29a',white='#fff4e0',beak='#59628a',mouth='#e8392b',tongue='#ff7a62',blue='#3f70f2',cream='#ffe9bd',red='#ff4b2e',
 eyew='#fffaf0',pup='#14121f',leg='#59628a',deep='#7a1622',brow='#454d74',f1='#6b4630',f2='#93643f',f3='#bd8c5c',ft='#262b42')
DARK=dict(black='#5b6388',ft='#5b6388',beak='#7d88b5',leg='#7d88b5',brow='#8f9ac6',f1='#85583d',deep='#9c2432')
NAMES=list(PAL);ALIAS=dict(eye='eyew',pupil='pup',bk='beak',ton='tongue')
a,e=math.radians(AZ),math.radians(EL)
to=np.array([-math.sin(a)*math.cos(e),-math.cos(a)*math.cos(e),math.sin(e)]);right=nz(np.cross((0,0,1),to));up_=np.cross(to,right)
VIEW=np.array([right,up_,to])                            # rows: x right, y up, z to the viewer
PARTS=['body','head','jaw','wing_left','wing_right','tails'];NP=len(PARTS)
bp=lambda p:bend_points(p)[0]
nek=np.array([-.86,0,2.1]);Jb=bp(J);jax=nz(bp(J+[0,.01,0])-bp(J-[0,.01,0]))
RIG={ # parent, turning point, axis (right hand rule), safe angles in degrees
 'body':(None,(0,0,0),(0,1,0),(0,0)),'head':('body',nek,(0,1,0),(-6,6)),'jaw':('head',Jb,jax,(-6,8)),
 'wing_left':('body',(.1,-.45,2.0),(1,0,0),(-12,12)),'wing_right':('body',(.1,.45,2.0),(1,0,0),(-12,12)),'tails':('body',kn,(0,1,0),(-10,10))}
def Rm(ax,deg):return np.array(Matrix.Rotation(math.radians(deg),3,Vector(nz(ax))))
def pose(P,part,ang,vec=False):
    """turn points by the angles of their part and of its parents"""
    P=P.copy()
    for i,n in enumerate(PARTS):
        k=part==i;q=n
        while q:
            par,pv,ax,_=RIG[q];pv=np.zeros(3) if vec else np.asarray(pv,float)
            if ang.get(q):P[k]=(P[k]-pv)@Rm(ax,ang[q]).T+pv
            q=par
    return P
# ------------------------------------------------ all triangles with part and material
TV=[];TP=[];TM=[];TA=[];ob=[];base=0;AT=['neck','cheek','rump','chest','dots','st'];allA=[]
for o in sc.objects:
    if o.type!='MESH':continue
    me=o.data;me.calc_loop_triangles();n=len(me.vertices);c=np.empty(n*3,np.float32);me.vertices.foreach_get('co',c);c=c.reshape(-1,3).astype(float)
    t=np.empty(len(me.loop_triangles)*3,np.int32);me.loop_triangles.foreach_get('vertices',t);t=t.reshape(-1,3)
    A=np.ones((n,len(AT)))
    for i,x in enumerate(AT):
        if x in me.attributes:v=np.empty(n,np.float32);me.attributes[x].data.foreach_get('value',v);A[:,i]=v
    p=PARTS.index(o['part']) if 'part' in o else 0;pp=np.full(len(t),p)
    if o==body:pp=np.where(A[t,0].mean(1)<0,1,0)
    TV.append(c);allA.append(A);TA.append(t+base);TP.append(pp);TM+= [me.materials[0].name]*len(t);base+=n
V=np.concatenate(TV);A=np.concatenate(allA);T=np.concatenate(TA);TP=np.concatenate(TP);TM=np.array(TM)
fn=np.cross(V[T[:,1]]-V[T[:,0]],V[T[:,2]]-V[T[:,0]]);ar=np.linalg.norm(fn,axis=1)/2;fn/=np.maximum(ar*2,1e-12)[:,None]
print('triangles',len(T))
# ------------------------------------------------ candidates, finer on the small features
fine=np.isin(TM,['eyew','pup','cheek']) ;w=ar*np.where(fine,5,1)
pt=rng.choice(len(T),CAND,p=w/w.sum());b=rng.random((CAND,2));f=b.sum(1)>1;b[f]=1-b[f];B=np.c_[1-b.sum(1),b]
P=(V[T[pt]]*B[:,:,None]).sum(1);PA=(A[T[pt]]*B[:,:,None]).sum(1);PN=fn[pt];PP=TP[pt];PM=TM[pt]
colr=[];star=np.zeros(CAND,bool)
for i in range(CAND):
    m=PM[i]
    if m in MASKS:
        cn,ly=MASKS[m]
        for at,cc in ly:
            if PA[i,AT.index(at)]<0:cn=cc
    else:cn=ALIAS.get(m,m)
    colr.append(NAMES.index(cn));star[i]=m=='patch' and PA[i,5]<.03
colr=np.array(colr)
# ------------------------------------------------ keep what can be seen from some view in some position
rest={};lo={k:v[3][0] for k,v in RIG.items()};hi={k:v[3][1] for k,v in RIG.items()}
mix1={k:(lo if i%2 else hi)[k] for i,k in enumerate(PARTS)};mix2={k:(hi if i%2 else lo)[k] for i,k in enumerate(PARTS)}
POSES=[rest,lo,hi,mix1,mix2]
VD=[]
for y in(0,-24,24,-12,12):
    for x in(0,-9,9):
        y_,x_=math.radians(y),math.radians(x);VD.append(np.array([math.sin(y_)*math.cos(x_),math.sin(x_),math.cos(y_)*math.cos(x_)])@VIEW)
vpart=np.zeros(len(V),int);vpart[T.ravel()]=np.repeat(TP,3)
def tree(V,T):return BVHTree.FromPolygons(V.tolist(),T.tolist(),all_triangles=True)
def seen(tr,Q,N,d,eps=.004):
    out=np.zeros(len(Q),bool);dv=Vector(d);o=Q+N*eps
    for i in np.nonzero(N@d>.02)[0]:out[i]=tr.ray_cast(Vector(o[i]),dv)[0] is None
    return out
t0=time.time();vis=np.zeros(CAND,bool);restseen=None
for ps in POSES:
    tr=tree(pose(V,vpart,ps),T);Q=pose(P,PP,ps);N=pose(PN,PP,ps,True)
    for d in VD:
        k=np.nonzero(~vis)[0];vis[k]|=seen(tr,Q[k],N[k],d)
print('visible candidates',vis.sum(),'of',CAND,round(time.time()-t0,1),'s')
# ------------------------------------------------ even spacing (Poisson disk, largest radius that still gives NPTS)
k=np.nonzero(vis)[0];rel=np.where(np.isin(PM[k],['eyew','pup','cheek'])|star[k],.58,1.0)
emb=np.c_[P[k],PN[k]*.05];order=rng.permutation(len(k));emb=emb[order];rel=rel[order];k=k[order]
kt=cKDTree(emb)
def pick(r):
    live=np.ones(len(k),bool);got=[]
    nb=kt.query_ball_point(emb,r*rel,workers=-1)
    for i in range(len(k)):
        if live[i]:got.append(i);live[nb[i]]=False
    return got
lo_,hi_=.02,.12
for _ in range(9):
    r=(lo_+hi_)/2;g_=pick(r)
    if len(g_)>=NPTS:lo_=r;best=g_
    else:hi_=r
sel=k[np.array(best)[rng.permutation(len(best))[:NPTS]]];print('spacing',round(lo_,4),'points',len(best),'->',len(sel))
# ------------------------------------------------ depth mesh, one closed shell for each part
def half(side):
    """one side of the skin, cut flat at the neck and closed, so that the remesh keeps it"""
    b=bmesh.new();b.from_mesh(body.data)
    bmesh.ops.bisect_plane(b,geom=b.verts[:]+b.edges[:]+b.faces[:],plane_co=(-.8,0,1.9),plane_no=Vector((1,0,.3)).normalized()*side,clear_inner=True)
    bmesh.ops.holes_fill(b,edges=[e for e in b.edges if e.is_boundary],sides=0);bmesh.ops.triangulate(b,faces=b.faces[:]);assert not any(e.is_boundary for e in b.edges)
    b.verts.index_update();r=np.array([v.co for v in b.verts]),np.array([[v.index for v in f.verts] for f in b.faces]);b.free();return r
def shell(i,ntri,inset):
    t=T[(TP==i)&(TM!='skin')];u,inv=np.unique(t,return_inverse=True);vv,ff=V[u],inv.reshape(-1,3)
    if i<2:hv,hf=half(1 if i==0 else -1);ff=np.r_[ff,hf+len(vv)];vv=np.r_[vv,hv]
    me=bpy.data.meshes.new('s');me.from_pydata(vv.tolist(),[],ff.tolist());o=bpy.data.objects.new('s',me);sc.collection.objects.link(o)
    r=o.modifiers.new('r','REMESH');r.mode='VOXEL';r.voxel_size=.03
    d=o.modifiers.new('d','DISPLACE');d.strength=-inset;d.mid_level=0
    c=o.modifiers.new('c','DECIMATE');bpy.context.view_layer.update()
    c.ratio=1;n=len(o.evaluated_get(bpy.context.evaluated_depsgraph_get()).to_mesh().polygons)*2;c.ratio=min(1,ntri/n);c.use_collapse_triangulate=True
    bpy.context.view_layer.update();m=bpy.data.meshes.new_from_object(o.evaluated_get(bpy.context.evaluated_depsgraph_get()));m.calc_loop_triangles()
    vv=np.array([x.co for x in m.vertices]);tt=np.array([x.vertices for x in m.loop_triangles]);bpy.data.objects.remove(o);return vv,tt
share=[.27,.20,.05,.21,.21,.06];MV=[];MT=[];MP=[];n=0
for i in range(NP):
    vv,tt=shell(i,int(NTRI*share[i]),.04);MV.append(vv);MT.append(tt+n);MP+=[i]*len(vv);n+=len(vv)
MV=np.concatenate(MV);MT=np.concatenate(MT);MP=np.array(MP);print('mesh',len(MV),'corners',len(MT),'triangles')
# ------------------------------------------------ write
QV=lambda x:(np.asarray(x,float)-TGT)@VIEW.T
p_,m_=QV(P[sel]),QV(MV);S_=max(np.abs(p_).max(),np.abs(m_).max())/32767
def octa(n):
    n=n/np.abs(n).sum(1,keepdims=True);x,y,z=n.T;sx,sy=np.where(x>=0,1,-1),np.where(y>=0,1,-1)
    return np.rint(np.where(z<0,[(1-abs(y))*sx,(1-abs(x))*sy],[x,y])*127).astype(np.int8).T
pd_=np.zeros(len(sel),np.dtype([('p','<i2',3),('n','i1',2),('c','u1'),('g','u1')]));pd_['p']=np.rint(p_/S_);pd_['n']=octa(PN[sel]@VIEW.T);pd_['c']=colr[sel];pd_['g']=PP[sel]
md=np.zeros(len(MV),np.dtype([('p','<i2',3),('g','u1'),('e','u1')]));md['p']=np.rint(m_/S_);md['g']=MP
raw=pd_.tobytes()+md.tobytes()+MT.astype('<u2').tobytes();open(f'{OUT}/goose.bin','wb').write(raw)
js=dict(points=len(sel),corners=len(MV),triangles=len(MT),scale=S_,axes='x right, y up, z to the viewer; right hand',order=['points','corners','triangles'],
 colors=[PAL[c] for c in NAMES],colors_dark=[DARK.get(c,PAL[c]) for c in NAMES],color_names=NAMES,
 parts=[dict(name=n,parent=PARTS.index(RIG[n][0]) if RIG[n][0] else None,at=[round(float(v),4) for v in (QV(RIG[n][1]) if i else (0,0,0))],axis=[round(float(v),5) for v in VIEW@nz(RIG[n][2])],degrees=RIG[n][3]) for i,n in enumerate(PARTS)])
json.dump(js,open(f'{OUT}/goose.json','w'),indent=1);print('bytes',len(raw),'json',os.path.getsize(f'{OUT}/goose.json'))
# ------------------------------------------------ check the files against the full model, and draw them
def read():
    j=json.load(open(f'{OUT}/goose.json'));r=open(f'{OUT}/goose.bin','rb').read();a=j['points']*10;b=a+j['corners']*8
    p=np.frombuffer(r[:a],pd_.dtype);m=np.frombuffer(r[a:b],md.dtype);t=np.frombuffer(r[b:],'<u2').reshape(-1,3)
    o=p['n']/127.;z=1-np.abs(o).sum(1);x,y=o.T;f=z<0;n=np.stack([np.where(f,(1-abs(y))*np.where(x>=0,1,-1),x),np.where(f,(1-abs(x))*np.where(y>=0,1,-1),y),z],1)
    return j,p['p']*j['scale'],n/np.linalg.norm(n,axis=1,keepdims=True),p['c'],p['g'],m['p']*j['scale'],m['g'],t.astype(int)
j,FP,FN,FC,FG,FM,FMG,FT=read()
def fpose(P,g,ang,vec=False):
    P=P.copy()
    for i,q in enumerate(j['parts']):
        k=g==i;c=i
        while c is not None:
            d=j['parts'][c];pv=np.zeros(3) if vec else np.array(d['at'])
            if ang.get(d['name']):P[k]=(P[k]-pv)@Rm(d['axis'],ang[d['name']]).T+pv
            c=d['parent']
    return P
from PIL import Image,ImageDraw
im=Image.new('RGB',(2000,1500),(17,17,16));ImageDraw.Draw(im).rectangle((1000,0,2000,750),fill=(246,245,243));dr=ImageDraw.Draw(im)
err=[]
for q,(ps,y,x,light) in enumerate([(rest,0,0,0),(rest,0,0,1),(hi,24,9,0),(lo,-24,-9,0)]):
    y_,x_=math.radians(y),math.radians(x);Rv=np.array(Matrix.Rotation(x_,3,'X')@Matrix.Rotation(y_,3,'Y'));d=Rv.T@np.array([0,0,1.])
    a1=fpose(FP,FG,ps);n1=fpose(FN,FG,ps,True);s1=seen(tree(fpose(FM,FMG,ps),FT),a1,n1,d,0)
    s2=seen(tree(pose(V,vpart,ps),T),pose(P[sel],PP[sel],ps),pose(PN[sel],PP[sel],ps,True),d@VIEW)
    err.append((int(s2.sum()),round(float((s2&~s1).sum()/s2.sum()*100),2),round(float((s1&~s2).sum()/s2.sum()*100),2)))
    c=a1@Rv.T;pal=j['colors'] if light else j['colors_dark'];L=nz((-.4,.7,.6));X0,Y0=(q%2)*1000+500,(q//2)*750+375
    for i in np.nonzero(s1)[0]:
        f=.62+.45*max(0,n1[i]@Rv.T@L);h=pal[FC[i]];rgb=tuple(min(255,int(int(h[u:u+2],16)*f)) for u in(1,3,5));X,Y=X0+c[i,0]*150,Y0-c[i,1]*150;dr.ellipse((X-2.3,Y-2.3,X+2.3,Y+2.3),fill=rgb)
tr=tree(FM,FT);nd=[tr.find_nearest(Vector(p))[3] for p in FP];H=np.ptp(FP[:,1])
print('distance of the points to the mesh, % of the height: median, 95%, 99%, largest',[round(float(np.percentile(nd,q)/H*100),2) for q in(50,95,99,100)])
print('view: seen in the full model, % wrongly hidden, % wrongly shown',err);im.save(f'{OUT}/goose-points.png')
i2=Image.new('RGB',(1000,800),(255,255,255));d2=ImageDraw.Draw(i2);f2=lambda p:(500+p[0]*150,440-p[1]*150)
for t in FT[np.argsort(FM[FT][:,:,2].mean(1))]:
    n=np.cross(FM[t[1]]-FM[t[0]],FM[t[2]]-FM[t[0]]);g=int(120+90*abs(n[2])/(np.linalg.norm(n)+1e-9));d2.polygon([f2(FM[v]) for v in t],fill=(g,g,g))
i2.save(f'{OUT}/mesh.png')
