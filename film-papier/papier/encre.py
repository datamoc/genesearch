"""Encre qui se trace, main qui écrit, feuilles et images posées sur la table.

Les images d'encre sont des PNG transparents : seul le trait authentique de l'acte est visible."""
from .socle import *
def inkmat(name,img=None,rev=None,col='2a1a10'):
    m=bpy.data.materials.new(name); m.use_nodes=True; m.surface_render_method='BLENDED'; n=m.node_tree; L=n.links.new; b=n.nodes['Principled BSDF']; b.inputs['Base Color'].default_value=lin(col); b.inputs['Roughness'].default_value=.6
    uv=n.nodes.new('ShaderNodeUVMap'); a=None
    if img: i=n.nodes.new('ShaderNodeTexImage'); i.image=bpy.data.images.load(os.path.abspath(img),check_existing=True); L(uv.outputs[0],i.inputs[0]); a=i.outputs['Alpha']
    if rev:
        sx=n.nodes.new('ShaderNodeSeparateXYZ'); L(uv.outputs[0],sx.inputs[0]); r=n.nodes.new('ShaderNodeMapRange'); L(sx.outputs[0],r.inputs[0]); r.inputs[3].default_value=1; r.inputs[4].default_value=0
        v=n.nodes.new('ShaderNodeValue'); ad=n.nodes.new('ShaderNodeMath'); ad.inputs[1].default_value=.012; L(v.outputs[0],r.inputs[1]); L(v.outputs[0],ad.inputs[0]); L(ad.outputs[0],r.inputs[2])
        for t,x in rev:
            v.outputs[0].default_value=x; v.outputs[0].keyframe_insert('default_value',frame=f(t))
        if a: k=n.nodes.new('ShaderNodeMath'); k.operation='MULTIPLY'; L(a,k.inputs[0]); L(r.outputs[0],k.inputs[1]); a=k.outputs[0]
        else: a=r.outputs[0]
    if a: L(a,b.inputs['Alpha'])
    return m
def encre(name,img,box,ox,oz,rev=None,haut=False,y=.03,k=1):
    x0,y0,x1,y1=[v/100*k for v in box]; me=bpy.data.meshes.new(name); me.from_pydata([(x0,0,-y1),(x1,0,-y1),(x1,0,-y0),(x0,0,-y0)],[],[(0,1,2,3)]); uv=me.uv_layers.new()
    for l,c in zip(uv.data,[(0,1),(1,1),(1,0),(0,0)] if haut else [(0,0),(1,0),(1,1),(0,1)]): l.uv=c
    o=bpy.data.objects.new(name,me); S.collection.objects.link(o); o.location=(SC.ox+ox,y,oz); m=inkmat(name,img,rev); me.materials.append(m)
    if haut:
        n=m.node_tree; sx=[k for k in n.nodes if k.type=='SEPXYZ'][0]; r=[k for k in n.nodes if k.type=='MAP_RANGE'][0]; n.links.new(sx.outputs[1],r.inputs[0])
    return o
def main(nm,coat,skin,pts,t0,t1,manche2=None):
    "pts : [(t,x,z)] ; la plume suit les points"
    e=bpy.data.objects.new('main_'+nm,None); S.collection.objects.link(e)
    H=[cut('plume_'+nm,[(0,0),(.05,.09),(.22,.42),(.38,.95),(.36,1.35),(.2,1.1),(.1,.75),(.04,.35)],-.24,paper('f6efdc')),
       cut('doigts_'+nm,[(.06,.12),(.02,.06),(.06,-.02),(.18,-.08),(.34,-.2),(.6,-.42),(.85,-.42),(.95,-.12),(.75,.1),(.5,.24),(.3,.28),(.15,.22)],-.2,paper(skin)),
       cut('pouce_'+nm,[(.1,.08),(.16,.16),(.34,.12),(.55,-.02),(.5,-.14),(.3,-.06)],-.27,paper('d39f77')),
       cut('poignet_'+nm,[(.62,-.5),(.8,-.02),(1.02,-.08),(1.0,-.62),(.8,-.68)],-.3,paper('f4ecd8')),
       cut('manche_'+nm,[(.78,-.66),(.98,.0),(1.3,-.05),(3.8,-1.5),(3.3,-3.0),(1.0,-.85)],-.34,paper(coat))]
    for h in H: h.parent=e
    x,z=pts[0][1:]; key(e,'location',t0,(x+2.8,-.3,z-4.5))
    for t,x,z in pts: key(e,'location',t,(x,0,z))
    key(e,'location',pts[-1][0]+.2,(x+.15,-.2,z-.1)); key(e,'location',t1,(x+4,-.3,z-5))
    for h in H:
        for t,v in((0,True),(t0,False),(t1,True)): h.hide_render=v; h.keyframe_insert('hide_render',frame=int(f(t)))
def feuille(x0,x1,z0,z1,sd,y=.05):
    r=random.Random(sd); P=[]
    for (ax,az),(bx,bz) in zip([(x0,z0),(x1,z0),(x1,z1),(x0,z1)],[(x1,z0),(x1,z1),(x0,z1),(x0,z0)]):
        for i in range(14): P.append((ax+(bx-ax)*i/14+r.uniform(-.05,.05),az+(bz-az)*i/14+r.uniform(-.05,.05)))
    return C('feuille',P,0,0,y,'ecdcb8',False)
def signature(nm,img,I,ox,oz,t0,t1,coat,suite=True):
    b,P=I['box'],I['p']; n=len(P); w=b[2]-b[0]; tt=[t0+(t1-t0)*i/(n-1) for i in range(n)]
    encre('sig_'+nm,img,b,ox,oz,[(0,-.02),(t0,-.02)]+[(t,(p[0]-b[0])/w) for t,p in zip(tt,P)]+[(t1+.05,1.02)])
    main(nm,coat,'e2b48c',[(t,SC.ox+ox+p[0]/100,oz-p[1]/100) for t,p in list(zip(tt,P))[::3]+[(t1,P[-1])]],t0-.7,t1+.7)
def courbe(P,n=30):
    Q=[];N_=len(P)
    for i in range(N_-1):
        p0,p1,p2,p3=[P[max(0,min(N_-1,i+j))] for j in(-1,0,1,2)]
        for s in range(n):
            t=s/n; Q.append(tuple(.5*(2*p1[k]+(p2[k]-p0[k])*t+(2*p0[k]-5*p1[k]+4*p2[k]-p3[k])*t*t+(3*p1[k]-p0[k]-3*p2[k]+p3[k])*t**3) for k in(0,1)))
    return Q+[P[-1]]
def trait(Q,col,t0,t1,w=.05,y=.02):
    L=[0]
    for a_,b_ in zip(Q,Q[1:]): L.append(L[-1]+math.dist(a_,b_))
    V=[];F=[];U=[]
    for i in range(len(Q)-1):
        a_,b_=Vector(Q[i]),Vector(Q[i+1]); d=(b_-a_).normalized()*w; n=Vector((-d.y,d.x)); k=len(V)
        for v,u in((a_+n,L[i]),(b_+n,L[i+1]),(b_-n,L[i+1]),(a_-n,L[i])): V.append((v.x,0,v.y)); U.append((u/L[-1],0))
        F.append((k,k+3,k+2,k+1))
    me=bpy.data.meshes.new('trait'); me.from_pydata(V,[],F); uv=me.uv_layers.new()
    for l in me.loops: uv.data[l.index].uv=U[l.vertex_index]
    o=bpy.data.objects.new('trait',me); S.collection.objects.link(o); o.location=(SC.ox,y,0); K=[(0,-.02),(t0,-.02)]+[(t0+(t1-t0)*k/8,(1-math.cos(math.pi*k/8))/2) for k in range(1,8)]+[(t1,1.02)]; me.materials.append(inkmat('trait'+str(random.random()),None,K,col)); return o
def imat(n,p,emit=0,alpha=False):
    m=bpy.data.materials.new(n); m.use_nodes=True; m.surface_render_method='DITHERED'; t=m.node_tree; b=t.nodes['Principled BSDF']; i=t.nodes.new('ShaderNodeTexImage'); i.image=bpy.data.images.load(p,check_existing=True); b.inputs['Roughness'].default_value=.95; b.inputs['Specular IOR Level'].default_value=.05; t.links.new(i.outputs[0],b.inputs['Base Color'])
    if alpha: t.links.new(i.outputs[1],b.inputs['Alpha'])
    return m
def quad(nm,x0,z0,x1,z1,y,mat):
    me=bpy.data.meshes.new(nm); me.from_pydata([(x0,0,z0),(x1,0,z0),(x1,0,z1),(x0,0,z1)],[],[(0,1,2,3)]); uv=me.uv_layers.new()
    for l,c in zip(uv.data,[(0,0),(1,0),(1,1),(0,1)]): l.uv=c
    me.materials.append(mat); o=bpy.data.objects.new(nm,me); S.collection.objects.link(o); o.location=(SC.ox,y,0); return o
def image(p,w,x=0,z=0,y=0,cadre='f7efd9',bord=.14,dos='4b3222'):
    "photo ou gravure, posée comme une feuille ; renvoie la hauteur"
    m=imat(os.path.basename(p),p); W,H=m.node_tree.nodes['Image Texture'].image.size; h=w*H/W
    if dos: C('dos',[(-20,-14),(20,-14),(20,14),(-20,14)],0,0,y+.5,dos,False)
    if cadre: C('bord',[(-w/2-bord,-h/2-bord),(w/2+bord,-h/2-bord*.9),(w/2+bord*.9,h/2+bord),(-w/2-bord*.95,h/2+bord*.95)],x,z,y+.04,cadre,False)
    quad('image',x-w/2,z-h/2,x+w/2,z+h/2,y,m); return h
