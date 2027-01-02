"""Prend les éléments dans les fichiers .blend de bibliotheque/ : ce que l'on retouche dans Blender se retrouve dans le film."""
from .gestes import *
BIB=os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),'bibliotheque').replace('\\','/')+'/'
_mat={}
def charger(fichier,cle):
    "ajoute une copie de l'élément « cle » ; renvoie (objets, propriétés, position d'origine)"
    with bpy.data.libraries.load(BIB+fichier+'.blend',link=False) as (a,b):
        if cle not in a.collections: raise KeyError(f'{cle} absent de {fichier}.blend ; éléments : {sorted(a.collections)}')
        b.collections=[cle]
    c=b.collections[0]; O=list(c.all_objects); p={k:c[k] for k in c.keys()}; d=c.instance_offset.copy()
    for o in O:
        S.collection.objects.link(o)
        for s in o.material_slots:
            n=re.sub(r'\.\d+$','',s.material.name); s.material=_mat.setdefault(n,s.material)
    bpy.data.collections.remove(c); return O,p,d
def recolorer(O,table):
    "table : {ancienne couleur: nouvelle}, en hexadécimal"
    for o in O:
        for s in o.material_slots:
            h=re.sub(r'\.\d+$','',s.material.name).replace('papier_','')
            if h in table and table[h]!=h: s.material=paper(table[h])
def _monter(o,cle,dz=0,teinte=None):
    "fixe sur le personnage une pièce de la bibliothèque : coiffure ou plume"
    O,p,d=charger('costumes',cle)
    for q in O:
        if q.type=='ARMATURE': continue
        q.parent=o; q.matrix_parent_inverse.identity(); q.location=(0,0,dz)
        for m in q.modifiers: m.object=o
        if teinte: recolorer([q],{h:teinte for h in p['couleurs']})
    for q in O:
        if q.type=='ARMATURE': bpy.data.objects.remove(q)
def personnage(nm,cle,x=0,y=0,flip=False,taille=1,quill=False,chap=None):
    """cle : 'h1843', ou recoloré 'h1843/haut/ombre/bas'.
    chap : None garde la coiffure du costume, False l'enlève, 'casquette' ou 'casque/f4f0e6' la remplace."""
    cle,*coul=cle.split('/'); O,p,d=charger('costumes',cle); o=[q for q in O if q.type=='ARMATURE'][0]; o.name=nm
    if chap is not None:
        for q in [q for q in O if q.get('role')=='coiffe']: O.remove(q); bpy.data.objects.remove(q)
    recolorer([q for q in O if q is not o],dict(zip(p['couleurs'],coul)))
    if chap: k,_,t=chap.partition('/'); _monter(o,'coiffure_'+k,0 if p['sexe']=='h' else -.02,t or None)
    if quill: _monter(o,'ecrire_'+p['plume'])
    for b in o.pose.bones: b.rotation_mode='XYZ'
    o.location=(SC.ox+x,y,0); o.scale=(-taille if flip else taille,taille,taille)
    if p['jambes']: debout(o)
    else: jambes_libres(o)
    return o
def poser(fichier,cle,x,z,y=0,s=1):
    "pose un objet, un signe ou un drapeau ; renvoie son point d'attache"
    O,p,d=charger(fichier,cle); e=[q for q in O if not q.parent][0]; e.location=(SC.ox+x,y,z); e.scale=(s,s,s); return e
def objet(k,x,z,y=0,s=1): return poser('objets',k,x,z,y,s)
def signe(k,x,z,y=0,s=1): return poser('symboles','signe_'+k,x,z,y,s)
def drapeau(k,x,z,y=.3,l=1.05,hampe=1.9,t=None,t1=None,anime=(0,0)):
    "x,z : pied de la hampe ; t : le drapeau se hisse ; t1 : il descend ; anime : il flotte entre ces deux temps"
    e=poser('symboles','drapeau_'+k,x,z,y); r={re.sub(r'\.\d+$','',q.name):q for q in e.children}; k_=l/1.05; H_=l*.64
    m=r['hampe']; m.scale.z=(hampe+.1)/2.0; r['pomme'].location.z=hampe-1.9; w=r['toile']; w.scale=(k_,)*3; haut=(.03,0,hampe-H_); bas=(.03,0,.1); w.location=haut
    plein,vide=(k_,)*3,(0,1,0)
    if t is not None: key(w,'location',0,bas); key(w,'location',t,bas); key(w,'location',t+1.2,haut); key(w,'scale',0,vide); key(w,'scale',max(.01,t-.05),vide); key(w,'scale',t+.1,plein)
    if t1 is not None: key(w,'location',t1-.8,haut); key(w,'location',t1,bas); key(w,'scale',t1-.02,plein); key(w,'scale',t1+.02,vide)
    a,b=anime
    while a<b: w.rotation_euler.y=math.radians(2.2*math.sin(a*1.7)); w.keyframe_insert('rotation_euler',index=1,frame=f(a)); a+=.4
    return e
