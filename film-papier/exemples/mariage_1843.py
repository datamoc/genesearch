"""Exemple : un mariage à la mairie en 1843.
    blender -b -P exemples/mariage_1843.py                                              fabrique mariage_1843.blend
    blender -b mariage_1843.blend -P outils/rendu.py -- t images 50 1 30 90             rend les images 30 et 90"""
import sys,os
sys.path.insert(0,os.path.dirname(os.path.dirname(os.path.abspath(__file__)))); from papier import *
plan(0,[(0,(0,-7.5,1.6)),(5,(0,-6,1.5))]); mairie(); maire(0,.42,0,5)
marie=personnage('Marié','h1843',-1.6); mariee=personnage('Mariée','f1843/b9707a/85505a/b9707a',-1.0,-.1)
temoin=personnage('Témoin','b1843',1.6,0,flip=True,chap=False)
for p in(marie,mariee,temoin): vit(p,0,5)
bras(marie,[(0,10,20),(2,10,20),(3,46,34)]); drapeau('france',2.0,0,.9,.7,2.3,anime=(0,5)); etiq('20 février 1843',1.7,2.9,.5)
enregistrer('mariage_1843.blend',5)
