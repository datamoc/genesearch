#!/usr/bin/env python3
"""Manage media files with SHA-256 sealing and derivative tracking.

Usage: python media.py <base.db> <command> [options]

Commands:
  ajouter   --fichier PATH [--source ID] [--type original|derivative|transcription]
            [--parent ID] [--page N] [--zone x,y,w,h] [--mime TYPE]
            [--notes "..."]                                    Enregistre un média
  lier      MEDIA_ID --personne ID [--role R]                  Lie à une personne
  lier-event MEDIA_ID --evenement ID                           Lie à un événement
  sceller   [--racine DOSSIER]                                 Calcule les SHA-256 manquants
  verifier  [--racine DOSSIER]                                 Vérifie l'intégrité des fichiers
  liste     [--source ID] [--json]                             Liste les médias
  detail    MEDIA_ID [--json]                                  Détail d'un média
  derives   MEDIA_ID [--json]                                  Liste les dérivés d'un média

Exemples:
  python media.py arbre.db ajouter --fichier sources/acte_1936.jpg --source 1
  python media.py arbre.db ajouter --fichier sources/crop.jpg --parent 1 --page 17 --zone 10,50,480,96
  python media.py arbre.db lier 1 --personne 42 --role portrait
  python media.py arbre.db sceller
  python media.py arbre.db verifier
  python media.py arbre.db derives 1

Stdlib only.
"""
import hashlib
import json
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from schema_utils import get_conn  # noqa: E402


# Module-level db_path for path resolution (set in main)
_db_path = None


def compute_sha256(path):
    """Compute SHA-256 of a file."""
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def resolve_path(filename, project_root=None):
    """Resolve a media filename to an absolute path."""
    p = Path(filename.replace("\\", "/"))
    if p.is_absolute():
        return p
    if project_root:
        return Path(project_root) / p
    # Try relative to DB directory
    if _db_path:
        return Path(_db_path).parent / p
    return p


def cmd_ajouter(conn, args):
    """Register a media file."""
    filename = None
    source_id = None
    media_type = "original"
    parent_id = None
    page = None
    region = None
    mime_type = None
    notes = None

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--fichier" and i + 1 < len(args):
            filename = args[i + 1]
            i += 2
        elif a == "--source" and i + 1 < len(args):
            source_id = int(args[i + 1])
            i += 2
        elif a == "--type" and i + 1 < len(args):
            media_type = args[i + 1]
            i += 2
        elif a == "--parent" and i + 1 < len(args):
            parent_id = int(args[i + 1])
            i += 2
        elif a == "--page" and i + 1 < len(args):
            page = int(args[i + 1])
            i += 2
        elif a == "--zone" and i + 1 < len(args):
            region = args[i + 1]
            i += 2
        elif a == "--mime" and i + 1 < len(args):
            mime_type = args[i + 1]
            i += 2
        elif a == "--notes" and i + 1 < len(args):
            notes = args[i + 1]
            i += 2
        else:
            i += 1

    if not filename:
        print(tr("media.err_file_required"), file=sys.stderr)
        return 2

    if media_type not in ("original", "derivative", "transcription"):
        print(tr("media.err_bad_type", type=media_type), file=sys.stderr)
        return 2

    # Auto-detect derivative type if parent is set
    if parent_id and media_type == "original":
        media_type = "derivative"

    cur = conn.execute(
        "INSERT INTO media (source_id, filename, media_type, derived_from_media_id, "
        "derived_page, derived_region, mime_type, notes) "
        "VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        (source_id, filename, media_type, parent_id, page, region, mime_type, notes),
    )
    conn.commit()
    print(tr("media.created", id=cur.lastrowid, file=filename))
    return 0


def cmd_lier(conn, args):
    """Link media to a person."""
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("media.err_media_id_required"), file=sys.stderr)
        return 2

    media_id = int(positional[0])
    person_id = None
    role = None

    i = 0
    while i < len(args):
        a = args[i]
        if a in ("--personne", "--person") and i + 1 < len(args):
            person_id = int(args[i + 1])
            i += 2
        elif a == "--role" and i + 1 < len(args):
            role = args[i + 1]
            i += 2
        else:
            i += 1

    if person_id is None:
        print(tr("media.err_person_required"), file=sys.stderr)
        return 2

    media = conn.execute("SELECT id FROM media WHERE id = ?", (media_id,)).fetchone()
    person = conn.execute("SELECT id FROM persons WHERE id = ?", (person_id,)).fetchone()
    if not media:
        print(tr("media.err_media_not_found", id=media_id), file=sys.stderr)
        return 1
    if not person:
        print(tr("media.err_person_not_found", id=person_id), file=sys.stderr)
        return 1

    conn.execute(
        "INSERT OR REPLACE INTO media_people (media_id, person_id, role) VALUES (?, ?, ?)",
        (media_id, person_id, role),
    )
    conn.commit()
    print(tr("media.linked_person", media=media_id, person=person_id))
    return 0


def cmd_lier_event(conn, args):
    """Link media to an event."""
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("media.err_media_id_required"), file=sys.stderr)
        return 2

    media_id = int(positional[0])
    event_id = None

    i = 0
    while i < len(args):
        a = args[i]
        if a in ("--evenement", "--event") and i + 1 < len(args):
            event_id = int(args[i + 1])
            i += 2
        else:
            i += 1

    if event_id is None:
        print(tr("media.err_event_required"), file=sys.stderr)
        return 2

    media = conn.execute("SELECT id FROM media WHERE id = ?", (media_id,)).fetchone()
    event = conn.execute("SELECT id FROM events WHERE id = ?", (event_id,)).fetchone()
    if not media:
        print(tr("media.err_media_not_found", id=media_id), file=sys.stderr)
        return 1
    if not event:
        print(tr("media.err_event_not_found", id=event_id), file=sys.stderr)
        return 1

    conn.execute(
        "INSERT OR REPLACE INTO media_events (media_id, event_id) VALUES (?, ?)",
        (media_id, event_id),
    )
    conn.commit()
    print(tr("media.linked_event", media=media_id, event=event_id))
    return 0


def cmd_sceller(conn, args):
    """Compute and store missing SHA-256 hashes."""
    project_root = None

    i = 0
    while i < len(args):
        a = args[i]
        if a in ("--racine", "--root") and i + 1 < len(args):
            project_root = args[i + 1]
            i += 2
        else:
            i += 1

    rows = conn.execute(
        "SELECT id, filename FROM media WHERE sha256 IS NULL OR sha256 = ''"
    ).fetchall()

    if not rows:
        print(tr("media.nothing_to_seal"))
        return 0

    sealed = 0
    missing = 0
    for row in rows:
        path = resolve_path(row["filename"], project_root)
        if not path.exists():
            print(tr("media.file_missing", file=row["filename"]), file=sys.stderr)
            missing += 1
            continue
        digest = compute_sha256(path)
        conn.execute("UPDATE media SET sha256 = ? WHERE id = ?", (digest, row["id"]))
        sealed += 1

    conn.commit()
    print(tr("media.sealed", sealed=sealed, missing=missing))
    return 0 if missing == 0 else 1


def cmd_verifier(conn, args):
    """Verify file integrity against stored SHA-256."""
    project_root = None

    i = 0
    while i < len(args):
        a = args[i]
        if a in ("--racine", "--root") and i + 1 < len(args):
            project_root = args[i + 1]
            i += 2
        else:
            i += 1

    rows = conn.execute(
        "SELECT id, filename, sha256 FROM media WHERE sha256 IS NOT NULL AND sha256 != ''"
    ).fetchall()

    if not rows:
        print(tr("media.nothing_to_verify"))
        return 0

    ok = 0
    changed = 0
    missing = 0
    for row in rows:
        path = resolve_path(row["filename"], project_root)
        if not path.exists():
            print(tr("media.verify_missing", file=row["filename"]))
            missing += 1
            continue
        actual = compute_sha256(path)
        if actual == row["sha256"]:
            ok += 1
        else:
            print(tr("media.verify_changed", file=row["filename"]))
            changed += 1

    print(tr("media.verify_summary", ok=ok, changed=changed, missing=missing))
    return 0 if changed == 0 and missing == 0 else 1


def cmd_liste(conn, args):
    """List media files."""
    source_id = None
    as_json = "--json" in args

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--source" and i + 1 < len(args):
            source_id = int(args[i + 1])
            i += 2
        else:
            i += 1

    query = "SELECT m.*, s.label AS source_label FROM media m LEFT JOIN sources s ON s.id = m.source_id WHERE 1=1"
    params = []
    if source_id:
        query += " AND m.source_id = ?"
        params.append(source_id)
    query += " ORDER BY m.id"

    rows = conn.execute(query, params).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("media.none"))
        return 0

    for r in rows:
        dtype = f" ({r['media_type']})" if r["media_type"] != "original" else ""
        sealed = " [scellé]" if r["sha256"] else ""
        parent = f" ← n°{r['derived_from_media_id']}" if r["derived_from_media_id"] else ""
        print(f"  n°{r['id']} · {r['filename']}{dtype}{sealed}{parent}")
    print(tr("media.total", n=len(rows)))
    return 0


def cmd_detail(conn, args):
    """Show detail of one media."""
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("media.err_media_id_required"), file=sys.stderr)
        return 2

    media_id = int(positional[0])
    as_json = "--json" in args

    row = conn.execute(
        "SELECT m.*, s.label AS source_label FROM media m "
        "LEFT JOIN sources s ON s.id = m.source_id WHERE m.id = ?",
        (media_id,),
    ).fetchone()
    if not row:
        print(tr("media.err_media_not_found", id=media_id), file=sys.stderr)
        return 1

    people = conn.execute(
        "SELECT p.id, p.full_name, mp.role FROM media_people mp "
        "JOIN persons p ON p.id = mp.person_id WHERE mp.media_id = ?",
        (media_id,),
    ).fetchall()
    events = conn.execute(
        "SELECT e.id, e.kind, p.full_name FROM media_events me "
        "JOIN events e ON e.id = me.event_id "
        "JOIN persons p ON p.id = e.person_id WHERE me.media_id = ?",
        (media_id,),
    ).fetchall()

    if as_json:
        result = dict(row)
        result["people"] = [dict(p) for p in people]
        result["events"] = [dict(e) for e in events]
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0

    d = dict(row)
    print(f"Média n°{d['id']} · {d['filename']}")
    print(f"  Type : {d['media_type']}")
    if d["source_label"]:
        print(f"  Source : {d['source_label']}")
    if d["sha256"]:
        print(f"  SHA-256 : {d['sha256'][:16]}…")
    else:
        print(f"  SHA-256 : (non scellé)")
    if d["derived_from_media_id"]:
        print(f"  Dérivé de : média n°{d['derived_from_media_id']}"
              f" (page {d['derived_page'] or '?'}, zone {d['derived_region'] or '?'})")
    if d["mime_type"]:
        print(f"  MIME : {d['mime_type']}")
    if d["notes"]:
        print(f"  Notes : {d['notes']}")
    if people:
        print(f"  Personnes liées :")
        for p in people:
            role = f" ({p['role']})" if p["role"] else ""
            print(f"    - n°{p['id']} {p['full_name']}{role}")
    if events:
        print(f"  Événements liés :")
        for e in events:
            print(f"    - n°{e['id']} {e['kind']} ({e['full_name']})")
    return 0


def cmd_derives(conn, args):
    """List derivatives of a media."""
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("media.err_media_id_required"), file=sys.stderr)
        return 2

    media_id = int(positional[0])
    as_json = "--json" in args

    rows = conn.execute(
        "SELECT * FROM media WHERE derived_from_media_id = ? ORDER BY id",
        (media_id,),
    ).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("media.no_derivatives"))
        return 0

    print(tr("media.derivatives_title", id=media_id, n=len(rows)))
    for r in rows:
        page = f" page {r['derived_page']}" if r["derived_page"] else ""
        region = f" zone {r['derived_region']}" if r["derived_region"] else ""
        print(f"  n°{r['id']} · {r['filename']}{page}{region}")
    return 0


COMMANDS = {
    "ajouter": cmd_ajouter,
    "add": cmd_ajouter,
    "lier": cmd_lier,
    "link": cmd_lier,
    "lier-event": cmd_lier_event,
    "link-event": cmd_lier_event,
    "sceller": cmd_sceller,
    "seal": cmd_sceller,
    "verifier": cmd_verifier,
    "verify": cmd_verifier,
    "liste": cmd_liste,
    "list": cmd_liste,
    "detail": cmd_detail,
    "derives": cmd_derives,
    "derivatives": cmd_derives,
}


def main():
    global _db_path
    args = i18n.init(sys.argv[1:])
    if not args or args[0] in ("-h", "--help"):
        print(__doc__)
        return 0 if args else 2

    db_path = args[0]
    if not Path(db_path).is_file():
        print(tr("media.err_db_not_found", db=db_path), file=sys.stderr)
        return 2

    _db_path = db_path

    if len(args) < 2:
        print(__doc__, file=sys.stderr)
        return 2

    command = args[1]
    if command not in COMMANDS:
        print(tr("media.err_bad_command", cmd=command), file=sys.stderr)
        return 2

    conn = get_conn(db_path)
    try:
        return COMMANDS[command](conn, args[2:])
    except sqlite3.Error as error:
        print(tr("media.err_db", error=str(error)), file=sys.stderr)
        return 1
    except ValueError as error:
        print(tr("media.err_value", error=str(error)), file=sys.stderr)
        return 2
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
