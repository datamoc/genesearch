#!/usr/bin/env python3
"""Manage places (as entities) and semantic dates on events.

Usage: python places.py <base.db> <command> [options]

Commands:
  lieu      --nom "..." [--parent ID] [--lat X] [--lon Y] [--precision P]
            [--historique JSON] [--notes "..."]              Crée un lieu
  lieux     [--json]                                          Liste les lieux
  date      EVENT_ID --valeur "..."                           Définit une date sémantique
  evenements --lieu ID [--json]                               Événements liés à un lieu
  lier-lieu EVENT_ID PLACE_ID                                 Lie un événement à un lieu

Exemples:
  python places.py arbre.db lieu --nom "Lyon" --lat 45.76 --lon 4.83
  python places.py arbre.db lieu --nom "Lyon" --parent 1 --historique '[{"name":"Lugdunum","from":-43,"to":476}]'
  python places.py arbre.db date 42 --valeur "about:1936"
  python places.py arbre.db date 42 --valeur "between:1900:1910"
  python places.py arbre.db lier-lieu 42 1
  python places.py arbre.db evenements --lieu 1

Stdlib only.
"""
import json
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from schema_utils import get_conn  # noqa: E402
from semantic_dates import parse_semantic_date, format_semantic_date, normalize_date_input  # noqa: E402


def cmd_lieu(conn, args):
    """Create a place entity."""
    name = None
    parent_id = None
    lat = None
    lon = None
    precision = None
    historical = None
    notes = None

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--nom" and i + 1 < len(args):
            name = args[i + 1]
            i += 2
        elif a == "--parent" and i + 1 < len(args):
            parent_id = int(args[i + 1])
            i += 2
        elif a == "--lat" and i + 1 < len(args):
            lat = float(args[i + 1])
            i += 2
        elif a == "--lon" and i + 1 < len(args):
            lon = float(args[i + 1])
            i += 2
        elif a == "--precision" and i + 1 < len(args):
            precision = args[i + 1]
            i += 2
        elif a in ("--historique", "--historical") and i + 1 < len(args):
            historical = args[i + 1]
            i += 2
        elif a == "--notes" and i + 1 < len(args):
            notes = args[i + 1]
            i += 2
        else:
            i += 1

    if not name:
        print(tr("places.err_name_required"), file=sys.stderr)
        return 2

    cur = conn.execute(
        "INSERT INTO places (name, parent_place_id, latitude, longitude, precision, historical_names, notes) "
        "VALUES (?, ?, ?, ?, ?, ?, ?)",
        (name, parent_id, lat, lon, precision, historical, notes),
    )
    conn.commit()
    print(tr("places.place_created", id=cur.lastrowid, name=name))
    return 0


def cmd_lieux(conn, args):
    """List places."""
    as_json = "--json" in args
    rows = conn.execute(
        "SELECT p.*, parent.name AS parent_name FROM places p "
        "LEFT JOIN places parent ON parent.id = p.parent_place_id ORDER BY p.name"
    ).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("places.none"))
        return 0

    for r in rows:
        parent = f" (dans {r['parent_name']})" if r["parent_name"] else ""
        coords = f" [{r['latitude']}, {r['longitude']}]" if r["latitude"] is not None else ""
        print(f"  n°{r['id']} · {r['name']}{parent}{coords}")
    print(tr("places.total", n=len(rows)))
    return 0


def cmd_date(conn, args):
    """Set a semantic date on an event."""
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("places.err_event_id_required"), file=sys.stderr)
        return 2

    event_id = int(positional[0])
    value = None
    i = 0
    while i < len(args):
        if args[i] in ("--valeur", "--value") and i + 1 < len(args):
            value = args[i + 1]
            i += 2
        else:
            i += 1

    if not value:
        print(tr("places.err_date_value_required"), file=sys.stderr)
        return 2

    row = conn.execute("SELECT id FROM events WHERE id = ?", (event_id,)).fetchone()
    if not row:
        print(tr("places.err_event_not_found", id=event_id), file=sys.stderr)
        return 1

    date_col, date_sem, date_orig = normalize_date_input(value)

    # Check which columns exist
    cols = {r[1] for r in conn.execute("PRAGMA table_info(events)")}
    updates = []
    params = []
    if "date" in cols and date_col is not None:
        updates.append("date = ?")
        params.append(date_col)
    if "date_semantic" in cols:
        updates.append("date_semantic = ?")
        params.append(date_sem)
    if "date_original" in cols:
        updates.append("date_original = ?")
        params.append(date_orig)

    if not updates:
        print(tr("places.err_no_date_columns"), file=sys.stderr)
        return 1

    params.append(event_id)
    conn.execute(f"UPDATE events SET {', '.join(updates)} WHERE id = ?", params)
    conn.commit()

    parsed = parse_semantic_date(value)
    if parsed:
        print(tr("places.date_set_semantic", id=event_id, semantic=format_semantic_date(parsed)))
    else:
        print(tr("places.date_set_original", id=event_id, original=value))
    return 0


def cmd_lier_lieu(conn, args):
    """Link an event to a place entity."""
    positional = [a for a in args if not a.startswith("--")]
    if len(positional) < 2:
        print(tr("places.err_link_required"), file=sys.stderr)
        return 2

    event_id, place_id = int(positional[0]), int(positional[1])

    event = conn.execute("SELECT id FROM events WHERE id = ?", (event_id,)).fetchone()
    place = conn.execute("SELECT id, name FROM places WHERE id = ?", (place_id,)).fetchone()
    if not event:
        print(tr("places.err_event_not_found", id=event_id), file=sys.stderr)
        return 1
    if not place:
        print(tr("places.err_place_not_found", id=place_id), file=sys.stderr)
        return 1

    cols = {r[1] for r in conn.execute("PRAGMA table_info(events)")}
    if "place_id" not in cols:
        print(tr("places.err_no_place_id_column"), file=sys.stderr)
        return 1

    conn.execute("UPDATE events SET place_id = ? WHERE id = ?", (place_id, event_id))
    conn.commit()
    print(tr("places.event_linked", event=event_id, place=place_id, name=place["name"]))
    return 0


def cmd_evenements(conn, args):
    """List events linked to a place."""
    place_id = None
    as_json = "--json" in args

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--lieu" and i + 1 < len(args):
            place_id = int(args[i + 1])
            i += 2
        else:
            i += 1

    if place_id is None:
        print(tr("places.err_place_id_required"), file=sys.stderr)
        return 2

    cols = {r[1] for r in conn.execute("PRAGMA table_info(events)")}
    if "place_id" not in cols:
        print(tr("places.err_no_place_id_column"), file=sys.stderr)
        return 1

    rows = conn.execute(
        "SELECT e.*, p.full_name FROM events e "
        "JOIN persons p ON p.id = e.person_id "
        "WHERE e.place_id = ? ORDER BY e.id",
        (place_id,),
    ).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("places.no_events"))
        return 0

    for r in rows:
        date_str = r["date_semantic"] or r["date"] or r["date_original"] or "?"
        print(f"  n°{r['id']} · {r['full_name']} · {r['kind']} · {date_str}")
    print(tr("places.total_events", n=len(rows)))
    return 0


COMMANDS = {
    "lieu": cmd_lieu,
    "place": cmd_lieu,
    "lieux": cmd_lieux,
    "places": cmd_lieux,
    "date": cmd_date,
    "lier-lieu": cmd_lier_lieu,
    "link-place": cmd_lier_lieu,
    "evenements": cmd_evenements,
    "events": cmd_evenements,
}


def main():
    args = i18n.init(sys.argv[1:])
    if not args or args[0] in ("-h", "--help"):
        print(__doc__)
        return 0 if args else 2

    db_path = args[0]
    if not Path(db_path).is_file():
        print(tr("places.err_db_not_found", db=db_path), file=sys.stderr)
        return 2

    if len(args) < 2:
        print(__doc__, file=sys.stderr)
        return 2

    command = args[1]
    if command not in COMMANDS:
        print(tr("places.err_bad_command", cmd=command), file=sys.stderr)
        return 2

    conn = get_conn(db_path)
    try:
        return COMMANDS[command](conn, args[2:])
    except sqlite3.Error as error:
        print(tr("places.err_db", error=str(error)), file=sys.stderr)
        return 1
    except ValueError as error:
        print(tr("places.err_value", error=str(error)), file=sys.stderr)
        return 2
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
