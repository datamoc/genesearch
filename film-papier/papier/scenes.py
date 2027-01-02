"""Décors et objets animés : atelier, rue, fiacre, maison de pierre, bal, lignée, arbre en éventail.

Comme pour les marches, la distance commande : les roues roulent sans glisser et les sabots posés restent en place."""
from .bibliotheque import *
from .decors import *
from .encre import *
disque=lambda r,n=28:[(r*math.cos(i*2*math.pi/n),r*math.sin(i*2*math.pi/n)) for i in range(n)]
def interieur(mur='d9c9a8',bas='b7a47c',par='8a6a48',h=.7):
    C('mur',[(-7,-1),(7,-1),(7,5),(-7,5)],0,0,1.8,mur,False); C('sb',[(-7,-1),(7,-1),(7,h),(-7,h)],0,0,1.7,bas,False); C('solb',[(-8,-3),(8,-3),(8,.03),(-8,.03)],0,0,1.0,par,False)
def fenetre(x,z=1.3,w=1.2,h=1.5,c='cfe4ea',em=.4,bois='e8dfc8'):
    C('fen',rec(w,h),x,z,1.7,c,False,em); C('mV',rec(.06,h),x,z,1.66,bois,False); C('mH',rec(w,.06),x,z+h*.5,1.65,bois,False)
def roue(x,z,r,y=0,n=10,tourne=None,fer='3a3532',bois='8a5a34'):
    "roue de charron : bandage, jante, rais, moyeu ; tourne=(t0,t1,tours)"
    e=bpy.data.objects.new('roue',None); S.collection.objects.link(e); e.location=(SC.ox+x,y,z); L=[]
    L.append(cut('bandage',disque(r),0,paper(fer),False,hole=[disque(r*.93)])); L.append(cut('jante',disque(r*.95),-.02,paper(bois),False,hole=[disque(r*.78)]))
    for k in range(n): o=cut('rai',[(r*.1,-r*.035),(r*.82,-r*.025),(r*.82,r*.025),(r*.1,r*.035)],-.01,paper('a5713f'),False); o.rotation_euler.y=2*math.pi*k/n; L.append(o)
    L.append(cut('moyeu',disque(r*.17,14),-.04,paper('6b4329'),False)); L.append(cut('axe',disque(r*.06,10),-.06,paper(fer),False))
    for o in L: o.parent=e
    if tourne: a,b,k=tourne; key(e,'rotation_euler',a,(0,0,0)); key(e,'rotation_euler',b,(0,k*2*math.pi,0))
    return e
def atelier(mur='b99a6c'):
    "atelier de bois : établi, outils au mur, copeaux"
    interieur(mur,'8d6b45','6e5236',.5); fenetre(1.9,1.35,1.1,1.1,'e9efdc',.5,'5a3d26')
    for x in(-3.2,3.4): C('poteau',rec(.22,5),x,0,1.5,'5a3d26',False)
    C('poutre',[(-7,3.1),(7,3.05),(7,3.35),(-7,3.4)],0,0,1.4,'4a3020',False); C('ratelier',rec(1.9,.07),-.3,2.35,1.6,'5a3d26',False)
    for k,(w,h,c) in enumerate(((.05,.6,'6b7176'),(.12,.45,'7a5a38'),(.05,.7,'6b7176'),(.16,.35,'5b6166'),(.05,.55,'7a5a38'))): C('outil',[(-w/2,0),(w/2,0),(w*.7,-h*.7),(0,-h),(-w*.7,-h*.7)],-1.05+k*.38,2.36,1.55,c,False)
    r=random.Random(4)
    for k in range(16): C('copeau',[(-.06,0),(0,.05),(.07,.01),(.0,.02)],r.uniform(-2,2.2),.02,r.uniform(-.6,.5),'dcbd86')
def etabli(x,y=.05,w=1.7):
    C('plateau',rec(w,.12),x,.8,y,'9a6b3e',False)
    for d in(-w*.4,w*.4): C('pied',rec(.13,.8),x+d,0,y+.05,'7a5230',False)
    C('trav',rec(w*.8,.09),x,.28,y+.06,'7a5230',False); C('presse',rec(.1,.3),x-w*.36,.62,y-.04,'6b4329',False)
def scier(o,t0,t1,p=.9,a=(34,26),b=(58,10),l=(-12,-20)):
    "va-et-vient du bras et du buste (rabot, scie, bêche)"
    t=t0
    while t<t1+p: bras(o,[(t,*a),(t+p/2,*b)]); rot(o,'torse',t,l[0]); rot(o,'torse',t+p/2,l[1]); t+=p
def berceau(x,y=0,k=1,bois='a5713f',bercer=None):
    e=bpy.data.objects.new('berceau',None); S.collection.objects.link(e); e.location=(SC.ox+x,y,0); q=lambda P:[(a*k,b*k) for a,b in P]
    for P_,yy,c in((q([(-.42,.42),(-.36,.12),(.36,.12),(.42,.42),(.52,.72),(.36,.74),(.28,.46)]),0,bois),(q([(-.44,.1),(0,.0),(.44,.1),(.34,.16),(0,.08),(-.34,.16)]),-.02,'7a4f2a'),(q([(-.34,.4),(0,.5),(.3,.44),(.28,.3),(-.3,.3)]),-.05,'f4ecda'),(q([(.19+.085*math.cos(i*math.pi/5),.5+.085*math.sin(i*math.pi/5)) for i in range(10)]),-.04,'e6bb95')): o=cut('ber',P_,yy,paper(c)); o.parent=e
    if bercer:
        t=bercer[0]
        while t<bercer[1]: key(e,'rotation_euler',t,(0,math.radians(5)*math.sin(t*2.2),0)); t+=.2
    return e
def bebe(o,lange='f4ecda'):
    "nouveau-né dans les bras du personnage o ; prévoir bras(40,80)"
    acc(o,'torse',[(.06,1.02),(.3,1.0),(.36,1.12),(.28,1.24),(.08,1.2)],-.2,lange); acc(o,'torse',[(.27,1.1),(.38,1.1),(.4,1.2),(.33,1.26),(.26,1.2)],-.21,'e6bb95')
def valise(o): acc(o,'avbras_av',[(-.2,.74),(.2,.74),(.21,.45),(-.21,.45)],-.2,'8a5a34',False); acc(o,'avbras_av',[(-.06,.74),(.06,.74),(.04,.79),(-.04,.79)],-.19,'4a3020',False)
def rue(enseigne=None,num=None,imm=((-5.2,2.8,5.6,'d9cba6'),(-2.35,2.6,6.4,'e4d6b2'),(.5,2.9,5.8,'d2c29a'),(3.4,2.7,6.6,'dfd0aa'),(6.2,2.6,5.6,'cfc09c'))):
    fond('d9dcd2',5)
    for x,w,h,c in imm:
        C('imm',rec(w,h),x,0,2.0,c,False); C('toitz',[(-w/2,h),(w/2,h),(w/2-.25,h+.8),(-w/2+.25,h+.8)],x,0,1.97,'6b757c',False)
        for i in range(3):
            for z in(1.75,3.0,4.25): C('fen',rec(.36,.75),x+(i-1)*w*.3,z,1.95,'6f8086',False); C('vol',rec(.12,.75),x+(i-1)*w*.3-.25,z,1.93,'8d9b8e',False); C('vol',rec(.12,.75),x+(i-1)*w*.3+.25,z,1.93,'8d9b8e',False)
        C('band',rec(w,.1),x,1.5,1.92,'b7a47c',False)
    if enseigne: C('porte',rec(.8,1.4),.5,0,1.9,'5b3a24',False); C('marq',[(-.75,0),(.75,0),(.6,.2),(-.6,.2)],.5,1.46,1.75,'8c2f2a',False); etiq(enseigne,.5,1.76,None,I_,.2,1.7,font=FB)
    for x in(-2.35,3.4): C('bout',rec(1.8,1.15),x,0,1.9,'4f6b5c',False); C('vit',rec(1.5,.75),x,.25,1.85,'c9d3cb',False)
    C('reverb',rec(.07,2.5),-1.0,0,.9,'2d3330',False); C('lamp',[(-.13,0),(.13,0),(.18,.35),(0,.5),(-.18,.35)],-1.0,2.5,.9,'f3dc9a',False,.8); sol('b3a98f','8d846e')
def groupe(nom,x,y,t0,t1,x0,x1,L):
    "pièces L=[(points,prof,couleur,lisse)] sur un support qui avance ; renvoie le support"
    e=bpy.data.objects.new(nom,None); S.collection.objects.link(e); e.location=(SC.ox+x,y,0)
    for Q,yy,c,s in L: o=cut(nom,Q,yy,paper(c),s); o.parent=e
    key(e,'location',t0,(SC.ox+x0,y,0)); key(e,'location',t1,(SC.ox+x1,y,0)); return e
def cheval_pas(e,pattes,t0,t1,x0,x1,y,jambe=.86,pas=.62):
    "attelage à vitesse constante : les sabots posés restent en place ; les pattes partent à un demi-pas d'écart"
    pas=(x1-x0)/max(1,round((x1-x0)/pas)); t=t0
    while t<t1+.001:
        d=(x1-x0)*(t-t0)/(t1-t0); key(e,'location',t,(SC.ox+x0+d,y,0))
        for patte,decalage in zip(pattes,(.5,1.5,1.0,0.0)):
            x,levee=appui(d/pas+decalage,pas); key(patte,'rotation_euler',t,(0,-math.asin(x/jambe),0)); key(patte,'location',t,.86+.06*levee,2)
        t+=1/15
    for o in (e,*pattes): lineaire(o,('location','rotation'))
def fiacre(t0,t1,x0,x1,y=.3):
    "fiacre parisien : caisse, cocher, cheval au pas ; avance vers la droite"
    N='26282c'; e=groupe('fiacre',0,y,t0,t1,x0,x1,[([(-1.55,.62),(-.35,.62),(-.25,.95),(-.3,1.75),(-1.5,1.75),(-1.6,1.1)],0,'3b2f4a',False),([(-1.35,1.1),(-.95,1.1),(-.95,1.6),(-1.35,1.6)],-.03,'b9c6c8',False),([(-.85,.7),(-.42,.7),(-.42,1.62),(-.85,1.62)],-.03,'4b3c5e',False),([(-1.62,1.73),(-.2,1.73),(-.28,1.83),(-1.55,1.83)],-.02,N,False),([(-.3,.62),(.25,.62),(.3,1.14),(-.1,1.22),(-.3,1.12)],-.01,N,False),([(.2,.72),(1.75,.86),(1.75,.91),(.2,.78)],-.12,'5b4129',False)])
    for x,r in((-1.2,.45),(-.1,.34)): w=roue(0,r,r,0,10,(t0,t1,(x1-x0)/(2*math.pi*r)),'2a2a2c','8c2f2a'); w.parent=e; w.location=(x,-.08,r)
    B='6b4a32'; cheval=[([(.95,.85),(1.1,1.22),(1.7,1.2),(2.0,1.3),(2.2,1.72),(2.36,1.9),(2.44,1.86),(2.72,1.62),(2.7,1.5),(2.48,1.56),(2.36,1.3),(2.2,.95),(1.9,.8),(1.3,.82)],-.04,B,True),([(2.0,1.3),(2.14,1.72),(2.32,1.92),(2.28,1.65),(2.16,1.35)],-.06,'2f2018',True),([(.97,1.15),(.84,.95),(.8,.5),(.92,.62),(1.03,.95)],-.02,'2f2018',True),([(1.86,.82),(1.98,.84),(2.06,1.38),(1.94,1.36)],-.07,N,False)]
    for Q,yy,c,s in cheval: o=cut('cheval',Q,yy,paper(c),s); o.parent=e
    L=[]
    for k,(x,yy) in enumerate(((1.12,0),(1.28,-.06),(2.0,0),(2.14,-.06))):
        j=cut('patte',[(-.07,.04),(.08,.04),(.05,-.4),(.05,-.78),(.09,-.86),(-.05,-.86),(-.03,-.4)],yy,paper(B if yy else '573b28')); j.parent=e; j.location=(x,0,.86); L.append(j)
    cheval_pas(e,L,t0,t1,x0,x1,y)
    for w in e.children:
        if w.name.startswith('roue'): lineaire(w,('rotation',))
    return e
def charrette():
    C('plat',[(-1.0,.68),(1.0,.68),(1.1,.95),(-1.1,.95)],.2,0,.3,'8a5a34',False); C('brasc',[(1.0,.8),(1.7,.95),(1.7,1.0),(1.0,.88)],.2,0,.31,'6b4329',False); C('pied',rec(.07,.68),.95,0,.32,'6b4329',False)
    for i in range(12): C('leg',disque(.125,10),-.72+i*.168,1.0+.09*(i%2),.33-.004*i,('7f9a4e','c4552f','e0a63c','8a4a6b')[i%4])
    roue(-.15,.45,.45,.22,8,None,'4a3020','8a5a34')
def maison_pierre(x,y,t=None,k=1.25,linteau=None):
    "maison de pierre à toit de lauzes ; linteau : texte gravé au-dessus de la porte ; t : elle se construit à partir de ce temps"
    av=set(S.objects); q=lambda P:[(a*k,b*k) for a,b in P]; r=random.Random(9)
    C('mur',q(rec(2.5,1.75)),x,0,y,'b9ab93',False)
    for i in range(34): w,h=r.uniform(.12,.26),r.uniform(.07,.12); C('pierre',q([(-w/2,0),(w/2,.01),(w/2-.02,h),(-w/2+.01,h)]),x+k*r.uniform(-1.1,1.1),k*r.uniform(.05,1.55),y-.02,('a89a82','c7bba4','9d917c')[i%3],False,0,.004)
    a=set(S.objects)-av
    b=[C('toit',q([(-1.42,1.7),(1.42,1.7),(1.05,2.55),(-1.05,2.55)]),x,0,y-.07,'5f625f',False),C('chem',q([(.55,2.4),(.85,2.4),(.85,2.95),(.55,2.95)]),x,0,y+.02,'8d8272',False)]
    c=[C('porte',q(rec(.42,.95)),x,0,y-.08,'5b3a24',False),C('linteau',q(rec(.72,.2)),x,.95*k,y-.1,'d8cdb6',False)]
    for d in(-.8,.8):
        for z in(.55,1.15): c.append(C('cadre',q(rec(.4,.44)),x+d*k,z*k,y-.07,'e6dcc6',False)); c.append(C('vitre',q(rec(.3,.34)),x+d*k,(z+.05)*k,y-.1,'7f9397',False))
    if linteau: c.append(etiq(linteau,x,.995*k,None,I_,.12*k,y-.13,fd='d8cdb6',font=FB))
    if t is not None:
        for o in a: z=o.location.z; d=t+max(0,z/2.2)*1.2+(.0 if o.name.startswith('mur') else .5); s=tuple(o.scale); key(o,'scale',0,(1,1,0)); key(o,'scale',d,(1,1,0)); key(o,'scale',d+.8,s)
        for o in b: p=tuple(o.location); key(o,'location',0,(p[0],p[1],p[2]+6)); key(o,'location',t+2.1,(p[0],p[1],p[2]+6)); key(o,'location',t+2.8,p)
        for i,o in enumerate(c): pop(o,t+1.9+i*.06)
def confettis(t0,n=46,x0=2.2):
    r_=random.Random(4)
    for k in range(n):
        t=t0+r_.random()*3.0; x=r_.uniform(-x0,x0); o=C('conf',[(-.03,-.02),(.03,-.02),(.03,.02),(-.03,.02)],0,0,0,('d8604c','86b4d2','f1c93b','f4f0e6')[k%4],False,.3,.003); key(o,'location',0,(SC.ox+x,-.5,5.5)); key(o,'location',t,(SC.ox+x,r_.uniform(-.8,.6),3.9)); key(o,'location',t+2.4,(SC.ox+x+r_.uniform(-.4,.4),-.5,-.2)); key(o,'rotation_euler',t,(0,0,0)); key(o,'rotation_euler',t+2.4,(0,r_.uniform(4,12),0))
def accordeon(a,x,t0,t1,y=-.32):
    "soufflet qui joue devant le personnage a, placé en x et tourné vers la droite"
    S_=[C('souf',[(-.035,-.2),(.035,-.17),(.035,.17),(-.035,.2)],x+.25,1.08,y,('b23a2e','f1e4c4')[k%2],False) for k in range(7)]
    g1=C('cg',rec(.1,.46),x+.05,.85,y-.01,'2c2a30',False); g2=C('cd',rec(.1,.46),x+.45,.85,y-.02,'2c2a30',False); t=t0
    while t<t1+.2:
        w=.26+.16*(1+math.sin((t-t0)*4.2))/2*1.6
        for k,o in enumerate(S_): key(o,'location',t,(SC.ox+x+.11+w*(k+.5)/7,y,1.08))
        key(g1,'location',t,(SC.ox+x+.07,y-.01,.85)); key(g2,'location',t,(SC.ox+x+.15+w,y-.02,.85)); rot(a,'avbras_av',t,60+w*40); rot(a,'bras_av',t,30+w*34); t+=.12
def chaine(L,z0,t0,dt,col,x=0,pas=1.0,sz=.3,y=-.1):
    "lignée qui descend : L=[noms], une étiquette tous les dt"
    for k,s in enumerate(L):
        t=t0+k*dt
        if k: trait([(x,z0-(k-1)*pas-.2),(x,z0-k*pas+.35)],col,t-.35,t,.03,.02)
        etiq(s,x,z0-k*pas,t,col,sz,y)
def eventail(parents,racine,lignes=(),t=0,gen=8,pale=None,k=1.04):
    """arbre d'ascendance en éventail : la racine en bas, chaque génération sur un demi-cercle.
    parents : {personne: [père, mère]} ; lignes : [(chemin depuis la racine, couleur, début, fin, nom)] ;
    pale : à partir de ce temps, tout s'estompe sauf les lignes. Rend {chemin: (x,z)}."""
    R=[0,2.1,3.8,5.3,6.6,7.8,8.9,9.9,10.8]; N=[]; assert gen<len(R)
    def pose(i,ch,a,b,g):
        if g==gen: return
        m=(a+b)/2
        for p,(u,v) in zip(parents.get(i,[]),((a,m),(m,b))):
            if p is None: continue
            N.append((ch+(p,),g+1,(u+v)/2,m)); pose(p,ch+(p,),u,v,g+1)
    pose(racine,(racine,),0,1,0)
    def branche(n,pts=10):   # de l'enfant vers l'ancêtre : l'angle tourne, le rayon croît
        _,g,u,uo=n; Q=[]
        for j in range(pts+1):
            q=j/pts; r=R[g-1]+(R[g]-R[g-1])*q; a=math.pi*(1-(uo+(u-uo)*lisse(min(1,q*1.15)))); Q.append((r*math.cos(a)*k,r*math.sin(a)))
        return Q
    for g in range(1,gen+1):   # un seul maillage par génération : rubans et ronds
        V,F=[],[]; w=.065-.0055*g; rond_=.22-.021*g
        for n in N:
            if n[1]!=g: continue
            Q=branche(n)
            for a,b in zip(Q,Q[1:]):
                dx,dz=b[0]-a[0],b[1]-a[1]; l=math.hypot(dx,dz) or 1; nx,nz=-dz/l*w,dx/l*w; i=len(V); V+=[(a[0]+nx,0,a[1]+nz),(a[0]-nx,0,a[1]-nz),(b[0]-nx,0,b[1]-nz),(b[0]+nx,0,b[1]+nz)]; F.append((i,i+1,i+2,i+3))
            i=len(V); V+=[(Q[-1][0]+x,-.02,Q[-1][1]+z) for x,z in disque(rond_,12)]; F.append(tuple(range(i,i+12)))
        if not V: break
        me=bpy.data.meshes.new('generation'); me.from_pydata(V,[],F); o=bpy.data.objects.new(f'generation{g}',me); S.collection.objects.link(o); o.location=(SC.ox,.44,0)
        m=bpy.data.materials.new(f'generation{g}'); m.use_nodes=True; n_=m.node_tree.nodes['Principled BSDF']; n_.inputs['Roughness'].default_value=.9; c=n_.inputs['Base Color']; me.materials.append(m)
        for q,h in((0,'5f4426'),)+(((pale,'5f4426'),(pale+1.5,'d2c094')) if pale is not None else ()): c.default_value=lin(h); c.keyframe_insert('default_value',frame=f(q))
        q=t+.05+.2*g; key(o,'scale',0,(0,0,0)); key(o,'scale',q-.08,(0,0,0)); key(o,'scale',q,(.94,1,.94)); key(o,'scale',q+.25,(1,1,1))
    P={n[0]:n for n in N}
    for ch,col,t0,t1,nom in lignes:
        Q=[]; n=len(ch)-1
        for i in range(n,0,-1): q=branche(P[tuple(ch[:i+1])])[::-1]; Q+=q if not Q else q[1:]
        trait(Q,col,t0,t1,.085,.3)
        for i in range(n,0,-1): x,z=branche(P[tuple(ch[:i+1])])[-1]; pop(C('noeud',disque(.2,14),x,z,.2,col),t0+(t1-t0)*(n-i)/n)
        if nom: x,z=branche(P[tuple(ch)])[-1]; etiq(nom,x,z+.45,t0-.1,col,.6,-.05)
    return {c_:branche(n)[-1] for c_,n in P.items()}
