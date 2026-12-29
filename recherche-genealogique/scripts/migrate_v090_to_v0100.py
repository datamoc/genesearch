#!/usr/bin/env python3
"""Migrate an investigation database from schema v0.9.0 to v0.10.0.

Adds the Phase 2 tables (questions, tasks) and enriches research_log
with new columns for structured research tracking.

Usage: python migrate_v090_to_v0100.py <base.db> [--essai]

--essai rolls back everything at the end (dry run).
Stdlib only.
"""
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from schema_utils import column_exists  # noqa: E402
from migration_utils import MigrationError, preflight  # noqa: E402

SOURCE_VERSION = "0.9.0"
TARGET_VERSION = "0.10.0"
REQUIRED_COLUMNS = {
    "persons": {"id"},
    "research_log": {"id", "base", "query", "result"},
}
FORBIDDEN_OBJECTS = ("questions", "tasks")

NEW_TABLES = [
    """CREATE TABLE IF NOT EXISTS questions (
  id              INTEGER PRIMARY KEY,
  subject_person_id INTEGER REFERENCES persons(id),
  question        TEXT NOT NULL,
  priority        TEXT NOT NULL DEFAULT 'normal'
                  CHECK (priority IN ('low','normal','high')),
  state           TEXT NOT NULL DEFAULT 'open'
                  CHECK (state IN ('open','in_progress','blocked','closed')),
  next_step       TEXT,
  opened_at       TEXT DEFAULT (datetime('now')),
  closed_at       TEXT,
  closing_decision TEXT,
  created_by      TEXT
)""",
    """CREATE TABLE IF NOT EXISTS tasks (
  id              INTEGER PRIMARY KEY,
  question_id     INTEGER REFERENCES questions(id),
  description     TEXT NOT NULL,
  assignee        TEXT,
  due_date        TEXT,
  blocked_by      TEXT,
  status          TEXT NOT NULL DEFAULT 'pending'
                  CHECK (status IN ('pending','done','abandoned')),
  result          TEXT,
  created_at      TEXT DEFAULT (datetime('now')),
  completed_at    TEXT
)""",
    "CREATE INDEX IF NOT EXISTS idx_questions_subject ON questions(subject_person_id)",
    "CREATE INDEX IF NOT EXISTS idx_questions_state ON questions(state)",
    "CREATE INDEX IF NOT EXISTS idx_tasks_question ON tasks(question_id)",
    "CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status)",
]

# New columns to add to research_log (name, type, default)
NEW_COLUMNS = [
    ("question_id", "INTEGER REFERENCES questions(id)", None),
    ("operator", "TEXT", None),
    ("repository", "TEXT", None),
    ("scope", "TEXT", None),
    ("query_literal", "TEXT", None),
    ("spellings", "TEXT", None),
    ("filters", "TEXT", None),
    ("page_range", "TEXT", None),
    ("method", "TEXT", None),
    ("outcome", "TEXT", None),
    ("cost", "TEXT", None),
    ("resume_instructions", "TEXT", None),
]


def migrate(conn):
    """Apply the v0.10.0 schema. Returns stats."""
    preflight(conn, SOURCE_VERSION, TARGET_VERSION, REQUIRED_COLUMNS,
              FORBIDDEN_OBJECTS)
    stats = {"tables_created": 0, "columns_added": 0, "columns_skipped": 0}

    conn.execute("BEGIN")

    # 1. Create new tables
    for stmt in NEW_TABLES:
        conn.execute(stmt)
        stats["tables_created"] += 1

    # 2. Add new columns to research_log
    for col_name, col_type, col_default in NEW_COLUMNS:
        if column_exists(conn, "research_log", col_name):
            stats["columns_skipped"] += 1
            continue
        default_clause = f" DEFAULT {col_default}" if col_default else ""
        conn.execute(
            f"ALTER TABLE research_log ADD COLUMN {col_name} {col_type}{default_clause}"
        )
        stats["columns_added"] += 1

    # 3. Record schema version
    conn.execute("INSERT OR IGNORE INTO schema_version (version) VALUES ('0.10.0')")
    return stats


def main():
    args = i18n.init(sys.argv[1:])
    dry_run = "--essai" in args
    args = [a for a in args if a != "--essai"]
    if len(args) != 1 or not Path(args[0]).is_file():
        print(__doc__, file=sys.stderr)
        return 2

    db_path = args[0]

    conn = sqlite3.connect(db_path)
    conn.execute("PRAGMA foreign_keys = ON")
    try:
        stats = migrate(conn)
        if dry_run:
            conn.rollback()
            print(tr("migrate2.dry_run", **stats))
        else:
            conn.commit()
            print(tr("migrate2.done", db=db_path, **stats))
        return 0
    except MigrationError as error:
        conn.rollback()
        print(tr("migrate2.error", error=tr(error.key, **error.values)),
              file=sys.stderr)
        return 1
    except sqlite3.Error as error:
        conn.rollback()
        print(tr("migrate2.error", error=str(error)), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
