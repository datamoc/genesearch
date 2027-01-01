#!/usr/bin/env python3
"""Tell the stories of places and people: read and write the v0.15.0 tables.

Usage: python recits.py <base.db> <command> [options]   (--help lists the commands)
Same rules as the connector of arbre-gpui, for use when the application is closed.
Stdlib only.
"""
import argparse
import json
import re
import sqlite3
import sys
import time
from datetime import datetime
from pathlib import Path, PureWindowsPath

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from migrate_v0130_to_v0140 import derived_bounds  # noqa: E402
from schema_utils import fold, get_conn  # noqa: E402
from semantic_dates import normalize_date_input  # noqa: E402

# Word used on the command line: (table, column of chronicle_evidence).
ELEMENTS = {
    "recit": ("stories", "story_id"),
    "participation": ("story_people", "story_person_id"),
    "lieu": ("places", "place_id"),
    "occupation": ("person_places", "person_place_id"),
}
DELETABLE = {name: table for name, (table, _) in ELEMENTS.items()}
DELETABLE.update(etape="story_places", preuve="chronicle_evidence")
# What still uses an element: deleting it would lose these links silently.
CITATIONS = {
    "lieu": [("person_places", "place_id"), ("story_places", "place_id"), ("events", "place_id"),
             ("places", "parent_place_id"), ("union_details", "place_id")],
    "recit": [("stories", "parent_story_id")],
}
STANCES = {"soutient": "supports", "contredit": "contradicts", "neutre": "neutral"}
MONTHS = ("JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC")  # GEDCOM
IMAGES = {".jpg", ".jpeg", ".png", ".gif", ".webp", ".tif", ".tiff"}
BACKUP_INTERVAL = 3600  # seconds during which one copy protects several changes


class Refused(Exception):
    """A request refused before anything is written."""


def refuse(key, **values):
    raise Refused(tr("recits." + key, **values))


# --- Checks ---------------------------------------------------------------

def need(conn, table, number):
    if not conn.execute(f"SELECT 1 FROM {table} WHERE id = ?", (number,)).fetchone():
        refuse("err_missing", table=table, id=number)


def need_code(conn, table, code):
    codes = [row[0] for row in conn.execute(f"SELECT code FROM {table} ORDER BY code")]
    if code not in codes:
        refuse("err_code", code=code, codes=", ".join(codes))


def need_parent(conn, table, column, number, parent):
    """Refuse a parent that is the element itself or one of its descendants."""
    need(conn, table, parent)
    seen = set()
    while parent is not None and parent not in seen:
        if parent == number:
            refuse("err_loop", id=number)
        seen.add(parent)
        parent = conn.execute(f"SELECT {column} FROM {table} WHERE id = ?", (parent,)).fetchone()[0]


def bounds(date):
    """ISO bounds of a date typed as text; (None, None) when it is not understood."""
    if not date:
        return None, None
    value, semantic, _ = normalize_date_input(date)
    found = derived_bounds(value or date, semantic)
    return (found[0], found[1]) if found else (None, None)


# --- Writing --------------------------------------------------------------

def update(conn, table, key, number, fields):
    """Change only the fields that were given. Tells whether there was any."""
    given = {name: value for name, value in fields.items() if value is not None}
    for name, value in given.items():
        conn.execute(f"UPDATE {table} SET {name} = ? WHERE {key} = ?", (value, number))
    return bool(given)


def long_text(args):
    if args.fichier_texte:
        return Path(args.fichier_texte).read_text(encoding="utf-8-sig").strip()
    return args.texte


def write_place(conn, args, number=None):
    if args.type:
        need_code(conn, "place_kinds", args.type)
    if (args.lat is None) != (args.lon is None):
        refuse("err_coordinates")
    if args.lat is not None and not (abs(args.lat) <= 90 and abs(args.lon) <= 180):
        refuse("err_coordinates")
    if args.dans is not None:
        need_parent(conn, "places", "parent_place_id", number, args.dans)
    if number is None:
        number = conn.execute("INSERT INTO places (name) VALUES (?)", (args.nom,)).lastrowid
    else:
        need(conn, "places", number)
    conn.execute("INSERT OR IGNORE INTO place_details (place_id) VALUES (?)", (number,))
    common = update(conn, "places", "id", number, {
        "name": args.nom, "parent_place_id": args.dans, "latitude": args.lat,
        "longitude": args.lon, "notes": args.notes})
    details = update(conn, "place_details", "place_id", number, {
        "kind": args.type, "address": args.adresse, "history": long_text(args)})
    if not (common or details):
        refuse("err_nothing")
    return tr("recits.place_saved", id=number)


def write_story(conn, args, number=None):
    if args.type:
        need_code(conn, "story_kinds", args.type)
    if args.dans is not None:
        need_parent(conn, "stories", "parent_story_id", number, args.dans)
    if number is None:
        number = conn.execute("INSERT INTO stories (title, created_by) VALUES (?, ?)",
                              (args.titre, args.agent)).lastrowid
    else:
        need(conn, "stories", number)
    fields = {"title": args.titre, "kind": args.type, "date": args.date,
              "narrative": long_text(args), "parent_story_id": args.dans, "notes": args.notes}
    if not update(conn, "stories", "id", number, fields):
        refuse("err_nothing")
    if args.date is not None:
        conn.execute("UPDATE stories SET date_min = ?, date_max = ? WHERE id = ?", (*bounds(args.date), number))
    conn.execute("UPDATE stories SET updated_at = datetime('now') WHERE id = ?", (number,))
    return tr("recits.story_saved", id=number)


def link(conn, args):
    given = {name for name in ("recit", "lieu", "personne", "evenement") if getattr(args, name) is not None}
    tables = {"recit": "stories", "lieu": "places", "personne": "persons", "evenement": "events"}
    if given not in ({"recit", "personne"}, {"recit", "lieu"}, {"recit", "evenement"},
                     {"lieu", "personne"}, {"lieu", "evenement"}):
        refuse("err_link")
    if (args.date or args.notes) and given != {"lieu", "personne"}:
        refuse("err_link_date")
    for name in given:
        need(conn, tables[name], getattr(args, name))
    try:
        if given == {"recit", "personne"}:
            number = conn.execute("INSERT INTO story_people (story_id, person_id, role) VALUES (?, ?, ?)",
                                  (args.recit, args.personne, args.role or "participant")).lastrowid
            return tr("recits.linked", element="participation", id=number)
        if given == {"recit", "lieu"}:
            number = conn.execute(
                "INSERT INTO story_places (story_id, place_id, role, position) "
                "SELECT ?1, ?2, ?3, COUNT(*) FROM story_places WHERE story_id = ?1",
                (args.recit, args.lieu, args.role or "principal")).lastrowid
            return tr("recits.linked", element="etape", id=number)
        if given == {"recit", "evenement"}:
            conn.execute("INSERT INTO story_events (story_id, event_id) VALUES (?, ?)", (args.recit, args.evenement))
        elif given == {"lieu", "evenement"}:
            conn.execute("UPDATE events SET place_id = ? WHERE id = ?", (args.lieu, args.evenement))
        else:
            role = args.role or "habitant"
            need_code(conn, "place_roles", role)
            number = conn.execute(
                "INSERT INTO person_places (person_id, place_id, role, date, date_min, date_max, notes) "
                "VALUES (?, ?, ?, ?, ?, ?, ?)",
                (args.personne, args.lieu, role, args.date, *bounds(args.date), args.notes)).lastrowid
            return tr("recits.linked", element="occupation", id=number)
    except sqlite3.IntegrityError:
        refuse("err_already")
    return tr("recits.linked", element="evenement", id=args.evenement)


def prove(conn, args):
    table, column = ELEMENTS[args.element]
    need(conn, table, args.id)
    if args.certitude == "A" and args.lecture is None:
        refuse("err_proof_a")
    if args.certitude == "B" and args.lecture is None and args.source is None:
        refuse("err_proof_b")
    if args.lecture is not None:
        need(conn, "readings", args.lecture)
    if args.source is not None:
        need(conn, "sources", args.source)
    number = conn.execute(
        f"INSERT INTO chronicle_evidence (claim, {column}, certainty, reading_id, source_id, stance, notes, "
        "created_by) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        (args.affirmation, args.id, args.certitude, args.lecture, args.source,
         STANCES[args.position], args.notes, args.agent)).lastrowid
    return tr("recits.proved", id=number, certainty=args.certitude)


def illustrate(conn, args):
    need(conn, ELEMENTS[args.element][0], args.id)
    folder = Path(args.db).resolve().parent
    # Checked as text first: opening a network path would already connect to it.
    asked = PureWindowsPath(args.fichier)
    if asked.drive or asked.root or ".." in asked.parts:
        refuse("err_image", file=args.fichier)
    image = (folder / args.fichier).resolve()
    if folder not in image.parents or not image.is_file() or image.suffix.lower() not in IMAGES:
        refuse("err_image", file=args.fichier)
    name = image.relative_to(folder).as_posix()
    known = conn.execute("SELECT id FROM media WHERE filename = ? ORDER BY id", (name,)).fetchone()
    media = known[0] if known else conn.execute("INSERT INTO media (filename) VALUES (?)", (name,)).lastrowid
    table, column = ("media_places", "place_id") if args.element == "lieu" else ("media_stories", "story_id")
    try:
        conn.execute(f"INSERT INTO {table} (media_id, {column}, caption, position) "
                     f"SELECT ?1, ?2, ?3, COUNT(*) FROM {table} WHERE {column} = ?2",
                     (media, args.id, args.legende))
    except sqlite3.IntegrityError:
        refuse("err_already")
    return tr("recits.illustrated", file=name)


def delete(conn, args):
    table = DELETABLE[args.element]
    need(conn, table, args.id)
    for other, column in CITATIONS.get(args.element, ()):
        count = conn.execute(f"SELECT COUNT(*) FROM {other} WHERE {column} = ?", (args.id,)).fetchone()[0]
        if count:
            refuse("err_cited", element=args.element, id=args.id, n=count, table=other)
    if args.element == "lieu":
        conn.execute("DELETE FROM media_places WHERE place_id = ?", (args.id,))
    conn.execute(f"DELETE FROM {table} WHERE id = ?", (args.id,))
    return tr("recits.deleted", element=args.element, id=args.id, reason=args.motif)


def backup(conn, db_path):
    """Copy the database before a change that loses data, at most once an hour."""
    folder = Path(db_path).resolve().parent / "tmp"
    folder.mkdir(exist_ok=True)
    stem = Path(db_path).stem
    for old in folder.glob(f"{stem}_*_avant-recits.db"):
        if time.time() - old.stat().st_mtime < BACKUP_INTERVAL:
            return old
    path = folder / f"{stem}_{datetime.now():%Y%m%d_%H%M%S}_avant-recits.db"
    target = sqlite3.connect(path)
    try:
        conn.backup(target)
    finally:
        target.close()
    return path


WRITERS = {
    "creer-lieu": write_place, "modifier-lieu": lambda conn, args: write_place(conn, args, args.id),
    "creer": write_story, "modifier": lambda conn, args: write_story(conn, args, args.id),
    "relier": link, "prouver": prove, "illustrer": illustrate, "supprimer": delete,
}
LOSSY = {"modifier-lieu", "modifier", "supprimer"}


def write(conn, args):
    """Run one change and its line in the log, both or neither."""
    saved = backup(conn, args.db) if args.command in LOSSY else None
    conn.execute("BEGIN IMMEDIATE")
    try:
        message = WRITERS[args.command](conn, args)
        conn.execute(
            "INSERT INTO research_log (searched_on, base, query, period, result, next_step) "
            "VALUES (date('now'), 'recits.py', ?, '', ?, '')",
            (f"recits {args.command} ({args.agent})", message))
        conn.execute("COMMIT")
    except BaseException:
        conn.execute("ROLLBACK")
        raise
    print(message)
    if saved:
        print(tr("recits.backup", path=saved))


# --- Reading --------------------------------------------------------------

def rows(conn, sql, *values):
    return [dict(row) for row in conn.execute(sql, values)]


def by_date(items):
    """Oldest first, undated last. Many dates have no stored bounds: they are read in the text."""
    def key(item):
        date = item.get("date") or ""
        year = re.search(r"\b\d{4}\b", date)
        if not year:
            return item.get("date_min") or "9999"
        month = re.search(r"\b(" + "|".join(MONTHS) + r")\b", date.upper())
        day = re.search(r"\b(\d{1,2}) " + month.group(), date.upper()) if month else None
        return item.get("date_min") or "-".join(
            [year.group()] + ([f"{MONTHS.index(month.group()) + 1:02}"] if month else [])
            + ([f"{int(day.group(1)):02}"] if day else []))
    return sorted(items, key=key)


def proofs(conn, column, number):
    return rows(conn, "SELECT c.id, c.claim, c.certainty, c.stance, s.label AS source, r.locator_value AS reference "
                "FROM chronicle_evidence c LEFT JOIN readings r ON r.id = c.reading_id "
                "LEFT JOIN sources s ON s.id = COALESCE(c.source_id, r.source_id) "
                f"WHERE c.{column} = ? ORDER BY c.certainty, c.id", number)


def with_proofs(conn, items, column):
    for item in items:
        item["proofs"] = proofs(conn, column, item["id"])
    return items


def read_list(conn, args):
    places = rows(conn, "SELECT p.id, p.name, d.kind, parent.name AS parent FROM places p "
                  "LEFT JOIN place_details d ON d.place_id = p.id "
                  "LEFT JOIN places parent ON parent.id = p.parent_place_id")
    places.sort(key=lambda place: fold(place["name"]))
    return {"stories": by_date(rows(conn, "SELECT id, title, kind, date, date_min FROM stories ORDER BY id")),
            "places": places}


def read_place(conn, args):
    need(conn, "places", args.id)
    place = rows(conn, "SELECT p.id, p.name, d.kind, d.address, d.history, p.notes, parent.name AS parent "
                 "FROM places p LEFT JOIN place_details d ON d.place_id = p.id "
                 "LEFT JOIN places parent ON parent.id = p.parent_place_id WHERE p.id = ?", args.id)[0]
    place["proofs"] = proofs(conn, "place_id", args.id)
    place["people"] = with_proofs(conn, by_date(rows(
        conn, "SELECT s.id, s.person_id, p.full_name, s.role, s.date, s.date_min, s.notes FROM person_places s "
        "JOIN persons p ON p.id = s.person_id WHERE s.place_id = ?", args.id)), "person_place_id")
    place["chronicle"] = by_date(rows(
        conn, "SELECT origine AS origin, origine_id AS id, type AS kind, titre AS title, date_texte AS date, date_min "
        "FROM chronique_lieux WHERE place_id = ?", args.id))
    place["images"] = rows(conn, "SELECT m.filename, l.caption FROM media_places l JOIN media m ON m.id = l.media_id "
                           "WHERE l.place_id = ? ORDER BY l.position", args.id)
    return place


def read_story(conn, args):
    need(conn, "stories", args.id)
    story = rows(conn, "SELECT id, title, kind, date, narrative, notes, parent_story_id FROM stories WHERE id = ?",
                 args.id)[0]
    story["proofs"] = proofs(conn, "story_id", args.id)
    story["people"] = with_proofs(conn, rows(
        conn, "SELECT s.id, s.person_id, p.full_name, s.role FROM story_people s "
        "JOIN persons p ON p.id = s.person_id WHERE s.story_id = ? ORDER BY s.id", args.id), "story_person_id")
    story["places"] = rows(conn, "SELECT s.id, s.place_id, p.name, s.role FROM story_places s "
                           "JOIN places p ON p.id = s.place_id WHERE s.story_id = ? ORDER BY s.position", args.id)
    story["chronicle"] = by_date(rows(
        conn, "SELECT 'evenement' AS origin, e.id, e.kind, p.full_name AS title, e.date FROM story_events s "
        "JOIN events e ON e.id = s.event_id JOIN persons p ON p.id = e.person_id WHERE s.story_id = ?", args.id))
    story["images"] = rows(conn, "SELECT m.filename, l.caption FROM media_stories l JOIN media m ON m.id = l.media_id "
                           "WHERE l.story_id = ? ORDER BY l.position", args.id)
    return story


def read_person(conn, args):
    need(conn, "persons", args.id)
    name = conn.execute("SELECT full_name FROM persons WHERE id = ?", (args.id,)).fetchone()[0]
    return {"id": args.id, "name": name, "chronicle": by_date(rows(
        conn, "SELECT origine AS origin, origine_id AS id, type AS kind, titre AS title, role, date_texte AS date, "
        "date_min FROM chronique_personnes WHERE person_id = ?", args.id))}


READERS = {"liste": read_list, "lieu": read_place, "recit": read_story, "personne": read_person}


def show_proofs(items, indent):
    for proof in items:
        origin = " · ".join(part for part in (proof["source"], proof["reference"]) if part)
        stance = "" if proof["stance"] == "supports" else f" ({proof['stance']})"
        print(f"{indent}[{proof['certainty']}]{stance} {proof['claim']}" + (f" — {origin}" if origin else ""))


def show(data):
    """Plain text; only the sections that have something to say."""
    for key in ("stories", "places"):
        if key in data and "title" not in data:
            print(tr("recits.head_" + key))
            for item in data[key]:
                inside = f" ({item['parent']})" if item.get("parent") else ""
                date = f" · {item['date']}" if item.get("date") else ""
                print(f"  n°{item['id']} · {item.get('title') or item.get('name')}{inside} · {item['kind'] or '?'}{date}")
    if "id" not in data:
        return
    title = data.get("title") or data["name"]
    print(f"n°{data['id']} · {title}" + (f" ({data['parent']})" if data.get("parent") else ""))
    print("  " + " · ".join(str(data[key]) for key in ("kind", "date", "address") if data.get(key)))
    for key in ("narrative", "history", "notes"):
        if data.get(key):
            print(data[key])
    show_proofs(data.get("proofs", ()), "  ")
    if data.get("people"):
        print(tr("recits.head_people"))
        for item in data["people"]:
            print(f"  {item['role']} · {item['full_name']} (n°{item['person_id']})"
                  + (f" · {item['date']}" if item.get("date") else "") + f" [{item['id']}]")
            show_proofs(item["proofs"], "    ")
    if data.get("places") and "title" in data:
        print(tr("recits.head_places"))
        for item in data["places"]:
            print(f"  {item['role']} · {item['name']} (n°{item['place_id']}) [{item['id']}]")
    if data.get("chronicle"):
        print(tr("recits.head_chronicle"))
        for item in data["chronicle"]:
            role = f" · {item['role']}" if item.get("role") else ""
            print(f"  {item['date'] or '?'} · {item['kind']} · {item['title']}{role} ({item['origin']} n°{item['id']})")
    for image in data.get("images", ()):
        print(f"  {image['filename']}" + (f" — {image['caption']}" if image["caption"] else ""))


# --- Command line ---------------------------------------------------------

def build_parser():
    parser = argparse.ArgumentParser(prog="recits.py", add_help=False, allow_abbrev=False)
    parser.add_argument("db")
    commands = parser.add_subparsers(dest="command", required=True)

    def command(name):
        sub = commands.add_parser(name, add_help=False, allow_abbrev=False)
        if name in WRITERS:
            sub.add_argument("--agent", default="humain")
        else:
            sub.add_argument("--json", action="store_true")
        return sub

    command("liste")
    for name in ("lieu", "recit", "personne"):
        command(name).add_argument("id", type=int)
    for name in ("creer-lieu", "modifier-lieu", "creer", "modifier"):
        sub = command(name)
        new = name.startswith("creer")
        if not new:
            sub.add_argument("id", type=int)
        sub.add_argument("--type")
        sub.add_argument("--dans", type=int)
        sub.add_argument("--notes")
        text = sub.add_mutually_exclusive_group()
        text.add_argument("--texte")
        text.add_argument("--fichier-texte")
        if name.endswith("-lieu"):
            sub.add_argument("--nom", required=new)
            sub.add_argument("--adresse")
            sub.add_argument("--lat", type=float)
            sub.add_argument("--lon", type=float)
        else:
            sub.add_argument("--titre", required=new)
            sub.add_argument("--date")
    sub = command("relier")
    for option in ("--recit", "--lieu", "--personne", "--evenement"):
        sub.add_argument(option, type=int)
    for option in ("--role", "--date", "--notes"):
        sub.add_argument(option)
    sub = command("prouver")
    sub.add_argument("element", choices=ELEMENTS)
    sub.add_argument("id", type=int)
    sub.add_argument("--affirmation", required=True)
    sub.add_argument("--certitude", required=True, choices="ABC")
    sub.add_argument("--lecture", type=int)
    sub.add_argument("--source", type=int)
    sub.add_argument("--position", choices=STANCES, default="soutient")
    sub.add_argument("--notes")
    sub = command("illustrer")
    sub.add_argument("element", choices=("recit", "lieu"))
    sub.add_argument("id", type=int)
    sub.add_argument("--fichier", required=True)
    sub.add_argument("--legende")
    sub = command("supprimer")
    sub.add_argument("element", choices=DELETABLE)
    sub.add_argument("id", type=int)
    sub.add_argument("--motif", required=True)
    return parser


def main():
    argv = i18n.init(sys.argv[1:])
    if not argv or "-h" in argv or "--help" in argv:
        print(tr("recits.help"))
        return 0 if argv else 2
    args = build_parser().parse_args(argv)
    if not Path(args.db).is_file():
        print(tr("places.err_db_not_found", db=args.db), file=sys.stderr)
        return 2
    conn = get_conn(args.db)
    conn.isolation_level = None
    try:
        if not conn.execute("SELECT 1 FROM sqlite_master WHERE name = 'chronicle_evidence'").fetchone():
            refuse("err_schema")
        if args.command in WRITERS:
            for name, value in vars(args).items():
                if isinstance(value, str) and not value.strip():
                    refuse("err_empty", name=name)
            write(conn, args)
        else:
            data = READERS[args.command](conn, args)
            if args.json:
                print(json.dumps(data, ensure_ascii=False, indent=2))
            else:
                show(data)
        return 0
    except (Refused, OSError, UnicodeDecodeError) as error:
        print(error, file=sys.stderr)
        return 1
    except sqlite3.Error as error:
        print(tr("places.err_db", error=error), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
