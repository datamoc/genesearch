#!/usr/bin/env python3
"""Passer de « proposed » à « supported » les affirmations appuyées par une pièce.

Décision de Michel (01/01/2027) : une preuve enregistrée compte tout de suite,
elle ne reste pas en attente de validation. Le script ne change jamais la
lettre (A, B, C) ni la proposition ; il ne touche qu'aux affirmations :
  - au statut « proposed », de certitude A ou B ;
  - liées (claim_readings, « supports ») à une lecture d'une source demandée,
    dont la transcription n'est pas vide ;
  - sans affirmation « disputed » ou « rejected » sur le même lien pour la même
    lecture.

Usage :
  python scripts/valider_affirmations.py essai BASE.db --sources 4158-4193,4202
  python scripts/valider_affirmations.py appliquer BASE.db --sources ...
  option : --retirer-cible READING_TARGET_ID (cible liée par erreur)

« appliquer » exige le droit « scripts » de l'agent `valider_affirmations`
(onglet Agents d'arbre-gpui), prend le verrou, sauvegarde et journalise.
"""
import argparse
import sqlite3
import sys
from pathlib import Path

import outils_communs as oc

SELECTION = """
SELECT DISTINCT c.id, c.certainty FROM claims c
JOIN claim_readings cr ON cr.claim_id = c.id AND cr.stance = 'supports'
JOIN readings r ON r.id = cr.reading_id
WHERE c.status = 'proposed' AND c.certainty IN ('A', 'B')
  AND trim(coalesce(r.transcription, '')) <> ''
  AND r.source_id IN ({sources})
  AND NOT EXISTS (
    SELECT 1 FROM claims d JOIN claim_readings dr ON dr.claim_id = d.id
    WHERE d.subject_type = c.subject_type AND d.subject_id = c.subject_id
      AND d.status IN ('disputed', 'rejected') AND dr.reading_id = cr.reading_id)
ORDER BY c.id"""


def lire_plages(texte):
    """« 4158-4160,4202 » -> [4158, 4159, 4160, 4202]"""
    ids = []
    for partie in texte.split(","):
        debut, _, fin = partie.strip().partition("-")
        ids.extend(range(int(debut), int(fin or debut) + 1))
    return ids


def selectionner(conn, sources):
    return conn.execute(
        SELECTION.format(sources=",".join("?" * len(sources))), sources).fetchall()


def ecrire(conn, choix, cible):
    conn.executemany("UPDATE claims SET status = 'supported' WHERE id = ?",
                     [(ident,) for ident, _ in choix])
    if cible is not None:
        conn.execute("DELETE FROM reading_targets WHERE id = ?", (cible,))
    oc.journaliser(
        conn, "Validation d'affirmations appuyées par une pièce",
        "Passage de proposed à supported, lettre inchangée (décision de Michel, 01/01/2027)",
        f"{len(choix)} affirmations : {', '.join(str(i) for i, _ in choix)[:3000]}"
        + (f" ; cible de lecture {cible} retirée (liée par erreur)" if cible else ""))


def main(argv=None):
    analyseur = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    analyseur.add_argument("mode", choices=("essai", "appliquer"))
    analyseur.add_argument("base", type=Path)
    analyseur.add_argument("--sources", required=True, type=lire_plages)
    analyseur.add_argument("--retirer-cible", type=int)
    args = analyseur.parse_args(argv)
    if not args.base.is_file():
        analyseur.error(f"base introuvable : {args.base}")
    base = args.base.resolve()
    if args.mode == "essai":
        conn = oc.ouvrir_lecture(base)
        choix = selectionner(conn, args.sources)
        conn.close()
    else:
        agent = oc.exiger_droit_ecriture(base, oc.nom_agent_defaut())  # AVANT le verrou
        with oc.verrou_ecriture(base):
            print("sauvegarde:", oc.sauvegarder(base, "validation-affirmations"))
            conn = sqlite3.connect(base)
            try:
                choix = selectionner(conn, args.sources)
                with conn:
                    ecrire(conn, choix, args.retirer_cible)
                print("intégrité:", conn.execute("PRAGMA integrity_check").fetchone()[0])
            finally:
                conn.close()
        oc.marquer_utilisation(base, agent)
    for lettre in "AB":
        print(lettre, sum(c == lettre for _, c in choix))
    return 0


if __name__ == "__main__":
    sys.exit(main())
