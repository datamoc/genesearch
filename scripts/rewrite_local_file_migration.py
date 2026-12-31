"""Réécrit sources.local_file dans arbre.db pour la migration du 2026-12-25.

Mapping (validé par Michel) :
  sources/...                              -> travail/sources/...
  cache_web/...                            -> tmp/cache_web/...
  sauvegardes/2026-12-23_annesso/...        -> travail/2026-12-23_annesso/...
  sauvegardes/2026-12-24_storyboard_thais/ -> travail/2026-12-24_storyboard_thais/...
Les backslashes sont normalisés en '/'. Toute valeur commençant par
« sauvegardes » hors de ces deux dossiers interrompt le script.

Usage :
  python scripts/rewrite_local_file_migration.py essai BASE.db COPIE.db
  python scripts/rewrite_local_file_migration.py appliquer BASE.db

« appliquer » exige le droit d'écriture standing de l'agent (portée « scripts »,
fichier <stem>.droits-agents.json à côté de la base, accordé/révoqué dans
l'onglet « Agents » d'arbre-gpui ; nom d'agent : variable d'environnement
ARBRE_AGENT ou nom du script), vérifié AVANT le verrou « un seul writer »
(échec rapide), puis prend le verrou, fait une sauvegarde SQLite dans tmp/ via
le socle, annonce l'opération dans le journal partagé, écrit en transaction
courte, ajoute une entrée research_log et vérifie que seules
sources.local_file et research_log changent.

Socle (phase 0) : scripts/outils_communs.py — droits d'écriture, verrou,
sauvegarde, journal, research_log.
"""
import shutil
import sqlite3
import sys
from pathlib import Path

import outils_communs as oc

REGLES = [
    ("sources/", "travail/sources/"),
    ("cache_web/", "tmp/cache_web/"),
    ("sauvegardes/2026-12-23_annesso/", "travail/2026-12-23_annesso/"),
    ("sauvegardes/2026-12-24_storyboard_thais/", "travail/2026-12-24_storyboard_thais/"),
]


def reecrire_valeur(valeur):
    """Réécrit une valeur local_file ; lève ValueError sur préfixe inconnu."""
    partes = []
    for part in valeur.split(";"):
        part = part.strip()
        if not part:
            continue
        p = part.replace("\\", "/")
        for ancien, nouveau in REGLES:
            if p.startswith(ancien):
                p = nouveau + p[len(ancien):]
                break
        else:
            if p.lower().startswith("sauvegardes"):
                raise ValueError(f"préfixe sauvegardes inconnu : {part!r}")
        partes.append(p)
    return "; ".join(partes)


def appliquer_reecriture(conn):
    """Applique la réécriture dans la connexion ; retourne les statistiques."""
    rows = conn.execute(
        "SELECT id, local_file FROM sources WHERE coalesce(local_file,'')<>''"
    ).fetchall()
    changes, inchanges, erreurs = 0, 0, []
    for identifiant, valeur in rows:
        try:
            nouvelle = reecrire_valeur(valeur)
        except ValueError as exc:
            erreurs.append(str(exc))
            continue
        if nouvelle != valeur:
            conn.execute("UPDATE sources SET local_file=? WHERE id=?",
                         (nouvelle, identifiant))
            changes += 1
        else:
            inchanges += 1
    if erreurs:
        raise ValueError("valeurs non réécrites : " + " | ".join(erreurs[:5]))
    return {"lues": len(rows), "changees": changes, "inchangees": inchanges}


def journaliser(conn):
    oc.journaliser(
        conn, "Migration d'organisation 2026-12-25",
        "Réécriture de sources.local_file (sources/ -> travail/sources/, "
        "cache_web/ -> tmp/cache_web/, sauvegardes/2026-12-23_annesso/ et "
        "sauvegardes/2026-12-24_storyboard_thais/ -> travail/...)",
        "Faite : chemins local_file alignés sur tmp/, travail/, tools/ ; "
        "dossiers déplacés ; backslashes normalisés",
        "Vérifier fichier_manquant=0 au prochain contrôle")


def verifier(avant, apres):
    """Compare deux bases : seules sources.local_file et research_log changent."""
    problemes = []
    for table in ("persons", "events", "relations", "evidence", "help_requests"):
        a = avant.execute(f"SELECT * FROM {table} ORDER BY id").fetchall()
        b = apres.execute(f"SELECT * FROM {table} ORDER BY id").fetchall()
        if a != b:
            problemes.append(f"table {table} modifiée")
    a = avant.execute("SELECT id, label, reference, url FROM sources ORDER BY id").fetchall()
    b = apres.execute("SELECT id, label, reference, url FROM sources ORDER BY id").fetchall()
    if a != b:
        problemes.append("sources hors local_file modifiées")
    logs_a = avant.execute("SELECT COUNT(*) FROM research_log").fetchone()[0]
    logs_b = apres.execute("SELECT COUNT(*) FROM research_log").fetchone()[0]
    if logs_b != logs_a + 1:
        problemes.append(f"research_log {logs_a} -> {logs_b} (attendu +1)")
    for conn, nom in ((apres, "après"),):
        if conn.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
            problemes.append(f"intégrité {nom}")
        if conn.execute("PRAGMA foreign_key_check").fetchall():
            problemes.append(f"clés étrangères {nom}")
    return problemes


def main():
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    mode, base = sys.argv[1], Path(sys.argv[2])
    if mode == "essai":
        if len(sys.argv) < 4:
            print(__doc__)
            return 2
        copie = Path(sys.argv[3])
        shutil.copyfile(base, copie)
        conn = sqlite3.connect(copie)
        with conn:
            stats = appliquer_reecriture(conn)
            journaliser(conn)
        avant = sqlite3.connect(f"file:{base}?mode=ro", uri=True)
        problemes = verifier(avant, conn)
        avant.close()
        conn.close()
        print("essai:", stats)
        print("problèmes:", problemes or "aucun")
        return 1 if problemes else 0
    if mode == "appliquer":
        agent = oc.nom_agent_defaut()
        agent = oc.exiger_droit_ecriture(base, agent)  # échec rapide, AVANT le verrou
        with oc.verrou_ecriture(base):
            sauvegarde = oc.sauvegarder(base, "migration-local_file")
            print("sauvegarde:", sauvegarde)
            oc.annoncer_journal(
                "rewrite_local_file_migration.py",
                f"ANNONCE : réécriture local_file sur {base.name}"
                f" (droit d'écriture de l'agent « {agent} », révocable dans"
                " l'onglet Agents d'arbre-gpui)",
                "en cours")
            conn = sqlite3.connect(base)
            try:
                with conn:
                    stats = appliquer_reecriture(conn)
                    journaliser(conn)
                avant = oc.ouvrir_lecture(sauvegarde)
                problemes = verifier(avant, conn)
                avant.close()
            finally:
                conn.close()
        oc.marquer_utilisation(base, agent)  # best effort, après écriture réussie
        oc.annoncer_journal(
            "rewrite_local_file_migration.py",
            f"réécriture local_file sur {base.name}",
            f"{stats['changees']} changées, {stats['inchangees']} inchangées ; "
            f"problèmes : {problemes or 'aucun'}")
        print("appliqué:", stats)
        print("problèmes:", problemes or "aucun")
        return 1 if problemes else 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
