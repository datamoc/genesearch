"""Fabrique bibliotheque/*.blend. À lancer une seule fois : ensuite, on retouche les éléments dans Blender.
    blender -b -P fabrique/fabriquer.py -- costumes|symboles|objets|decors [--ecraser]"""
import sys,os
R=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); sys.dont_write_bytecode=True; sys.path.insert(0,R)
from fabrique.objets import *
from papier.decors import *
from papier.de_face import *
import uuid,tempfile
A_=sys.argv[sys.argv.index('--')+1:]; quoi=A_[0]; sortie=os.path.join(R,'bibliotheque',quoi+'.blend')
if os.path.exists(sortie) and '--ecraser' not in A_: sys.exit(f'{sortie} existe déjà et peut contenir vos retouches. Ajoutez --ecraser pour le refaire.')
cat=lambda n:str(uuid.uuid5(uuid.NAMESPACE_URL,'film-papier/'+n))
CATS=['Costumes/1769-1799','Costumes/1800-1849','Costumes/1850-1899','Costumes/1900-1949','Costumes/1950-2002','Costumes/Militaires','Costumes/Coiffures','Costumes/Plumes en main','Drapeaux','Signes religieux','Objets','Decors','Personnages de face']
open(os.path.join(R,'bibliotheque','blender_assets.cats.txt'),'w',encoding='utf-8',newline='\n').write('VERSION 1\n\n'+''.join(f'{cat(c)}:{c}:{c.replace("/","-")}\n' for c in CATS))
L=[]; pas=1.6 if quoi!='decors' else 16; tmp=tempfile.mkdtemp()
def ajoute(cle,titre,c,faire,cadre,**props):
    "faire(x) construit l'élément à l'abscisse x ; cadre=(centre z, hauteur, décalage x) de la vignette"
    n=len(L); col=12 if quoi!='decors' else 4; x,z=n%col*pas,-(n//col)*(3.2 if quoi!='decors' else 8); avant=set(S.objects); faire(x)
    k=bpy.data.collections.new(cle); S.collection.children.link(k)
    for o in set(S.objects)-avant:
        S.collection.objects.unlink(o); k.objects.link(o); o.animation_data_clear()
        if not o.parent: o.location.z+=z
        if o.type=='EMPTY': o.empty_display_size=.1
    k.instance_offset=(x,0,z); k.asset_mark(); k.asset_data.description=titre; k.asset_data.catalog_id=cat(c); k.asset_data.author='film-papier'; k.asset_data.license='MIT'
    for a,v in props.items(): k[a]=v
    L.append((k,x+cadre[2],z+cadre[0],cadre[1]))
hexas=lambda avant:sorted({m.name[7:] for o in set(S.objects)-avant for m in o.data.materials if m} if True else ())
if quoi=='costumes':
    for c,v in COSTUMES.items():
        an=int(re.search(r'\d{4}',v['titre']).group()); g='Militaires' if c[0] in 'FA' else '1769-1799' if an<1800 else '1800-1849' if an<1850 else '1850-1899' if an<1900 else '1900-1949' if an<1950 else '1950-2002'
        ajoute(c,v['titre'],'Costumes/'+g,lambda x:figure(c,c,x),(.98,2.25,0),sexe=v['sx'],plume=v['plume'],jambes=int(v['sx']=='h' or v['bas']=='jean'),couleurs=list(v['c']))
    for t in('tricorne','haut','feutre','paille','casquette','beret','kepi','kepi_couvert','kepi_rail','mutze','pointe','adrian','stahl','casque','bonnet','coiffe','foulard','capote_f','voile'):
        avant=set(S.objects)
        def f_(x): o=squelette('support_'+t); o.location.x=x; coiffer(o,t)
        ajoute('coiffure_'+t,'Coiffure : '+t,'Costumes/Coiffures',f_,(1.7,.8,0)); L[-1][0]['couleurs']=sorted({o.data.materials[0].name[7:] for o in L[-1][0].objects if o.type=='MESH'})
    for t in('oie','metal'):
        def f_(x):
            o=squelette('support_'+t); o.location.x=x
            if t=='oie': _=[piece(o,'avbras_av',QUILL,-.16,'f4ecd8')]
            else: piece(o,'avbras_av',TIGE,-.16,'7a3b2a',False); piece(o,'avbras_av',[(.018,.795),(.036,.8),(.05,.735)],-.161,'8f9498',False)
        ajoute('ecrire_'+t,{'oie':"Plume d'oie tenue en main",'metal':'Porte-plume tenu en main'}[t],'Costumes/Plumes en main',f_,(.9,.6,0),couleurs=['f4ecd8'])
if quoi=='symboles':
    for k,t in DRAPEAUX.items(): ajoute('drapeau_'+k,t,'Drapeaux',lambda x:drapeau(k,x,0,0),(1.0,2.4,.5))
    for k,t in SIGNES.items(): ajoute('signe_'+k,t,'Signes religieux',lambda x:signe(k,x,0),(.55,1.6,0))
if quoi=='objets':
    for k,t in OBJETS.items(): ajoute(k,t,'Objets',lambda x:objet(k,x,0),(.42,1.5,0))
if quoi=='decors':
    def dans(fn):
        def g(x): SC.ox=x; fn(); SC.ox=0
        return g
    for k,t,fn,c in(('maison','Maison',lambda:maison(0,0),(1.1,3.2,0)),('maison_eclairee','Maison, fenêtres éclairées',lambda:maison(0,0,lum=True),(1.1,3.2,0)),('arbre','Arbre',lambda:arbre(0,0),(1.2,3,0)),('arbre_nu',"Arbre d'hiver",lambda:arbre(0,0,nu=True),(1.0,2.6,0)),('eglise_village','Église de village',lambda:eglise_ext(0,0),(2.1,5,.9)),('eglise_interieur',"Intérieur d'église",lambda:eglise_interieure(1),(1.6,4.6,0)),('sacristie','Sacristie',lambda:sacristie(0,1),(1.6,4.2,0)),('mairie_oie','Mairie, avant 1850',lambda:mairie(),(1.5,4.4,0)),('mairie_metal','Mairie, après 1850',lambda:mairie(plume='metal'),(1.5,4.4,0))): ajoute(k,t,'Decors',dans(fn),c)
    ajoute('pretre_mariage','Prêtre, étole dorée','Personnages de face',dans(lambda:pretre(0,0)),(.9,2.2,0)); ajoute('pretre_enterrement','Prêtre, étole noire','Personnages de face',dans(lambda:pretre(0,0,etole='26242a')),(.9,2.2,0)); ajoute('maire','Maire assis, écharpe tricolore','Personnages de face',dans(lambda:maire(0,0,0,1)),(1.3,1.4,0))
# vignettes
S.render.resolution_x=S.render.resolution_y=256; S.eevee.taa_render_samples=8; S.render.image_settings.file_format='PNG'; W.node_tree.nodes['Background'].inputs[0].default_value=(.80,.69,.5,1); W.node_tree.nodes['Background'].inputs[1].default_value=.8
cd=bpy.data.cameras.new('camera'); cam=bpy.data.objects.new('camera',cd); S.collection.objects.link(cam); cd.type='ORTHO'; cam.rotation_euler=(math.pi/2,0,0); S.camera=cam; vl=bpy.context.view_layer
for k,*_ in L: vl.layer_collection.children[k.name].exclude=True
for k,x,z,h in L:
    lc=vl.layer_collection.children[k.name]; lc.exclude=False; cam.location=(x,-8,z); cd.ortho_scale=h; S.render.filepath=p=os.path.join(tmp,k.name+'.png'); bpy.ops.render.render(write_still=True); lc.exclude=True
    with bpy.context.temp_override(id=k): bpy.ops.ed.lib_id_load_custom_preview(filepath=p)
for k,*_ in L: vl.layer_collection.children[k.name].exclude=False
S.render.filepath='//'; S.render.resolution_x,S.render.resolution_y=1920,1080; cam.location=(pas*5.5,-20,-2); cd.ortho_scale=pas*13
for c in(bpy.data.fonts,): 
    for i in list(c): c.remove(i)
bpy.data.orphans_purge(do_recursive=True); bpy.context.preferences.filepaths.save_version=0; bpy.ops.wm.save_as_mainfile(filepath=sortie,compress=True)
print('FABRIQUE',quoi,len(L))
