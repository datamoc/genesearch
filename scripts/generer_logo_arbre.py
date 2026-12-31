#!/usr/bin/env python3
"""Génère le logo de l'application : un arbre très schématisé en 10 segments
droits (choix de Michel, planche tmp/logo_candidats.png, candidat « P »).

Géométrie : un tronc, trois branches (gauche, centrale, droite) qui fourchent
chacune en deux rameaux — 1 + 3 + 6 = 10 segments. Chaque fourche évoque une
génération : la métaphore de l'arbre généalogique.

Une seule définition de géométrie produit :
- `arbre-gpui/assets/logo.svg`   (source vectorielle, relue par les humains)
- `arbre-gpui/assets/logo-256.png` (aperçu)
- `arbre-gpui/assets/logo-ui.png`  (96 px, embarqué dans l'application via
  `include_bytes!` — GPUI ne sait peindre un SVG qu'en masque monochrome
  teinté par la couleur du texte : l'image PNG garde les couleurs du logo)
- `arbre-gpui/assets/logo.ico`   (icône Windows multi-tailles, entrées PNG)

Les couleurs reprennent la charte de l'application (theme.rs) : fond prune
sombre, liseré rose, tronc brun chaud, branches vertes « succès ».

Dépendances : Pillow (déjà présent sur le poste). Usage :
    python scripts/generer_logo_arbre.py
"""
import math
from pathlib import Path
import struct

from PIL import Image, ImageDraw

Racine = Path(__file__).resolve().parent.parent
Sortie = Racine / "arbre-gpui" / "assets"

# Charte (arbre-gpui/src/ui/theme.rs)
FOND = (0x2A, 0x1A, 0x24, 0xFF)        # BG prune sombre
BORDURE = (0xE4, 0x8F, 0xB4, 0xFF)     # ACCENT rose
VERT = (0x4A, 0xDE, 0x80, 0xFF)        # SUCCESS vert
TRONC = (0xC8, 0x9B, 0x6E, 0xFF)       # brun chaud clair (lisible sur fond sombre)

# Géométrie dans un repère 64 x 64 (y vers le bas, angles en degrés,
# -90 = vers le haut). Candidat « P » de tmp/logo_candidats.png.
PIED = (32.0, 56.0)        # bas du tronc
LONGUEUR_TRONC = 14.0
ECART_BRANCHES = 30.0      # ouverture des branches latérales
LONGUEUR_BRANCHE = 13.0
FOURCHE_COTE = 35.0        # demi-angle de fourche des branches latérales
FOURCHE_CENTRE = 50.0      # demi-angle de fourche de la branche centrale
LONGUEUR_RAMEAU = 11.0
LARGEURS = [3.4, 2.8, 2.2]  # tronc, branches, rameaux


def segment(x, y, angle_deg, longueur, niveau, segments):
    """Ajoute un segment droit et renvoie son extrémité."""
    a = math.radians(angle_deg)
    x2 = x + longueur * math.cos(a)
    y2 = y + longueur * math.sin(a)
    couleur = TRONC if niveau <= 1 else VERT
    segments.append(((round(x, 2), round(y, 2)), (round(x2, 2), round(y2, 2)),
                     couleur, LARGEURS[niveau]))
    return x2, y2


def geometrie():
    """Les 10 segments : tronc + 3 branches + 6 rameaux."""
    segments = []
    xt, yt = segment(*PIED, -90, LONGUEUR_TRONC, 0, segments)
    branches = [(-90 - ECART_BRANCHES, FOURCHE_COTE),
                (-90, FOURCHE_CENTRE),
                (-90 + ECART_BRANCHES, FOURCHE_COTE)]
    for angle, fourche in branches:
        xb, yb = segment(xt, yt, angle, LONGUEUR_BRANCHE, 1, segments)
        for delta in (-fourche, fourche):
            segment(xb, yb, angle + delta, LONGUEUR_RAMEAU, 2, segments)
    return segments


SEGMENTS = geometrie()


def dessiner(taille: int, badge: bool) -> Image.Image:
    """Dessine le logo à `taille` pixels (suréchantillonnage x4 puis réduction)."""
    s = 4
    grand = taille * s
    img = Image.new("RGBA", (grand, grand), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    k = grand / 64.0  # repère 64 -> pixels

    if badge:
        # Disque de fond avec liseré, légèrement plus grand que le dessin
        d.ellipse([2 * k, 2 * k, 62 * k, 62 * k], fill=FOND, outline=BORDURE,
                  width=max(1, round(1.6 * k)))

    for (x1, y1), (x2, y2), couleur, largeur in SEGMENTS:
        # Largeur minimale d'environ 1,2 pixel final : à 16 px, des traits
        # trop fins disparaîtraient après réduction.
        w = max(round(largeur * k), round(1.2 * s))
        d.line([(x1 * k, y1 * k), (x2 * k, y2 * k)], fill=couleur, width=w)
        # Bouts arrondis
        r = w / 2
        for bx, by in ((x1 * k, y1 * k), (x2 * k, y2 * k)):
            d.ellipse([bx - r, by - r, bx + r, by + r], fill=couleur)

    return img.resize((taille, taille), Image.Resampling.LANCZOS)


def svg() -> str:
    """Le même dessin en SVG (repère 64 x 64)."""
    lignes = ""
    for (x1, y1), (x2, y2), couleur, largeur in SEGMENTS:
        teinte = "#c89b6e" if couleur == TRONC else "#4ade80"
        lignes += (f'  <line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" '
                   f'stroke="{teinte}" stroke-width="{largeur}" '
                   f'stroke-linecap="round"/>\n')
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
  <!-- Arbre schématisé en 10 segments — logo de l'application (charte : theme.rs) -->
  <circle cx="32" cy="32" r="30" fill="#2a1a24" stroke="#e48fb4" stroke-width="1.6"/>
{lignes}</svg>
"""


def png_octets(img: Image.Image) -> bytes:
    import io
    tampon = io.BytesIO()
    img.save(tampon, format="PNG")
    return tampon.getvalue()


def ecrire_ico(chemin: Path, images: list[tuple[int, Image.Image]]):
    """Assemble un .ico dont chaque entrée est un PNG (Windows Vista+)."""
    entrees = []
    donnees = b""
    for taille, img in images:
        blob = png_octets(img)
        entrees.append((taille, blob))
        donnees += blob
    entete = struct.pack("<HHH", 0, 1, len(entrees))
    directory = b""
    offset = 6 + 16 * len(entrees)
    for taille, blob in entrees:
        octet_taille = 0 if taille >= 256 else taille
        directory += struct.pack(
            "<BBBBHHII", octet_taille, octet_taille, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    chemin.write_bytes(entete + directory + donnees)


def main():
    Sortie.mkdir(parents=True, exist_ok=True)
    (Sortie / "logo.svg").write_text(svg(), encoding="utf-8")

    apercu = dessiner(256, badge=True)
    apercu.save(Sortie / "logo-256.png")

    # Version embarquée dans l'application (barre latérale, 30 px logiques :
    # 96 px source reste net jusqu'à 300 % de mise à l'échelle Windows).
    dessiner(96, badge=True).save(Sortie / "logo-ui.png")

    tailles = [16, 24, 32, 48, 64, 128, 256]
    images = [(t, dessiner(t, badge=True)) for t in tailles]
    ecrire_ico(Sortie / "logo.ico", images)

    # Planche de contrôle : les petites tailles agrandies pour inspection
    planche = Image.new("RGBA", (sum(t * 2 for t in (16, 24, 32, 48)) + 50, 96),
                        (0x1C, 0x11, 0x19, 0xFF))
    x = 10
    for t in (16, 24, 32, 48):
        img = dessiner(t, badge=True).resize((t * 2, t * 2), Image.Resampling.NEAREST)
        planche.paste(img, (x, 10), img)
        x += t * 2 + 10
    planche.save(Sortie / "logo-controle.png")

    print(f"écrit : {Sortie}/logo.svg, logo-256.png, logo-ui.png, logo.ico, logo-controle.png")
    print(f"tailles ICO : {tailles}")
    print(f"segments : {len(SEGMENTS)}")


if __name__ == "__main__":
    main()
