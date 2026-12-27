#!/usr/bin/env python3
"""Recherche plein-texte multi-mots (insensible à la casse et aux accents) dans arbre.db.

Fonctionne dans toute langue (ex. dispense, consanguinitatis, Ehedispens, illegitimate,
judgement, tuteur, veuve, témoin…). Par défaut tous les mots doivent être présents (ET) ;
utiliser --ou pour chercher au moins un des mots (OU).

Usage :
  python grep_base.py MOT [MOT...] [--base arbre.db] [--ou] [--table ALL|persons|events|evidence|sources|research_log] [--limit 50]
"""
import argparse
import sqlite3
import sys
import unicodedata
from pathlib import Path

TABLES = ("persons", "events", "evidence", "sources", "research_log")


def fold(text: str) -> str:
    norm = unicodedata.normalize("NFD", text or "")
    return "".join(c for c in norm if unicodedata.category(c) != "Mn").lower()


def excerpt(text: str, terms, width: int = 180) -> str:
    flat = " ".join((text or "").split())
    folded = fold(flat)
    pos = min((folded.find(t) for t in terms if t in folded), default=0)
    start = max(0, pos - 40)
    snippet = flat[start:start + width]
    return ("…" if start > 0 else "") + snippet + ("…" if start + width < len(flat) else "")


def search_db(db_path: Path, words, match_any: bool = False, table: str = "all", limit: int = 50):
    terms = [fold(w) for w in words if w.strip()]
    if not terms:
        return [], 0

    def matches(blob: str) -> bool:
        f = fold(blob)
        return any(t in f for t in terms) if match_any else all(t in f for t in terms)

    con = sqlite3.connect(f"{db_path.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()
    wanted = TABLES if table == "all" else (table,)
    hits = []

    if "persons" in wanted:
        for pid, name, notes in cur.execute("SELECT id, full_name, notes FROM persons"):
            blob = f"{name or ''} {notes or ''}"
            if matches(blob):
                hits.append(("persons", f"P#{pid} {name}", excerpt(blob, terms)))

    if "events" in wanted:
        for eid, pid, kind, date, place, details in cur.execute(
            "SELECT id, person_id, kind, date, place, details FROM events"
        ):
            blob = f"{kind or ''} {date or ''} {place or ''} {details or ''}"
            if matches(blob):
                hits.append(("events", f"E#{eid} (P#{pid}, {kind})", excerpt(blob, terms)))

    if "evidence" in wanted:
        for evid, eid, rid, sid, cert, claim, notes in cur.execute(
            "SELECT id, event_id, relation_id, source_id, certainty, claim, notes FROM evidence"
        ):
            blob = f"{claim or ''} {notes or ''}"
            if matches(blob):
                ref = f"EV#{evid} [{cert}] src#{sid}"
                if eid:
                    ref += f" E#{eid}"
                if rid:
                    ref += f" R#{rid}"
                hits.append(("evidence", ref, excerpt(blob, terms)))

    if "sources" in wanted:
        for sid, label, ref, url in cur.execute("SELECT id, label, reference, url FROM sources"):
            blob = f"{label or ''} {ref or ''} {url or ''}"
            if matches(blob):
                hits.append(("sources", f"SRC#{sid}", excerpt(blob, terms)))

    if "research_log" in wanted:
        for lid, day, base, query, result, nxt in cur.execute(
            "SELECT id, searched_on, base, query, result, next_step FROM research_log"
        ):
            blob = f"{base or ''} {query or ''} {result or ''} {nxt or ''}"
            if matches(blob):
                hits.append(("research_log", f"LOG#{lid} ({day})", excerpt(blob, terms)))

    con.close()
    return hits[:limit], len(hits)


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mots", nargs="+", help="Mots ou expressions à rechercher")
    p.add_argument("--base", type=Path, default=Path("arbre.db"))
    p.add_argument("--ou", action="store_true", help="Au moins un mot (défaut : tous les mots)")
    p.add_argument("--table", choices=("all",) + TABLES, default="all")
    p.add_argument("--limit", type=int, default=50)
    o = p.parse_args(argv)

    hits, total = search_db(o.base, o.mots, match_any=o.ou, table=o.table, limit=o.limit)
    mode = "OU" if o.ou else "ET"
    print(f"{total} résultat(s) ({mode} : {', '.join(o.mots)})")
    for tbl, ref, text in hits:
        print(f"  [{tbl}] {ref} — {text}")
    if total > len(hits):
        print(f"  … et {total - len(hits)} autre(s) (voir --limit).")
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
