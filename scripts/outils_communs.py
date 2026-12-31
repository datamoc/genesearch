#!/usr/bin/env python3
"""Socle commun des scripts Python du projet (phase 0, 31/12/2026).

But : les scripts doivent rester utilisables quand l'application arbre-gpui
n'est pas disponible (le skill recherche-genealogique est le point d'entrée
principal), tout en appliquant les MÊMES règles que le connecteur Rust
(arbre-gpui/src/filae/) :

- **porte vie privée** (règle de Michel du 31/12/2026, `peut_etre_echangee`) :
  née APRÈS 1900 → écartée sauf décès enregistré dans la base avec une
  preuve de niveau A (acte lu) ; née en 1900 ou avant (ou sans date de
  naissance) → écartée si peut-être vivante (fenêtre de 111 ans) ou note
  privée ; sans aucune date → écartée. Miroir de `may_be_sent` (mod.rs).
- **un seul writer** : `verrou_ecriture` (verrou inter-processus sur un
  fichier `.verrou` à côté de la base).
- **sauvegarde horodatée avant toute écriture** : `sauvegarder` (backup
  SQLite dans tmp/, intégrité vérifiée).
- **research_log** : `journaliser` (une ligne par opération).
- **journal partagé multi-agents** : `annoncer_journal` (travail/filae_journal.md,
  annonce AVANT d'agir).
- **cadence documents** : `CadenceDocument` — 1 document (téléchargement ou
  envoi) toutes les 10 secondes (règle du 31/12/2026).
- **unicité des images** : `media_connu` / `page_connue` / `acte_connu` /
  `contenu_connu` / `enregistrer_identite` (paramètres filae.media/page/acte,
  sha256 des media).

Usage : `from outils_communs import ...` (même dossier que les scripts).
Tests : `python scripts/test_outils_communs.py`.
"""
import contextlib
import os
import sqlite3
import time
import unicodedata
from datetime import datetime, timezone
from pathlib import Path

from hash_utils import sha256  # ré-exporté pour les scripts
from droits_agents import (  # ré-exportés pour les scripts
    accorder_droit, droit_accorde, exiger_droit_ecriture, liste_agents,
    marquer_utilisation, nom_agent_defaut, revoquer_droit,
)

ROOT = Path(__file__).resolve().parent.parent
JOURNAL = ROOT / "travail" / "filae_journal.md"

# Règle vie privée (miroir de arbre-gpui/src/filae/mod.rs et privacy.rs).
PRIVATE_BIRTH_YEAR = 1900
LIVING_WINDOW_YEARS = 111

# Cadence des transferts de documents (règle de Michel du 31/12/2026).
DOCUMENT_PACE_SECONDS = 10


# ---------------------------------------------------------------------------
# Base : lecture seule, écriture verrouillée
# ---------------------------------------------------------------------------

def ouvrir_lecture(base):
    """Ouvre la base en lecture seule (URI mode=ro)."""
    return sqlite3.connect(f"file:{Path(base).resolve()}?mode=ro", uri=True)


def _verrouiller_fichier(fichier):
    """Verrou exclusif non bloquant (Windows msvcrt, sinon fcntl)."""
    try:
        import msvcrt
        msvcrt.locking(fichier.fileno(), msvcrt.LK_NBLCK, 1)
    except ImportError:
        import fcntl
        fcntl.flock(fichier.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)


def _deverrouiller_fichier(fichier):
    try:
        import msvcrt
        fichier.seek(0)
        msvcrt.locking(fichier.fileno(), msvcrt.LK_UNLCK, 1)
    except ImportError:
        import fcntl
        fcntl.flock(fichier.fileno(), fcntl.LOCK_UN)


@contextlib.contextmanager
def verrou_ecriture(base):
    """Verrou « un seul writer » sur la base (fichier `<base>.verrou`).

    Lève RuntimeError si un autre processus tient déjà le verrou. Le verrou
    porte sur l'octet 0 ; le fichier est créé garni d'un octet par O_EXCL
    (msvcrt.locking refuse une région au-delà de la fin du fichier, et
    Windows interdit jusqu'à la LECTURE d'une région verrouillée par un
    autre processus — d'où l'absence de toute lecture ici). Le verrou est
    relâché à la sortie du bloc (ou à la mort du processus) : pas de verrou
    périmé.
    """
    chemin = Path(str(base) + ".verrou")
    try:
        fd = os.open(chemin, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        try:
            os.write(fd, b"\0")
        finally:
            os.close(fd)
    except FileExistsError:
        pass  # le fichier existe déjà, garni de son octet
    with open(chemin, "r+b") as fichier:
        fichier.seek(0)
        try:
            _verrouiller_fichier(fichier)
        except OSError as exc:
            raise RuntimeError(
                f"base déjà ouverte en écriture par un autre processus : {base}"
            ) from exc
        try:
            yield
        finally:
            fichier.seek(0)
            _deverrouiller_fichier(fichier)


# ---------------------------------------------------------------------------
# Sauvegarde avant écriture, research_log, journal partagé
# ---------------------------------------------------------------------------

def aujourd_hui():
    """Date ISO du jour (UTC), comme les autres écritures du projet."""
    return datetime.now(timezone.utc).strftime("%Y-%m-%d")


def sauvegarder(base, motif, dossier=None):
    """Sauvegarde SQLite horodatée avant une écriture.

    Nommage aligné sur le connecteur Rust : `<stem>_<AAAAMMJJ_HHMMSS>_avant-<motif>.db`.
    L'intégrité de la copie est vérifiée. Retourne le chemin de la copie.
    `dossier` permet de rediriger la copie (tests) ; défaut : tmp/ du projet.
    """
    base = Path(base)
    horodatage = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S")
    dossier = Path(dossier) if dossier else ROOT / "tmp"
    destination = dossier / f"{base.stem}_{horodatage}_avant-{motif}.db"
    destination.parent.mkdir(parents=True, exist_ok=True)
    source = ouvrir_lecture(base)
    cible = sqlite3.connect(destination)
    try:
        with cible:
            source.backup(cible)
        integrite = cible.execute("PRAGMA integrity_check").fetchone()[0]
    finally:
        cible.close()
        source.close()
    if integrite != "ok":
        raise RuntimeError(f"sauvegarde incomplète ({integrite}) : {destination}")
    return destination


def journaliser(conn, base_nom, query, result, next_step=""):
    """Une ligne research_log pour l'opération (dans la transaction appelante)."""
    conn.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)"
        " VALUES (?,?,?,?,?,?)",
        (aujourd_hui(), base_nom, query, "", result, next_step),
    )


def annoncer_journal(agent, recherche, resultat, chemin=None):
    """Ajoute une ligne au journal partagé multi-agents (annonce AVANT d'agir).

    `chemin` permet de rediriger le journal (tests) ; défaut : travail/filae_journal.md.
    """
    chemin = Path(chemin) if chemin else JOURNAL
    heure = datetime.now(timezone.utc).strftime("%H:%M")
    chemin.parent.mkdir(parents=True, exist_ok=True)
    if not chemin.exists():
        chemin.write_text(
            "# Journal des consultations Filae\n\n"
            "| Heure | Agent | Recherche | Résultat |\n|---|---|---|---|\n",
            encoding="utf-8",
        )
    with chemin.open("a", encoding="utf-8") as journal:
        journal.write(f"| {heure} | {agent} | {recherche} | {resultat} |\n")


# ---------------------------------------------------------------------------
# Cadence des transferts de documents
# ---------------------------------------------------------------------------

class CadenceDocument:
    """Espace les transferts de documents (téléchargements ou envois).

    Règle de Michel du 31/12/2026 : 1 document toutes les 10 secondes.
    """

    def __init__(self, pace=DOCUMENT_PACE_SECONDS):
        self.pace = pace
        self._dernier = None

    def attendre(self):
        """À appeler AVANT chaque transfert de document."""
        if self._dernier is not None:
            ecoule = time.monotonic() - self._dernier
            if ecoule < self.pace:
                time.sleep(self.pace - ecoule)
        self._dernier = time.monotonic()


# ---------------------------------------------------------------------------
# Porte vie privée (miroir fidèle de may_be_sent, mod.rs)
# ---------------------------------------------------------------------------

def _normaliser(texte):
    """Miroir de model::normalize : NFKD, sans marques combinatoires, minuscules."""
    decompose = unicodedata.normalize("NFKD", texte or "")
    return "".join(c for c in decompose if not unicodedata.combining(c)).lower()


def _plier(texte):
    """Miroir de privacy::fold : NFD, sans marques combinatoires, minuscules."""
    decompose = unicodedata.normalize("NFD", texte or "")
    return "".join(c for c in decompose if not unicodedata.combining(c)).lower()


def extraire_annee(date):
    """Miroir de model::extract_year : premier groupe de 4 chiffres, sinon
    la chaîne entière si elle fait au plus 4 chiffres."""
    if not date:
        return None
    index = 0
    while index < len(date):
        if date[index] not in "0123456789":
            index += 1
            continue
        debut = index
        while index < len(date) and date[index] in "0123456789":
            index += 1
        if index - debut == 4:
            return int(date[debut:index])
    trimmed = date.strip()
    if trimmed and len(trimmed) <= 4 and all(c in "0123456789" for c in trimmed):
        return int(trimmed)
    return None


# Kinds normalisés (miroir de is_birth_kind / is_death_kind / is_death_event).
_KINDS_NAISSANCE_LIFE_DATES = ("naissance", "birth", "birt")
_KINDS_DECES_PROUVE = ("deces", "death", "deat", "inhumation", "burial", "succession")
# Kinds BRUTS exacts (miroir de privacy::life_status, match sur la chaîne brute).
_KINDS_DECES_STATUT = ("décès", "inhumation", "succession", "death", "burial")
_KINDS_NAISSANCE_STATUT = ("naissance", "baptême", "birth")


def _mort_prouvee(conn, events):
    """Un événement de décès avec une preuve de niveau A (acte lu)."""
    for event_id, kind, _date in events:
        if _normaliser(kind) in _KINDS_DECES_PROUVE:
            for (certainty,) in conn.execute(
                "SELECT certainty FROM evidence WHERE event_id = ?", (event_id,)
            ):
                if (certainty or "").strip().upper() == "A":
                    return True
    return False


def peut_etre_echangee(conn, person_id):
    """Porte vie privée (règle de Michel du 31/12/2026) — miroir de may_be_sent.

    Née APRÈS 1900 : il faut un décès enregistré avec une preuve de niveau A.
    Née en 1900 ou avant (ou sans date de naissance) : écartée si peut-être
    vivante (fenêtre de 111 ans) ou note privée. Sans aucune date : écartée.
    """
    events = conn.execute(
        "SELECT id, kind, date FROM events WHERE person_id = ? ORDER BY id",
        (person_id,),
    ).fetchall()
    row = conn.execute("SELECT notes FROM persons WHERE id = ?", (person_id,)).fetchone()
    notes = row[0] if row else None

    # life_dates : dates de naissance (kinds normalisés) jointes par « | ».
    naissances = [
        date for _id, kind, date in events
        if date and _normaliser(kind) in _KINDS_NAISSANCE_LIFE_DATES
    ]
    birth_year = extraire_annee(" | ".join(naissances)) if naissances else None
    if birth_year is not None and birth_year > PRIVATE_BIRTH_YEAR:
        return _mort_prouvee(conn, events)

    # life_status : kinds bruts exacts.
    has_death = any(kind in _KINDS_DECES_STATUT for _id, kind, _date in events)
    annees = [
        extraire_annee(date)
        for _id, kind, date in events
        if kind in _KINDS_NAISSANCE_STATUT and date
    ]
    annees = [annee for annee in annees if annee is not None]
    birth_year_statut = min(annees) if annees else None
    plie = _plier(notes) if notes else ""
    marked_private = (not has_death) and ("[prive" in plie or "#apriv" in plie)
    cutoff = datetime.now(timezone.utc).year - LIVING_WINDOW_YEARS
    maybe_living = marked_private or (
        not has_death and (birth_year_statut is None or birth_year_statut >= cutoff)
    )
    return not maybe_living


# ---------------------------------------------------------------------------
# Unicité des images (miroir des couches du connecteur Rust)
# ---------------------------------------------------------------------------

def parametre(conn, cle):
    """Valeur d'un paramètre, ou None."""
    row = conn.execute("SELECT valeur FROM parametres WHERE cle = ?", (cle,)).fetchone()
    return row[0] if row else None


def media_connu(conn, guid):
    """Couche 1 : ce média Filae a déjà été synchronisé."""
    return parametre(conn, f"filae.media.{guid}") is not None


def page_connue(conn, page_id):
    """Couche 2 : cette page Filae est déjà connue."""
    return parametre(conn, f"filae.page.{page_id}") is not None


def acte_connu(conn, acte_id):
    """Couche 2 : cet acte Filae est déjà connu."""
    return parametre(conn, f"filae.acte.{acte_id}") is not None


def contenu_connu(conn, empreinte):
    """Couche 3 : ce contenu (sha256) est déjà en base."""
    row = conn.execute(
        "SELECT 1 FROM media WHERE sha256 = ? LIMIT 1", (empreinte,)
    ).fetchone()
    return row is not None


def enregistrer_identite(conn, cle, valeur):
    """Enregistre une identité (filae.media/page/acte.<guid>) dans parametres."""
    conn.execute(
        "INSERT INTO parametres (cle, valeur) VALUES (?, ?)"
        " ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
        (cle, str(valeur)),
    )
