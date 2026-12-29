#!/usr/bin/env python3
"""Manage research questions, tasks, and session resume.

Usage: python research.py <base.db> <command> [options]

Commands:
  question  --question "..." [--personne ID] [--priorite low|normal|high]
            [--prochaine-etape "..."] [--createur NOM]     Crée une question
  tache     --description "..." [--question ID] [--assigne NOM]
            [--echeance AAAA-MM-JJ] [--bloque-par "..."]   Crée une tâche
  journal   --base NOM --requete "..." [--question ID] [--operateur NOM]
            [--repository NOM] [--scope "..."] [--methode M] [--resultat R]
            [--outcome O] [--pages P] [--cout C] [--reprise "..."]
                                                               Journalise une recherche
  resume    [--personne ID] [--question ID] [--json]        Reprend une session
  questions [--statut S] [--json]                           Liste les questions
  taches    [--statut S] [--json]                           Liste les tâches
  clore     QUESTION_ID [--decision "..."]                  Clôt une question
  done      TACHE_ID [--resultat "..."]                     Marque une tâche terminée

Exemples:
  python research.py arbre.db question --question "Quel navire pour Rosa ?" --personne 42
  python research.py arbre.db tache --description "Lire scan 18" --question 1
  python research.py arbre.db journal --base "AD69" --requete "Martin" --outcome none
  python research.py arbre.db resume --personne 42
  python research.py arbre.db questions --statut open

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


def cmd_question(conn, args):
    """Create a research question."""
    question = None
    person_id = None
    priority = "normal"
    next_step = None
    created_by = None

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--question" and i + 1 < len(args):
            question = args[i + 1]
            i += 2
        elif a in ("--personne", "--person") and i + 1 < len(args):
            person_id = int(args[i + 1])
            i += 2
        elif a in ("--priorite", "--priority") and i + 1 < len(args):
            priority = args[i + 1]
            i += 2
        elif a in ("--prochaine-etape", "--next-step") and i + 1 < len(args):
            next_step = args[i + 1]
            i += 2
        elif a in ("--createur", "--creator") and i + 1 < len(args):
            created_by = args[i + 1]
            i += 2
        else:
            i += 1

    if not question:
        print(tr("research.err_question_required"), file=sys.stderr)
        return 2

    if priority not in ("low", "normal", "high"):
        print(tr("research.err_bad_priority", priority=priority), file=sys.stderr)
        return 2

    cur = conn.execute(
        "INSERT INTO questions (subject_person_id, question, priority, next_step, created_by) "
        "VALUES (?, ?, ?, ?, ?)",
        (person_id, question, priority, next_step, created_by),
    )
    conn.commit()
    print(tr("research.question_created", id=cur.lastrowid))
    return 0


def cmd_tache(conn, args):
    """Create a task."""
    description = None
    question_id = None
    assignee = None
    due_date = None
    blocked_by = None

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--description" and i + 1 < len(args):
            description = args[i + 1]
            i += 2
        elif a == "--question" and i + 1 < len(args):
            question_id = int(args[i + 1])
            i += 2
        elif a in ("--assigne", "--assignee") and i + 1 < len(args):
            assignee = args[i + 1]
            i += 2
        elif a in ("--echeance", "--due") and i + 1 < len(args):
            due_date = args[i + 1]
            i += 2
        elif a in ("--bloque-par", "--blocked-by") and i + 1 < len(args):
            blocked_by = args[i + 1]
            i += 2
        else:
            i += 1

    if not description:
        print(tr("research.err_description_required"), file=sys.stderr)
        return 2

    cur = conn.execute(
        "INSERT INTO tasks (question_id, description, assignee, due_date, blocked_by) "
        "VALUES (?, ?, ?, ?, ?)",
        (question_id, description, assignee, due_date, blocked_by),
    )
    conn.commit()
    print(tr("research.task_created", id=cur.lastrowid))
    return 0


def cmd_journal(conn, args):
    """Log a research attempt with enriched fields."""
    base = None
    query = None
    question_id = None
    operator = None
    repository = None
    scope = None
    method = None
    result = ""
    outcome = None
    page_range = None
    cost = None
    resume_instructions = None
    period = None
    next_step = None

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--base" and i + 1 < len(args):
            base = args[i + 1]
            i += 2
        elif a in ("--requete", "--query") and i + 1 < len(args):
            query = args[i + 1]
            i += 2
        elif a == "--question" and i + 1 < len(args):
            question_id = int(args[i + 1])
            i += 2
        elif a in ("--operateur", "--operator") and i + 1 < len(args):
            operator = args[i + 1]
            i += 2
        elif a == "--repository" and i + 1 < len(args):
            repository = args[i + 1]
            i += 2
        elif a == "--scope" and i + 1 < len(args):
            scope = args[i + 1]
            i += 2
        elif a in ("--methode", "--method") and i + 1 < len(args):
            method = args[i + 1]
            i += 2
        elif a in ("--resultat", "--result") and i + 1 < len(args):
            result = args[i + 1]
            i += 2
        elif a == "--outcome" and i + 1 < len(args):
            outcome = args[i + 1]
            i += 2
        elif a in ("--pages", "--page-range") and i + 1 < len(args):
            page_range = args[i + 1]
            i += 2
        elif a in ("--cout", "--cost") and i + 1 < len(args):
            cost = args[i + 1]
            i += 2
        elif a in ("--reprise", "--resume") and i + 1 < len(args):
            resume_instructions = args[i + 1]
            i += 2
        elif a == "--periode" and i + 1 < len(args):
            period = args[i + 1]
            i += 2
        elif a in ("--suite", "--next-step") and i + 1 < len(args):
            next_step = args[i + 1]
            i += 2
        else:
            i += 1

    if not base or not query:
        print(tr("research.err_journal_required"), file=sys.stderr)
        return 2

    # Check which columns exist (for backward compatibility with pre-0.10.0 DBs)
    columns = {row[1] for row in conn.execute("PRAGMA table_info(research_log)")}

    values = {
        "base": base,
        "query": query,
        "result": result,
        "searched_on": "datetime('now')",
    }
    if "period" in columns and period:
        values["period"] = period
    if "next_step" in columns and next_step:
        values["next_step"] = next_step
    if "question_id" in columns and question_id:
        values["question_id"] = question_id
    if "operator" in columns and operator:
        values["operator"] = operator
    if "repository" in columns and repository:
        values["repository"] = repository
    if "scope" in columns and scope:
        values["scope"] = scope
    if "method" in columns and method:
        values["method"] = method
    if "outcome" in columns and outcome:
        values["outcome"] = outcome
    if "page_range" in columns and page_range:
        values["page_range"] = page_range
    if "cost" in columns and cost:
        values["cost"] = cost
    if "resume_instructions" in columns and resume_instructions:
        values["resume_instructions"] = resume_instructions

    # Build INSERT dynamically based on available columns
    cols = []
    placeholders = []
    params = []
    for col, val in values.items():
        if col == "searched_on":
            cols.append(col)
            placeholders.append(val)  # SQL function, not a parameter
        else:
            cols.append(col)
            placeholders.append("?")
            params.append(val)

    sql = f"INSERT INTO research_log ({', '.join(cols)}) VALUES ({', '.join(placeholders)})"
    cur = conn.execute(sql, params)
    conn.commit()
    print(tr("research.journal_created", id=cur.lastrowid))
    return 0


def cmd_resume(conn, args):
    """Resume a research session: show open questions and next steps."""
    person_id = None
    question_id = None
    as_json = "--json" in args

    i = 0
    while i < len(args):
        a = args[i]
        if a in ("--personne", "--person") and i + 1 < len(args):
            person_id = int(args[i + 1])
            i += 2
        elif a == "--question" and i + 1 < len(args):
            question_id = int(args[i + 1])
            i += 2
        else:
            i += 1

    # Build query for open questions
    query = "SELECT q.*, p.full_name FROM questions q LEFT JOIN persons p ON p.id = q.subject_person_id WHERE q.state IN ('open','in_progress','blocked')"
    params = []
    if person_id:
        query += " AND q.subject_person_id = ?"
        params.append(person_id)
    if question_id:
        query += " AND q.id = ?"
        params.append(question_id)
    query += " ORDER BY CASE q.priority WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END, q.opened_at"

    questions = conn.execute(query, params).fetchall()

    result = {"questions": []}
    for q in questions:
        q_dict = dict(q)
        # Get recent search attempts for this question
        try:
            searches = conn.execute(
                "SELECT id, searched_on, base, query, result, outcome, next_step, resume_instructions "
                "FROM research_log WHERE question_id = ? ORDER BY id DESC LIMIT 5",
                (q["id"],),
            ).fetchall()
            q_dict["recent_searches"] = [dict(s) for s in searches]
        except sqlite3.OperationalError:
            # Column question_id doesn't exist yet (pre-0.10.0 DB)
            q_dict["recent_searches"] = []

        # Get pending tasks
        tasks = conn.execute(
            "SELECT id, description, assignee, due_date, blocked_by, status "
            "FROM tasks WHERE question_id = ? AND status = 'pending' ORDER BY id",
            (q["id"],),
        ).fetchall()
        q_dict["pending_tasks"] = [dict(t) for t in tasks]

        result["questions"].append(q_dict)

    if as_json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0

    if not result["questions"]:
        print(tr("research.no_open_questions"))
        return 0

    print(tr("research.resume_title", n=len(result["questions"])))
    for q in result["questions"]:
        priority_icon = {"high": "!!!", "normal": "!!", "low": "!"}.get(q["priority"], "!")
        state_label = {"open": "ouverte", "in_progress": "en cours", "blocked": "bloquée"}.get(q["state"], q["state"])
        person_label = f" · {q['full_name']}" if q.get("full_name") else ""
        print(f"\n  [{priority_icon}] Question n°{q['id']} · {state_label}{person_label}")
        print(f"      {q['question']}")
        if q["next_step"]:
            print(f"      -> Prochaine étape : {q['next_step']}")

        if q["pending_tasks"]:
            print(f"      Tâches en attente ({len(q['pending_tasks'])}) :")
            for t in q["pending_tasks"]:
                assignee = f" ({t['assignee']})" if t["assignee"] else ""
                blocked = f" [bloquée: {t['blocked_by']}]" if t["blocked_by"] else ""
                print(f"        - n°{t['id']} : {t['description']}{assignee}{blocked}")

        if q["recent_searches"]:
            print(f"      Recherches récentes :")
            for s in q["recent_searches"]:
                outcome = f" [{s['outcome']}]" if s.get("outcome") else ""
                print(f"        - {s['searched_on'] or '?'} · {s['base']} · « {s['query']} » -> {s['result']}{outcome}")
                if s.get("resume_instructions"):
                    print(f"          reprise : {s['resume_instructions']}")
    return 0


def cmd_questions(conn, args):
    """List questions with optional status filter."""
    status = None
    as_json = "--json" in args

    i = 0
    while i < len(args):
        a = args[i]
        if a in ("--statut", "--status") and i + 1 < len(args):
            status = args[i + 1]
            i += 2
        else:
            i += 1

    query = "SELECT q.*, p.full_name FROM questions q LEFT JOIN persons p ON p.id = q.subject_person_id WHERE 1=1"
    params = []
    if status:
        query += " AND q.state = ?"
        params.append(status)
    query += " ORDER BY q.id DESC"

    rows = conn.execute(query, params).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("research.no_questions"))
        return 0

    for r in rows:
        person = f" · {r['full_name']}" if r["full_name"] else ""
        print(f"  n°{r['id']} · {r['state']} · {r['priority']}{person} · {r['question'][:70]}")
    print(tr("research.total_questions", n=len(rows)))
    return 0


def cmd_taches(conn, args):
    """List tasks with optional status filter."""
    status = None
    as_json = "--json" in args

    i = 0
    while i < len(args):
        a = args[i]
        if a in ("--statut", "--status") and i + 1 < len(args):
            status = args[i + 1]
            i += 2
        else:
            i += 1

    query = "SELECT t.*, q.question FROM tasks t LEFT JOIN questions q ON q.id = t.question_id WHERE 1=1"
    params = []
    if status:
        query += " AND t.status = ?"
        params.append(status)
    query += " ORDER BY t.id DESC"

    rows = conn.execute(query, params).fetchall()

    if as_json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=2))
        return 0

    if not rows:
        print(tr("research.no_tasks"))
        return 0

    for r in rows:
        assignee = f" · {r['assignee']}" if r["assignee"] else ""
        q_ref = f" · Q{r['question_id']}" if r["question_id"] else ""
        print(f"  n°{r['id']} · {r['status']}{assignee}{q_ref} · {r['description'][:70]}")
    print(tr("research.total_tasks", n=len(rows)))
    return 0


def cmd_clore(conn, args):
    """Close a question."""
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("research.err_question_id_required"), file=sys.stderr)
        return 2

    question_id = int(positional[0])
    decision = None
    i = 0
    while i < len(args):
        if args[i] in ("--decision",) and i + 1 < len(args):
            decision = args[i + 1]
            i += 2
        else:
            i += 1

    row = conn.execute("SELECT id FROM questions WHERE id = ?", (question_id,)).fetchone()
    if not row:
        print(tr("research.err_question_not_found", id=question_id), file=sys.stderr)
        return 1

    conn.execute(
        "UPDATE questions SET state = 'closed', closed_at = datetime('now'), closing_decision = ? WHERE id = ?",
        (decision, question_id),
    )
    conn.commit()
    print(tr("research.question_closed", id=question_id))
    return 0


def cmd_done(conn, args):
    """Mark a task as done."""
    positional = [a for a in args if not a.startswith("--")]
    if not positional:
        print(tr("research.err_task_id_required"), file=sys.stderr)
        return 2

    task_id = int(positional[0])
    result_text = None
    i = 0
    while i < len(args):
        if args[i] in ("--resultat", "--result") and i + 1 < len(args):
            result_text = args[i + 1]
            i += 2
        else:
            i += 1

    row = conn.execute("SELECT id FROM tasks WHERE id = ?", (task_id,)).fetchone()
    if not row:
        print(tr("research.err_task_not_found", id=task_id), file=sys.stderr)
        return 1

    conn.execute(
        "UPDATE tasks SET status = 'done', completed_at = datetime('now'), result = ? WHERE id = ?",
        (result_text, task_id),
    )
    conn.commit()
    print(tr("research.task_done", id=task_id))
    return 0


COMMANDS = {
    "question": cmd_question,
    "tache": cmd_tache,
    "task": cmd_tache,
    "journal": cmd_journal,
    "log": cmd_journal,
    "resume": cmd_resume,
    "questions": cmd_questions,
    "taches": cmd_taches,
    "tasks": cmd_taches,
    "clore": cmd_clore,
    "close": cmd_clore,
    "done": cmd_done,
}


def main():
    args = i18n.init(sys.argv[1:])
    if not args or args[0] in ("-h", "--help"):
        print(__doc__)
        return 0 if args else 2

    db_path = args[0]
    if not Path(db_path).is_file():
        print(tr("research.err_db_not_found", db=db_path), file=sys.stderr)
        return 2

    if len(args) < 2:
        print(__doc__, file=sys.stderr)
        return 2

    command = args[1]
    if command not in COMMANDS:
        print(tr("research.err_bad_command", cmd=command), file=sys.stderr)
        return 2

    conn = get_conn(db_path)
    try:
        return COMMANDS[command](conn, args[2:])
    except sqlite3.Error as error:
        print(tr("research.err_db", error=str(error)), file=sys.stderr)
        return 1
    except ValueError as error:
        print(tr("research.err_value", error=str(error)), file=sys.stderr)
        return 2
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
