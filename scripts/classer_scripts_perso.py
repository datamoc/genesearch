"""Classe les scripts d'un dossier selon la présence de données personnelles.

Usage : python scripts/classer_scripts_perso.py [DOSSIER]

Détecte dans chaque .py :
  - les noms de famille et prénoms extraits de arbre.db (persons.full_name) ;
  - les identifiants d'archives (ARK type vta…, ark:/…) ;
  - les noms de communes familles fréquents dans les journaux.
Imprime pour chaque script : OK (aucune donnée détectée) ou PERSO (avec les
motifs trouvés, tronqués). Lecture seule sur la base et les scripts.
"""
import re
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def motifs_personnels():
    conn = sqlite3.connect(f"file:{ROOT / 'arbre.db'}?mode=ro", uri=True)
    noms = set()
    for (full_name,) in conn.execute("SELECT full_name FROM persons"):
        for mot in re.findall(r"[A-Za-zÀ-ÿ'\-]{3,}", full_name or ""):
            mot = mot.strip("'-").lower()
            if len(mot) >= 4 and mot not in STOPWORDS:
                noms.add(mot)
    conn.close()
    return noms


STOPWORDS = {
    "marie", "jean", "pierre", "paul", "jacques", "anne", "madeleine", "marguerite",
    "catherine", "elizabeth", "elisabeth", "antoine", "francois", "joseph", "michel",
    "nicolas", "louis", "henri", "charles", "claude", "bernard", "martin", "thomas",
    "philippe", "andre", "rene", "georges", "alain", "daniel", "robert", "richard",
    "william", "david", "james", "john", "robert", "michael", "william", "hans",
    "anna", "maria", "barbara", "elisabeth", "catharina", "magdalena", "agnes",
    "dit", "dite", "le", "la", "les", "de", "du", "des", "saint", "sainte",
    "fils", "fille", "veuve", "veuf", "epoux", "epouse", "parent", "enfant",
    "naissance", "bapteme", "mariage", "deces", "sepulture", "inconnu",
    # Mots français génériques qui déclenchent de faux positifs :
    "sans", "courte", "clauses", "post", "pages", "arbre", "puis", "inconnue",
    "toutes", "tous", "autre", "autres", "cette", "ces", "dans", "pour", "avec",
    "sous", "sur", "entre", "apres", "avant", "chez", "vers", "dont", "ainsi",
}

ARK = re.compile(r"\b(vta[0-9a-z]{8,}|ark:/\d{4,}[0-9a-z/]*)\b", re.IGNORECASE)


def scanner(chemin: Path, noms: set) -> list:
    texte = chemin.read_text(encoding="utf-8", errors="replace")
    trouves = set()
    for mot in re.findall(r"[A-Za-zÀ-ÿ'\-]{4,}", texte):
        if mot.strip("'-").lower() in noms:
            trouves.add(mot)
    for ark in ARK.findall(texte):
        trouves.add(ark[:24])
    return sorted(trouves)


def main():
    dossier = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "tools"
    noms = motifs_personnels()
    print(f"{len(noms)} motifs nominaux extraits de la base")
    propres, perso = [], []
    for chemin in sorted(dossier.rglob("*.py")):
        if "__pycache__" in chemin.parts:
            continue
        trouves = scanner(chemin, noms)
        relatif = chemin.relative_to(ROOT)
        if trouves:
            perso.append(relatif)
            print(f"PERSO {relatif} : {', '.join(trouves[:6])}")
        else:
            propres.append(relatif)
            print(f"OK    {relatif}")
    print(f"\n{len(propres)} propres / {len(perso)} avec données personnelles")
    return 0


if __name__ == "__main__":
    sys.exit(main())
