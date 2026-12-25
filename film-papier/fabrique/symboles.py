"""Drapeaux datés et signes religieux."""
from .costumes import *
def ensemble(nm,x,y,z):
    e=bpy.data.objects.new(nm,None); S.collection.objects.link(e); e.location=(SC.ox+x,y,z); return e
def mis(e,P,y,col,sm=False): q=cut(e.name+'_p',P,y,paper(col),sm,.004); q.parent=e; return q
def alerion(e,cx,cz,s,y,col='f4ecda'): mis(e,[(cx+a*s,cz+b*s) for a,b in((0,.5),(.12,.38),(.1,.2),(.5,.42),(.46,.0),(.2,-.12),(.16,-.42),(0,-.55),(-.16,-.42),(-.2,-.12),(-.46,0),(-.5,.42),(-.1,.2),(-.12,.38))],y,col)
def lys(e,cx,cz,s,y,col=LAITON):
    for P in([(0,.5),(.13,.2),(.08,-.1),(-.08,-.1),(-.13,.2)],[(.08,-.08),(.2,.22),(.38,.24),(.42,.05),(.3,.1),(.16,-.12)],[(-.08,-.08),(-.16,-.12),(-.3,.1),(-.42,.05),(-.38,.24),(-.2,.22)],[(-.22,-.1),(.22,-.1),(.22,-.18),(-.22,-.18)],[(0,-.18),(.1,-.18),(.0,-.48),(-.1,-.18)]): mis(e,[(cx+a*s,cz+b*s) for a,b in P],y,col)
DRAPEAUX={'france':'France','royal':'France royale, avant 1790','lorraine':'Duché de Lorraine','empire':'Empire allemand, 1871-1918','occitan':'Croix occitane','europe':'Union européenne'}
def drapeau(k,x,z,y=.3,l=1.05,hampe=1.9,t=None,t1=None,anime=(0,0)):
    "x,z : pied de la hampe ; t : le drapeau se hisse à cet instant"
    H_=l*.64; e=ensemble('drapeau_'+k,x,y,z); m=mis(e,rec(.05,hampe+.1),.02,'5b4129'); m.name='hampe'; m=mis(e,rond(0,hampe+.13,.05),.02,LAITON,True); m.name='pomme'; f_=ensemble('toile_'+k,0,0,0); f_.location=(.03,0,hampe-H_); f_.parent=e; f_.name='toile'
    onde=lambda u:.035*math.sin(u/l*5.5)*(u/l)
    def bande(u0,u1,v0,v1,col,yy=0): n=8; U=[u0+(u1-u0)*i/n for i in range(n+1)]; mis(f_,[(u,v0*H_+onde(u)) for u in U]+[(u,v1*H_+onde(u)) for u in U[::-1]],yy,col)
    if k=='france': [bande(l*i/3,l*(i+1)/3,0,1,c) for i,c in enumerate(('2f4f8f','f4ecda','b5382e'))]
    if k=='empire': [bande(0,l,i/3,(i+1)/3,c) for i,c in enumerate(('b5382e','f4ecda','26242a'))]
    if k=='royal': bande(0,l,0,1,'f7f1e0'); [lys(f_,a*l,b*H_+onde(a*l),.2,-.01) for a,b in((.3,.72),(.7,.72),(.5,.3))]
    if k=='lorraine': bande(0,l,0,1,'e8b92f'); mis(f_,[(0,.8*H_),(0,H_),(.2*l,H_+onde(.2*l)),(l,.2*H_+onde(l)),(l,onde(l)),(.8*l,onde(.8*l))],-.008,'b5382e'); [alerion(f_,a*l,(1-a)*H_+onde(a*l),.2,-.016) for a in(.22,.5,.78)]
    if k=='occitan':
        bande(0,l,0,1,'b5382e'); cx,cz=l/2,H_/2
        for a in range(4): r=a*math.pi/2; R=lambda P:[(cx+(u*math.cos(r)-v*math.sin(r))*H_,cz+(u*math.sin(r)+v*math.cos(r))*H_) for u,v in P]; mis(f_,R([(.0,.04),(.2,.06),(.3,.15),(.38,.0),(.3,-.15),(.2,-.06),(0,-.04)]),-.008,'e8b92f'); [mis(f_,[(px+cx+(u*math.cos(r)-v*math.sin(r))*H_,pz+cz+(u*math.sin(r)+v*math.cos(r))*H_) for px,pz in rond(0,0,.014,6)],-.01,'e8b92f') for u,v in((.41,0),(.31,.19),(.31,-.19))]
    if k=='europe':
        bande(0,l,0,1,'2f4f8f')
        for i in range(12): a=i*math.pi/6; mis(f_,[(l/2+.33*H_*math.sin(a)+(.055 if j%2==0 else .022)*H_*math.sin(j*math.pi/5),H_/2+.33*H_*math.cos(a)+(.055 if j%2==0 else .022)*H_*math.cos(j*math.pi/5)) for j in range(10)],-.008,'e8b92f')
    if t is not None: key(f_,'location',0,(.03,0,.1)); key(f_,'location',t,(.03,0,.1)); key(f_,'location',t+1.2,(.03,0,hampe-H_)); key(f_,'scale',0,(.0,1,.0)); key(f_,'scale',max(.01,t-.05),(.0,1,.0)); key(f_,'scale',t+.1,(1,1,1))
    if t1 is not None: key(f_,'location',t1-.8,(.03,0,hampe-H_)); key(f_,'location',t1,(.03,0,.1)); key(f_,'scale',t1-.02,(1,1,1)); key(f_,'scale',t1+.02,(0,1,0))
    a,b=anime; s=a
    while s<b: f_.rotation_euler.y=math.radians(2.2*math.sin(s*1.7)); f_.keyframe_insert('rotation_euler',index=1,frame=f(s)); s+=.4
    return e
# ---------- signes religieux ----------
def signe(k,x,z,y=0,s=1):
    e=ensemble('signe_'+k,x,y,z); q=lambda P,yy,c,sm=False:mis(e,[(a*s,b*s) for a,b in P],yy,c,sm)
    croix=lambda L,H_,w,b:[(-w,0),(w,0),(w,b-w),(L,b-w),(L,b+w),(w,b+w),(w,H_),(-w,H_),(-w,b+w),(-L,b+w),(-L,b-w),(-w,b-w)]
    if k=='croix': q(croix(.24,1.0,.05,.72),0,'8b6a45')
    if k=='crucifix': q(croix(.24,.9,.04,.62),0,'5a3d26'); q([(-.2,.68),(-.05,.62),(-.035,.42),(-.02,.2),(.02,.2),(.035,.42),(.05,.62),(.2,.68),(.2,.655),(.03,.55),(-.03,.55),(-.2,.655)],-.012,'e9dcc0'); q(rond(0,.66,.04),-.014,'e9dcc0'); q([(-.04,.46),(.045,.46),(.04,.38),(-.04,.38)],-.016,'f7f2e4'); q([(-.05,.78),(.05,.78),(.05,.82),(-.05,.82)],-.012,'f1e8d2')
    if k=='calvaire': q([(-.42,0),(.42,0),(.42,.14),(-.42,.14)],0,'a59f90'); q([(-.28,.14),(.28,.14),(.24,.45),(-.24,.45)],0,'b5af9f'); q([(a,b+.45) for a,b in croix(.24,1.15,.055,.82)],0,'a59f90'); q(rond(0,1.27,.1,10),-.012,'c2bcab')
    if k=='benitier': q([(-.06,0),(.06,0),(.05,.55),(-.05,.55)],0,'a59f90'); q([(-.26,.55),(.26,.55),(.3,.74),(-.3,.74)],-.01,'b5af9f'); q([(-.26,.74),(.26,.74),(.22,.7),(-.22,.7)],-.016,'8fb0c4'); q([(.05,.72),(.08,.72),(.27,1.02),(.24,1.03)],-.02,'5a3d26'); q(rond(.27,1.05,.045),-.022,LAITON)
    if k=='chapelet':
        for i in range(24): a=i*math.pi/12; q(rond(.26*math.sin(a),.62+.32*math.cos(a),.024 if i%6 else .034,6),0,'6b3a2a' if i%6 else LAITON)
        for i in range(3): q(rond(0,.25-.055*i,.02,6),0,'6b3a2a')
        q([(a*.32,b*.24-.14) for a,b in croix(.24,1.0,.07,.7)],0,LAITON)
    if k=='calice': q([(-.17,0),(.17,0),(.04,.07),(.03,.3),(.05,.34),(-.05,.34),(-.03,.3),(-.04,.07)],0,LAITON); q([(-.15,.62),(.15,.62),(.12,.42),(.0,.33),(-.12,.42)],-.01,'d9b45a',True); q(rond(0,.72,.1,14),.01,'f7f2e4')
    if k=='ostensoir':
        for i in range(12): a=i*math.pi/6; q([(.13*math.sin(a-.13),.78+.13*math.cos(a-.13)),(.32*math.sin(a),.78+.32*math.cos(a)),(.13*math.sin(a+.13),.78+.13*math.cos(a+.13))],0,LAITON)
        q(rond(0,.78,.15,14),-.01,'d9b45a'); q(rond(0,.78,.09,14),-.016,'f7f2e4'); q([(-.16,0),(.16,0),(.035,.08),(.03,.5),(-.03,.5),(-.035,.08)],.01,LAITON)
    if k=='missel': q([(-.25,0),(.25,0),(.25,.62),(-.25,.62)],0,'4a2a24'); q([(.25,.02),(.28,.03),(.28,.6),(.25,.6)],.004,'f1e8d2'); q([(a*.55,b*.36+.13) for a,b in croix(.24,1.0,.05,.7)],-.012,LAITON); q([(.17,.33),(.27,.33),(.27,.28),(.17,.28)],-.014,LAITON)
    if k=='cierge': q([(-.16,0),(.16,0),(.05,.07),(.05,.3),(.12,.33),(-.12,.33),(-.05,.3),(-.05,.07)],0,LAITON); q([(-.045,.33),(.045,.33),(.045,.85),(-.045,.85)],-.006,'f3e8cc'); q([(0,.85),(.04,.91),(.02,.98),(0,1.05),(-.02,.98),(-.04,.91)],-.01,'ffc45a',True)
    if k=='cloche': q([(-.32,0),(.32,0),(.24,.14),(.19,.45),(.1,.58),(-.1,.58),(-.19,.45),(-.24,.14)],0,'a5813a',True); q(rond(0,-.03,.06),.006,'6b5326'); q([(-.3,.58),(.3,.58),(.3,.66),(-.3,.66)],0,'5a3d26'); q([(-.23,.17),(.23,.17),(.22,.21),(-.22,.21)],-.01,'7a5f2a')
    if k=='vierge': q([(-.14,0),(.14,0),(.2,.45),(.14,.78),(.08,.98),(-.08,.98),(-.14,.78),(-.2,.45)],0,'4f6f9a',True); q([(-.06,.03),(.06,.03),(.08,.5),(.05,.78),(-.05,.78),(-.08,.5)],-.01,'f4ecda',True); q(rond(0,.88,.06,10),-.012,'e6bb95'); q([(-.09,.6),(0,.72),(.09,.6),(.05,.56),(0,.62),(-.05,.56)],-.016,'e6bb95')
    return e
SIGNES={'croix':'Croix de bois','crucifix':'Crucifix','calvaire':'Calvaire de chemin','benitier':'Bénitier et goupillon','chapelet':'Chapelet','calice':'Calice et hostie','ostensoir':'Ostensoir','missel':'Missel','cierge':'Cierge','cloche':'Cloche','vierge':'Vierge en bois peint'}
