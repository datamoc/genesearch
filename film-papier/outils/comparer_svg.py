"""Dit ce qui a changé dans les dessins retouchés (Python seul, sans Blender).
    python outils/comparer_svg.py svg
Compare svg/a_modifier à svg/_origine : pièces déplacées, tournées, redessinées, recolorées, réordonnées,
textes, ajouts et suppressions. Les distances sont en pixels du dessin, les angles dans le sens horaire."""
import bisect, glob, math, os, re, sys
import xml.etree.ElementTree as ET

SVG = '{http://www.w3.org/2000/svg}'
INKSCAPE = '{http://www.inkscape.org/namespaces/inkscape}'
IDENTITE = (1, 0, 0, 1, 0, 0)
IGNORES = ('defs', 'metadata', 'title', 'desc', 'namedview')
VALEURS_PAR_COMMANDE = {'M': 2, 'L': 2, 'T': 2, 'H': 1, 'V': 1, 'C': 6, 'S': 4, 'Q': 4, 'A': 7}


def nombres(texte):
    return [float(v) for v in re.findall(r'[-+]?(?:\d*\.\d+|\d+\.?)(?:[eE][-+]?\d+)?', texte or '')]


def multiplie(m, n):
    return (m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5])


def applique(m, x, y):
    return m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]


def matrice(transformation):
    resultat = IDENTITE
    for nom, arguments in re.findall(r'(\w+)\s*\(([^)]*)\)', transformation or ''):
        v = nombres(arguments)
        if nom == 'translate':
            etape = (1, 0, 0, 1, v[0], v[1] if len(v) > 1 else 0)
        elif nom == 'scale':
            etape = (v[0], 0, 0, v[-1], 0, 0)
        elif nom == 'rotate':
            c, s = math.cos(math.radians(v[0])), math.sin(math.radians(v[0]))
            x, y = v[1:] if len(v) == 3 else (0, 0)
            etape = (c, s, -s, c, x - c * x + s * y, y - s * x - c * y)
        elif nom == 'matrix':
            etape = tuple(v)
        else:
            raise ValueError(f'transformation non prise en charge : {nom}')
        resultat = multiplie(resultat, etape)
    return resultat


def points_du_chemin(trace):
    "extrémités des segments ; une courbe compte par ses deux bouts"
    points, x, y, depart = [], 0, 0, (0, 0)
    for lettre, arguments in re.findall(r'([MmLlHhVvCcSsQqTtAaZz])([^MmLlHhVvCcSsQqTtAaZz]*)', trace or ''):
        if lettre in 'Zz':
            x, y = depart
            continue
        commande, relatif, v = lettre.upper(), lettre.islower(), nombres(arguments)
        pas = VALEURS_PAR_COMMANDE[commande]
        for i in range(0, len(v) - pas + 1, pas):
            dx, dy = (x, y) if relatif else (0, 0)
            if commande == 'H':
                x = v[i] + dx
            elif commande == 'V':
                y = v[i] + dy
            else:
                x, y = v[i + pas - 2] + dx, v[i + pas - 1] + dy
            if commande == 'M' and i == 0:
                depart = (x, y)
            points.append((x, y))
    return points


def points_de(element, genre):
    def valeur(nom):
        return (nombres(element.get(nom)) or [0])[0]
    if genre == 'path':
        return points_du_chemin(element.get('d'))
    if genre in ('polygon', 'polyline'):
        v = nombres(element.get('points'))
        return list(zip(v[::2], v[1::2]))
    if genre in ('circle', 'ellipse'):
        rx, ry = valeur('r') or valeur('rx'), valeur('r') or valeur('ry')
        return [(valeur('cx') - rx, valeur('cy') - ry), (valeur('cx') + rx, valeur('cy') + ry)]
    if genre == 'text':
        return [(valeur('x'), valeur('y'))]
    x, y, largeur, hauteur = (valeur(n) for n in ('x', 'y', 'width', 'height'))
    return [(x, y), (x + largeur, y), (x + largeur, y + hauteur), (x, y + hauteur)]


def style(element, nom):
    trouve = re.search(rf'(?:^|;)\s*{nom}\s*:\s*([^;]+)', element.get('style') or '')
    return (trouve[1] if trouve else element.get(nom) or '').strip().lower()


def lit(chemin):
    "{identifiant: pièce}, dans l'ordre du dessin : les dernières sont devant"
    trouvees = {}

    def visite(element, transformation, groupe):
        genre = element.tag.replace(SVG, '') if isinstance(element.tag, str) else ''
        if genre in IGNORES or style(element, 'display') == 'none':
            return
        transformation = multiplie(transformation, matrice(element.get('transform')))
        groupe = element.get('data-groupe') or groupe
        if genre in ('path', 'rect', 'circle', 'ellipse', 'polygon', 'polyline', 'text', 'image'):
            identifiant = element.get('id') or f'sans-id-{len(trouvees)}'
            trouvees[identifiant] = {
                'nom': ' > '.join(filter(None, (groupe, element.get(INKSCAPE + 'label') or identifiant))),
                'groupe': groupe, 'couleur': style(element, 'fill'),
                'texte': ''.join(element.itertext()).strip() if genre == 'text' else '',
                'points': [applique(transformation, *p) for p in points_de(element, genre)]}
            return
        for enfant in element:
            visite(enfant, transformation, groupe)
    visite(ET.parse(chemin).getroot(), IDENTITE, None)
    return trouvees


def centre(points):
    xs, ys = zip(*points)
    return sum(xs) / len(xs), sum(ys) / len(ys)


def mouvement(avant, apres):
    "None si rien ne bouge, sinon une phrase : déplacement, rotation autour d'un point, ou nouvelle forme"
    if len(avant) != len(apres):
        return 'forme redessinée'
    if all(math.dist(p, q) < 1 for p, q in zip(avant, apres)):
        return None
    ax, ay = centre(avant)
    bx, by = centre(apres)
    a = [complex(x - ax, y - ay) for x, y in avant]
    b = [complex(x - bx, y - by) for x, y in apres]
    etendue = sum(abs(v) ** 2 for v in a)
    rapport = sum(q * p.conjugate() for p, q in zip(a, b)) / etendue if etendue else 1
    if max(abs(q - rapport * p) for p, q in zip(a, b)) > 1.5:
        return 'forme redessinée'
    phrase = f'déplacée de ({round(bx - ax):+d}, {round(by - ay):+d})'
    angle = math.degrees(math.atan2(rapport.imag, rapport.real)) if etendue else 0
    if abs(angle) > .5:
        pivot = (complex(bx, by) - rapport * complex(ax, ay)) / (1 - rapport)
        phrase = f'tournée de {angle:+.1f}° autour de ({pivot.real:.0f}, {pivot.imag:.0f})'
    if abs(abs(rapport) - 1) > .01:
        phrase += f', taille × {abs(rapport):.2f}'
    return phrase


def hors_ordre(avant, apres):
    "pièces à l'écart de la plus longue suite restée dans le même ordre"
    rang = {identifiant: i for i, identifiant in enumerate(apres)}
    communs = [i for i in avant if i in rang]
    fins, bouts, precedent = [], [], {}
    for i in communs:
        k = bisect.bisect_left(fins, rang[i])
        precedent[i] = bouts[k - 1] if k else None
        fins[k:k + 1] = [rang[i]]
        bouts[k:k + 1] = [i]
    en_ordre, i = set(), bouts[-1] if bouts else None
    while i is not None:
        en_ordre.add(i)
        i = precedent[i]
    return [i for i in communs if i not in en_ordre]


def compare(origine, modifie):
    "liste de phrases ; les pièces d'un même groupe qui bougent ensemble n'en font qu'une"
    avant, apres = lit(origine), lit(modifie)
    phrases, mouvements = [], {}
    for identifiant, piece in avant.items():
        nouvelle = apres.get(identifiant)
        if nouvelle is None:
            phrases.append(f"{piece['nom']} : supprimée")
            continue
        for champ in ('couleur', 'texte'):
            if piece[champ] != nouvelle[champ]:
                phrases.append(f"{piece['nom']} : {champ} « {piece[champ]} » -> « {nouvelle[champ]} »")
        phrase = mouvement(piece['points'], nouvelle['points'])
        if phrase:
            mouvements.setdefault((piece['groupe'], phrase), []).append(piece['nom'])
    for (groupe, phrase), noms in mouvements.items():
        entier = groupe and len(noms) > 1 and len(noms) == sum(p['groupe'] == groupe for p in avant.values())
        phrases += [f'{groupe} (tout le groupe) : {phrase}'] if entier else [f'{nom} : {phrase}' for nom in dict.fromkeys(noms)]
    phrases += [f"{piece['nom']} : ajoutée" for i, piece in apres.items() if i not in avant]
    deplaces = dict.fromkeys(avant[i]['groupe'] or avant[i]['nom'] for i in hors_ordre(avant, apres))
    return phrases + [f'{nom} : passe devant ou derrière d\'autres pièces' for nom in deplaces]


def principal(dossier):
    modifies = 0
    for chemin in sorted(glob.glob(os.path.join(dossier, 'a_modifier', '*.svg'))):
        nom = os.path.basename(chemin)
        origine = os.path.join(dossier, '_origine', nom)
        if not os.path.exists(origine):
            print(f'{nom} : nouveau dessin, sans original')
            continue
        phrases = compare(origine, chemin)
        if phrases:
            modifies += 1
            print(f'\n{nom}', *phrases, sep='\n  - ')
    print(f'\n{modifies} dessin(s) modifié(s)')


if __name__ == '__main__':
    principal(sys.argv[1] if len(sys.argv) > 1 else 'svg')
