#!/usr/bin/env python3
"""Manage claims (propositions) and readings (localized source readings).

Usage: python claims.py <base.db> <command> [options]

Commands:
  lire      SOURCE_ID --transcription "..." [--scan N] [--page N] [--zone x,y,w,h]
            [--observation "..."] [--lecteur NOM]     Enregistre une lecture localisée
  claim     --sujet TYPE:ID --proposition "..." [--niveau A|B|C] [--statut S]
            [--createur NOM] [--notes "..."]           Crée une proposition
  lier      CLAIM_ID READING_ID [--position supports|contradicts|neutral] [--note "..."]
                                                       Lie une lecture à un claim
  liste     [--sujet TYPE:ID] [--statut S] [--json]    Liste les claims
  detail    CLAIM_ID [--json]                          Détail d'un claim avec ses lectures
  lectures  SOURCE_ID [--json]                         Liste les lectures d'une source
  contredits [--json]                                  Claims disputed ou avec contradictions

Exemples:
  python claims.py arbre.db lire 3 --scan 17 --transcription "Décédé le 8 mai 1936"
  python claims.py arbre.db claim --sujet event:42 --proposition "Décès à Lyon le 08-05-1936" --niveau A
  python claims.py arbre.db lier 1 1 --position supports
  python claims.py arbre.db liste --statut disputed
  python claims.py arbre.db contredits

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


def cmd_lire(conn, args):
    """Record a localized reading of a source."""
    source_id = None
    transcription = None
    translation = None
    observation = None
    reader = None
    locator_type = None
    locator_value = None
    region = None

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--scan" and i + 1 < len(args):
            locator_type, locator_value = "scan", args[i + 1]
            i += 2
        elif a == "--page" and i + 1 < len(args):
            locator_type, locator_value = "page", args[i + 1]
            i += 2
        elif a == "--entree" and i + 1 < len(args):
            locator_type, locator_value = "entry", args[i + 1]
            i += 2
        elif a == "--zone" and i + 1 < len(args):
            region = args[i + 1]
            i += 2
        elif a == "--transcription" and i + 1 < len(args):
            transcription = args[i + 1]
            i += 2
        elif a == "--traduction" and i + 1 < len(args):
            translation = args[i + 1]
            i += 2
        elif a == "--observation" and i + 1 < len(args):
            observation = args[i + 1]
            i += 2
        elif a in ("--lecteur", "--reader") and i + 1 < len(args):
            reader = args[i + 1]
            i += 2
        elif not a.startswith("--") and source_id is None:
            source_id = int(a)
            i += 1
        else:
            i += 1

    if source_id is None:
        print(tr("claims.err_source_required"), file=sys.stderr)
        return 2

    # Verify source exists
    row = conn.execute("SELECT id, label FROM sources WHERE id = ?", (source_id,)).fetchone()
    if not row:
        print(tr("claims.err_source_not_found", id=source_id), file=sys.stderr)
        return 1

    cur = conn.execute(
        "INSERT INTO readings (source_id, locator_type, locator_value, region, "
        "transcription, translation, observation, reader) "
        "VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        (source_id, locator_type, locator_value, region,
         transcription, translation, observation, reader),
    )
    conn.commit()
    print(tr("claims.reading_created", id=cur.lastrowid, source=row["label"]))
    return 0


def cmd_claim(conn, args):
    """Create a claim (proposition)."""
    subject_type = None
    subject_id = None
    proposition = None
    certainty = None
    status = "proposed"
    created_by = None
    notes = None

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--sujet" and i + 1 < len(args):
            parts = args[i + 1].split(":", 1)
            if len(parts) == 2:
                subject_type, subject_id = parts[0], int(parts[1])
            i += 2
        elif a == "--proposition" and i + 1 < len(args):
            proposition = args[i + 1]
            i += 2
        elif a == "--niveau" and i + 1 < len(args):
            certainty = args[i + 1].upper()
            i += 2
        elif a == "--statut" and i + 1 < len(args):
            status = args[i + 1]
            i += 2
        elif a in ("--createur", "--creator") and i + 1 < len(args):
            created_by = args[i + 1]
            i += 2
        elif a == "--notes" and i + 1 < len(args):
            notes = args[i + 1]
            i += 2
        else:
            i += 1

    if not subject_type or subject_id is None or not proposition:
        print(tr("claims.err_claim_required"), file=sys.stderr)
        return 2

    if subject_type not in ("person", "event", "relation"):
        print(tr("claims.err_bad_subject_type", type=subject_type), file=sys.stderr)
        return 2

    if certainty and certainty not in ("A", "B", "C"):
        print(tr("claims.err_bad_certainty", level=certainty), file=sys.stderr)
        return 2

    if status not in ("proposed", "supported", "disputed", "rejected"):
        print(tr("claims.err_bad_status", status=status), file=sys.stderr)
        return 2

    cur = conn.execute(
        "INSERT INTO claims (subject_type, subject_id, proposition, status, certainty, created_by, notes) "
        "VALUES (?, ?, ?, ?, ?, ?, ?)",
        (subject_type, subject_id, proposition, status, certainty, created_by, notes),
    )
    conn.commit()
    print(tr("claims.claim_created", id=cur.lastrowid, subject=f"{subject_type}:{subject_id}"))
    return 0


def cmd_lier(conn, args):
    """Link a reading to a claim with a stance."""
    claim_id = None
    reading_id = None
    stance = "supports"
    note = None

    positional = []
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--position" and i + 1 < len(args):
            stance = args[i + 1]
            i += 2
        elif a == "--note" and i + 1 < len(args):
            note = args[i + 1]
            i += 2
        elif not a.startswith("--"):
            positional.append(a)
            i += 1
        else:
            i += 1

    if len(positional) >= 2:
        claim_id, reading_id = int(positional[0]), int(positional[1])

    if claim_id is None or reading_id is None:
        print(tr("claims.err_link_required"), file=sys.stderr)
        return 2

    if stance not in ("supports", "contradicts", "neutral"):
        print(tr("claims.err_bad_stance", stance=stance), file=sys.stderr)
        return 2

    # Verify both exist
    claim = conn.execute("SELECT id FROM claims WHERE id = ?", (claim_id,)).fetchone()
    reading = conn.execute("SELECT id FROM readings WHERE id = ?", (reading_id,)).fetchone()
    if not claim:
        print(tr("claims.err_claim_not_found", id=claim_id), file=sys.stderr)
        return 1
    if not reading:
        print(tr("claims.err_reading_not_found", id=reading_id), file=sys.stderr)
        return 1

    try:
        conn.execute(
            "INSERT INTO claim_readings (claim_id, reading_id, stance, note) VALUES (?, ?, ?, ?)",
            (claim_id, reading_id, stance, note),
        )
        conn.commit()
        print(tr("claims.link_created", claim=claim_id, reading=reading_id, stance=stance))
        return 0
    except sqlite3.IntegrityError:
        print(tr("claims.err_link_exists", claim=claim_id, reading=reading_id), file=sys.stderr)
        return 1


def cmd_liste(conn, args):
    """List claims with optional filters."""
    subject_filter = None
    status_filter = None
    as_json = "--json" in args

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--sujet" and i + 1 < len(args):
            subject_filter = args[i + 1]
            i += 2
        elif a == "--statut" and i + 1 < len(args):
            status_filter = args[i + 1]
            i += 2
        else:
            i += 1

    query = "SELECT * FROM claims WHERE 1=1"
    params = []
    if subject_filter:
        parts = subject_filter.split(":", 1)
        if len(parts) == 2:
            query += " AND subject_type = ? AND subject_id = ?"
            params.extend([parts[0], int(parts[1])])
    if status_filter:
        query += " AND status = ?"
        params.append(status_filter)
    query += " ORDER BY id DESC"

    rows = conn.execute(query, params).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("claims.none"))
        return 0

    for r in rows:
        cert = f" [{r['certainty']}]" if r["certainty"] else ""
        print(f"  n°{r['id']} · {r['subject_type']}:{r['subject_id']} · "
              f"{r['status']}{cert} · {r['proposition'][:80]}")
    print(tr("claims.total", n=len(rows)))
    return 0


def cmd_detail(conn, args):
    """Show detail of one claim with its readings."""
    as_json = "--json" in args
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("claims.err_claim_id_required"), file=sys.stderr)
        return 2

    claim_id = int(positional[0])
    claim = conn.execute("SELECT * FROM claims WHERE id = ?", (claim_id,)).fetchone()
    if not claim:
        print(tr("claims.err_claim_not_found", id=claim_id), file=sys.stderr)
        return 1

    readings = conn.execute(
        "SELECT r.*, cr.stance, cr.note AS link_note "
        "FROM claim_readings cr JOIN readings r ON r.id = cr.reading_id "
        "WHERE cr.claim_id = ? ORDER BY r.id",
        (claim_id,),
    ).fetchall()

    if as_json:
        result = dict(claim)
        result["readings"] = [dict(r) for r in readings]
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0

    cert = f" [{claim['certainty']}]" if claim["certainty"] else ""
    print(f"Claim n°{claim['id']} · {claim['subject_type']}:{claim['subject_id']} · "
          f"{claim['status']}{cert}")
    print(f"  Proposition : {claim['proposition']}")
    if claim["notes"]:
        print(f"  Notes : {claim['notes']}")
    if claim["created_by"]:
        print(f"  Créé par : {claim['created_by']} le {claim['created_at']}")
    if claim["supersedes"]:
        print(f"  Remplace : claim n°{claim['supersedes']}")

    if readings:
        print(f"\n  Lectures liées ({len(readings)}) :")
        for r in readings:
            loc = ""
            if r["locator_type"] and r["locator_value"]:
                loc = f" [{r['locator_type']} {r['locator_value']}]"
            stance_icon = {"supports": "+", "contradicts": "-", "neutral": "o"}.get(r["stance"], "?")
            print(f"    {stance_icon} reading n°{r['id']}{loc} · {r['stance']}")
            if r["transcription"]:
                text = r["transcription"][:100]
                print(f"      « {text} »")
            if r["reader"]:
                print(f"      lu par {r['reader']}")
    else:
        print(tr("claims.no_readings"))
    return 0


def cmd_lectures(conn, args):
    """List readings for a source."""
    as_json = "--json" in args
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("claims.err_source_id_required"), file=sys.stderr)
        return 2

    source_id = int(positional[0])
    source = conn.execute("SELECT id, label FROM sources WHERE id = ?", (source_id,)).fetchone()
    if not source:
        print(tr("claims.err_source_not_found", id=source_id), file=sys.stderr)
        return 1

    rows = conn.execute(
        "SELECT * FROM readings WHERE source_id = ? ORDER BY id", (source_id,)
    ).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    print(f"Source n°{source_id} : {source['label']}")
    if not rows:
        print(tr("claims.no_readings"))
        return 0

    for r in rows:
        loc = ""
        if r["locator_type"] and r["locator_value"]:
            loc = f" [{r['locator_type']} {r['locator_value']}]"
        if r["region"]:
            loc += f" zone {r['region']}"
        print(f"  n°{r['id']}{loc} · lu par {r['reader'] or '?'} le {r['read_at']}")
        if r["transcription"]:
            print(f"    « {r['transcription'][:100]} »")
        if r["supersedes"]:
            print(f"    (remplace la lecture n°{r['supersedes']})")
    return 0


def cmd_contredits(conn, args):
    """List disputed claims or claims with contradicting readings."""
    as_json = "--json" in args

    # Claims with status disputed
    disputed = conn.execute(
        "SELECT * FROM claims WHERE status = 'disputed' ORDER BY id"
    ).fetchall()

    # Claims with at least one 'contradicts' reading
    contradicted = conn.execute(
        "SELECT DISTINCT c.* FROM claims c "
        "JOIN claim_readings cr ON cr.claim_id = c.id "
        "WHERE cr.stance = 'contradicts' ORDER BY c.id"
    ).fetchall()

    all_ids = {r["id"] for r in disputed} | {r["id"] for r in contradicted}
    rows = conn.execute(
        f"SELECT * FROM claims WHERE id IN ({','.join('?' * len(all_ids))}) ORDER BY id",
        list(all_ids),
    ).fetchall() if all_ids else []

    if as_json:
        result = []
        for r in rows:
            d = dict(r)
            d["readings"] = [dict(x) for x in conn.execute(
                "SELECT r.*, cr.stance FROM claim_readings cr "
                "JOIN readings r ON r.id = cr.reading_id WHERE cr.claim_id = ?",
                (r["id"],),
            ).fetchall()]
            result.append(d)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("claims.no_contradictions"))
        return 0

    print(tr("claims.contradictions_title", n=len(rows)))
    for r in rows:
        cert = f" [{r['certainty']}]" if r["certainty"] else ""
        print(f"\n  Claim n°{r['id']} · {r['subject_type']}:{r['subject_id']} · {r['status']}{cert}")
        print(f"    {r['proposition']}")
        readings = conn.execute(
            "SELECT r.id, r.transcription, r.locator_type, r.locator_value, cr.stance "
            "FROM claim_readings cr JOIN readings r ON r.id = cr.reading_id "
            "WHERE cr.claim_id = ? ORDER BY cr.stance, r.id",
            (r["id"],),
        ).fetchall()
        for rd in readings:
            icon = {"supports": "+", "contradicts": "-", "neutral": "o"}.get(rd["stance"], "?")
            loc = f" [{rd['locator_type']} {rd['locator_value']}]" if rd["locator_type"] else ""
            text = (rd["transcription"] or "")[:80]
            print(f"      {icon} n°{rd['id']}{loc} · {rd['stance']} · « {text} »")
    return 0


COMMANDS = {
    "lire": cmd_lire,
    "claim": cmd_claim,
    "lier": cmd_lier,
    "liste": cmd_liste,
    "list": cmd_liste,
    "detail": cmd_detail,
    "lectures": cmd_lectures,
    "readings": cmd_lectures,
    "contredits": cmd_contredits,
    "contradictions": cmd_contredits,
}


def main():
    args = i18n.init(sys.argv[1:])
    if not args or args[0] in ("-h", "--help"):
        print(__doc__)
        return 0 if args else 2

    db_path = args[0]
    if not Path(db_path).is_file():
        print(tr("claims.err_db_not_found", db=db_path), file=sys.stderr)
        return 2

    if len(args) < 2:
        print(__doc__, file=sys.stderr)
        return 2

    command = args[1]
    if command not in COMMANDS:
        print(tr("claims.err_bad_command", cmd=command), file=sys.stderr)
        return 2

    conn = get_conn(db_path)
    try:
        return COMMANDS[command](conn, args[2:])
    except sqlite3.Error as error:
        print(tr("claims.err_db", error=str(error)), file=sys.stderr)
        return 1
    except ValueError as error:
        print(tr("claims.err_value", error=str(error)), file=sys.stderr)
        return 2
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
