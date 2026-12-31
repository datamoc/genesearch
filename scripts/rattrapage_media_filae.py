#!/usr/bin/env python3
"""Rattrapage des médias Filae importés manuellement dans arbre.db.

Contexte (règle d'unicité des images du 31/12/2026, scripts/filae-api.md §1) :
les images Filae téléchargées manuellement ont un sources.local_file mais
souvent AUCUNE ligne media (donc pas de sha256) ni clé d'identité : le
connecteur Rust ne peut pas les détecter avant transfert. Ce script crée les
lignes media (avec sha256) et les liens media_people, et enregistre les
identités retrouvables hors ligne (paramètres filae.acte.<guid> /
filae.page.<guid> extraits de l'URL de la source).

Périmètre : sources dont le label ou l'url mentionne Filae, avec un
local_file image (jpg, jpeg, png, gif, webp, tif, tiff, bmp, pdf) présent sur
disque, et sans ligne media existante. Les sources d'arbre (local_file =
fichier .ged) sont ignorées.

Usage (pattern du projet, cf. rewrite_local_file_migration.py) :
  python scripts/rattrapage_media_filae.py essai BASE.db COPIE.db
  python scripts/rattrapage_media_filae.py appliquer BASE.db

« appliquer » exige le droit d'écriture standing de l'agent (portée « scripts »,
fichier <stem>.droits-agents.json à côté de la base, accordé/révoqué dans
l'onglet « Agents » d'arbre-gpui ; nom d'agent : variable d'environnement
ARBRE_AGENT ou nom du script), vérifié AVANT le verrou « un seul writer »
(échec rapide), puis prend le verrou, fait une sauvegarde SQLite dans tmp/ via
le socle, annonce l'opération dans le journal partagé, écrit en une
transaction, ajoute UNE entrée research_log et vérifie que seules media,
media_people, parametres et research_log changent (intégrité + clés étrangères
contrôlées).

Socle (phase 0) : scripts/outils_communs.py — droits d'écriture, verrou,
sauvegarde, journal, research_log. Porte vie privée (règle du 31/12/2026) appliquée aux liens
media_people : une personne écartée par peut_etre_echangee ne reçoit pas de
lien (comptés dans « liens_ecartes_vie_privee ») ; la ligne media est créée
quand même (l'image existe déjà localement, et son sha256 sert l'unicité).
"""
import os
import re
import sqlite3
import sys
from pathlib import Path

from hash_utils import sha256
import outils_communs as oc

ROOT = Path(__file__).resolve().parent.parent

EXTENSIONS_IMAGE = (".jpg", ".jpeg", ".png", ".gif", ".webp",
                    ".tif", ".tiff", ".bmp", ".pdf")
MIME = {
    ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".png": "image/png",
    ".gif": "image/gif", ".webp": "image/webp", ".tif": "image/tiff",
    ".tiff": "image/tiff", ".bmp": "image/bmp", ".pdf": "application/pdf",
}
GUID = r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"
RE_ACTE = re.compile(r"(?:idActe|acteId|actGuid)=(" + GUID + r")", re.I)
RE_PAGE = re.compile(r"(?:pageId|pageGuid)=(" + GUID + r")", re.I)


def chemin_disque(chemin):
    """Chemin absolu sur disque : les local_file relatifs partent de la racine."""
    p = Path(chemin)
    return p if p.is_absolute() else ROOT / p


def sources_candidates(conn):
    """Sources Filae avec image locale présente, sans ligne media."""
    rows = conn.execute(
        "SELECT id, label, url, local_file FROM sources "
        "WHERE (label LIKE '%Filae%' OR url LIKE '%filae.com%') "
        "AND coalesce(local_file,'')<>'' "
        "AND NOT EXISTS (SELECT 1 FROM media m WHERE m.source_id = sources.id) "
        "ORDER BY id"
    ).fetchall()
    candidats, ignores = [], []
    for identifiant, label, url, local_file in rows:
        chemins = [p.strip() for p in local_file.split(";") if p.strip()]
        images = [p for p in chemins
                  if p.lower().endswith(EXTENSIONS_IMAGE)
                  and chemin_disque(p).exists()]
        if not images:
            ignores.append((identifiant, label, "pas d'image présente sur disque"))
            continue
        if len(images) > 1:
            ignores.append((identifiant, label,
                            f"plusieurs images ({len(images)}) : première retenue"))
        candidats.append((identifiant, label, url or "", images[0]))
    return candidats, ignores


def identites_url(url):
    """Identifiants Filae retrouvables dans l'URL (acte, page)."""
    acte = RE_ACTE.search(url or "")
    page = RE_PAGE.search(url or "")
    return (acte.group(1).lower() if acte else None,
            page.group(1).lower() if page else None)


def personnes_de_la_source(conn, source_id):
    """Personnes reliées à la source via evidence (événement ou relation)."""
    personnes = set()
    for (person_id,) in conn.execute(
        "SELECT ev.person_id FROM evidence e JOIN events ev ON ev.id = e.event_id "
        "WHERE e.source_id = ?", (source_id,)):
        personnes.add(person_id)
    for a, b in conn.execute(
        "SELECT r.person_a, r.person_b FROM evidence e "
        "JOIN relations r ON r.id = e.relation_id WHERE e.source_id = ?",
        (source_id,)):
        personnes.update((a, b))
    return sorted(personnes)


def appliquer_rattrapage(conn):
    """Crée les lignes media, les liens et les identités ; retourne les stats."""
    candidats, ignores = sources_candidates(conn)
    stats = {"sources": len(candidats), "media_crees": 0, "liens_personnes": 0,
             "liens_ecartes_vie_privee": 0,
             "identites_acte": 0, "identites_page": 0, "ignores": len(ignores)}
    for index, (source_id, label, url, chemin) in enumerate(candidats, 1):
        empreinte = sha256(chemin_disque(chemin))
        extension = os.path.splitext(chemin)[1].lower()
        curseur = conn.execute(
            "INSERT INTO media (source_id, filename, original_filename, sha256,"
            " media_type, mime_type) VALUES (?,?,?,?, 'original', ?)",
            (source_id, chemin, os.path.basename(chemin), empreinte,
             MIME.get(extension)))
        media_id = curseur.lastrowid
        stats["media_crees"] += 1
        for person_id in personnes_de_la_source(conn, source_id):
            if not oc.peut_etre_echangee(conn, person_id):
                # Porte vie privée : pas de nouveau lien document <-> personne
                # écartée (née après 1900 sans décès prouvé A, ou vivante).
                stats["liens_ecartes_vie_privee"] += 1
                continue
            conn.execute(
                "INSERT OR IGNORE INTO media_people (media_id, person_id, role)"
                " VALUES (?,?, 'document')", (media_id, person_id))
            stats["liens_personnes"] += 1
        acte, page = identites_url(url)
        for cle, valeur in ((f"filae.acte.{acte}", acte), (f"filae.page.{page}", page)):
            if valeur:
                conn.execute(
                    "INSERT INTO parametres (cle, valeur) VALUES (?, ?)"
                    " ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
                    (cle, str(media_id)))
                stats["identites_acte" if cle.startswith("filae.acte") else "identites_page"] += 1
        if index % 50 == 0:
            print(f"  … {index}/{len(candidats)} sources traitées", flush=True)
    return stats, ignores


def journaliser(conn, stats):
    oc.journaliser(
        conn, "Rattrapage médias Filae",
        "Création des lignes media (sha256) et liens media_people pour les images"
        " Filae importées manuellement ; identités filae.acte/filae.page"
        " retrouvables dans les URL ; porte vie privée sur les liens",
        f"Faite : {stats['media_crees']} media créés, "
        f"{stats['liens_personnes']} liens personnes, "
        f"{stats['liens_ecartes_vie_privee']} liens écartés (vie privée), "
        f"{stats['identites_acte']} identités acte, {stats['identites_page']} page ; "
        f"{stats['ignores']} sources ignorées",
        "Le connecteur détectera ces images par sha256 avant tout stockage")


def verifier(avant, apres):
    """Seules media, media_people, parametres et research_log changent."""
    problemes = []
    for table in ("persons", "events", "relations", "evidence", "sources"):
        a = avant.execute(f"SELECT * FROM {table} ORDER BY id").fetchall()
        b = apres.execute(f"SELECT * FROM {table} ORDER BY id").fetchall()
        if a != b:
            problemes.append(f"table {table} modifiée")
    logs_a = avant.execute("SELECT COUNT(*) FROM research_log").fetchone()[0]
    logs_b = apres.execute("SELECT COUNT(*) FROM research_log").fetchone()[0]
    if logs_b != logs_a + 1:
        problemes.append(f"research_log {logs_a} -> {logs_b} (attendu +1)")
    if apres.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
        problemes.append("intégrité après")
    if apres.execute("PRAGMA foreign_key_check").fetchall():
        problemes.append("clés étrangères après")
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
        import shutil
        copie = Path(sys.argv[3])
        shutil.copyfile(base, copie)
        conn = sqlite3.connect(copie)
        with conn:
            stats, ignores = appliquer_rattrapage(conn)
            journaliser(conn, stats)
        avant = sqlite3.connect(f"file:{base}?mode=ro", uri=True)
        problemes = verifier(avant, conn)
        avant.close()
        conn.close()
        print("essai:", stats)
        for identifiant, label, raison in ignores[:10]:
            print(f"  ignoré #{identifiant} {label[:60]} : {raison}")
        print("problèmes:", problemes or "aucun")
        return 1 if problemes else 0
    if mode == "appliquer":
        agent = oc.nom_agent_defaut()
        agent = oc.exiger_droit_ecriture(base, agent)  # échec rapide, AVANT le verrou
        with oc.verrou_ecriture(base):
            sauvegarde = oc.sauvegarder(base, "rattrapage-media")
            print("sauvegarde:", sauvegarde)
            oc.annoncer_journal(
                "rattrapage_media_filae.py",
                f"ANNONCE : rattrapage médias Filae sur {base.name}"
                f" (droit d'écriture de l'agent « {agent} », révocable dans"
                " l'onglet Agents d'arbre-gpui)",
                "en cours")
            conn = sqlite3.connect(base)
            try:
                with conn:
                    stats, ignores = appliquer_rattrapage(conn)
                    journaliser(conn, stats)
                avant = oc.ouvrir_lecture(sauvegarde)
                problemes = verifier(avant, conn)
                avant.close()
            finally:
                conn.close()
        oc.marquer_utilisation(base, agent)  # best effort, après écriture réussie
        oc.annoncer_journal(
            "rattrapage_media_filae.py",
            f"rattrapage médias Filae sur {base.name}",
            f"{stats['media_crees']} media, {stats['liens_personnes']} liens, "
            f"{stats['liens_ecartes_vie_privee']} écartés (vie privée) ; "
            f"problèmes : {problemes or 'aucun'}")
        print("appliqué:", stats)
        for identifiant, label, raison in ignores[:10]:
            print(f"  ignoré #{identifiant} {label[:60]} : {raison}")
        print("problèmes:", problemes or "aucun")
        return 1 if problemes else 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
