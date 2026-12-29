#!/usr/bin/env python3
"""Export published records as a static HTML site or JSON snapshot.

Usage: python publish.py <base.db> <command> [options]

Commands:
  publier    TABLE ID [--value 0|1]    Define/undef a record for publication
  export-site --output DIR [--racine ID] [--titre "..."]
                                       Generate a static HTML site from published records
  snapshot  --output FILE              Export full database as JSON (private, no binaries)
  stats     [--json]                   Publication statistics

Examples:
  python publish.py arbre.db publier persons 42 --value 1
  python publish.py arbre.db publier events 15 --value 1
  python publish.py arbre.db export-site --output site/ --titre "Famille Martin"
  python publish.py arbre.db snapshot --output backup.json
  python publish.py arbre.db stats

Privacy: living persons are ALWAYS excluded from export-site, regardless of
the published flag. The snapshot command exports everything (private use only).

Stdlib only.
"""
import json
import sqlite3
import sys
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from schema_utils import get_conn  # noqa: E402
from migration_utils import VERSION_ORDER  # noqa: E402

PUBLISHABLE_TABLES = ["persons", "sources", "events", "relations", "places", "media"]


def is_probably_alive(conn, person_id):
    """Check if a person is probably alive (born < 100 years ago, no death)."""
    row = conn.execute(
        "SELECT id FROM events WHERE person_id = ? AND kind IN ('décès','death','inhumation','burial')",
        (person_id,),
    ).fetchone()
    if row:
        return False
    row = conn.execute(
        "SELECT date FROM events WHERE person_id = ? AND kind IN ('naissance','birth','baptême','baptism')",
        (person_id,),
    ).fetchone()
    if not row or not row["date"]:
        return True  # No birth date and no death = probably alive
    # Extract year from date
    import re
    m = re.search(r"(\d{4})", row["date"])
    if not m:
        return True
    birth_year = int(m.group(1))
    current_year = date.today().year
    return (current_year - birth_year) < 100


def cmd_publier(conn, args):
    """Set or unset the published flag on a record."""
    positional = [a for a in args if not a.startswith("--")]
    if len(positional) < 2:
        print(tr("publish.err_table_id_required"), file=sys.stderr)
        return 2

    table = positional[0]
    record_id = int(positional[1])
    value = 1

    i = 0
    while i < len(args):
        if args[i] == "--value" and i + 1 < len(args):
            value = int(args[i + 1])
            i += 2
        else:
            i += 1

    if table not in PUBLISHABLE_TABLES:
        print(tr("publish.err_bad_table", table=table), file=sys.stderr)
        return 2

    # Check column exists
    cols = {r[1] for r in conn.execute(f"PRAGMA table_info({table})")}
    if "published" not in cols:
        print(tr("publish.err_no_published_column", table=table), file=sys.stderr)
        return 1

    row = conn.execute(f"SELECT id FROM {table} WHERE id = ?", (record_id,)).fetchone()
    if not row:
        print(tr("publish.err_record_not_found", table=table, id=record_id), file=sys.stderr)
        return 1

    conn.execute(f"UPDATE {table} SET published = ? WHERE id = ?", (value, record_id))
    conn.commit()
    action = tr("publish.published") if value else tr("publish.unpublished")
    print(tr("publish.done", action=action, table=table, id=record_id))
    return 0


def cmd_stats(conn, args):
    """Show publication statistics."""
    as_json = "--json" in args
    stats = {}
    for table in PUBLISHABLE_TABLES:
        cols = {r[1] for r in conn.execute(f"PRAGMA table_info({table})")}
        if "published" not in cols:
            stats[table] = {"total": 0, "published": 0, "error": "no published column"}
            continue
        total = conn.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
        published = conn.execute(
            f"SELECT COUNT(*) FROM {table} WHERE published = 1"
        ).fetchone()[0]
        stats[table] = {"total": total, "published": published}

    if as_json:
        print(json.dumps(stats, ensure_ascii=False, indent=2))
        return 0

    for table, s in stats.items():
        if "error" in s:
            print(f"  {table}: {s['error']}")
        else:
            print(f"  {table}: {s['published']}/{s['total']} publiés")
    return 0


def cmd_snapshot(conn, args):
    """Export full database as JSON snapshot (private use only)."""
    output = None
    i = 0
    while i < len(args):
        if args[i] == "--output" and i + 1 < len(args):
            output = args[i + 1]
            i += 2
        else:
            i += 1

    if not output:
        print(tr("publish.err_output_required"), file=sys.stderr)
        return 2

    versions = {row[0] for row in conn.execute(
        "SELECT version FROM schema_version"
    )} if conn.execute(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_version'"
    ).fetchone() else set()
    current_version = max(
        versions, key=lambda version: VERSION_ORDER.get(version, -1)
    ) if versions else "unknown"
    snapshot = {"version": current_version, "tables": {}}
    tables = [r[0] for r in conn.execute(
        "SELECT name FROM sqlite_master WHERE type='table' "
        "AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'recherche_fts%' "
        "ORDER BY name"
    )]
    for table in tables:
        rows = conn.execute(f"SELECT * FROM {table}").fetchall()
        snapshot["tables"][table] = [dict(r) for r in rows]

    Path(output).write_text(
        json.dumps(snapshot, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    total = sum(len(v) for v in snapshot["tables"].values())
    print(tr("publish.snapshot_done", path=output, records=total))
    return 0


def cmd_export_site(conn, args):
    """Generate a static HTML site from published records."""
    output = None
    root_id = None
    title = "Famille"

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--output" and i + 1 < len(args):
            output = args[i + 1]
            i += 2
        elif a in ("--racine", "--root") and i + 1 < len(args):
            root_id = int(args[i + 1])
            i += 2
        elif a in ("--titre", "--title") and i + 1 < len(args):
            title = args[i + 1]
            i += 2
        else:
            i += 1

    if not output:
        print(tr("publish.err_output_required"), file=sys.stderr)
        return 2

    output_dir = Path(output)
    output_dir.mkdir(parents=True, exist_ok=True)

    # Get published persons (excluding probably alive)
    cols = {r[1] for r in conn.execute("PRAGMA table_info(persons)")}
    if "published" not in cols:
        print(tr("publish.err_no_published_column", table="persons"), file=sys.stderr)
        return 1

    published_persons = conn.execute(
        "SELECT * FROM persons WHERE published = 1 ORDER BY full_name"
    ).fetchall()

    # Filter out probably alive
    visible_persons = []
    masked_count = 0
    for p in published_persons:
        if is_probably_alive(conn, p["id"]):
            masked_count += 1
            continue
        visible_persons.append(p)

    # Generate index.html
    html_parts = [
        "<!DOCTYPE html>\n"
        "<html lang='fr'>\n"
        "<head>\n"
        "  <meta charset='UTF-8'>\n"
        "  <meta name='viewport' content='width=device-width, initial-scale=1.0'>\n"
        "  <title>" + _esc(title) + "</title>\n"
        "  <style>\n"
        "    body { font-family: Georgia, serif; max-width: 800px; margin: 2rem auto; padding: 0 1rem; }\n"
        "    h1 { color: #2c3e50; border-bottom: 2px solid #2c3e50; }\n"
        "    .person { background: #f8f9fa; border: 1px solid #dee2e6; border-radius: 8px;\n"
        "              padding: 1rem; margin: 1rem 0; }\n"
        "    .person h2 { margin: 0 0 0.5rem 0; color: #2c3e50; }\n"
        "    .event { margin: 0.25rem 0; padding-left: 1rem; }\n"
        "    .level { display: inline-block; padding: 0.1rem 0.4rem; border-radius: 4px;\n"
        "             font-size: 0.8rem; font-weight: bold; }\n"
        "    .level-A { background: #d4edda; color: #155724; }\n"
        "    .level-B { background: #fff3cd; color: #856404; }\n"
        "    .level-C { background: #f8d7da; color: #721c24; }\n"
        "    .footer { margin-top: 2rem; padding-top: 1rem; border-top: 1px solid #dee2e6;\n"
        "              font-size: 0.8rem; color: #6c757d; }\n"
        "    .masked-note { background: #fff3cd; padding: 0.5rem; border-radius: 4px; }\n"
        "  </style>\n"
        "</head>\n"
        "<body>\n"
        "  <h1>" + _esc(title) + "</h1>\n",
    ]

    if masked_count:
        html_parts.append(
            f"  <p class='masked-note'>{masked_count} personne(s) probablement vivante(s) masquée(s).</p>\n"
        )

    for p in visible_persons:
        html_parts.append(f"  <div class='person'>\n")
        html_parts.append(f"    <h2>{_esc(p['full_name'])}</h2>\n")

        # Get published events for this person
        events = conn.execute(
            "SELECT * FROM events WHERE person_id = ? AND published = 1 ORDER BY date",
            (p["id"],),
        ).fetchall()
        for e in events:
            date_str = e["date_semantic"] or e["date"] or e["date_original"] or "?"
            place_str = e["place"] or ""
            html_parts.append(
                f"    <div class='event'><strong>{_esc(e['kind'])}</strong> : "
                f"{_esc(date_str)} {_esc(place_str)}</div>\n"
            )

        # Get evidence levels
        evidence = conn.execute(
            "SELECT certainty, COUNT(*) as n FROM evidence e "
            "JOIN events ev ON ev.id = e.event_id "
            "WHERE ev.person_id = ? GROUP BY certainty",
            (p["id"],),
        ).fetchall()
        if evidence:
            levels = ", ".join(f"{r['certainty']}:{r['n']}" for r in evidence)
            html_parts.append(f"    <div class='event'>Preuves : {levels}</div>\n")

        html_parts.append(f"  </div>\n")

    html_parts.append(
        "  <div class='footer'>\n"
        f"    Généré le {date.today().isoformat()} · "
        f"{len(visible_persons)} personne(s) publiée(s)\n"
        "  </div>\n</body>\n</html>\n"
    )

    index_path = output_dir / "index.html"
    index_path.write_text("".join(html_parts), encoding="utf-8")
    print(tr("publish.site_done", path=str(index_path), persons=len(visible_persons),
              masked=masked_count))
    return 0


def _esc(text):
    """HTML escape."""
    if text is None:
        return ""
    return (str(text).replace("&", "&amp;").replace("<", "&lt;")
            .replace(">", "&gt;").replace('"', "&quot;"))


COMMANDS = {
    "publier": cmd_publier,
    "publish": cmd_publier,
    "stats": cmd_stats,
    "snapshot": cmd_snapshot,
    "export-site": cmd_export_site,
    "export": cmd_export_site,
}


def main():
    args = i18n.init(sys.argv[1:])
    if not args or args[0] in ("-h", "--help"):
        print(__doc__)
        return 0 if args else 2

    db_path = args[0]
    if not Path(db_path).is_file():
        print(tr("publish.err_db_not_found", db=db_path), file=sys.stderr)
        return 2

    if len(args) < 2:
        print(__doc__, file=sys.stderr)
        return 2

    command = args[1]
    if command not in COMMANDS:
        print(tr("publish.err_bad_command", cmd=command), file=sys.stderr)
        return 2

    conn = get_conn(db_path)
    try:
        return COMMANDS[command](conn, args[2:])
    except sqlite3.Error as error:
        print(tr("publish.err_db", error=str(error)), file=sys.stderr)
        return 1
    except ValueError as error:
        print(tr("publish.err_value", error=str(error)), file=sys.stderr)
        return 2
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
