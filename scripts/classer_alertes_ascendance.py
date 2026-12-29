#!/usr/bin/env python3
"""Classe les alertes selon les parentés directes, conjugales et descendantes.

Usage : python scripts/classer_alertes_ascendance.py BASE.db "NOM Exact" RAPPORT.json SORTIE.json [--ajouts|--all]

Lecture seule de la base et du rapport. La sortie JSON est locale et sensible ;
la console ne donne que des comptes et des IDs. Un mariage ne transforme pas les
parents du conjoint en ancêtres directs. Classes : direct, ascendance_conjoint,
descendance_directe, partiel, hors_perimetre et relation_introuvable.
"""
import hashlib
import json
import sqlite3
import sys
from collections import Counter, defaultdict
from pathlib import Path


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def main():
    if len(sys.argv) not in (5, 6) or (len(sys.argv) == 6 and sys.argv[5] not in ("--ajouts", "--all")):
        raise SystemExit(__doc__)
    db_path, root_name, report_path, output_path = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]), Path(sys.argv[4])
    scope = sys.argv[5] if len(sys.argv) == 6 else "--ajouts"
    report = json.loads(report_path.read_text(encoding="utf-8"))
    issues = (report.get("issues", []) if scope == "--all"
              else report.get("comparison", {}).get("added_issues", []))
    connection = sqlite3.connect(db_path.resolve().as_uri() + "?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("BEGIN")
        roots = connection.execute("SELECT id FROM persons WHERE full_name = ?", (root_name,)).fetchall()
        if len(roots) != 1:
            raise ValueError(f"Racine : {len(roots)} personne(s) portent exactement ce nom")
        root_id = roots[0]["id"]
        names = {row["id"]: row["full_name"] for row in connection.execute("SELECT id, full_name FROM persons")}
        parents = defaultdict(list)
        children = defaultdict(list)
        for row in connection.execute("SELECT person_a, person_b FROM relations WHERE kind = 'parent'"):
            parents[row["person_b"]].append(row["person_a"])
            children[row["person_a"]].append(row["person_b"])

        def generations_from(person_id, adjacency):
            generations = {person_id: 0}
            queue = [person_id]
            for current in queue:
                for related in adjacency[current]:
                    if related not in generations:
                        generations[related] = generations[current] + 1
                        queue.append(related)
            return generations

        direct = generations_from(root_id, parents)
        descendants = generations_from(root_id, children)
        spouse_ids = set()
        for row in connection.execute(
                "SELECT person_a, person_b FROM relations WHERE kind = 'époux' AND (person_a = ? OR person_b = ?)",
                (root_id, root_id)):
            spouse_ids.add(row["person_b"] if row["person_a"] == root_id else row["person_a"])
        conjoints = [{
            "id": spouse_id,
            "name": names.get(spouse_id),
            "generations": generations_from(spouse_id, parents),
        } for spouse_id in sorted(spouse_ids)]

        relation_cache = {}
        event_cache = {}

        def relation(relation_id):
            if relation_id not in relation_cache:
                relation_cache[relation_id] = connection.execute(
                    "SELECT id, person_a, person_b, kind FROM relations WHERE id = ?", (relation_id,)
                ).fetchone()
            return relation_cache[relation_id]

        def event(event_id):
            if event_id not in event_cache:
                event_cache[event_id] = connection.execute(
                    "SELECT id, person_id, kind FROM events WHERE id = ?", (event_id,)
                ).fetchone()
            return event_cache[event_id]

        classified = []
        for issue in issues:
            relation_id = issue.get("relation_id")
            if relation_id is None and issue.get("type", "").startswith("relation"):
                relation_id = issue.get("id")
            event_id = issue.get("event_id")
            row = relation(relation_id) if relation_id is not None else None
            event_row = event(event_id) if row is None and event_id is not None else None
            if row is not None:
                person_ids = sorted({row["person_a"], row["person_b"]})
                target_kind = row["kind"]
            elif event_row is not None:
                person_ids = [event_row["person_id"]]
                target_kind = event_row["kind"]
            else:
                person_ids = []
                target_kind = None

            memberships = {}
            for person_id in person_ids:
                sets = []
                if person_id in direct:
                    sets.append("direct")
                if person_id != root_id and person_id in descendants:
                    sets.append("descendance")
                sets.extend(f"conjoint:{conjoint['id']}" for conjoint in conjoints
                            if person_id in conjoint["generations"])
                memberships[person_id] = sets

            conjoint_match = None
            if not person_ids:
                classification = "relation_introuvable"
            elif all("direct" in memberships[person_id] for person_id in person_ids):
                classification = "direct"
            elif all("descendance" in memberships[person_id] for person_id in person_ids):
                classification = "descendance_directe"
            else:
                conjoint_match = next((conjoint["id"] for conjoint in conjoints
                                       if all(f"conjoint:{conjoint['id']}" in memberships[person_id]
                                              for person_id in person_ids)), None)
                if conjoint_match is not None:
                    classification = "ascendance_conjoint"
                elif any(memberships[person_id] for person_id in person_ids):
                    classification = "partiel"
                else:
                    classification = "hors_perimetre"
            classified.append({
                "issue_key": f"{issue.get('type')}:{issue.get('id')}",
                "type": issue.get("type"),
                "id": issue.get("id"),
                "relation_id": relation_id,
                "event_id": event_id,
                "target_kind": target_kind,
                "classification": classification,
                "conjoint_id": conjoint_match,
                "persons": [{
                    "id": person_id,
                    "name": names.get(person_id),
                    "direct_generation": direct.get(person_id),
                    "descendant_generation": descendants.get(person_id),
                    "memberships": memberships[person_id],
                } for person_id in person_ids],
            })

        counts = Counter(item["classification"] for item in classified)
        by_type = {classification: dict(Counter(item["type"] for item in classified
                                                if item["classification"] == classification))
                   for classification in sorted(counts)}
        result = {
            "db": str(db_path.resolve()),
            "db_sha256": sha256(db_path),
            "report": str(report_path.resolve()),
            "report_sha256": sha256(report_path),
            "scope": scope,
            "root": {"id": root_id, "name": root_name},
            "direct_ancestor_count_including_root": len(direct),
            "direct_descendant_count_including_root": len(descendants),
            "spouses": [{"id": conjoint["id"], "name": conjoint["name"],
                         "ancestor_count_including_spouse": len(conjoint["generations"])}
                        for conjoint in conjoints],
            "classified_total": len(classified),
            "classification_counts": dict(counts),
            "counts_by_type": by_type,
            "classified_issues": classified,
        }
        output_path.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(json.dumps({
            "db_sha256": result["db_sha256"],
            "root_id": root_id,
            "scope": scope,
            "direct_ancestor_count_including_root": len(direct),
            "direct_descendant_count_including_root": len(descendants),
            "spouses": result["spouses"],
            "classified_total": len(classified),
            "classification_counts": dict(counts),
            "counts_by_type": by_type,
            "ids_by_classification": {classification: [item["issue_key"] for item in classified
                                                        if item["classification"] == classification]
                                      for classification in sorted(counts)},
            "output": str(output_path.resolve()),
        }, ensure_ascii=False, indent=2))
        return 0
    finally:
        connection.close()


if __name__ == "__main__":
    raise SystemExit(main())
