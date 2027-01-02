"""Catalogue local des documents en ligne, sans dépendance à arbre-gpui.

Usage (depuis le skill ou le dépôt) :
  python catalogue_documents.py [--base CHEMIN] etat
  python catalogue_documents.py [--base CHEMIN] chercher MOT [MOT...]
  python catalogue_documents.py [--base CHEMIN] a-lire [--depot D] [--serie S] [--annee AAAA]
  python catalogue_documents.py [--base CHEMIN] importer FICHIER.jsonl \
      [--accepter-ecriture] [--agent NOM]

Le chemin peut aussi venir de ARBRE_DOCUMENTS_DB (ou DOCUMENTS_DB). Sans option,
le script cherche travail/documents.db depuis le dossier courant. Les lectures
ouvrent SQLite en mode=ro et ne créent jamais le schéma. Seul importer écrit,
avec verrou, copie avant import et journal_documents. Dans le dépôt, le socle et
le droit « scripts » sont exigés ; hors dépôt, --accepter-ecriture est requis.

La recherche plain texte porte sur les titres, cotes et textes déjà enregistrés
dans vues.texte ; elle ne lance aucun OCR. Un indice OCR ou index est une piste,
pas une preuve : la relecture de l'acte original reste nécessaire.
"""
import argparse
import contextlib
import hashlib
import json
import os
import re
import sqlite3
import sys
import unicodedata
import zipfile
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path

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
CREATE TABLE IF NOT EXISTS journal_documents(
  id INTEGER PRIMARY KEY, searched_on TEXT NOT NULL, agent TEXT NOT NULL,
  outil TEXT NOT NULL, cle TEXT NOT NULL, vue INTEGER, resultat TEXT NOT NULL,
  maj TEXT NOT NULL DEFAULT (datetime('now','localtime')));
CREATE TABLE IF NOT EXISTS document_acces(
  cle TEXT PRIMARY KEY, cle_document TEXT NOT NULL REFERENCES documents(cle),
  type TEXT NOT NULL, url TEXT, fichier TEXT, note TEXT);
"""
# « registre.zip!/image.jpg » : une image dans une archive. Seul le zip est ouvert.
ARCHIVES = (".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".cbz")
CHAMPS_DOC = ("depot", "serie", "titre", "cote", "debut", "fin", "url", "nb_vues", "statut", "note")
CHAMPS_VUE = ("url_image", "fichier", "sha256", "texte", "nature", "lecteur", "source_id")


def base_par_defaut():
    """Choisis une base existante, sans toucher au disque pour les lectures."""
    for variable in ("ARBRE_DOCUMENTS_DB", "DOCUMENTS_DB"):
        valeur = os.environ.get(variable)
        if valeur and valeur.strip():
            return Path(valeur).expanduser()
    dossiers = [
        Path.cwd() / "travail" / "documents.db",
        Path.cwd() / "documents.db",
        Path(__file__).resolve().parent.parent / "travail" / "documents.db",
    ]
    for candidat in dossiers:
        if candidat.is_file():
            return candidat
    return dossiers[0]


def ouvrir(base, ecriture=False):
    """Ouvre en lecture seule par défaut ; seul l'import explicite l'écriture."""
    base = Path(base)
    if not ecriture:
        if not base.is_file():
            raise FileNotFoundError(
                f"catalogue introuvable : {base}. Utilise --base ou ARBRE_DOCUMENTS_DB."
            )
        # as_uri échappe les caractères du chemin ; mode=ro interdit toute écriture.
        return sqlite3.connect(base.resolve().as_uri() + "?mode=ro", uri=True, timeout=30)
    base.parent.mkdir(parents=True, exist_ok=True)
    connexion = sqlite3.connect(str(base), timeout=30)
    connexion.executescript(SCHEMA)
    return connexion


def _racine_catalogue(base):
    base = Path(base).resolve()
    return base.parent.parent if base.parent.name == "travail" else base.parent


def _trouver_socle(base):
    """Retrouve uniquement le socle de la racine de ce catalogue."""
    racine = _racine_catalogue(base)
    dossier = racine / "scripts"
    if not (dossier / "outils_communs.py").is_file():
        return None, None
    if str(dossier) not in sys.path:
        sys.path.insert(0, str(dossier))
    import outils_communs

    return outils_communs, racine / "arbre.db"


@contextlib.contextmanager
def _verrou_local(base):
    """Verrou inter-processus autonome, compatible avec le socle Python."""
    chemin = Path(str(base) + ".verrou")
    chemin.parent.mkdir(parents=True, exist_ok=True)
    with chemin.open("a+b") as fichier:
        fichier.seek(0, os.SEEK_END)
        if fichier.tell() == 0:
            fichier.write(b"\0")
            fichier.flush()
        fichier.seek(0)
        try:
            try:
                import msvcrt

                msvcrt.locking(fichier.fileno(), msvcrt.LK_NBLCK, 1)
            except ImportError:
                import fcntl

                fcntl.flock(fichier.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as erreur:
            raise RuntimeError(
                f"base déjà ouverte en écriture par un autre processus : {base}"
            ) from erreur
        try:
            yield
        finally:
            fichier.seek(0)
            try:
                import msvcrt

                msvcrt.locking(fichier.fileno(), msvcrt.LK_UNLCK, 1)
            except ImportError:
                import fcntl

                fcntl.flock(fichier.fileno(), fcntl.LOCK_UN)


def _sauvegarde_locale(base):
    """Copie SQLite autonome avant un import ; retourne None pour une nouvelle base."""
    base = Path(base)
    if not base.is_file():
        return None
    dossier = base.parent / "tmp"
    dossier.mkdir(parents=True, exist_ok=True)
    horodatage = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S_%f")
    destination = dossier / f"{base.stem}_{horodatage}_avant-import-catalogue.db"
    source = ouvrir(base)
    cible = sqlite3.connect(destination)
    try:
        with cible:
            source.backup(cible)
        integrite = cible.execute("PRAGMA integrity_check").fetchone()[0]
        if integrite != "ok":
            raise RuntimeError(f"sauvegarde incomplète ({integrite}) : {destination}")
    except Exception:
        destination.unlink(missing_ok=True)
        raise
    finally:
        cible.close()
        source.close()
    return destination


def executer_import(base, chemin, agent, accepter_ecriture=False):
    """Exécute un import autorisé, avec socle si présent ou protections locales."""
    socle, base_principale = _trouver_socle(base)
    if socle is not None and base_principale.is_file():
        # Dans le dépôt, le droit « scripts » reste obligatoire, même avec le drapeau.
        agent = socle.exiger_droit_ecriture(base_principale, agent)
    elif not accepter_ecriture:
        raise ValueError(
            "écriture refusée sans droit du socle : relance avec --accepter-ecriture "
            "et --agent NOM pour une installation autonome du skill"
        )
    agent = (agent or Path(sys.argv[0]).stem).strip()
    if not agent or len(agent) > 100 or any(ord(c) < 32 or ord(c) == 127 for c in agent):
        raise ValueError("nom d'agent invalide (1 à 100 caractères sans contrôle)")
    base = Path(base)
    base.parent.mkdir(parents=True, exist_ok=True)
    if socle is not None:
        verrou = socle.verrou_ecriture(base)

        def sauvegarde():
            if not base.is_file():
                return None
            return socle.sauvegarder(
                base, "import-catalogue", dossier=base.parent / "tmp"
            )

    else:
        verrou = _verrou_local(base)
        sauvegarde = lambda: _sauvegarde_locale(base)
    with verrou:
        copie = sauvegarde()
        with closing(ouvrir(base, ecriture=True)) as connexion:
            importer(connexion, chemin, agent)
        if socle is not None and base_principale.is_file():
            socle.marquer_utilisation(base_principale, agent)
    return copie


def normaliser(texte):
    if not texte:
        return ""
    decompose = unicodedata.normalize("NFKD", str(texte))
    return "".join(c for c in decompose if not unicodedata.combining(c)).casefold()


def mots_recherche(mots):
    return [mot for mot in re.split(r"[\s\-''’,]+", normaliser(" ".join(mots))) if mot]


def correspond(mots, texte):
    texte = normaliser(texte)
    return all(mot in texte for mot in mots)


def chercher(connexion, mots):
    """Recherche dans les textes stockés, jamais en relançant un OCR."""
    mots = mots_recherche(mots)
    if not mots:
        return []
    colonnes = "d.cle, d.cote, d.titre, d.debut, v.vue, v.nature, v.fichier, v.source_id, v.texte"
    lignes = []
    cles_avec_vue = set()
    requete_vues = connexion.execute(
        f"SELECT {colonnes} FROM documents d JOIN vues v ON v.cle=d.cle "
        "WHERE v.texte IS NOT NULL AND trim(v.texte) <> ''"
    )
    for ligne in requete_vues:
        if correspond(mots, ligne[8]):
            lignes.append(ligne)
            cles_avec_vue.add(ligne[0])
    requete_documents = connexion.execute(
        "SELECT d.cle, d.cote, d.titre, d.debut, NULL, NULL, NULL, NULL, NULL FROM documents d"
    )
    for ligne in requete_documents:
        if ligne[0] in cles_avec_vue:
            continue
        if correspond(mots, " ".join(str(ligne[i] or "") for i in (0, 1, 2))):
            lignes.append(ligne)
    return sorted(lignes, key=lambda ligne: (ligne[3] or "", ligne[0], ligne[4] if ligne[4] is not None else -1))


def a_lire(connexion, depot=None, serie=None, annee=None):
    serie_like = f"%{serie}%" if serie else None
    return connexion.execute(
        "SELECT cle, cote, titre, debut, fin, url FROM documents "
        "WHERE statut IN ('a_lire','partiel') "
        "AND (?1 IS NULL OR lower(depot)=lower(?1)) "
        "AND (?2 IS NULL OR serie LIKE ?2) "
        "AND (?3 IS NULL OR (debut GLOB '[0-9][0-9][0-9][0-9]*' "
        "AND cast(substr(debut,1,4) AS integer)<=?3 "
        "AND coalesce(fin,debut) GLOB '[0-9][0-9][0-9][0-9]*' "
        "AND cast(substr(coalesce(fin,debut),1,4) AS integer)>=?3)) "
        "ORDER BY debut",
        (depot, serie_like, annee),
    ).fetchall()


def etat(connexion):
    return connexion.execute(
        "SELECT depot, serie, statut, count(*), min(debut), max(fin) FROM documents "
        "GROUP BY depot, serie, statut ORDER BY depot, serie, statut"
    ).fetchall()


def enregistrer(base, table, cles, champs, ligne):
    """Ajoute ou complète une ligne ; un champ absent n'efface rien."""
    donnees = {c: ligne[c] for c in champs if ligne.get(c) is not None}
    valeurs_cles = [ligne[c] for c in cles]
    if table == "documents":
        existe = base.execute(
            "SELECT 1 FROM documents WHERE cle=?", valeurs_cles
        ).fetchone()
        if existe:
            if donnees:
                affectations = ", ".join(f"{c}=?" for c in donnees)
                base.execute(
                    f"UPDATE documents SET {affectations}, "
                    "maj=datetime('now','localtime') WHERE cle=?",
                    list(donnees.values()) + valeurs_cles,
                )
            return
        manquants = [c for c in ("depot", "titre") if ligne.get(c) is None]
        if manquants:
            raise ValueError(
                f"nouveau document {ligne['cle']} : champs requis manquants : {', '.join(manquants)}"
            )
    noms = [*cles, *donnees]
    maj = ", ".join(f"{c}=excluded.{c}" for c in donnees)
    suite = f"DO UPDATE SET {maj}, maj=datetime('now','localtime')" if maj else "DO NOTHING"
    base.execute(
        f"INSERT INTO {table}({','.join(noms)}) "
        f"VALUES({','.join('?' for _ in noms)}) "
        f"ON CONFLICT({','.join(cles)}) {suite}",
        valeurs_cles + list(donnees.values()),
    )


def separer_archive(nom):
    """« archive.zip!/image.jpg » -> (archive, image) ; (nom, None) sinon."""
    for m in re.finditer("!/", nom):
        if nom[: m.start()].lower().endswith(ARCHIVES):
            return nom[: m.start()], nom[m.end() :]
    return nom, None


def chemin_local(base, nom):
    """Chemin d'un fichier local existant, relatif à la racine du catalogue ou absolu."""
    texte = str(nom).strip()
    if not texte:
        raise ValueError("fichier vide")
    if "://" in texte:
        raise ValueError(
            "fichier doit être un chemin local ; utilise url_image "
            f"pour une ressource en ligne : {nom}"
        )
    # Le simple accès à \\serveur\partage enverrait l'identité Windows à ce serveur.
    if texte.replace("\\", "/").startswith("//"):
        raise ValueError(f"chemin réseau refusé, utilise une lettre de lecteur : {nom}")
    if re.match(r"^[A-Za-z]:($|[^/\\])", texte):
        raise ValueError(
            f"chemin de lecteur relatif refusé, utilise un chemin absolu : {nom}"
        )
    candidat = Path(texte).expanduser()
    if not candidat.is_absolute():
        candidat = _racine_catalogue(base) / candidat
    candidat = candidat.resolve()
    if not candidat.is_file():
        raise FileNotFoundError(f"fichier introuvable : {nom}")
    return candidat


def sha256_fichier(base, nom):
    """SHA-256 d'un fichier local ou d'une image dans un zip.

    None pour une image dans une archive d'un autre format : elle est notée
    sans être vérifiée. Les ressources en ligne restent dans url_image.
    """
    archive, image = separer_archive(str(nom).strip())
    candidat = chemin_local(base, archive)
    empreinte = hashlib.sha256()

    def lire(flux):
        for bloc in iter(lambda: flux.read(64 * 1024), b""):
            empreinte.update(bloc)
        return empreinte.hexdigest()

    if image is None:
        with candidat.open("rb") as flux:
            return lire(flux)
    if not image or "\\" in image or {"", ".", ".."} & set(image.split("/")):
        raise ValueError(f"nom d'image invalide dans l'archive : {nom}")
    if not archive.lower().endswith((".zip", ".cbz")):
        return None
    with zipfile.ZipFile(candidat) as contenu:
        if image not in contenu.namelist():
            raise FileNotFoundError(f"image absente de l'archive : {nom}")
        with contenu.open(image) as flux:
            return lire(flux)


def noter_archive(base, cle, nom):
    """Archive locale du document entier ; même nom = même archive, déplacée."""
    if not str(nom).lower().endswith(ARCHIVES):
        raise ValueError(f"archive : extension attendue parmi {', '.join(ARCHIVES)} : {nom}")
    chemin_local(base, nom)
    nom = str(nom).strip().replace("\\", "/")
    base.execute(
        "INSERT INTO document_acces(cle,cle_document,type,fichier) VALUES (?,?,'archive',?) "
        "ON CONFLICT(cle) DO UPDATE SET fichier=excluded.fichier",
        (f"{cle}#archive:{nom.rsplit('/', 1)[-1]}", cle, nom),
    )


def importer(base, chemin, agent="script"):
    with open(chemin, encoding="utf-8") as flux, base:
        for brut in filter(str.strip, flux):
            ligne = json.loads(brut)
            if "vue" not in ligne:
                enregistrer(base, "documents", ("cle",), CHAMPS_DOC, ligne)
                if ligne.get("archive"):
                    noter_archive(base, ligne["cle"], ligne["archive"])
                numero = None
                resultat = "document"
            else:
                if ligne.get("fichier"):
                    calcule = sha256_fichier(base, ligne["fichier"])
                    ligne["sha256"] = calcule or ligne.get("sha256")
                enregistrer(base, "vues", ("cle", "vue"), CHAMPS_VUE, ligne)
                numero = ligne["vue"]
                if ligne.get("resultat") in ("trouve", "aucun_resultat"):
                    resultat = ligne["resultat"]
                elif any(
                    ligne.get(champ) is not None
                    for champ in ("texte", "fichier", "url_image", "sha256", "nature", "source_id")
                ):
                    resultat = "trouve"
                else:
                    resultat = "aucun_resultat"
            base.execute(
                "INSERT INTO journal_documents"
                "(searched_on,agent,outil,cle,vue,resultat) VALUES (?,?,?,?,?,?)",
                (
                    datetime.now(timezone.utc).strftime("%Y-%m-%d"),
                    agent,
                    "importer",
                    ligne["cle"],
                    numero,
                    resultat,
                ),
            )


def afficher(lignes, json_sortie=False):
    lignes = list(lignes)
    if json_sortie:
        print(json.dumps(lignes, ensure_ascii=False, default=str))
        return
    if not lignes:
        print("aucun résultat dans le catalogue (ce n'est pas une absence dans les archives)")
        return
    for ligne in lignes:
        print(" | ".join("" if valeur is None else str(valeur) for valeur in ligne))


def main(argv=None):
    analyse = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    analyse.add_argument("--base", type=Path, help="chemin de documents.db")
    analyse.add_argument("--json", action="store_true", help="sortie JSON pour les agents")
    analyse.add_argument(
        "--accepter-ecriture",
        action="store_true",
        help="autorise un import autonome hors socle du dépôt",
    )
    analyse.add_argument(
        "--agent",
        default=os.environ.get("ARBRE_AGENT") or Path(sys.argv[0]).stem,
        help="nom de l'agent inscrit dans journal_documents",
    )
    ordres = analyse.add_subparsers(dest="ordre", required=True)
    ordres.add_parser("etat")
    ordres.add_parser("chercher").add_argument("mots", nargs="+")
    a_lire_parser = ordres.add_parser("a-lire")
    a_lire_parser.add_argument("--depot")
    a_lire_parser.add_argument("--serie")
    a_lire_parser.add_argument("--annee")
    ordres.add_parser("importer").add_argument("fichier", type=Path)
    args = analyse.parse_args(argv)
    base = args.base or base_par_defaut()
    try:
        if args.ordre == "importer":
            copie = executer_import(base, args.fichier, args.agent, args.accepter_ecriture)
            with closing(ouvrir(base)) as connexion:
                afficher(etat(connexion), args.json)
            if copie is not None:
                print(f"sauvegarde : {copie}", file=sys.stderr)
            return 0
        with closing(ouvrir(base)) as connexion:
            if args.ordre == "etat":
                lignes = etat(connexion)
            elif args.ordre == "chercher":
                lignes = chercher(connexion, args.mots)
            else:
                lignes = a_lire(connexion, args.depot, args.serie, args.annee)
            afficher(lignes, args.json)
        return 0
    except (OSError, RuntimeError, sqlite3.Error, ValueError) as erreur:
        print(f"erreur : {erreur}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
