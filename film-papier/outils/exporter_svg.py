"""Exporte des dessins SVG à retoucher dans Inkscape, sans passer par Blender.
    blender -b scene.blend -P outils/exporter_svg.py -- svg        un dessin par plan
    blender -b -P outils/exporter_svg.py -- svg                    un dessin par élément de bibliotheque/
Crée svg/a_modifier (à retoucher) et svg/_origine (à ne pas toucher : sert à outils/comparer_svg.py).
Un fichier déjà présent dans a_modifier n'est jamais remplacé."""
import base64, glob, html, math, os, re, sys
import bpy

LARGEUR, HAUTEUR = 1920, 1080
PIXELS_PAR_UNITE = 400      # échelle des éléments de la bibliothèque
MARGE = 30
TAILLE_TEXTE = .75          # Blender compte la taille autrement que SVG : rapport approché
ENTETE = ("<svg xmlns='http://www.w3.org/2000/svg' xmlns:inkscape='http://www.inkscape.org/namespaces/inkscape' "
          "viewBox='{x:.0f} {y:.0f} {l:.0f} {h:.0f}' width='{l:.0f}' height='{h:.0f}'>\n<title>{titre}</title>\n")


def sans_numero(nom):
    return re.sub(r'\.\d{3}$', '', nom)


def attribut(texte):
    return html.escape(str(texte), quote=True)


def racine(objet):
    while objet.parent:
        objet = objet.parent
    return objet


def couleur(materiau):
    nom = sans_numero(materiau.name)
    if nom.startswith('papier_'):
        return '#' + nom[7:]
    noeud = next((n for n in materiau.node_tree.nodes if n.type == 'BSDF_PRINCIPLED'), None)
    if noeud is None:
        return '#808080'
    lineaire = noeud.inputs['Base Color'].default_value[:3]
    srgb = [12.92 * v if v < .0031308 else 1.055 * v ** (1 / 2.4) - .055 for v in lineaire]
    return '#' + ''.join(f'{round(255 * min(1, v)):02x}' for v in srgb)


def image_du_materiau(materiau):
    return next((n.image for n in materiau.node_tree.nodes if n.type == 'TEX_IMAGE' and n.image), None)


def pas_encore_trace(materiau):
    "une encre se dévoile par une valeur de 0 à 1"
    valeurs = [n for n in materiau.node_tree.nodes if n.type == 'VALUE']
    return bool(valeurs) and valeurs[0].outputs[0].default_value < .5


def bords(faces):
    "suit les arêtes qui n'appartiennent qu'à une face : ce sont les contours"
    aretes = {(a, b) for face in faces for a, b in zip(face, face[1:] + face[:1])}
    suivants = {}
    for a, b in aretes:
        if (b, a) not in aretes:
            suivants.setdefault(a, []).append(b)
    while suivants:
        depart = next(iter(suivants))
        contour = [depart]
        while contour[-1] in suivants:
            point = contour[-1]
            suivant = suivants[point].pop()
            if not suivants[point]:
                del suivants[point]
            if suivant == depart:
                break
            contour.append(suivant)
        if len(contour) > 2:
            yield contour


def contours(maillage, matrice):
    "contours de la face avant d'une feuille de papier, et sa profondeur"
    points = [matrice @ v.co for v in maillage.vertices]
    faces = []
    for face in maillage.polygons:
        a, b, c = (points[i] for i in face.vertices[:3])
        normale = (b - a).cross(c - a)
        if normale.length and abs(normale.y) / normale.length > .9:
            faces.append((sum(points[i].y for i in face.vertices) / len(face.vertices), face.vertices[:]))
    if not faces:
        return [], 0
    avant = min(y for y, _ in faces)
    visibles = [face for y, face in faces if y < avant + .006]
    return [[points[i] for i in contour] for contour in bords(visibles)], avant


def simplifie(points, ecart=.35):
    "retire les points qui s'écartent de moins de `ecart` pixel du tracé"
    def reduit(ligne):
        if len(ligne) < 3:
            return ligne
        (x0, y0), (x1, y1) = ligne[0], ligne[-1]
        longueur = math.hypot(x1 - x0, y1 - y0)

        def distance(p):
            if longueur < 1e-6:
                return math.hypot(p[0] - x0, p[1] - y0)
            return abs((x1 - x0) * (y0 - p[1]) - (x0 - p[0]) * (y1 - y0)) / longueur
        pire = max(range(len(ligne)), key=lambda i: distance(ligne[i]))
        if distance(ligne[pire]) < ecart:
            return [ligne[0], ligne[-1]]
        return reduit(ligne[:pire + 1])[:-1] + reduit(ligne[pire:])
    loin = max(range(len(points)), key=lambda i: math.dist(points[i], points[0]))
    if not loin:
        return points
    return reduit(points[:loin + 1])[:-1] + reduit(points[loin:] + points[:1])[:-1]


class Identifiants:
    "identifiants uniques et stables d'un dessin"
    def __init__(self):
        self.vus = {}

    def nouveau(self, nom):
        base = re.sub(r'[^a-zA-Z0-9]+', '-', sans_numero(nom)).strip('-') or 'piece'
        self.vus[base] = self.vus.get(base, 0) + 1
        return f'{base}-{self.vus[base]}'


def encode(image):
    if image.packed_file:
        donnees = image.packed_file.data
    else:
        with open(bpy.path.abspath(image.filepath), 'rb') as fichier:
            donnees = fichier.read()
    genre = 'png' if donnees[:4] == b'\x89PNG' else 'jpeg'
    return f'data:image/{genre};base64,' + base64.b64encode(donnees).decode()


def dessine(objet, graphe, projette, echelle):
    "renvoie (profondeur, balise avec {attributs} à remplir, points), ou None si rien n'est visible"
    materiau = objet.material_slots[0].material if objet.material_slots else None
    taille = objet.matrix_world.to_scale()
    if materiau is None or min(abs(taille.x), abs(taille.y if objet.type == 'FONT' else taille.z)) < .05:
        return None
    if objet.type == 'FONT':
        centre = objet.matrix_world.translation
        x, y = projette(centre)
        pixels = objet.data.size * abs(taille.x) * echelle(centre.y) * TAILLE_TEXTE
        balise = (f"<text x='{x}' y='{y}' font-size='{pixels:.1f}' text-anchor='middle' font-family='Georgia, serif' "
                  f"fill='{couleur(materiau)}' {{attributs}}>{html.escape(objet.data.body)}</text>")
        return centre.y, balise, [(x, y)]
    if pas_encore_trace(materiau):
        return None
    evalue = objet.evaluated_get(graphe)
    lignes, profondeur = contours(evalue.to_mesh(), evalue.matrix_world)
    evalue.to_mesh_clear()
    traces = [t for t in (simplifie([projette(p) for p in ligne]) for ligne in lignes) if len(t) > 2]
    if not traces:
        return None
    points = [p for trace in traces for p in trace]
    image = image_du_materiau(materiau)
    if image:
        xs, ys = zip(*points)
        balise = (f"<image x='{min(xs)}' y='{min(ys)}' width='{max(xs) - min(xs):.1f}' height='{max(ys) - min(ys):.1f}' "
                  f"preserveAspectRatio='none' href='{encode(image)}' {{attributs}}/>")
        return profondeur, balise, points
    chemin = ' '.join('M' + ' L'.join(f'{x:g},{y:g}' for x, y in t) + ' Z' for t in traces)
    return profondeur, f"<path d='{chemin}' fill='{couleur(materiau)}' fill-rule='evenodd' {{attributs}}/>", points


def pieces(objets, projette, echelle, cadre=None):
    "dessine les objets visibles, réunis par personnage ou par étiquette, du plus loin au plus près"
    graphe = bpy.context.evaluated_depsgraph_get()
    groupes, tous_les_points = {}, []
    for objet in objets:
        dessin = dessine(objet, graphe, projette, echelle) if objet.type in ('MESH', 'FONT') else None
        if dessin is None:
            continue
        profondeur, balise, points = dessin
        xs, ys = zip(*points)
        if cadre and (max(xs) < 0 or min(xs) > cadre[0] or max(ys) < 0 or min(ys) > cadre[1]):
            continue
        support = racine(objet)
        groupes.setdefault(support.name if support is not objet else None, []).append((profondeur, objet, balise))
        tous_les_points += points
    blocs = []
    for nom, contenu in groupes.items():
        if nom is None:
            blocs += [(piece[0], None, [piece]) for piece in contenu]
        else:
            contenu.sort(key=lambda piece: -piece[0])
            blocs.append((sum(piece[0] for piece in contenu) / len(contenu), nom, contenu))
    blocs.sort(key=lambda bloc: -bloc[0])
    identifiants, lignes = Identifiants(), []
    for _, nom, contenu in blocs:
        if nom:
            lignes.append(f"<g id='{identifiants.nouveau('groupe-' + nom)}' data-groupe='{attribut(nom)}' "
                          f"inkscape:label='{attribut(nom)}'>")
        for profondeur, objet, balise in contenu:
            attributs = (f"id='{identifiants.nouveau(objet.name)}' data-objet='{attribut(objet.name)}' "
                         f"data-prof='{profondeur:.3f}' inkscape:label='{attribut(sans_numero(objet.name))}'")
            lignes.append(balise.replace('{attributs}', attributs))
        if nom:
            lignes.append('</g>')
    return lignes, tous_les_points


def ecrit(dossier, nom, contenu):
    for sous_dossier in ('_origine', 'a_modifier'):
        chemin = os.path.join(dossier, sous_dossier, nom + '.svg')
        os.makedirs(os.path.dirname(chemin), exist_ok=True)
        if sous_dossier == 'a_modifier' and os.path.exists(chemin):
            print('GARDE', chemin, '(déjà présent)')
            return
        with open(chemin, 'w', encoding='utf-8') as fichier:
            fichier.write(contenu)


def exporte_plans(dossier):
    scene = bpy.context.scene
    debuts = list(scene['plans'])
    cameras = [m.camera for m in sorted(scene.timeline_markers, key=lambda m: m.frame) if m.camera]
    nom_scene = os.path.splitext(os.path.basename(bpy.data.filepath))[0]
    for numero, (debut, camera) in enumerate(zip(debuts, cameras)):
        fin = debuts[numero + 1] if numero + 1 < len(debuts) else scene.frame_end
        scene.frame_set(round(debut + .8 * (fin - debut)))      # les étiquettes sont alors posées
        oeil = camera.matrix_world.translation

        def echelle(y):
            return camera.data.lens / camera.data.sensor_width * LARGEUR / (y - oeil.y)

        def projette(p):
            k = echelle(p.y)
            return round(LARGEUR / 2 + (p.x - oeil.x) * k, 1), round(HAUTEUR / 2 - (p.z - oeil.z) * k, 1)
        objets = [o for o in scene.objects if o.get('plan', -1) == numero]
        lignes, _ = pieces(objets, projette, echelle, (LARGEUR, HAUTEUR))
        titre = f'{nom_scene}, plan {numero + 1}'
        entete = ENTETE.format(x=0, y=0, l=LARGEUR, h=HAUTEUR, titre=attribut(titre))
        ecrit(dossier, f'{nom_scene}_plan-{numero + 1:02d}', entete + '\n'.join(lignes) + '\n</svg>\n')
    print('SVG', len(debuts), 'plans')


def exporte_bibliotheque(dossier):
    bibliotheque = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'bibliotheque')
    total = 0
    for fichier in sorted(glob.glob(os.path.join(bibliotheque, '*.blend'))):
        bpy.ops.wm.open_mainfile(filepath=fichier)
        planche = os.path.splitext(os.path.basename(fichier))[0]
        for collection in [c for c in bpy.data.collections if c.asset_data]:
            scene = bpy.data.scenes.new('svg')
            scene.collection.children.link(collection)
            bpy.context.window.scene = scene
            origine = collection.instance_offset

            def projette(p):
                return round((p.x - origine.x) * PIXELS_PAR_UNITE, 1), round((origine.z - p.z) * PIXELS_PAR_UNITE, 1)
            lignes, points = pieces(collection.all_objects, projette, lambda y: PIXELS_PAR_UNITE)
            bpy.data.scenes.remove(scene)
            if not points:
                print('VIDE', collection.name)
                continue
            xs, ys = zip(*points)
            entete = ENTETE.format(x=min(xs) - MARGE, y=min(ys) - MARGE, l=max(xs) - min(xs) + 2 * MARGE,
                                   h=max(ys) - min(ys) + 2 * MARGE,
                                   titre=attribut(collection.asset_data.description or collection.name))
            ecrit(dossier, f'{planche}_{collection.name}', entete + '\n'.join(lignes) + '\n</svg>\n')
            total += 1
    print('SVG', total, 'éléments')


sortie = os.path.abspath(sys.argv[sys.argv.index('--') + 1] if '--' in sys.argv else 'svg')
if 'plans' in bpy.context.scene:
    exporte_plans(sortie)
else:
    exporte_bibliotheque(sortie)
