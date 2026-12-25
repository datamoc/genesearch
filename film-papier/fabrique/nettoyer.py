"""Efface de bibliotheque/*.blend le nom d'utilisateur que Blender y inscrit dans les chemins. À lancer avant de partager.
    blender -b -P fabrique/nettoyer.py"""
import bpy,glob,gzip,os,re,tempfile
R=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); nom=os.path.basename(os.path.expanduser('~')).encode(); t=os.path.join(tempfile.mkdtemp(),'x.blend')
for f in sorted(glob.glob(os.path.join(R,'bibliotheque','*.blend'))):
    bpy.ops.wm.open_mainfile(filepath=f); n=len([c for c in bpy.data.collections if c.asset_data]); bpy.ops.wm.save_as_mainfile(filepath=t,compress=False,copy=True)
    d=open(t,'rb').read(); d,k=re.subn(re.escape(nom),b'x'*len(nom),d,flags=re.I)   # même longueur : la structure du fichier ne bouge pas
    with gzip.GzipFile(f+'.tmp','wb',mtime=0) as g: g.write(d)
    os.replace(f+'.tmp',f); bpy.ops.wm.open_mainfile(filepath=f); m=[c for c in bpy.data.collections if c.asset_data]; assert len(m)==n and all(c.preview.image_size[0] for c in m)
    print('NETTOYÉ',os.path.basename(f),n,'éléments,',k,'noms effacés,',round(os.path.getsize(f)/1e6,1),'Mo')
os.remove(t)
