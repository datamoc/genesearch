"""Squelette commun et gestes : respirer, marcher, écrire."""
import re
from .socle import *
BONES={'bassin':((0,.88),(0,.98),None),'torse':((0,.98),(0,1.42),'bassin'),'tete':((.01,1.42),(.02,1.72),'torse'),'basque':((0,.97),(0,.5),'bassin')}
for s in 'av','ar':
    BONES['bras_'+s]=((0,1.36),(0,1.08),'torse'); BONES['avbras_'+s]=((0,1.08),(0,.79),'bras_'+s)
    BONES['cuisse_'+s]=((0,.9),(0,.48),'bassin'); BONES['jambe_'+s]=((0,.48),(0,.05),'cuisse_'+s)
def squelette(nm):
    A=bpy.data.armatures.new(nm); o=bpy.data.objects.new(nm,A); S.collection.objects.link(o); bpy.context.view_layer.objects.active=o; bpy.ops.object.mode_set(mode='EDIT')
    for b,(h,t,p) in BONES.items():
        e=A.edit_bones.new(b); e.head=(h[0],0,h[1]); e.tail=(t[0],0,t[1]); e.align_roll((0,-1,0))
        if p: e.parent=A.edit_bones[p]
    bpy.ops.object.mode_set(mode='OBJECT')
    for p in o.pose.bones: p.rotation_mode='XYZ'
    return o
def rot(o,b,t,deg): p=o.pose.bones[b]; p.rotation_euler[2]=math.radians(deg); p.keyframe_insert('rotation_euler',index=2,frame=f(t))
def ik(sh,t,l1=.28,l2=.36):
    dx,dz=t[0]-sh[0],t[1]-sh[1]; d=min(math.hypot(dx,dz),(l1+l2)*.999); g=math.atan2(dx,-dz)
    A1=math.acos((l1*l1+d*d-l2*l2)/(2*l1*d)); B=math.acos((l1*l1+l2*l2-d*d)/(2*l1*l2)); return math.degrees(g-A1),math.degrees(math.pi-B)
def debout(o):
    for b,v in(('cuisse_av',3),('jambe_av',-2),('cuisse_ar',-4),('jambe_ar',-1)): rot(o,b,0,v)
def vit(o,t0,t1,tete=-5,bras=None,ph=None):
    "respiration ; bras=(épaule,coude) ou None pour bras ballants"
    ph=random.random()*6 if ph is None else ph; t=t0
    while t<=t1+.4: rot(o,'torse',t,1.2*math.sin(t*1.9+ph)); rot(o,'tete',t,tete+2*math.sin(t*1.1+ph)); t+=.4
    a,b=bras or (6,12)
    for s,d in(('av',0),('ar',-5)): rot(o,'bras_'+s,t0,a+d); rot(o,'avbras_'+s,t0,b)
def bras(o,L):
    "L=[(t,épaule,coude)] pour le bras de devant"
    for t,a,b in L: rot(o,'bras_av',t,a); rot(o,'avbras_av',t,b)
def marche(o,t0,t1,x0,x1,jupe=False,k=1):
    y=o.location.y; key(o,'location',t0,(SC.ox+x0,y,0)); key(o,'location',t1,(SC.ox+x1,y,0))
    for c in o.animation_data.action.layers[0].strips[0].channelbags[0].fcurves:
        if c.data_path=='location':
            for q in c.keyframe_points: q.interpolation='LINEAR'
    t=t0
    while t<t1+.05:
        p=(t-t0)/(1.05*k)*2*math.pi; q=max(0,min(1,(t1-t)/.35))
        for s,h in(('av',0),('ar',math.pi)):
            if not jupe: rot(o,'cuisse_'+s,t,q*24*math.sin(p+h)); rot(o,'jambe_'+s,t,-q*(8+30*max(0,math.cos(p+h))))
            rot(o,'bras_'+s,t,8-q*14*math.sin(p+h)); rot(o,'avbras_'+s,t,14)
        if jupe: rot(o,'bassin',t,q*2.2*math.sin(p))
        rot(o,'torse',t,-3*q+q*1.2*math.sin(p)); t+=.1
def acc(o,b,P,y,col,sm=True):
    m=paper(col); q=cut(o.name+'_acc',P,y,m,sm); g=q.vertex_groups.new(name=b); g.add(range(len(q.data.vertices)),1,'REPLACE'); q.modifiers.new('squelette','ARMATURE').object=o; q.parent=o; q.matrix_parent_inverse.identity(); return q
