#!/usr/bin/env python3
"""Génère le logo de l'application : un arbre de V (choix de Michel, 01/01/2027).

Trois étages de V, deux fois moins larges à chaque étage : 1, puis 2, puis 4,
soit 2 + 4 + 8 = 14 branches. Chaque V est une personne et ses deux parents.
Les 8 branches du haut portent les couleurs de l'arc-en-ciel, de gauche à
droite ; chaque étage garde des couleurs de celui du dessus (4, puis 2), si
bien que quatre lignées se suivent à l'œil.

Une seule définition de géométrie produit :
- `arbre-gpui/assets/logo.svg`   (source vectorielle, relue par les humains)
- `arbre-gpui/assets/logo-256.png` (aperçu)
- `arbre-gpui/assets/logo-ui.png`  (96 px, embarqué dans l'application via
  `include_bytes!` — GPUI ne sait peindre un SVG qu'en masque monochrome
  teinté par la couleur du texte : l'image PNG garde les couleurs du logo)
- `arbre-gpui/assets/logo.ico`   (icône Windows multi-tailles, entrées PNG)

Les couleurs reprennent la charte de l'application (theme.rs) : fond prune
sombre et liseré rose.

Dépendances : Pillow (déjà présent sur le poste). Usage :
    python scripts/generer_logo_arbre.py
"""
from pathlib import Path
import struct

from PIL import Image, ImageDraw

Racine = Path(__file__).resolve().parent.parent
Sortie = Racine / "arbre-gpui" / "assets"

# Charte (arbre-gpui/src/ui/theme.rs)
FOND = (0x2A, 0x1A, 0x24, 0xFF)        # BG prune sombre
BORDURE = (0xE4, 0x8F, 0xB4, 0xFF)     # ACCENT rose
# Arc-en-ciel, éclairci pour rester lisible sur le fond sombre.
ARC_EN_CIEL = [
    (0xFF, 0x3B, 0x30, 0xFF),  # rouge
    (0xFF, 0x95, 0x00, 0xFF),  # orange
    (0xFF, 0xDB, 0x1A, 0xFF),  # jaune
    (0x3D, 0xD6, 0x5C, 0xFF),  # vert
    (0x2F, 0xD8, 0xE8, 0xFF),  # cyan
    (0x3B, 0x82, 0xFF, 0xFF),  # bleu
    (0x7C, 0x6B, 0xFF, 0xFF),  # indigo
    (0xD9, 0x5C, 0xF0, 0xFF),  # violet
]

# Géométrie dans un repère 64 x 64 (y vers le bas).
PIED_X = 32.0
HAUTEURS = [55.5, 40.5, 27.0, 15.5]  # pied du premier V, puis haut de chaque étage
DEMI_LARGEURS = [11.2, 5.6, 2.8]     # d'un V, par étage
LARGEURS = [3.8, 3.0, 2.3]           # des traits, par étage
# Couleur de chaque branche, par étage : la branche gauche prolonge celle de
# gauche du V posé sur elle, la droite celle de droite.
COULEURS = [[0, 7], [0, 3, 4, 7], list(range(8))]


def geometrie():
    """Les 14 branches, du haut vers le bas : le pied est peint en dernier."""
    etages = []
    pieds = [PIED_X]
    for etage, demi in enumerate(DEMI_LARGEURS):
        bouts = [x + cote for x in pieds for cote in (-demi, demi)]
        etages.append([
            ((pieds[i // 2], HAUTEURS[etage]), (bout, HAUTEURS[etage + 1]),
             ARC_EN_CIEL[COULEURS[etage][i]], LARGEURS[etage])
            for i, bout in enumerate(bouts)
        ])
        pieds = bouts
    return [branche for etage in reversed(etages) for branche in etage]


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
        teinte = "#%02x%02x%02x" % couleur[:3]
        lignes += (f'  <line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" '
                   f'stroke="{teinte}" stroke-width="{largeur}" '
                   f'stroke-linecap="round"/>\n')
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
  <!-- Arbre de V : 1, 2 puis 4 — logo de l'application (charte : theme.rs) -->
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
    planche = Image.new("RGBA", (sum(t * 2 for t in (16, 24, 32, 48)) + 50, 116),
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
