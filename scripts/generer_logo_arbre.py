#!/usr/bin/env python3
"""Génère le logo de l'application : un petit arbre stylisé à racines.

Une seule définition de géométrie produit :
- `arbre-gpui/assets/logo.svg`   (source vectorielle, relue par les humains)
- `arbre-gpui/assets/logo-256.png` (aperçu)
- `arbre-gpui/assets/logo.ico`   (icône Windows multi-tailles, entrées PNG)

L'arbre porte des racines : la métaphore de l'arbre généalogique. Les couleurs
reprennent la charte de l'application (theme.rs) : fond prune sombre, houppier
vert « succès », tronc et racines brun chaud.

Dépendances : Pillow (déjà présent sur le poste). Usage :
    python scripts/generer_logo_arbre.py
"""
from pathlib import Path
import struct
import zlib

from PIL import Image, ImageDraw

Racine = Path(__file__).resolve().parent.parent
Sortie = Racine / "arbre-gpui" / "assets"

# Charte (arbre-gpui/src/ui/theme.rs)
FOND = (0x2A, 0x1A, 0x24, 0xFF)        # BG prune sombre
BORDURE = (0xE4, 0x8F, 0xB4, 0xFF)     # ACCENT rose
HOUPPIER = (0x4A, 0xDE, 0x80, 0xFF)    # SUCCESS vert
HOUPPIER_OMBRE = (0x22, 0xB0, 0x5E, 0xFF)
TRONC = (0xC8, 0x9B, 0x6E, 0xFF)       # brun chaud clair (lisible sur fond sombre)

# Géométrie dans un repère 64 x 64 (y vers le bas)
SOL = 45.0
CERCLE_CENTRE = (32.0, 21.0, 13.5)     # (cx, cy, r)
CERCLE_GAUCHE = (20.5, 27.0, 9.5)
CERCLE_DROIT = (43.5, 27.0, 9.5)
TRONC_POLY = [(29.0, 31.0), (35.0, 31.0), (37.0, SOL), (27.0, SOL)]
RACINES = [  # (depart, milieu, arrivee) — courbes quadratiques
    ((32.0, SOL), (26.0, 50.0), (20.0, 55.0)),
    ((32.0, SOL), (32.0, 51.0), (32.0, 57.0)),
    ((32.0, SOL), (38.0, 50.0), (44.0, 55.0)),
]
EPAISSEUR_RACINE = 2.6


def quadratique(p0, p1, p2, n=24):
    """Points d'une courbe de Bézier quadratique."""
    points = []
    for i in range(n + 1):
        t = i / n
        x = (1 - t) ** 2 * p0[0] + 2 * (1 - t) * t * p1[0] + t ** 2 * p2[0]
        y = (1 - t) ** 2 * p0[1] + 2 * (1 - t) * t * p1[1] + t ** 2 * p2[1]
        points.append((x, y))
    return points


def dessiner(taille: int, badge: bool) -> Image.Image:
    """Dessine le logo à `taille` pixels (suréchantillonnage x4 puis réduction)."""
    s = 4
    grand = taille * s
    img = Image.new("RGBA", (grand, grand), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    k = grand / 64.0  # repère 64 -> pixels

    def pts(liste):
        return [(x * k, y * k) for x, y in liste]

    if badge:
        # Disque de fond avec liseré, légèrement plus grand que le dessin
        d.ellipse([2 * k, 2 * k, 62 * k, 62 * k], fill=FOND, outline=BORDURE,
                  width=max(1, round(1.6 * k)))

    # Racines (derrière le tronc)
    for p0, p1, p2 in RACINES:
        courbe = pts(quadratique(p0, p1, p2))
        d.line(courbe, fill=TRONC, width=max(1, round(EPAISSEUR_RACINE * k)),
               joint="curve")
        # bout arrondi
        for bout in (courbe[0], courbe[-1]):
            r = EPAISSEUR_RACINE * k / 2
            d.ellipse([bout[0] - r, bout[1] - r, bout[0] + r, bout[1] + r], fill=TRONC)

    # Tronc
    d.polygon(pts(TRONC_POLY), fill=TRONC)

    # Houppier : trois disques, l'ombre d'abord (léger décalage vers le bas)
    for cx, cy, r in (CERCLE_GAUCHE, CERCLE_DROIT, CERCLE_CENTRE):
        d.ellipse([(cx - r) * k, (cy - r + 1.2) * k, (cx + r) * k, (cy + r + 1.2) * k],
                  fill=HOUPPIER_OMBRE)
    for cx, cy, r in (CERCLE_GAUCHE, CERCLE_DROIT, CERCLE_CENTRE):
        d.ellipse([(cx - r) * k, (cy - r) * k, (cx + r) * k, (cy + r) * k], fill=HOUPPIER)

    return img.resize((taille, taille), Image.Resampling.LANCZOS)


def svg() -> str:
    """Le même dessin en SVG (repère 64 x 64)."""
    racines = ""
    for p0, p1, p2 in RACINES:
        racines += (f'    <path d="M {p0[0]} {p0[1]} Q {p1[0]} {p1[1]} {p2[0]} {p2[1]}" '
                    f'stroke="#c89b6e" stroke-width="{EPAISSEUR_RACINE}" fill="none" '
                    f'stroke-linecap="round"/>\n')
    tronc = " ".join(f"{x},{y}" for x, y in TRONC_POLY)
    disque = lambda c, coul: (f'    <circle cx="{c[0]}" cy="{c[1]}" r="{c[2]}" fill="{coul}"/>\n')
    ombre = "".join(disque(c, "#22b05e") for c in (CERCLE_GAUCHE, CERCLE_DROIT, CERCLE_CENTRE))
    houppier = "".join(disque(c, "#4ade80") for c in (CERCLE_GAUCHE, CERCLE_DROIT, CERCLE_CENTRE))
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
  <!-- Arbre stylisé à racines — logo de l'application (charte : theme.rs) -->
  <circle cx="32" cy="32" r="30" fill="#2a1a24" stroke="#e48fb4" stroke-width="1.6"/>
{racines}    <polygon points="{tronc}" fill="#c89b6e"/>
{ombre}{houppier}</svg>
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

    print(f"écrit : {Sortie}/logo.svg, logo-256.png, logo.ico, logo-controle.png")
    print(f"tailles ICO : {tailles}")


if __name__ == "__main__":
    main()
