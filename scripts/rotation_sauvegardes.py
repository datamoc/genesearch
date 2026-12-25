"""Sauvegarde horodatée de la base et rotation des sauvegardes (politique GFS).

Politique de rétention (heure locale, semaines ISO commençant le lundi),
validée par Michel le 2026-12-25 :
  - journée courante   : au plus une sauvegarde par heure (la plus récente) ;
  - semaine courante   : une par jour (la plus récente de chaque jour) ;
  - mois courant       : une par semaine ISO (la plus récente de chaque semaine) ;
  - année courante     : une par mois (la plus récente de chaque mois) ;
  - années précédentes : une par an (la plus récente de chaque année).
Dans chaque période, on garde la sauvegarde la plus récente ; les autres sont
proposées à la suppression. Les fichiers sans date exploitable sont conservés
et signalés (« hors politique »). Le fichier arbre.db lui-même n'est jamais touché.

Usage :
  python scripts/rotation_sauvegardes.py backup [BASE.db] [DOSSIER]
      Crée une sauvegarde SQLite horodatée arbre_AAAAMMJJ_HHMMSS.db
      (BASE = arbre.db à la racine, DOSSIER = sauvegarde/ à la racine).
  python scripts/rotation_sauvegardes.py nettoyer [DOSSIER] [--appliquer] [--rapport F.json]
      Dry-run par défaut : affiche les comptes et écrit le détail (noms de
      fichiers, potentiellement sensibles) dans un JSON local (tmp/ par défaut).
      --appliquer supprime réellement les fichiers proposés.

Stdlib uniquement. Aucune donnée personnelle dans ce script.
"""
import json
import re
import sqlite3
import sys
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

MOTIFS_DATE = [
    re.compile(r"(20\d{2})-(\d{2})-(\d{2})[T_ ]?(\d{2})?[:\-]?(\d{2})?[:\-]?(\d{2})?"),
    re.compile(r"(20\d{2})(\d{2})(\d{2})[_-](\d{2})(\d{2})(\d{2})"),
    re.compile(r"(20\d{2})(\d{2})(\d{2})[_-](\d{2})(\d{2})(?!\d)"),
    re.compile(r"(20\d{2})(\d{2})(\d{2})"),
]


def date_du_fichier(chemin: Path):
    """Date de la sauvegarde : nom de fichier d'abord, sinon mtime."""
    nom = chemin.name
    for motif in MOTIFS_DATE:
        m = motif.search(nom)
        if m:
            groupes = [int(g) for g in m.groups() if g is not None]
            while len(groupes) < 6:
                groupes.append(0)
            try:
                return datetime(*groupes[:6]), "nom"
            except ValueError:
                break
    return datetime.fromtimestamp(chemin.stat().st_mtime), "mtime"


def cle_periode(dt: datetime, maintenant: datetime):
    """Clé de rétention selon la politique GFS."""
    if dt.date() == maintenant.date():
        return ("heure", dt.strftime("%Y-%m-%d %H"))
    annee_s, semaine_s, _ = maintenant.isocalendar()
    annee_d, semaine_d, _ = dt.isocalendar()
    if (annee_d, semaine_d) == (annee_s, semaine_s):
        return ("jour", dt.strftime("%Y-%m-%d"))
    if (dt.year, dt.month) == (maintenant.year, maintenant.month):
        return ("semaine", f"{annee_d}-S{semaine_d:02d}")
    if dt.year == maintenant.year:
        return ("mois", dt.strftime("%Y-%m"))
    return ("an", str(dt.year))


def analyser(dossier: Path, maintenant: datetime):
    """Classe les .db du dossier : conservés / à supprimer / hors politique."""
    par_cle = {}
    hors = []
    for chemin in sorted(dossier.glob("*.db")):
        if chemin.name == "arbre.db":
            hors.append({"fichier": chemin.name, "raison": "base courante"})
            continue
        if not chemin.name.startswith("arbre_"):
            hors.append({"fichier": chemin.name, "raison": "copie de travail (nom hors arbre_*)"})
            continue
        dt, source = date_du_fichier(chemin)
        cle = cle_periode(dt, maintenant)
        par_cle.setdefault(cle, []).append((dt, chemin.name, source))
    conserves, supprimes = [], []
    for cle, fichiers in sorted(par_cle.items()):
        fichiers.sort(key=lambda f: (f[0], f[1]))
        gardes = fichiers[-1]
        conserves.append({"periode": cle[0], "cle": cle[1], "fichier": gardes[1],
                          "date": gardes[0].isoformat(), "source_date": gardes[2]})
        for dt, nom, source in fichiers[:-1]:
            supprimes.append({"periode": cle[0], "cle": cle[1], "fichier": nom,
                             "date": dt.isoformat(), "source_date": source})
    return conserves, supprimes, hors


def commande_backup(base: Path, dossier: Path):
    dossier.mkdir(parents=True, exist_ok=True)
    horodatage = datetime.now().strftime("%Y%m%d_%H%M%S")
    cible = dossier / f"arbre_{horodatage}.db"
    if cible.exists():
        print(f"ABANDON : {cible.name} existe déjà (même seconde)")
        return 1
    source = sqlite3.connect(f"file:{base}?mode=ro", uri=True)
    dest = sqlite3.connect(cible)
    with dest:
        source.backup(dest)
    integrite = dest.execute("PRAGMA integrity_check").fetchone()[0]
    dest.close()
    source.close()
    print(f"sauvegarde : {cible}")
    print(f"intégrité  : {integrite}")
    return 0 if integrite == "ok" else 1


def commande_nettoyer(dossier: Path, appliquer: bool, rapport: Path):
    maintenant = datetime.now()
    conserves, supprimes, hors = analyser(dossier, maintenant)
    detail = {
        "dossier": str(dossier),
        "maintenant": maintenant.isoformat(),
        "conserves": conserves,
        "a_supprimer": supprimes,
        "hors_politique": hors,
        "applique": appliquer,
    }
    rapport.parent.mkdir(parents=True, exist_ok=True)
    rapport.write_text(json.dumps(detail, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"conservés     : {len(conserves)}")
    print(f"à supprimer   : {len(supprimes)}")
    print(f"hors politique: {len(hors)}")
    print(f"détail        : {rapport}")
    if appliquer:
        for item in supprimes:
            (dossier / item["fichier"]).unlink()
        print(f"supprimés     : {len(supprimes)}")
    else:
        print("dry-run : aucune suppression (--appliquer pour appliquer)")
    return 0


def main():
    args = sys.argv[1:]
    if not args:
        print(__doc__)
        return 2
    commande = args[0]
    if commande == "backup":
        base = Path(args[1]) if len(args) > 1 else ROOT / "arbre.db"
        dossier = Path(args[2]) if len(args) > 2 else ROOT / "sauvegarde"
        return commande_backup(base, dossier)
    if commande == "nettoyer":
        dossier = Path(args[1]) if len(args) > 1 and not args[1].startswith("--") else ROOT / "sauvegarde"
        appliquer = "--appliquer" in args
        rapport = ROOT / "tmp" / f"rotation_{datetime.now().strftime('%Y%m%d_%H%M%S')}.json"
        for i, a in enumerate(args):
            if a == "--rapport" and i + 1 < len(args):
                rapport = Path(args[i + 1])
        return commande_nettoyer(dossier, appliquer, rapport)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
