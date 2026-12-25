"""Personnages vus de face : prêtre, maire assis."""
from .socle import *
LAITON='c9a24a'
def pretre(x,y,t0=0,gestes=(),etole='b08a2e'):
    "gestes : (temps, angle, côté -1 ou 1). Étole noire 26242a aux enterrements, or b08a2e ou blanche f4ecda aux mariages."
    y-=.5; NO,BL,PE='2b2622','f4ecda','e0b48f'; q=lambda n,P,yy,c,sm=True:C(n,P,x,0,y+yy,c,sm)
    q('soutane',[(-.13,1.36),(.13,1.36),(.24,1.0),(.29,.5),(.33,.02),(-.33,.02),(-.29,.5),(-.24,1.0)],.55,NO)
    q('surplis',[(-.17,1.42),(.17,1.42),(.27,1.05),(.31,.62),(.15,.57),(0,.61),(-.15,.57),(-.31,.62),(-.27,1.05)],.52,BL)
    for s in(-1,1):
        q('etole',[(s*.05,1.42),(s*.12,1.42),(s*.12,.72),(s*.05,.72)],.49,etole,False); k=LAITON if etole=='f4ecda' else 'f4ecda'
        for P in([(-.008,.76),(.008,.76),(.008,.84),(-.008,.84)],[(-.024,.805),(.024,.805),(.024,.821),(-.024,.821)]): q('croix_etole',[(a+s*.085,b) for a,b in P],.472,k,False)
    q('cou',[(-.05,1.36),(.05,1.36),(.05,1.5),(-.05,1.5)],.51,PE); q('rabat',[(-.045,1.44),(.045,1.44),(.05,1.33),(-.05,1.33)],.485,'2b2622',False)
    q('tete',[(0,1.44),(.075,1.48),(.105,1.58),(.09,1.69),(0,1.74),(-.09,1.69),(-.105,1.58),(-.075,1.48)],.48,PE)
    q('cheveux',[(-.11,1.52),(-.125,1.65),(-.07,1.76),(0,1.78),(.07,1.76),(.125,1.65),(.11,1.52),(.085,1.63),(.04,1.69),(-.04,1.69),(-.085,1.63)],.46,'8c8074')
    for s in(-1,1): q('oeil',rond(s*.035,1.6,.009,6),.462,'2a1a10',False)
    for s in(-1,1):
        e=bpy.data.objects.new('epaule',None); S.collection.objects.link(e); e.location=(SC.ox+x+s*.17,y+.47,1.36)
        m=cut('main',[(-.035,-.5),(.035,-.5),(.045,-.6),(.02,-.68),(-.02,-.68),(-.045,-.6)],.01,paper(PE)); a=cut('manche',[(-.055,.03),(.055,.03),(.09,-.3),(.12,-.53),(-.12,-.53),(-.09,-.3)],-.01,paper(BL)); m.parent=a.parent=e
        for t,v in [(0,18)]+[(t,v) for t,v,c in gestes if c==s]: e.rotation_euler.y=-s*math.radians(v); e.keyframe_insert('rotation_euler',index=1,frame=f(t))
def maire(x,y,t0,t1,echarpe=True):
    C('buste',[(-.24,.85),(.24,.85),(.26,1.2),(.2,1.4),(0,1.45),(-.2,1.4),(-.26,1.2)],x,0,y,'2f2f36')
    C('plastron',[(-.05,1.44),(.05,1.44),(0,1.15)],x,0,y-.02,'f1ead8',False)
    if echarpe:
        for k,c in enumerate(('2f5d9b','f1ead8','b23a2e')): C('ech',[(-.22+.0,1.36-k*.045),(-.17,1.4-k*.045),(.24,1.0-k*.045),(.22,.95-k*.045)],x,0,y-.03,c,False)
    C('cou',rec(.1,.14),x,1.4,y-.01,'dba883',False); h=C('tete',[(0,-.02),(.08,.02),(.105,.13),(.09,.24),(0,.29),(-.09,.24),(-.105,.13),(-.08,.02)],x,1.47,y-.04,'dba883'); c=C('chv',[(-.11,.05),(-.125,.2),(-.07,.32),(0,.34),(.07,.32),(.125,.2),(.11,.05),(.085,.18),(.04,.24),(-.04,.24),(-.085,.18)],x,1.48,y-.06,'6b6259'); m=C('mous',[(-.06,0),(0,.03),(.06,0),(0,-.01)],x,1.54,y-.06,'6b6259')
    for s in(-1,1): C('oeil',rond(s*.035,.125,.009,6),x,1.47,y-.065,'2a1a10',False)
    if echarpe: C('glands',[(.2,.96),(.27,.99),(.29,.9),(.25,.87),(.2,.89)],x,0,y-.05,LAITON)
    t=t0
    while t<t1:
        for o in(h,c,m): key(o,'rotation_euler',t,(0,math.radians(3*math.sin(t*1.3)),0))
        t+=.5
