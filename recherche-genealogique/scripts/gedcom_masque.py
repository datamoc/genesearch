#!/usr/bin/env python3
"""Hide probably living people in a GEDCOM export, then check the written file independently.

The rule that decides who is probably living is shared with the PDF report
(rapport_preuves.living_people). It works on names: a nickname or an allusion is not detected.
"""
import re
from datetime import date

from analyse_arbre import Tree
from i18n import tr
from rapport_preuves import fold, living_people


class FuiteDetectee(Exception):
    """A living person's name was found in the written file."""


def _aplati(texte) -> str:
    """Sans accents ni casse ; ponctuation et tirets réduits à une espace (« DUPONT-Léa_1999.jpg »)."""
    return " ".join(re.sub(r"[\W_]+", " ", fold(str(texte))).split())


class Masque:
    def __init__(self, db_path, actif: bool = True):
        self.vivants, self.motif = set(), None
        if not actif:
            return
        tree = Tree(str(db_path))
        try:
            self.vivants = living_people(tree, date.today().year)
            self.motif = self._motif(tree)
        finally:
            tree.db.close()  # Tree loads everything in __init__; release the file lock

    def _motif(self, tree):
        formes = set()
        for pid in self.vivants:
            p = tree.people[pid]
            prenoms, nom = _aplati(p["given_names"] or ""), _aplati(p["surname"] or "")
            formes.add(_aplati(p["full_name"]))
            if prenoms and nom:
                # Le premier prénom seul est la forme courante dans une note.
                for prenom in {prenoms, _aplati((p["given_names"] or "").split()[0])}:
                    formes |= {f"{prenom} {nom}", f"{nom} {prenom}"}
        # Au moins deux mots : un prénom ou un nom seul masquerait trop de choses.
        formes = sorted((f for f in formes if " " in f), key=len, reverse=True)
        return re.compile(r"\b(?:" + "|".join(map(re.escape, formes)) + r")\b") if formes else None

    def nomme_un_vivant(self, *textes) -> bool:
        return bool(self.motif) and any(self.motif.search(_aplati(t)) for t in textes if t)

    def texte(self, texte) -> str:
        """Le texte, ou un marqueur s'il nomme une personne probablement vivante."""
        if not texte:
            return ""
        return tr("exp.masked.note") if self.nomme_un_vivant(texte) else str(texte)

    def controler(self, chemin):
        """Seconde passe : relit le fichier écrit, sans rien savoir de la façon dont il l'a été.

        Les lignes NAME des fiches sont ignorées : un ancêtre mort peut porter le nom d'un vivant.
        """
        if not self.motif:
            return
        from gedcom_import import parse_records, read_text
        fuites = []

        def visiter(noeud, chemin_tags):
            tags = chemin_tags + [noeud["tag"]]
            if tags != ["INDI", "NAME"] and self.nomme_un_vivant(noeud["value"]):
                fuites.append("/".join(tags))
            for enfant in noeud["children"]:
                visiter(enfant, tags)

        for enregistrement in parse_records(read_text(chemin)):
            visiter(enregistrement, [])
        if fuites:
            raise FuiteDetectee(tr("exp.leak", n=len(fuites), where=", ".join(sorted(set(fuites)))))
