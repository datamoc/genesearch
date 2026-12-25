"""Décors : paysages, maisons, église, sacristie, mairie."""
from .socle import *
def _au_plan(avant):
    "décale vers le plan en cours les pièces créées depuis « avant »"
    for o in set(S.objects)-avant: o.location.x+=SC.ox
def fond(col,y=6,em=.35,w=30,h=16): return C('fond',[(-w/2,-4),(w/2,-4),(w/2,h),(-w/2,h)],0,0,y,col,False,em)
def sol(col,col2=None,z=0,y=2.5):
    C('sol',[(-15,-3),(15,-3),(15,z+.03),(-15,z+.03)],0,0,y,col,False)
    if col2: C('sol2',[(-15,-3),(15,-3),(15,-.02),(8,.0),(0,-.03),(-8,0),(-15,-.02)],0,0,-.7,col2,False)
def collines(L):
    for P,y,col in L: C('colline',[(-16,-1),(16,-1)]+P[::-1],0,0,y,col)
def maison(x,y,w=1.9,h=1.35,mur='e6d3ad',toit='8c4a34',lum=None,k=1,porte=True):
    q=lambda P:[(a*k,b*k) for a,b in P]
    C('mur',q(rec(w,h)),x,0,y,mur,False); C('toit',q([(-w/2-.16,h-.05),(w/2+.16,h-.05),(w/2-.22,h+.75),(-w/2+.22,h+.75)]),x,0,y-.05,toit,False); C('chem',q([(w/2-.62,h+.55),(w/2-.4,h+.55),(w/2-.4,h+1.05),(w/2-.62,h+1.05)]),x,0,y+.03,'7a5a48',False)
    if porte: C('porte',q(rec(.36,.8)),x-.05*k,0,y-.06,'6a4329',False)
    R=[]
    for d in(-w*.32,w*.3):
        C('cadre',q([(d-.2,.55),(d+.2,.55),(d+.2,1.02),(d-.2,1.02)]),x,0,y-.05,'6a4b30',False); R.append(C('vitre',q([(d-.15,.6),(d+.15,.6),(d+.15,.97),(d-.15,.97)]),x,0,y-.08,'ffd27a' if lum else '9fb3b5',False,2.2 if lum else 0))
    return R
def arbre(x,y,k=1,col='6f8458',nu=False):
    C('tronc',[(-.06*k,0),(.06*k,0),(.04*k,1.1*k),(-.04*k,1.1*k)],x,0,y,'5b4129')
    if nu:
        for a in(-50,-25,5,32,55): r=math.radians(a); C('br',[(0,.0),(.03*k,.0),(math.sin(r)*.75*k,math.cos(r)*.8*k)],x,.85*k,y+.01,'5b4129',False)
    else: C('feuil',[(k*(.62+.09*(i%2))*math.cos(i*math.pi/6),k*(.7+.08*(i%2))*math.sin(i*math.pi/6)) for i in range(12)],x,1.55*k,y-.02,col)
def eglise_ext(x,y,k=1):
    q=lambda P:[(a*k,b*k) for a,b in P]
    C('nef',q(rec(2.4,1.5)),x+1.4*k,0,y,'dcc8a0',False); C('nt',q([(-1.35,1.45),(1.35,1.45),(1.1,2.25),(-1.3,2.25)]),x+1.4*k,0,y-.04,'6d5648',False)
    C('tour',q(rec(1.0,2.7)),x,0,y-.08,'e6d3ad',False); C('fl',q([(-.62,2.65),(.62,2.65),(0,4.3)]),x,0,y-.12,'5f5148',False); C('po',q([(-.22,0),(.22,0),(.22,.6),(0,.85),(-.22,.6)]),x,0,y-.14,'6a4329',False); C('ba',q([(-.13,1.8),(.13,1.8),(.13,2.2),(0,2.35),(-.13,2.2)]),x,0,y-.14,'4a3828',False)
    for d in(.8,1.5,2.2): C('v',q([(-.12,.5),(.12,.5),(.12,1.0),(0,1.15),(-.12,1.0)]),x+d*k,0,y-.06,'8fa3a6',False)
def neige(t0,t1,n=45):
    r=random.Random(5)
    for i in range(n):
        e=.018+.02*r.random(); o=C('flocon',[(e*math.cos(a*math.pi/3),e*math.sin(a*math.pi/3)) for a in range(6)],0,0,0,'ffffff',False,.6,.003); x=r.uniform(-4.5,4.5); y=r.uniform(-2.6,1.2); per=r.uniform(4,7); p=r.random()*per; t=t0-p
        while t<t1:
            key(o,'location',max(t,0),(SC.ox+x+.25*math.sin(i),y,3.9-4.2*max(0,(max(t,0)-t)/per))); key(o,'location',t+per-.034,(SC.ox+x,y,-.3)); t+=per
        for c in o.animation_data.action.layers[0].strips[0].channelbags[0].fcurves:
            for k in c.keyframe_points: k.interpolation='LINEAR'
def eglise_interieure(t1=20):
    avant=set(S.objects)
    cut('mur',[(-7,-.6),(7,-.6),(7,5),(-7,5)],1.8,paper('cdb287'),False,hole=[[(x-.42,1.7),(x+.42,1.7),(x+.42,2.75),(x+.28,3.05),(x,3.2),(x-.28,3.05),(x-.42,2.75)] for x in(-1.75,1.75)])
    cut('ciel',[(-4,1),(4,1),(4,4),(-4,4)],2.6,paper('fbe6b4',.45),False)
    for x in(-1.75,1.75):
        cut('meneau',[(x-.02,1.65),(x+.02,1.65),(x+.02,3.25),(x-.02,3.25)],1.77,paper('6a4b30'),False)
        cut('traverse',[(x-.44,2.3),(x+.44,2.3),(x+.44,2.34),(x-.44,2.34)],1.76,paper('6a4b30'),False)
    cut('soubassement',[(-7,-.6),(7,-.6),(7,.7),(-7,.7)],1.6,paper('a98a5e'),False)
    cut('niche',[(-.95,0),(.95,0),(.95,2.6),(.65,3.1),(0,3.35),(-.65,3.1),(-.95,2.6)],1.5,paper('9b7a52'),False)
    cut('niche2',[(-.8,0),(.8,0),(.8,2.55),(.55,2.97),(0,3.18),(-.55,2.97),(-.8,2.55)],1.45,paper('7c5c3d'),False)
    cut('croix',[(-.045,2.15),(.045,2.15),(.045,2.62),(.2,2.62),(.2,2.71),(.045,2.71),(.045,2.92),(-.045,2.92),(-.045,2.71),(-.2,2.71),(-.2,2.62),(-.045,2.62)],1.38,paper('d9b45f'),False)
    for x in(-3.0,3.0):
        cut('colonne',[(x-.2,0),(x+.2,0),(x+.17,3.2),(x-.17,3.2)],.9,paper('b8996a'),False); cut('base',[(x-.28,0),(x+.28,0),(x+.24,.2),(x-.24,.2)],.86,paper('a38458'),False)
    cut('voute',[(-7,5),(-7,3.1),(-3,3.15),(-2.3,3.5),(-1,3.8),(0,3.85),(1,3.8),(2.3,3.5),(3,3.15),(7,3.1),(7,5)],.8,paper('8f7048'),False)
    cut('autel',[(-.75,0),(.75,0),(.75,.92),(-.75,.92)],1.1,paper('efe4c8'),False); cut('nappe',[(-.82,.86),(-.6,.76),(-.4,.86),(-.2,.76),(0,.86),(.2,.76),(.4,.86),(.6,.76),(.82,.86),(.82,.98),(-.82,.98)],1.05,paper('f8f0dc'))
    for x in(-.62,.62):
        cut('cierge',[(x-.03,.98),(x+.03,.98),(x+.03,1.42),(x-.03,1.42)],1.02,paper('f3e8cc'),False)
        fl=cut('flamme',[(0,0),(.025,.04),(.014,.09),(0,.13),(-.015,.085),(-.025,.04)],1.0,paper('ffc45a',4)); fl.location=(x,0,1.43)
        for i in range(int(t1*10)): key(fl,'scale',i*.1,(random.uniform(.92,1.08),1,random.uniform(.88,1.12)))
    cut('sol',[(-7,-1),(7,-1),(7,.03),(-7,.03)],.75,paper('8a6a48'),False); cut('sol2',[(-7,-1.2),(7,-1.2),(7,-.02),(-7,-.0)],-.6,paper('5b4129'),False)
    _au_plan(avant)
def sacristie(t0=0,t1=20):
    avant=set(S.objects)
    cut('mur',[(-5,-.6),(5,-.6),(5,4),(-5,4)],1.6,paper('c9a877'),False,hole=[[(-.55,1.55),(.55,1.55),(.55,2.5),(.38,2.78),(0,2.92),(-.38,2.78),(-.55,2.5)]])
    cut('ciel',[(-2,1),(2,1),(2,3.4),(-2,3.4)],2.3,paper('fbe6b4',.45),False)
    cut('colline',[(-2,1),(2,1),(2,1.95),(1,2.0),(.3,1.85),(-.4,2.02),(-1,1.9),(-2,1.8)],2.0,paper('8fa07a',.35))
    cut('clocher',[(.12,1.7),(.36,1.7),(.36,2.15),(.24,2.45),(.12,2.15)],1.95,paper('6f7f72',.25),False)
    for x in(0,): cut('meneau',[(x-.025,1.5),(x+.025,1.5),(x+.025,2.95),(x-.025,2.95)],1.56,paper('5a3d26'),False)
    cut('traverse',[(-.6,2.15),(.6,2.15),(.6,2.2),(-.6,2.2)],1.55,paper('5a3d26'),False)
    cut('soubassement',[(-5,-.6),(5,-.6),(5,.62),(-5,.62)],1.3,paper('8a6440'),False)
    cut('poutre',[(-5,3.05),(5,2.98),(5,3.35),(-5,3.4)],1.1,paper('4a3020'),False)
    cut('sol',[(-5,-.8),(5,-.8),(5,.03),(-5,.03)],.75,paper('6b4a30'),False)
    cut('sol2',[(-5,-1),(5,-1),(5,-.02),(-5,-.0)],-.6,paper('3f2a1c'),False)
    cut('armoire',[(-2.75,0),(-1.75,0),(-1.75,1.95),(-2.25,2.12),(-2.75,1.95)],1.0,paper('5f4029'),False)
    for z in(.25,1.1): cut('panneau',[(-2.62,z),(-1.88,z),(-1.88,z+.7),(-2.62,z+.7)],.95,paper('75502f'),False)
    cut('croix',[(1.76,1.75),(1.84,1.75),(1.84,2.15),(1.98,2.15),(1.98,2.23),(1.84,2.23),(1.84,2.42),(1.76,2.42),(1.76,2.23),(1.62,2.23),(1.62,2.15),(1.76,2.15)],1.45,paper('4a3020'),False)
    cut('table',[(-.52,.9),(.6,.9),(.6,.97),(-.52,.97)],-.02,paper('6e4527'),False)
    for x in(-.44,.44): cut('pied',[(x-.04,0),(x+.04,0),(x+.055,.45),(x+.04,.9),(x-.04,.9),(x-.055,.45)],.02,paper('57361f'))
    cut('registre',[(-.33,.97),(.0,.985),(.33,.97),(.34,1.0),(.17,1.05),(.0,1.0),(-.17,1.05),(-.34,1.0)],-.0,paper('f3e6c6'))
    cut('bougie',[(.45,.97),(.5,.97),(.5,1.2),(.45,1.2)],.05,paper('efe2c4'),False)
    fl=cut('flamme',[(0,0),(.022,.035),(.012,.08),(0,.115),(-.013,.075),(-.022,.035)],.04,paper('ffc45a',4),at=(.475,1.205))
    for i in range(int((t1-t0)*10)+10): key(fl,'scale',t0+i*.1,(1,1,random.uniform(.985,1.015)))
    _au_plan(avant)
def mairie(mur='c9c2a4',bureau=True,plume='oie'):
    fond('dfe9e4',2.6,.5); C('mur',[(-7,-.6),(7,-.6),(7,5),(1.95,5),(1.95,1.35),(.75,1.35),(.75,2.75),(1.95,2.75),(1.95,5),(-7,5)],0,0,1.6,mur,False)
    C('menH',[(.72,2.02),(1.98,2.02),(1.98,2.08),(.72,2.08)],0,0,1.55,'f1ead8',False); C('menV',[(1.32,1.33),(1.38,1.33),(1.38,2.78),(1.32,2.78)],0,0,1.56,'f1ead8',False)
    C('souba',[(-7,-.6),(7,-.6),(7,.85),(-7,.85)],0,0,1.4,'8d8a6c',False); C('corn',[(-7,3.15),(7,3.15),(7,3.4),(-7,3.4)],0,0,1.2,'efe6cc',False)
    for x in(-2.3,): 
        C('armoire',rec(1.3,2.3),x,0,1.1,'6f4c30',False)
        for z in(.2,.75,1.3,1.8):
            for k in range(7): C('reg',rec(.12,.36+.05*((k*3)%3)),x-.48+k*.16,z,1.05,('a5503c','c2a15e','5d7058','8a6a48')[(k+int(z*4))%4],False)
    C('cadre',rec(.62,.8),-.35,1.85,1.35,'c9a24a',False); C('tab',rec(.5,.68),-.35,1.91,1.32,'5b6b70',False); C('bust',[(-.14,0),(.14,0),(.1,.2),(.06,.28),(.09,.42),(0,.52),(-.09,.42),(-.06,.28),(-.1,.2)],-.35,1.93,1.3,'e8dcc4')
    C('sol',[(-7,-.8),(7,-.8),(7,.03),(-7,.03)],0,0,.8,'8a6a48',False); C('sol2',[(-7,-1.2),(7,-1.2),(7,-.02),(-7,0)],0,0,-.7,'59402a',False)
    if bureau: table(0,.12,plume=plume)
def table(x,y,w=1.5,plume=None):
    C('plateau',[(-w/2,.86),(w/2,.86),(w/2,.93),(-w/2,.93)],x,0,y,'74492a',False); C('face',[(-w/2+.08,0),(w/2-.08,0),(w/2-.08,.87),(-w/2+.08,.87)],x,0,y+.04,'5d3a22',False)
    C('livre',[(-.33,0),(0,.015),(.33,0),(.34,.03),(.17,.08),(0,.03),(-.17,.08),(-.34,.03)],x,.93,y-.02,'f3e6c6'); C('encrier',rec(.09,.1),x+.5,.93,y-.02,'2c2a30',False)
    if plume=='oie': C('plume',[(0,0),(.03,.05),(.1,.22),(.16,.42),(.12,.45),(.04,.3)],x+.51,1.0,y+.0,'fbf6e6')
    if plume=='metal': C('porteplume',[(0,0),(.015,0),(.12,.3),(.1,.31)],x+.5,1.0,y+.0,'7a3b2a',False)
