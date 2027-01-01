#!/usr/bin/env python3
"""Sortir de tmp/ les images de preuve et renseigner sources.local_file.

Une image de preuve ne doit pas vivre dans un répertoire temporaire. Le « Mur
des actes » (arbre-gpui/src/records.rs) montre les images de
sources.local_file (chemins séparés par « ; », relatifs au dossier de la
base), sinon retombe sur tmp/cache_web/images/<registre>/NNN.jpg déduit de
l'url, de la référence et du label. Règles appliquées à toutes les sources :

  1. sans image présente, mais servie par le cache : COPIE des pages vers
     travail/sources/registres/<registre>/NNN.jpg ;
  2. chemin de local_file dans tmp/ : copie vers travail/sources/captures/
     (ou registres/ pour le cache) et remplacement du chemin ;
  3. sans image présente, référence citant des captures existantes (chemin, ou
     nom de fichier présent dans travail/sources/ ou tmp/) : copie si dans
     tmp/, puis local_file ;
  4. « dossier/a.jpg; b.jpg » avec b.jpg dans le dossier de a.jpg : chemin
     corrigé ;
  5. --images FICHIER : [{"source_id": int, "fichiers": ["travail/..."]}].

Les fichiers sont copiés, jamais déplacés, écrasés ni supprimés (contenus
comparés par sha256). Seuls sources.local_file et research_log changent.

Usage :
  python scripts/migrer_preuves_vers_travail.py essai BASE.db COPIE.db
  python scripts/migrer_preuves_vers_travail.py appliquer BASE.db
  options : --images FICHIER.json  --rapport RAPPORT.json

« essai » n'écrit que la copie de base et le rapport (rien dans travail/).
« appliquer » exige le droit d'écriture « scripts » de l'agent (ARBRE_AGENT ou
nom du script), prend le verrou, sauvegarde la base, copie les fichiers puis
écrit la base en une transaction.
"""
import argparse
import json
import os
import re
import shutil
import sqlite3
import sys
from pathlib import Path

from hash_utils import sha256
import outils_communs as oc

AGENT_JOURNAL = "migrer_preuves_vers_travail.py"
# Mêmes extensions que le Mur des actes.
EXTENSIONS_IMAGE = (".jpg", ".jpeg", ".png", ".gif", ".webp", ".tif")
RE_FICHIER_CITE = re.compile(
    r"""[^\s;,«»"'`()\[\]{}:=<>|*?!…]+\.(?:jpe?g|png|gif|webp|tif)(?!\w)""", re.I)
# Noms trop génériques pour être identifiés sans dossier (012.jpg, v2.png…).
RE_NOM_GENERIQUE = re.compile(
    r"^(?:v|vue|p|page|img|image|crop|full|zoom|scan)?[_ -]?\d{0,4}$", re.I)


# ---------------------------------------------------------------------------
# Règle du Mur des actes (portage de records.rs)
# ---------------------------------------------------------------------------

def pages_citees(texte, mot):
    """« images 21 (bas) et 22 (haut) sur 25 » -> [21, 22] ; « image 3/42 » -> [3]."""
    if mot not in texte:
        return None
    reste = re.split(r"[/,]", texte.split(mot, 1)[1])[0].split(" sur ")[0]
    nombres = [int(n) for n in re.findall(r"[0-9]+", reste)]
    if not nombres:
        return None
    suite = len(nombres) > 1 and nombres[1] == nombres[0] + 1
    return nombres[:2] if suite else nombres[:1]


def pages_registre(url, reference, label):
    """(registre, pages) déduits de l'adresse et de la cote, ou None."""
    if not url or "ark:/" not in url:
        return None
    parties = url.split("ark:/", 1)[1].split("/")[1:]
    if not parties:
        return None
    registre = re.split(r"[?#]", parties[0])[0]
    if not re.fullmatch(r"[A-Za-z0-9.]+", registre) or ".." in registre:
        return None

    def citees(mots):
        for texte in (reference, label):
            for mot in mots:
                pages = pages_citees(texte or "", mot)
                if pages:
                    return pages
        return None

    page = parties[3] if len(parties) > 3 else ""
    if not re.fullmatch(r"[0-9]+", page):
        pages = citees(("vues ", "vue ", "images ", "image "))
        return (registre, pages) if pages else None
    pages = citees(("images ",))
    return registre, pages if pages and pages[0] == int(page) else [int(page)]


def page_en_cache(dossier, registre, page):
    """Fichier du cache pour une page : 012.jpg ou FRAD…_012.jpg, sinon None."""
    depot = dossier / "tmp" / "cache_web" / "images" / registre
    if not depot.is_dir():
        depot = dossier / "cache_web" / "images" / registre
    chemin = depot / f"{page:03}.jpg"
    if chemin.is_file():
        return chemin
    if not depot.is_dir():
        return None
    return next(iter(sorted(depot.glob(f"*_{page:03}.jpg"))), None)


# ---------------------------------------------------------------------------
# Plan des copies et des nouveaux local_file (aucune écriture)
# ---------------------------------------------------------------------------

def est_image(chemin):
    return chemin.lower().endswith(EXTENSIONS_IMAGE)


def decouper(local_file):
    return [p.strip().replace("\\", "/") for p in (local_file or "").split(";") if p.strip()]


class Plan:
    """Copies à faire et valeurs de local_file, calculées sans rien écrire."""

    def __init__(self, dossier):
        self.dossier = Path(dossier).resolve()
        self.copies = {}       # destination relative -> (origine, sha256)
        self.changements = {}  # source_id -> nouveau local_file
        self.regles = {f"regle_{n}": set() for n in range(1, 6)}
        self.anomalies = []    # {"source_id", "probleme", "detail"}
        self._index = None
        self._empreintes = {}

    def signaler(self, source_id, probleme, detail):
        self.anomalies.append(
            {"source_id": source_id, "probleme": probleme, "detail": str(detail)})

    def empreinte(self, chemin):
        cle = str(chemin)
        if cle not in self._empreintes:
            self._empreintes[cle] = sha256(chemin)
        return self._empreintes[cle]

    def relatif(self, chemin):
        """Chemin relatif au dossier de la base, ou None s'il en sort."""
        absolu = Path(os.path.abspath(self.dossier / chemin))
        try:
            return absolu.relative_to(self.dossier).as_posix()
        except ValueError:
            return None

    def present(self, chemin):
        return chemin in self.copies or (self.dossier / chemin).is_file()

    def a_image(self, chemins):
        return any(est_image(p) and self.present(p) for p in chemins)

    def reserver(self, origine, sous_dossier, noms):
        """Destination pour une copie : premier nom libre ou de même contenu."""
        empreinte = self.empreinte(origine)
        base, extension = os.path.splitext(noms[-1])
        for nom in (*noms, f"{base}_{empreinte[:8]}{extension}", f"{base}_{empreinte}{extension}"):
            relatif = f"{sous_dossier}/{nom}"
            existant = self.dossier / relatif
            if relatif in self.copies:
                if self.copies[relatif][1] == empreinte:
                    return relatif
            elif not existant.exists():
                self.copies[relatif] = (Path(origine), empreinte)
                return relatif
            elif existant.is_file() and self.empreinte(existant) == empreinte:
                return relatif
        raise RuntimeError(f"aucun nom libre pour {origine} dans {sous_dossier}")

    def hors_tmp(self, chemin):
        """Chemin durable pour un fichier du dossier de la base (copie si tmp/)."""
        parties = chemin.split("/")
        if parties[0].lower() not in ("tmp", "cache_web"):
            return chemin
        origine = self.dossier / chemin
        if "cache_web/images/" in chemin and len(parties) >= 2:
            return self.reserver(origine, f"travail/sources/registres/{parties[-2]}",
                                 [parties[-1]])
        noms = [parties[-1]]
        if len(parties) > 2:
            noms.append(f"{parties[-2]}_{parties[-1]}")
        if len(parties) > 2 and RE_NOM_GENERIQUE.match(Path(parties[-1]).stem):
            noms = noms[1:]
        return self.reserver(origine, "travail/sources/captures", noms)

    def copier_page(self, registre, page, origine):
        noms = [f"{page:03}.jpg"]
        if origine.name != noms[0]:
            noms.append(origine.name)
        return self.reserver(origine, f"travail/sources/registres/{registre}", noms)

    # -- règle 3 -----------------------------------------------------------

    def index_images(self):
        """nom de fichier -> chemins relatifs, pour travail/sources/ et tmp/."""
        if self._index is None:
            self._index = {}
            for racine in ("travail/sources", "tmp"):
                for courant, _sous, fichiers in os.walk(self.dossier / racine):
                    for nom in fichiers:
                        if est_image(nom):
                            relatif = Path(courant, nom).relative_to(self.dossier).as_posix()
                            self._index.setdefault(nom.lower(), []).append(relatif)
        return self._index

    def resoudre_citation(self, source_id, cite, voisins):
        """Fichier désigné par la référence, ou None (signalé si ambigu).

        Un nom nu est d'abord cherché dans `voisins` : dossiers des chemins
        déjà cités, puis cache du registre de la source.
        """
        cite = cite.replace("\\", "/").lstrip("./")
        if "/" in cite:
            for prefixe in ("", "tmp/", "travail/", "travail/sources/"):
                relatif = self.relatif(prefixe + cite)
                if relatif and (self.dossier / relatif).is_file():
                    voisins.insert(0, Path(relatif).parent.as_posix())
                    return relatif
            self.signaler(source_id, "capture citée introuvable", cite)
            return None
        for voisin in voisins:
            if (self.dossier / voisin / cite).is_file():
                return f"{voisin}/{cite}"
        candidats = sorted(self.index_images().get(cite.lower(), []))
        if not candidats:
            return None
        durables = [c for c in candidats if c.startswith("travail/")]
        candidats = durables or candidats
        contenus = {self.empreinte(self.dossier / c) for c in candidats}
        if RE_NOM_GENERIQUE.match(Path(cite).stem) or len(contenus) > 1:
            self.signaler(source_id, "nom cité ambigu",
                          f"{cite} : {len(candidats)} fichier(s), ex. {candidats[0]}")
            return None
        return candidats[0]

    # -- une source --------------------------------------------------------

    def traiter(self, source_id, label, url, reference, local_file, fournis):
        chemins = decouper(local_file)

        # Règle 4 : nom nu à chercher dans le dossier d'un autre chemin.
        for i, chemin in enumerate(chemins):
            if (self.dossier / chemin).exists():
                continue
            for autre in chemins:
                voisin = (Path(autre).parent / chemin).as_posix()
                if "/" in autre and (self.dossier / voisin).is_file():
                    chemins[i] = voisin
                    self.regles["regle_4"].add(source_id)
                    break

        # Règle 2 : chemins situés dans tmp/.
        for i, chemin in enumerate(chemins):
            relatif = self.relatif(chemin)
            if not relatif or relatif.split("/")[0].lower() not in ("tmp", "cache_web"):
                continue
            if (self.dossier / relatif).is_file():
                chemins[i] = self.hors_tmp(relatif)
                self.regles["regle_2"].add(source_id)
            else:
                self.signaler(source_id, "fichier de tmp/ absent", chemin)

        def ajouter(chemin, regle):
            if chemin not in chemins:
                chemins.append(chemin)
                self.regles[regle].add(source_id)

        # Règle 5 : fichiers désignés explicitement.
        for fichier in fournis:
            relatif = self.relatif(fichier)
            if relatif and (self.dossier / relatif).is_file():
                ajouter(self.hors_tmp(relatif), "regle_5")
            else:
                self.signaler(source_id, "fichier --images absent ou hors dossier", fichier)

        if not self.a_image(chemins):
            # Règle 1 : pages servies par le cache.
            registre_pages = pages_registre(url, reference, label)
            if registre_pages:
                registre, pages = registre_pages
                trouvees = [(n, page_en_cache(self.dossier, registre, n)) for n in pages]
                for page, origine in trouvees:
                    if origine:
                        ajouter(self.copier_page(registre, page, origine), "regle_1")
                manquantes = [n for n, origine in trouvees if not origine]
                if manquantes and len(manquantes) < len(pages):
                    self.signaler(source_id, "pages absentes du cache",
                                  f"{registre} : {manquantes}")
            # Règle 3 : captures citées par la référence.
            voisins = ([f"tmp/cache_web/images/{registre_pages[0]}"]
                       if registre_pages else [])
            for cite in RE_FICHIER_CITE.findall(reference or ""):
                trouve = self.resoudre_citation(source_id, cite, voisins)
                if trouve:
                    ajouter(self.hors_tmp(trouve), "regle_3")
        else:
            for cite in RE_FICHIER_CITE.findall(reference or ""):
                if cite.replace("\\", "/").startswith("tmp/") and self.present(cite):
                    self.signaler(source_id,
                                  "capture tmp/ citée, source déjà illustrée (non reprise)", cite)

        if chemins != decouper(local_file):
            self.changements[source_id] = "; ".join(chemins)
        return self.a_image(chemins)


def charger_images(fichier):
    """{source_id: [fichiers]} depuis le JSON de --images."""
    if not fichier:
        return {}
    fournis = {}
    for entree in json.loads(Path(fichier).read_text(encoding="utf-8-sig")):
        fournis.setdefault(int(entree["source_id"]), []).extend(entree["fichiers"])
    return fournis


def planifier(conn, dossier, fournis):
    plan = Plan(dossier)
    preuves_a = {ligne[0] for ligne in conn.execute(
        "SELECT source_id FROM evidence WHERE certainty='A'")}
    sans_image, connues = [], set()
    for source_id, label, url, reference, local_file in conn.execute(
            "SELECT id, label, url, reference, local_file FROM sources ORDER BY id").fetchall():
        connues.add(source_id)
        if not plan.traiter(source_id, label, url, reference, local_file,
                            fournis.get(source_id, [])):
            sans_image.append({"source_id": source_id, "label": label, "url": url,
                               "preuve_A": source_id in preuves_a})
    for source_id in sorted(set(fournis) - connues):
        plan.signaler(source_id, "source_id de --images inconnue", "")
    return plan, sans_image


def rapport_de(plan, sans_image):
    return {
        "comptes": {
            "sources_par_regle": {r: len(ids) for r, ids in plan.regles.items()},
            "sources_modifiees": len(plan.changements),
            "fichiers_a_copier": len(plan.copies),
            "octets_a_copier": sum(o.stat().st_size for o, _ in plan.copies.values()),
            "sans_image": len(sans_image),
            "sans_image_avec_preuve_A": sum(s["preuve_A"] for s in sans_image),
            "anomalies": len(plan.anomalies),
        },
        "sources_par_regle": {r: sorted(ids) for r, ids in plan.regles.items()},
        "changements": plan.changements,
        "copies": {d: str(o) for d, (o, _) in plan.copies.items()},
        "anomalies": plan.anomalies,
        "sans_image": sans_image,
    }


# ---------------------------------------------------------------------------
# Écriture
# ---------------------------------------------------------------------------

def copier_fichiers(plan):
    """Copie sans jamais écraser (création exclusive) et vérifie le contenu."""
    for relatif, (origine, empreinte) in plan.copies.items():
        cible = plan.dossier / relatif
        cible.parent.mkdir(parents=True, exist_ok=True)
        try:
            with origine.open("rb") as lecture, cible.open("xb") as ecriture:
                shutil.copyfileobj(lecture, ecriture)
        except FileExistsError:
            pass  # apparu entre-temps : accepté seulement si identique
        if sha256(cible) != empreinte:
            raise RuntimeError(f"contenu différent après copie : {cible}")


def ecrire_base(conn, plan, rapport):
    comptes = rapport["comptes"]
    conn.executemany("UPDATE sources SET local_file = ? WHERE id = ?",
                     [(valeur, sid) for sid, valeur in plan.changements.items()])
    oc.journaliser(
        conn, "Migration des images de preuve vers travail/",
        "Copie des images de tmp/ (cache et captures) vers travail/sources/ et"
        " mise à jour de sources.local_file",
        f"Faite : {comptes['sources_modifiees']} sources modifiées, "
        f"{comptes['fichiers_a_copier']} fichiers copiés ; par règle "
        f"{comptes['sources_par_regle']} ; {comptes['sans_image']} sources sans image "
        f"(dont {comptes['sans_image_avec_preuve_A']} avec preuve A)",
        "Retrouver les images des sources encore sans image (voir le rapport JSON)")


def verifier(avant, apres):
    """Seuls sources.local_file et research_log (+1) changent."""
    problemes = []
    tables = [t for (t,) in avant.execute(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
        " AND sql NOT LIKE 'CREATE VIRTUAL%'")]
    for table in tables:
        if table == "research_log":
            continue
        colonnes = [c[1] for c in avant.execute(f'PRAGMA table_info("{table}")')
                    if not (table == "sources" and c[1] == "local_file")]
        requete = 'SELECT {} FROM "{}"'.format(
            ", ".join(f'"{c}"' for c in colonnes), table)
        if (sorted(map(repr, avant.execute(requete)))
                != sorted(map(repr, apres.execute(requete)))):
            problemes.append(f"table {table} modifiée")
    compter = "SELECT COUNT(*) FROM research_log"
    logs_a = avant.execute(compter).fetchone()[0]
    logs_b = apres.execute(compter).fetchone()[0]
    if logs_b != logs_a + 1:
        problemes.append(f"research_log {logs_a} -> {logs_b} (attendu +1)")
    if apres.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
        problemes.append("intégrité après")
    nouvelles = (set(apres.execute("PRAGMA foreign_key_check"))
                 - set(avant.execute("PRAGMA foreign_key_check")))
    if nouvelles:
        problemes.append("clés étrangères après")
    return problemes


def terminer(rapport, chemin_rapport, problemes):
    rapport["problemes"] = problemes
    chemin_rapport.parent.mkdir(parents=True, exist_ok=True)
    chemin_rapport.write_text(
        json.dumps(rapport, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(rapport["comptes"], ensure_ascii=False, indent=2))
    print("rapport:", chemin_rapport)
    print("problèmes:", problemes or "aucun")
    return 1 if problemes else 0


def essai(base, copie, images, chemin_rapport):
    if copie.resolve() == base.resolve():
        raise SystemExit("la copie doit différer de la base")
    source, cible = oc.ouvrir_lecture(base), sqlite3.connect(copie)
    try:
        source.backup(cible)
        plan, sans_image = planifier(cible, base.parent, charger_images(images))
        rapport = rapport_de(plan, sans_image)
        with cible:
            ecrire_base(cible, plan, rapport)
        problemes = verifier(source, cible)
    finally:
        source.close()
        cible.close()
    return terminer(rapport, chemin_rapport or Path(f"{copie}.rapport.json"), problemes)


def appliquer(base, images, chemin_rapport):
    agent = oc.exiger_droit_ecriture(base, oc.nom_agent_defaut())  # AVANT le verrou
    fournis = charger_images(images)
    with oc.verrou_ecriture(base):
        sauvegarde = oc.sauvegarder(base, "migration-preuves")
        print("sauvegarde:", sauvegarde)
        oc.annoncer_journal(
            AGENT_JOURNAL,
            f"ANNONCE : migration des images de preuve sur {base.name}"
            f" (droit d'écriture de l'agent « {agent} »)", "en cours")
        conn = sqlite3.connect(base)
        try:
            plan, sans_image = planifier(conn, base.parent, fournis)
            rapport = rapport_de(plan, sans_image)
            copier_fichiers(plan)
            with conn:
                ecrire_base(conn, plan, rapport)
            avant = oc.ouvrir_lecture(sauvegarde)
            try:
                problemes = verifier(avant, conn)
            finally:
                avant.close()
        finally:
            conn.close()
    oc.marquer_utilisation(base, agent)
    oc.annoncer_journal(
        AGENT_JOURNAL, f"migration des images de preuve sur {base.name}",
        f"{rapport['comptes']['sources_modifiees']} sources, "
        f"{rapport['comptes']['fichiers_a_copier']} fichiers ; "
        f"problèmes : {problemes or 'aucun'}")
    defaut = base.parent / "travail" / f"migration_preuves_{sauvegarde.stem}.json"
    return terminer(rapport, chemin_rapport or defaut, problemes)


def main(argv=None):
    analyseur = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    analyseur.add_argument("mode", choices=("essai", "appliquer"))
    analyseur.add_argument("base", type=Path)
    analyseur.add_argument("copie", type=Path, nargs="?")
    analyseur.add_argument("--images")
    analyseur.add_argument("--rapport", type=Path)
    args = analyseur.parse_args(argv)
    if not args.base.is_file():
        analyseur.error(f"base introuvable : {args.base}")
    if args.mode == "essai":
        if not args.copie:
            analyseur.error("essai : COPIE.db requise")
        return essai(args.base, args.copie, args.images, args.rapport)
    if args.copie:
        analyseur.error("appliquer : pas de COPIE")
    return appliquer(args.base.resolve(), args.images, args.rapport)


if __name__ == "__main__":
    sys.exit(main())
