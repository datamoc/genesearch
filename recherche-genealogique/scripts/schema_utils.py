"""Utilitaires SQL partagés par l'initialisation et les migrations.

sqlite3.executescript() valide implicitement la transaction courante. Pour
préserver le mode --essai et les sauvegardes, les scripts sont ici découpés avec
sqlite3.complete_statement(), qui comprend les corps de déclencheurs.
"""
import hashlib
from pathlib import Path
import sqlite3
import unicodedata

from migration_utils import VERSION_ORDER


def sha256(path) -> str:
    """Return the lowercase hex SHA-256 digest of a file, streamed in 1 MiB chunks."""
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def get_conn(db_path):
    """Open a SQLite connection with Row factory and foreign_keys enabled."""
    conn = sqlite3.connect(db_path)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA foreign_keys = ON")
    return conn


def column_exists(conn, table, column):
    """Return True if `column` exists in `table`."""
    rows = conn.execute(f"PRAGMA table_info({table})").fetchall()
    return any(row[1] == column for row in rows)


def main_db_path(conn) -> str:
    """Return the filesystem path of the attached `main` SQLite database."""
    return next(r[2] for r in conn.execute("PRAGMA database_list") if r[1] == "main")


def resolve_root(cur, root_arg, *, allow_missing_table=False, require_person=True):
    """Resolve the root person id from an explicit arg, parametres, or first person."""
    if root_arg is not None:
        return root_arg
    try:
        row = cur.execute("SELECT valeur FROM parametres WHERE cle='racine_person_id'").fetchone()
        if row and str(row[0]).isdigit():
            return int(row[0])
    except sqlite3.OperationalError:
        if not allow_missing_table:
            raise
    row = cur.execute("SELECT id FROM persons ORDER BY id LIMIT 1").fetchone()
    if not row:
        if require_person:
            raise ValueError("La base ne contient aucune personne.")
        return None
    return row[0]


def fold(text, *, form="NFD", casefold=False, strip=False) -> str:
    """Normalize text by stripping combining accents and lowering case."""
    value = (text or "").strip() if strip else (text or "")
    decomposed = unicodedata.normalize(form, value)
    stripped = "".join(c for c in decomposed if unicodedata.category(c) != "Mn")
    return stripped.casefold() if casefold else stripped.lower()


def iter_statements(text):
    """Yield complete SQL statements, including CREATE TRIGGER bodies."""
    buffer = ""
    for line in text.splitlines(keepends=True):
        buffer += line
        if sqlite3.complete_statement(buffer):
            statement = buffer.strip()
            if _contains_sql(statement):
                yield statement
            buffer = ""
    if _contains_sql(buffer):
        yield buffer.strip()


def ensure_current_schema(conn, schema_text, error_type=ValueError,
                          current_version="0.14.0"):
    """Create an empty DB or refuse to replay schema on an older existing DB."""
    objects = {
        row[0]
        for row in conn.execute(
            "SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'"
        )
    }
    if not objects:
        started = not conn.in_transaction
        if started:
            conn.execute("BEGIN")
        try:
            execute_script(conn, schema_text)
        except Exception:
            if started:
                conn.rollback()
            raise
        return "created"

    versions = set()
    if "schema_version" in objects:
        versions = {
            row[0] for row in conn.execute("SELECT version FROM schema_version")
        }
    unknown = versions - set(VERSION_ORDER)
    if current_version not in versions or unknown:
        found = ", ".join(sorted(versions)) or "aucune"
        raise error_type(
            "Base existante dont le schéma n'est pas " + current_version +
            " (versions : " + found + "). Sauvegardez-la puis appliquez les "
            "migrations dans l'ordre avant --ajouter ; aucun import n'a été écrit."
        )
    return "existing"


def _contains_sql(statement):
    return any(line.strip() and not line.strip().startswith("--")
               for line in statement.splitlines())


def execute_script(conn, text):
    """Execute a script without executescript()'s implicit COMMIT."""
    count = 0
    for statement in iter_statements(text):
        conn.execute(statement)
        count += 1
    return count


def missing_fts5(error):
    message = str(error).lower()
    return "no such module" in message and "fts5" in message or "fts5" in message and "not available" in message


def apply_optional_fts(conn, text):
    """Apply FTS DDL in a savepoint; return ok, unavailable, or raise other errors."""
    conn.execute("SAVEPOINT schema_fts_v0140")
    try:
        execute_script(conn, text)
    except sqlite3.OperationalError as error:
        conn.execute("ROLLBACK TO schema_fts_v0140")
        conn.execute("RELEASE schema_fts_v0140")
        if missing_fts5(error):
            return "unavailable"
        raise
    else:
        conn.execute("RELEASE schema_fts_v0140")
        return "ok"


FTS_REBUILD_SQL = """
DELETE FROM recherche_fts;

INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
SELECT 'personne', p.id, COALESCE(p.full_name, ''),
       COALESCE((SELECT group_concat(e.place, ' ') FROM events e
                 WHERE e.person_id = p.id AND e.place IS NOT NULL), ''),
       COALESCE(p.notes, '')
FROM persons p;

INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
SELECT 'evenement', e.id, COALESCE(e.kind, ''), COALESCE(e.place, ''),
       COALESCE(e.date, '') || ' ' || COALESCE(e.date_original, '') || ' ' ||
       COALESCE(e.date_semantic, '') || ' ' || COALESCE(e.details, '')
FROM events e;

INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
SELECT 'citation', r.id, COALESCE(r.locator_value, r.locator_type, ''), '',
       COALESCE(r.transcription, '') || ' ' || COALESCE(r.translation, '') ||
       ' ' || COALESCE(r.observation, '')
FROM readings r;
"""


def rebuild_fts(conn):
    execute_script(conn, FTS_REBUILD_SQL)
