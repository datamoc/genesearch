# blender -b scene.blend -P outils/controle_pieds.py   (à lancer avant le rendu)
# Mesure la position réelle des semelles, une image sur deux. Un pied au moins doit rester fixe : deux images de suite
# sans appui fixe sont une glissade, une seule est un changement de pied.
import bpy
S=bpy.context.scene; FIXE=.012; total=mauvais=0
signe=lambda v:1 if v>0 else -1
def releve(o,i):
    S.frame_set(i); m=o.matrix_world
    return m.translation.x,[(m@o.pose.bones['jambe_'+c].tail).x for c in('av','ar')]
for o in bpy.data.objects:
    if o.type!='ARMATURE' or not o.get('marches'): continue
    M=list(o['marches'])
    for a,b in zip(M[::2],M[1::2]):
        R=[releve(o,i) for i in range(int(a*30)+1,int(b*30),2)]; suite=list(zip(R,R[1:]))
        avance=signe(R[-1][0]-R[0][0])==signe(o.scale.x)
        ecarts=[min(abs(q-p) for p,q in zip(avant[1],apres[1])) for avant,apres in suite]
        glisse=any(u>FIXE and v>FIXE for u,v in zip(ecarts,ecarts[1:])); mediane=sorted(ecarts)[len(ecarts)//2]
        ok=avance and not glisse and mediane<.003; total+=1; mauvais+=not ok
        print('PIED',o.name,f'{a:.1f}-{b:.1f}s','avance' if avance else 'RECULE',f'pied fixe à {mediane:.4f} près','OK' if ok else 'A REVOIR')
print('BILAN marches',total,'a revoir',mauvais)
