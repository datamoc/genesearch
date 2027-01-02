"""Socle : papier, découpe, clés, lumière, plans, étiquettes."""
import bpy,math,json,random,sys,os
from mathutils import Vector
class SC:
    "état de la scène en cours : décalage du plan, nombre de plans, images de coupe"
    ox=0; np=0; plans=[]
bpy.ops.wm.read_factory_settings(use_empty=True)
S=bpy.context.scene; FPS=30
S.render.fps=FPS; S.frame_start=0; S.render.engine='BLENDER_EEVEE'; S.render.resolution_x=1920; S.render.resolution_y=1080
S.eevee.taa_render_samples=16; S.eevee.use_raytracing=False; S.eevee.shadow_pool_size='128'; S.view_settings.view_transform='Standard'
W=bpy.data.worlds.new('m'); S.world=W; W.use_nodes=True
W.node_tree.nodes['Background'].inputs[0].default_value=(.75,.68,.6,1); W.node_tree.nodes['Background'].inputs[1].default_value=.55
f=lambda t:t*FPS
lisse=lambda u:u*u*(3-2*u)
R_,B_,I_='a83226','28597a','2a1a10'   # rouge, bleu, encre
def police(*noms):
    "première police trouvée ; sinon celle de Blender"
    for n in noms:
        for r in('C:/Windows/Fonts/','/usr/share/fonts/truetype/dejavu/','/System/Library/Fonts/Supplemental/','/Library/Fonts/'):
            if os.path.exists(r+n): return bpy.data.fonts.load(r+n,check_existing=True)
    return bpy.data.fonts.load('<builtin>')
FB=police('georgiab.ttf','Georgia Bold.ttf','DejaVuSerif-Bold.ttf'); FE=police('segoescb.ttf','Bradley Hand Bold.ttf','DejaVuSerif-Bold.ttf')
def lin(h):
    c=[int(h[i:i+2],16)/255 for i in(0,2,4)]; return tuple(x/12.92 if x<.04045 else((x+.055)/1.055)**2.4 for x in c)+(1,)
_m={}
def paper(h,emit=0,scale=1):
    if (h,emit) in _m: return _m[h,emit]
    m=bpy.data.materials.new('papier_'+h); m.use_nodes=True; n=m.node_tree; b=n.nodes['Principled BSDF']; L=n.links.new
    b.inputs['Roughness'].default_value=.95; b.inputs['Specular IOR Level'].default_value=.1
    g=n.nodes.new('ShaderNodeNewGeometry')
    a=n.nodes.new('ShaderNodeTexNoise'); a.inputs['Scale'].default_value=1.7; a.inputs['Detail'].default_value=8; L(g.outputs['Position'],a.inputs['Vector'])
    c=n.nodes.new('ShaderNodeTexNoise'); c.inputs['Scale'].default_value=70; c.inputs['Detail'].default_value=4; L(g.outputs['Position'],c.inputs['Vector'])
    r=n.nodes.new('ShaderNodeValToRGB'); k=lin(h); e=r.color_ramp.elements
    e[0].position=.3; e[1].position=.72; e[0].color=tuple(x*.72 for x in k[:3])+(1,); e[1].color=tuple(min(1,x*1.12) for x in k[:3])+(1,)
    L(a.outputs['Fac'],r.inputs[0]); L(r.outputs[0],b.inputs['Base Color'])
    u=n.nodes.new('ShaderNodeBump'); u.inputs['Strength'].default_value=.25; u.inputs['Distance'].default_value=.01; L(c.outputs['Fac'],u.inputs['Height']); L(u.outputs[0],b.inputs['Normal'])
    if emit: b.inputs['Emission Color'].default_value=k; b.inputs['Emission Strength'].default_value=emit
    _m[h,emit]=m; return m
def smooth(P,n=6):
    o=[]; N=len(P)
    for i in range(N):
        p0,p1,p2,p3=[P[(i+j)%N] for j in(-1,0,1,2)]
        for s in range(n):
            t=s/n; o.append(tuple(.5*(2*p1[k]+(p2[k]-p0[k])*t+(2*p0[k]-5*p1[k]+4*p2[k]-p3[k])*t*t+(3*p1[k]-p0[k]-3*p2[k]+p3[k])*t**3) for k in(0,1)))
    return o
_TS=bpy.data.scenes.new('decoupe')
def cut(name,P,y,mat,sm=True,th=.012,hole=None,at=(0,0)):
    "feuille découpée dans le plan X-Z, à la profondeur y ; évaluée dans une scène à part, sinon chaque feuille ralentit la suivante"
    cu=bpy.data.curves.new(name,'CURVE'); cu.dimensions='2D'; cu.fill_mode='BOTH'; cu.extrude=th; cu.bevel_depth=.003
    for Q in [P]+(hole or []):
        Q=smooth(Q) if sm else Q; s=cu.splines.new('POLY'); s.points.add(len(Q)-1); s.use_cyclic_u=True
        for p,q in zip(s.points,Q): p.co=(q[0],q[1],0,1)
    o=bpy.data.objects.new(name,cu); _TS.collection.objects.link(o); o.rotation_euler=(math.pi/2,0,0); o.location=(at[0],y,at[1])
    with bpy.context.temp_override(scene=_TS,view_layer=_TS.view_layers[0]): _DG=bpy.context.evaluated_depsgraph_get(); _DG.update()
    me=bpy.data.meshes.new_from_object(o.evaluated_get(_DG)); me.transform(o.evaluated_get(_DG).matrix_world.copy())
    bpy.data.objects.remove(o); bpy.data.curves.remove(cu); o=bpy.data.objects.new(name,me); S.collection.objects.link(o); me.materials.clear(); me.materials.append(mat); return o
def key(o,p,t,v,i=-1):
    setattr(o,p,v) if i<0 else getattr(o,p).__setitem__(i,v); o.keyframe_insert(p,index=i,frame=f(t))
def light(n,k,e,loc,to,col,size):
    l=bpy.data.lights.new(n,k); l.energy=e; l.color=col; o=bpy.data.objects.new(n,l); S.collection.objects.link(o); o.location=loc; o.rotation_euler=(Vector(to)-Vector(loc)).to_track_quat('-Z','Y').to_euler()
    if k=='SUN': l.angle=size
    else: l.size=size
light('jour','SUN',2.3,(-3,-5,6),(0,0,1),(1,.92,.78),.05)
def plan(t0,keys,lens=40):
    "nouveau plan : décor à X=60·n ; keys = [(t,(x,y,z))]"
    SC.ox=60*SC.np; SC.np+=1; c=bpy.data.cameras.new(f'cam{SC.np}'); c.lens=lens; c.clip_end=200; o=bpy.data.objects.new(f'cam{SC.np}',c); S.collection.objects.link(o); o.rotation_euler=(math.pi/2,0,0)
    for t,l in keys: key(o,'location',t,(SC.ox+l[0],l[1],l[2]))
    m=S.timeline_markers.new(o.name,frame=round(f(t0)) if SC.plans else 0); m.camera=o; SC.plans.append(m.frame)
    if SC.np==1: S.camera=o
    return o
def C(nm,P,x,z,y,col,sm=True,em=0,th=.012):
    o=cut(nm,P,0,paper(col,em) if isinstance(col,str) else col,sm,th); o.location=(SC.ox+x,y,z); return o
rec=lambda w,h:[(-w/2,0),(w/2,0),(w/2,h),(-w/2,h)]
rond=lambda x,z,r,n=8:[(x+r*math.cos(i*2*math.pi/n),z+r*math.sin(i*2*math.pi/n)) for i in range(n)]
def pop(o,t,s=1.0,t1=None):
    sx=lambda v:(v,v,v)
    key(o,'scale',0,(0,0,0)); key(o,'scale',max(.01,t-.12),(0,0,0)); key(o,'scale',t+.12,sx(1.12*s)); key(o,'scale',t+.26,sx(s))
    if t1: key(o,'scale',t1,sx(s)); key(o,'scale',t1+.2,(0,0,0))
def etiq(s,x,z,t=None,col=I_,sz=.2,y=-1.0,fd='f3e6c6',font=None,t1=None):
    e=bpy.data.objects.new('etiq',None); S.collection.objects.link(e); e.location=(SC.ox+x,y,z); L=s.split('\n'); W=[]
    for k,l in enumerate(L):
        tx=bpy.data.curves.new(l,'FONT'); tx.body=l; tx.font=font or FE; tx.size=sz; tx.align_x='CENTER'; w=bpy.data.objects.new(l,tx); S.collection.objects.link(w); w.rotation_euler=(math.pi/2,0,0); w.location=(0,-.03,(len(L)-1-k)*sz*1.3); tx.materials.append(paper(col)); W.append(w)
    bpy.context.view_layer.update(); l=max(w.dimensions.x for w in W)/2+sz*.5; h=(len(L)-1)*sz*1.3
    c=cut('pap',[(-l,-sz*.5),(l,-sz*.45),(l+.02,h+sz*1.05),(-l-.01,h+sz)],0,paper(fd),False,.004)
    for w in W+[c]: w.parent=e
    if t is not None: pop(e,t,1,t1)
    elif t1: key(e,'scale',0,(1,1,1)); key(e,'scale',t1,(1,1,1)); key(e,'scale',t1+.2,(0,0,0))
    return e
def enregistrer(chemin,duree,images=True):
    "marque chaque objet avec son plan (rendu.py ne charge que le plan visible) puis enregistre"
    if _TS.name in bpy.data.scenes: bpy.data.scenes.remove(_TS)
    S.render.image_settings.file_format='JPEG'; S.render.image_settings.quality=93; S.frame_end=round(duree*FPS)-1
    for o in S.collection.objects:
        if o.type=='CAMERA': continue
        r=o
        while r.parent: r=r.parent
        o['plan']=round(r.location.x/60) if o.type!='LIGHT' else -1
    S['plans']=SC.plans
    if images: bpy.ops.file.pack_all()
    bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(chemin),compress=True)
