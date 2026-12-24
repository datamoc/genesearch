#!/usr/bin/env python3
"""Enregistre un lot de découvertes (JSON) dans la base d'enquête, en une seule transaction.

Usage : python consigner.py arbre.db lot.json [--essai]

Le lot contient, tous facultatifs :
  "sources"     {"cle": {"label": "...", "url": "...", "reference": "..."}}
  "personnes"   {"cle": {"id": 12}}  ou  {"cle": {"prenoms": "...", "nom": "...", "sexe": "M"}}
  "evenements"  [[personne, nature, date, lieu, source, niveau, note], ...]
  "filiations"  [[parent, enfant, source, niveau, note], ...]
  "unions"      [[personne, personne, source, niveau, note], ...]
  "journal"     [[base, requete, periode, resultat, suite], ...]

Une valeur existante n'est jamais remplacée : une date différente devient une preuve notée [ECART].
Un homonyme né à 5 ans près (ou sans date) bloque le lot ; ajouter "homonyme_verifie": true à la
personne, ou donner son "id", après vérification. --essai annule tout à la fin.
"""
import json
import re
import sqlite3
import sys
from pathlib import Path

from analyse_arbre import year
from gedcom_relation_evidence import relation_claim


class Lot:
    def __init__(self, db, data):
        self.db, self.data = db, data
        self.sources, self.people = {}, {}
        self.last = self.one("SELECT coalesce(max(id), 0) FROM persons")[0]  # le lot ne se compare pas à lui-même

    def one(self, sql, *args):
        return self.db.execute(sql, args).fetchone()

    def insert(self, table, **values):
        columns = ", ".join(values)
        marks = ", ".join("?" * len(values))
        return self.db.execute(f"INSERT INTO {table}({columns}) VALUES ({marks})", tuple(values.values())).lastrowid

    def name(self, key):
        return self.one("SELECT full_name FROM persons WHERE id = ?", self.people[key])[0]

    def proof(self, claim, source, level, note, **target):
        self.insert("evidence", claim=claim, source_id=self.sources[source], certainty=level,
                    reader="assistant IA", notes=note, **target)

    def add_sources(self):
        for key, s in self.data.get("sources", {}).items():
            row = self.one("SELECT id FROM sources WHERE label = ? AND url IS ?", s["label"], s.get("url"))
            if row:
                self.sources[key] = row[0]
                continue
            self.sources[key] = self.insert("sources", label=s["label"], url=s.get("url"), reference=s.get("reference"))
            self.db.execute("UPDATE sources SET consulted = date('now') WHERE id = ?", (self.sources[key],))

    def namesakes(self, person, born):
        rows = self.db.execute(
            "SELECT p.id, p.full_name, (SELECT date FROM events WHERE person_id = p.id AND kind = 'naissance' LIMIT 1) "
            "FROM persons p WHERE upper(p.surname) = upper(?) AND p.id <= ?", (person["nom"], self.last)).fetchall()
        wanted = set(person["prenoms"].lower().split())
        for i, full, date in rows:
            words = set(re.findall(r"\w+", full.lower()))
            if wanted <= words and (not born or not year(date) or abs(born - year(date)) <= 5):
                yield f"n°{i} {full} ({date or 'sans date'})"

    def add_people(self):
        births = {e[0]: year(e[2]) for e in self.data.get("evenements", []) if e[1] == "naissance"}
        blocked = []
        for key, p in self.data.get("personnes", {}).items():
            if "id" in p:
                if not self.one("SELECT 1 FROM persons WHERE id = ?", p["id"]):
                    raise ValueError(f"personne n°{p['id']} inconnue")
                self.people[key] = p["id"]
                continue
            twins = [] if p.get("homonyme_verifie") else list(self.namesakes(p, births.get(key)))
            if twins:
                blocked.append(f"{key} ressemble à : {', '.join(twins)}")
                continue
            self.people[key] = self.insert("persons", full_name=f"{p['prenoms']} {p['nom']}", given_names=p["prenoms"],
                                           surname=p["nom"], sex=p["sexe"], notes="Ajouté par consigner.py")
        if blocked:
            raise ValueError("homonymes à vérifier\n  " + "\n  ".join(blocked))

    def add_events(self):
        for key, kind, date, place, source, level, note in self.data.get("evenements", []):
            person = self.people[key]
            row = self.one("SELECT id, date FROM events WHERE person_id = ? AND kind = ? "
                           "ORDER BY date IS NOT ?, id LIMIT 1", person, kind, date)
            if row and row[1] and row[1] != "Y" and row[1] != date:
                note = f"[ECART] la base indique {row[1]}. {note or ''}".strip()
                print(f"écart : {self.name(key)}, {kind} : base {row[1]}, source {date}")
            if not row:
                event = self.insert("events", person_id=person, kind=kind, date=date, place=place)
            else:
                event = row[0]
                if not row[1] or row[1] == "Y":
                    self.db.execute("UPDATE events SET date = ? WHERE id = ?", (date, event))
                self.db.execute("UPDATE events SET place = ? WHERE id = ? AND coalesce(place, '') = ''", (place, event))
            self.proof(f"{self.name(key)} : {kind} {date or ''} {place or ''}".strip(), source, level, note, event_id=event)

    def link(self, a, b, kind, source, level, note):
        pa, pb = self.people[a], self.people[b]
        row = self.one("SELECT id FROM relations WHERE kind = ? AND ((person_a = ? AND person_b = ?) "
                       "OR (kind = 'époux' AND person_a = ? AND person_b = ?))", kind, pa, pb, pb, pa)
        if not row and kind == "parent":
            sex = self.one("SELECT sex FROM persons WHERE id = ?", pa)[0]
            if self.one("SELECT 1 FROM relations r JOIN persons p ON p.id = r.person_a "
                        "WHERE r.kind = 'parent' AND r.person_b = ? AND p.sex = ?", pb, sex):
                raise ValueError(f"{self.name(b)} a déjà un parent de sexe {sex}")
        relation = row[0] if row else self.insert("relations", person_a=pa, person_b=pb, kind=kind)
        self.proof(relation_claim(kind, self.name(a), self.name(b)), source, level, note, relation_id=relation)

    def run(self):
        self.add_sources()
        self.add_people()
        self.add_events()
        for parent, child, *rest in self.data.get("filiations", []):
            self.link(parent, child, "parent", *rest)
        for a, b, *rest in self.data.get("unions", []):
            self.link(a, b, "époux", *rest)
        for base, query, period, result, following in self.data.get("journal", []):
            i = self.insert("research_log", base=base, query=query, period=period, result=result, next_step=following)
            self.db.execute("UPDATE research_log SET searched_on = date('now') WHERE id = ?", (i,))


def main():
    args = [a for a in sys.argv[1:] if a != "--essai"]
    if len(args) != 2 or not Path(args[0]).is_file():
        print(__doc__, file=sys.stderr)
        return 2
    sys.stdout.reconfigure(encoding="utf-8")
    db = sqlite3.connect(args[0])
    db.execute("PRAGMA foreign_keys = ON")
    lot = Lot(db, json.loads(Path(args[1]).read_text(encoding="utf-8")))
    try:
        lot.run()
    except (ValueError, KeyError, sqlite3.Error) as error:
        db.rollback()
        print(f"Rien n'a été enregistré : {error}", file=sys.stderr)
        return 1
    if "--essai" in sys.argv:
        db.rollback()
        print("Essai réussi, rien n'a été enregistré.")
    else:
        db.commit()
        print(f"Enregistré : {len(lot.people)} personnes concernées.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
