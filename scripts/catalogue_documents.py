#!/usr/bin/env python3
"""Catalogue des documents en ligne : où ils sont, ce qui est lu, où est la copie locale, et le texte lu.

Base séparée `travail/documents.db` : `arbre.db` n'est pas touchée. Un acte qui prouve un fait
se note toujours dans arbre.db (sources, lectures, affirmations) ; `vues.source_id` y renvoie.

  python scripts/catalogue_documents.py etat                       documents par dépôt, série et statut
  python scripts/catalogue_documents.py chercher MOT [MOT...]      dans les textes lus et les titres
  python scripts/catalogue_documents.py a-lire [--serie S] [--annee AAAA]
  python scripts/catalogue_documents.py importer FICHIER.jsonl     documents et vues, sans doublon

Ligne JSON d'un document : {"cle","depot","serie","titre","cote","debut","fin","url","nb_vues","statut"}
Ligne JSON d'une vue : {"cle","vue","url_image","fichier","texte","nature","source_id"}
Statuts : a_lire, partiel, lu, inaccessible. Natures : transcription, index, resume, ocr.
"""
import argparse
import hashlib
import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

RACINE = Path(__file__).resolve().parent.parent
BASE = RACINE / "travail" / "documents.db"
SCHEMA = """
CREATE TABLE IF NOT EXISTS documents(
  cle TEXT PRIMARY KEY, depot TEXT NOT NULL, serie TEXT, titre TEXT NOT NULL, cote TEXT,
  debut TEXT, fin TEXT, url TEXT, nb_vues INTEGER,
  statut TEXT NOT NULL DEFAULT 'a_lire' CHECK(statut IN ('a_lire','partiel','lu','inaccessible')),
  note TEXT, maj TEXT NOT NULL DEFAULT (datetime('now','localtime')));
CREATE TABLE IF NOT EXISTS vues(
  cle TEXT NOT NULL REFERENCES documents(cle), vue INTEGER NOT NULL,
  url_image TEXT, fichier TEXT, sha256 TEXT, texte TEXT,
  nature TEXT CHECK(nature IN ('transcription','index','resume','ocr')),
  lecteur TEXT, source_id INTEGER, maj TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY(cle, vue));
"""
CHAMPS_DOC = ("depot", "serie", "titre", "cote", "debut", "fin", "url", "nb_vues", "statut", "note")
CHAMPS_VUE = ("url_image", "fichier", "sha256", "texte", "nature", "lecteur", "source_id")


def enregistrer(base, table, cles, champs, ligne):
    """Ajoute la ligne, ou complète l'existante sans effacer un champ absent de l'import."""
    donnees = {c: ligne[c] for c in champs if ligne.get(c) is not None}
    noms = [*cles, *donnees]
    maj = ", ".join(f"{c}=excluded.{c}" for c in donnees)
    suite = f"DO UPDATE SET {maj}, maj=datetime('now','localtime')" if maj else "DO NOTHING"
    base.execute(
        f"INSERT INTO {table}({','.join(noms)}) VALUES({','.join('?' * len(noms))}) "
        f"ON CONFLICT({','.join(cles)}) {suite}",
        [ligne[c] for c in cles] + list(donnees.values()),
    )


def importer(base, chemin):
    with open(chemin, encoding="utf-8") as flux, base:
        for brut in filter(str.strip, flux):
            ligne = json.loads(brut)
            if "vue" not in ligne:
                enregistrer(base, "documents", ("cle",), CHAMPS_DOC, ligne)
                continue
            if ligne.get("fichier"):
                contenu = (RACINE / ligne["fichier"]).read_bytes()
                ligne["sha256"] = hashlib.sha256(contenu).hexdigest()
            enregistrer(base, "vues", ("cle", "vue"), CHAMPS_VUE, ligne)


def afficher(lignes):
    nombre = 0
    for nombre, ligne in enumerate(lignes, 1):
        print(" | ".join("" if v is None else str(v) for v in ligne))
    if not nombre:
        print("aucun résultat dans le catalogue (ce n'est pas une absence dans les archives)")


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    analyse = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ordres = analyse.add_subparsers(dest="ordre", required=True)
    ordres.add_parser("etat")
    ordres.add_parser("chercher").add_argument("mots", nargs="+")
    ordres.add_parser("importer").add_argument("fichier", type=Path)
    a_lire = ordres.add_parser("a-lire")
    a_lire.add_argument("--serie", default="")
    a_lire.add_argument("--annee")
    args = analyse.parse_args()
    with closing(sqlite3.connect(BASE, timeout=30)) as base:
        base.executescript(SCHEMA)
        if args.ordre == "importer":
            importer(base, args.fichier)
        if args.ordre in ("etat", "importer"):
            afficher(base.execute(
                "SELECT depot, serie, statut, count(*), min(debut), max(fin) FROM documents "
                "GROUP BY depot, serie, statut ORDER BY depot, serie, statut"))
        elif args.ordre == "chercher":
            champ = "coalesce(d.titre,'')||' '||coalesce(d.cote,'')||' '||coalesce(v.texte,'')"
            filtre = " AND ".join([f"{champ} LIKE ?"] * len(args.mots))
            afficher(base.execute(
                "SELECT d.cle, d.cote, d.titre, d.debut, v.vue, v.nature, v.fichier, v.source_id, v.texte "
                f"FROM documents d LEFT JOIN vues v USING(cle) WHERE {filtre} ORDER BY d.debut, v.vue",
                [f"%{m}%" for m in args.mots]))
        elif args.ordre == "a-lire":
            afficher(base.execute(
                "SELECT cle, cote, titre, debut, fin, url FROM documents WHERE statut IN ('a_lire','partiel') "
                "AND coalesce(serie,'') LIKE ? AND (? IS NULL OR ? BETWEEN substr(debut,1,4) AND substr(fin,1,4)) "
                "ORDER BY debut", (f"%{args.serie}%", args.annee, args.annee)))


if __name__ == "__main__":
    main()
