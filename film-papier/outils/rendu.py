# blender -b scene.blend -P outils/rendu.py -- t|f sortie pourcentage pas début fin   (t : images choisies ; f : suite)
# Reprend où il s'est arrêté. MAXI=160 (variable d'environnement) rend par petits lots et libère la mémoire entre deux.
import bpy,sys,os,time
S=bpy.context.scene; a=sys.argv[sys.argv.index('--')+1:]; mode,out,pct,pas=a[0],os.path.abspath(a[1]),int(a[2]),int(a[3]); os.makedirs(out,exist_ok=True)
S.render.resolution_percentage=pct
if pct==67: S.render.resolution_percentage=100; S.render.resolution_x,S.render.resolution_y=1280,720
if pct<100: S.eevee.taa_render_samples=8
P=list(S['plans']); fr=[int(x) for x in a[4:]] if mode=='t' else [i for i in range(int(a[4]),int(a[5])+1,pas)]
def plan(i): return max(k for k,p in enumerate(P) if p<=i)
fr=[i for i in fr if not os.path.exists(f'{out}/{i:05d}.jpg')]; cur=None; q=time.time(); fr=fr[:int(os.environ.get('MAXI','100000'))]
for i in fr:
    k=plan(i)
    if k!=cur:
        cur=k
        for c in S.collection.children: S.collection.children.unlink(c)
        G=bpy.data.collections.new('visible')
        S.collection.children.link(G)
        for o in list(bpy.data.objects):
            v=o.get('plan',-1) in(-1,k) or o.type=='CAMERA'
            for c in list(o.users_collection): c.objects.unlink(o)
            o.hide_viewport=False
            if v: G.objects.link(o)
            o.use_fake_user=True
    S.frame_set(i); S.render.filepath=f'{out}/{i:05d}.jpg'; bpy.ops.render.render(write_still=True)
print('RENDU',len(fr),round((time.time()-q)/max(1,len(fr)),2),'s/image')
