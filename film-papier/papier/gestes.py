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
    "respiration, suspendue pendant les marches"
    ph=random.random()*6 if ph is None else ph; M=list(o.get('marches',[])); M=list(zip(M[::2],M[1::2])); dans=lambda t:any(a-.05<=t<=b+.1 for a,b in M); t=t0
    while t<=t1+.4:
        if not dans(t): rot(o,'torse',t,1.2*math.sin(t*1.9+ph))
        rot(o,'tete',t,tete+2*math.sin(t*1.1+ph)); t+=.4
    a,b=bras or (6,12)
    ts=t0
    for u,v in sorted(M):
        if u-.05<=ts<=v: ts=v+.35
    for s,d in(('av',0),('ar',-5)): rot(o,'bras_'+s,ts,a+d); rot(o,'avbras_'+s,ts,b)
def bras(o,L):
    "L=[(t,épaule,coude)] pour le bras de devant"
    for t,a,b in L: rot(o,'bras_av',t,a); rot(o,'avbras_av',t,b)
HANCHE=.85   # de la hanche à la semelle

def _courbes(o):
    if not o.animation_data or not o.animation_data.action: return []
    return o.animation_data.action.layers[0].strips[0].channelbags[0].fcurves

def lineaire(o,chemins):
    "vitesse constante entre deux clés, pour les canaux dont le nom contient un de ces mots"
    for c in _courbes(o):
        if any(mot in c.data_path for mot in chemins):
            for cle in c.keyframe_points: cle.interpolation='LINEAR'

def _nettoie(o,t0,t1,chemins):
    "retire les gestes posés avant, pendant la marche"
    for c in _courbes(o):
        if not any(mot in c.data_path for mot in chemins): continue
        for cle in [k for k in c.keyframe_points if f(t0)-.5<=k.co.x<=f(t1)+.5][::-1]: c.keyframe_points.remove(cle)

def appui(u,s):
    "pied par rapport à la hanche, pour un pas de longueur s ; u en pas : 0-1 posé, 1-2 en l'air ; rend (x, pliure)"
    u%=2
    if u<1: return s/2-s*u,0
    return -s/2+s*lisse(u-1),math.sin(math.pi*(u-1))

def allure(distance,duree,taille):
    "vitesse plausible ; rend (temps de marche, distance) : s'arrête plus tôt, ou part de plus près si le temps manque"
    elan=.3; croisiere,maximum=1.15*taille**.5,1.75*taille**.5; d=abs(distance)
    temps=min(duree,d/croisiere+elan)
    if d/max(.1,temps-elan)>maximum: d=maximum*(temps-elan)
    return temps,d

def _instants(t0,duree,avance,changements):
    "quinze clés par seconde, plus une juste avant et juste après chaque changement de pied"
    T=[t0+i/15 for i in range(int(duree*15)+1)]+[t0+duree]
    for d in changements:
        a,b=0,duree
        for _ in range(40):
            m=(a+b)/2
            if avance(m)<d: a=m
            else: b=m
        T+=[t0+a-.0005,t0+b+.0005]
    R=[]
    for t in sorted(t for t in T if t0<=t<=t0+duree):
        if not R or t-R[-1]>.0004: R.append(t)
    return R

def marche(o,t0,t1,x0,x1,jupe=False):
    """va de x0 à x1, dans le sens du regard : la distance commande les pas et le pied posé ne bouge pas.
    Part à t0 et s'arrête dès que c'est fait ; si le temps manque, part de plus près. jupe : petits pas.
    Rend l'heure d'arrivée. Contrôle : outils/controle_pieds.py"""
    sens=1 if x1>x0 else -1; regard=1 if o.scale.x>0 else -1
    assert sens==regard,f'{o.name} marcherait à reculons ({x0} -> {x1})'
    taille=abs(o.scale.z); duree,distance=allure(x1-x0,t1-t0,taille); depart=x1-sens*distance; arrivee=t0+duree; y=o.location.y
    nb=max(1,round(distance/(o.get('pas',.62)*taille))); pas=distance/nb   # un nombre entier de pas : on part et on finit debout
    elan=min(.3,duree/3); vitesse=distance/(duree-elan)
    def avance(h):
        if h<elan: return vitesse*h*h/(2*elan)
        if h>duree-elan: return distance-vitesse*(duree-h)**2/(2*elan)
        return vitesse*(h-elan/2)
    _nettoie(o,t0,arrivee,('torse','bras_','cuisse','jambe','bassin')); o['marches']=list(o.get('marches',[]))+[t0,arrivee]
    genou,pli=(12,30) if jupe else (22,48)
    for t in _instants(t0,duree,avance,[(m+.5)*pas for m in range(nb)]):
        h=min(t-t0,duree); d=avance(h); u=d/pas; force=min(1,h/elan,(duree-h)/elan); z=0
        for cote,decalage in(('av',.5),('ar',1.5)):
            x,pliure=appui(u+decalage,pas/taille); pliure*=force; cuisse=math.degrees(math.asin(max(-.9,min(.9,x/HANCHE))))
            if (u+decalage)%2<1: z=-(HANCHE-math.sqrt(HANCHE**2-x*x))*taille   # jambe d'appui inclinée : la hanche descend
            rot(o,'cuisse_'+cote,t,cuisse+genou*pliure); rot(o,'jambe_'+cote,t,-pli*pliure-1)
            rot(o,'bras_'+cote,t,8-cuisse*(.3 if jupe else .6)); rot(o,'avbras_'+cote,t,14)
        rot(o,'torse',t,-3*force+force*1.2*math.sin(math.pi*u)); key(o,'location',t,(SC.ox+depart+sens*d,y,z))
    lineaire(o,('location','cuisse','jambe','bras_'))
    for os_,angle in(('cuisse_av',3),('jambe_av',-2),('cuisse_ar',-4),('jambe_ar',-1)): rot(o,os_,arrivee+.25,0 if jupe else angle)
    return arrivee

def jambes_libres(o):
    "robes : les jambes et chaussures, collées au bassin dans la bibliothèque, passent sur les os des jambes"
    pieces=[q for q in o.children if q.type=='MESH']
    if o.get('pas') or any('jambe_av' in q.vertex_groups for q in pieces): return
    jupe_courte=False
    for q in pieces:
        if 'bassin' not in q.vertex_groups: continue
        Z=[v.co.z for v in q.data.vertices]
        if min(Z)>.1 or max(Z)>.6: continue   # ni jambe, ni chaussure
        jupe_courte|=max(Z)>.3; cote='av' if q.location.y+q.data.vertices[0].co.y<.03 else 'ar'; q.vertex_groups.clear()
        for nom,sommets in(('cuisse_'+cote,[i for i,z in enumerate(Z) if z>.48]),('jambe_'+cote,[i for i,z in enumerate(Z) if z<=.48])):
            if sommets: q.vertex_groups.new(name=nom).add(sommets,1,'REPLACE')
    o['pas']=.52 if jupe_courte else .44

def acc(o,b,P,y,col,sm=True):
    m=paper(col); q=cut(o.name+'_acc',P,y,m,sm); g=q.vertex_groups.new(name=b); g.add(range(len(q.data.vertices)),1,'REPLACE'); q.modifiers.new('squelette','ARMATURE').object=o; q.parent=o; q.matrix_parent_inverse.identity(); return q
