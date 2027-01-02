"""Exemple : atelier, rue avec fiacre et passants, maison de pierre, bal, arbre en éventail. Tout est fictif.
    blender -b -P exemples/rue_et_ateliers.py
    blender -b rue_et_ateliers.blend -P outils/controle_pieds.py                        vérifie les pas
    blender -b rue_et_ateliers.blend -P outils/rendu.py -- t images 50 1 60 200 380 500 690"""
import sys,os
sys.path.insert(0,os.path.dirname(os.path.dirname(os.path.abspath(__file__)))); from papier import *
plan(0,[(0,(-.3,-6.4,1.5)),(4,(.2,-5.6,1.4))]); atelier(); roue(-2.3,.72,.7,.9); etabli(.1,.05,1.5); roue(.55,1.5,.55,-.12,10,(0,4,.6))
a=personnage('artisan','h1769/6b5a3a/4b3f28/4e4436',-.55,-.05); scier(a,0,4,1.0,(48,30),(74,6))
plan(4,[(4,(-.5,-8.2,1.9)),(10,(.6,-7.4,1.8))]); rue('Hôtel'); fiacre(4,10,-3.4,2.6,.5)
for nm,cle,x0,x1,y,jupe in(('passant','h1874',-2.6,2.2,-.3,False),('dame','d1874',3.2,-1.2,-.6,True)): p=personnage(nm,cle,x0,y,flip=x1<x0); vit(p,4,10); marche(p,4.2,9.8,x0,x1,jupe)
plan(10,[(10,(0,-8,1.9)),(15,(0,-7,1.75))]); fond('dcebe6'); sol('9aa565','7f8d50'); arbre(-3.7,2.4,1.2); maison_pierre(0,1.3,10,linteau='A  M')
plan(15,[(15,(0,-6.4,1.5)),(19,(0,-5.6,1.45))]); interieur('6b3f3a','4a2a28','7a5a38',.8); m=personnage('musicien','h1930',-.3,-.1,chap='casquette'); vit(m,15,19,-6,(38,68)); accordeon(m,-.3,15,19); confettis(15)
par={i:[2*i,2*i+1] for i in range(1,128)}   # numérotation de Sosa : 2n le père, 2n+1 la mère
plan(19,[(19,(0,-24,4)),(21,(0,-32,5.2)),(25,(0,-31,5.1))],50); C('feuille',[(-40,-22),(40,-22),(40,30),(-40,30)],0,0,.5,'e9dab4',False)
eventail(par,1,[((1,2,4,9,18),R_,21.5,23,'18'),((1,3,7,14,29),B_,22.5,24,'29')],19,7,21.5)
enregistrer('rue_et_ateliers.blend',25)
