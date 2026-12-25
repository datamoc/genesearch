#!/usr/bin/env python3
"""Build local and ID-only review reports from controle-preuves-dates-v14.json."""
import hashlib
import json
import sqlite3
from datetime import date
from pathlib import Path

import export_compare as ec

ROOT = Path(__file__).resolve().parent.parent
REPORT = ROOT / "travail/rapports/controle-preuves-dates-v14.json"
OWNERS = {
    "Gemini — Moselle/Sarre": {
        144, 2802, 3540, 3840, 3848, 3850, 3891, 4492, 5263,
        11379, 11416, 11495, 12805,
    },
    "Claude — Aveyron/Cantal": {
        787, 2301, 2305, 2309, 2311, 2312, 2571, 2574, 2604, 6749,
        6843, 8221, 8222, 8280, 8281, 8300, 11372, 11396, 11424,
        11454, 11455, 11634, 11716,
    },
    "À attribuer — ne pas rechercher sans réservation": {11398},
}


def main():
    report = json.loads(REPORT.read_text(encoding="utf-8"))
    issues = report["dates_B_divergentes"]
    ids = {issue["id"] for issue in issues}
    flat = [pid for group in OWNERS.values() for pid in group]
    assert len(flat) == len(set(flat)) == 37
    assert set(flat) == ids
    owner_of = {pid: owner for owner, group in OWNERS.items() for pid in group}

    conn = sqlite3.connect((ROOT / "arbre.db").as_uri() + "?mode=ro", uri=True)
    conn.row_factory = sqlite3.Row
    context = {}
    living = []
    for issue in issues:
        row = conn.execute(
            "SELECT e.id, e.claim, e.source_id, s.label AS source_label, "
            "ev.id AS event_id, ev.person_id, ev.kind, ev.date, ev.place, p.full_name "
            "FROM evidence e JOIN events ev ON ev.id=e.event_id "
            "JOIN persons p ON p.id=ev.person_id "
            "LEFT JOIN sources s ON s.id=e.source_id WHERE e.id=?",
            (issue["id"],),
        ).fetchone()
        value = dict(row)
        value.update(issue)
        context[issue["id"]] = value
        events = list(conn.execute(
            "SELECT kind, date FROM events WHERE person_id=?", (row["person_id"],)))
        deaths = [ec.year_of(event["date"]) for event in events
                  if event["kind"] in ("décès", "inhumation")]
        births = [ec.year_of(event["date"]) for event in events
                  if event["kind"] in ("naissance", "baptême")]
        deaths = [year for year in deaths if year is not None]
        births = [year for year in births if year is not None]
        if not deaths and (not births or min(births) > date(2026, 12, 24).year - 100):
            living.append(issue["id"])
    conn.close()
    assert not living, living

    lines = [
        "# Revue locale des divergences de dates B — audit v14",
        "",
        "Document local sensible. 37 alertes privées, pas 37 erreurs et aucune correction automatique.",
        "",
        "Couverture par propriétaire vérifiée : 37/37 ; personnes probablement vivantes selon le filtre conservateur : 0.",
        "",
    ]
    for owner, group in OWNERS.items():
        lines.extend([
            f"## {owner} ({len(group)})",
            "",
            "| Preuve | Événement | Date événement | Claim B | Exact normalisé | Années |",
            "|---:|---:|---|---|---|---|",
        ])
        for pid in sorted(group):
            value = context[pid]
            exact = ""
            if value.get("event_date_normalisee"):
                exact = value["event_date_normalisee"] + " → " + value["preuve_date_normalisee"]
            years = ""
            if value.get("event_years"):
                years = str(list(value["event_years"])) + " → " + str(list(value["preuve_years"]))
            claim = value["claim"].replace("|", "\\|")
            event_date = (value.get("event_date") or "").replace("|", "\\|")
            lines.append(
                f"| {pid} | {value['event_id']} | {event_date} | {claim} | {exact} | {years} |")
        lines.append("")
    local = ROOT / "travail/notes/2026-12-24_revue_dates_B_v14_locale.md"
    local.write_text("\n".join(lines), encoding="utf-8")

    shared = [
        "# Alertes de dates B v14 — transmission masquée",
        "",
        "Uniquement des identifiants : consulter le rapport JSON local sensible pour les claims. "
        "Aucune correction automatique ; traiter unitairement dans sa branche avec sauvegarde et `research_log`.",
        "Couverture 37/37 ; filtre conservateur : 0 personne probablement vivante dans cette liste.",
        "",
    ]
    for owner, group in OWNERS.items():
        shared.extend([f"## {owner}", ", ".join(str(pid) for pid in sorted(group)), ""])
    shared.extend([
        "Détails locaux : `travail/rapports/controle-preuves-dates-v14.json` et "
        "`travail/notes/2026-12-24_revue_dates_B_v14_locale.md`. "
        "Ne pas diffuser ce dernier sans nouveau filtrage.",
        "",
    ])
    masked = ROOT / "travail/notes/2026-12-24_dates_B_v14_partageable.md"
    masked.write_text("\n".join(shared), encoding="utf-8")
    print("coverage 37/37; probably_living 0")
    for path in (local, masked):
        print(hashlib.sha256(path.read_bytes()).hexdigest(), path.relative_to(ROOT))


if __name__ == "__main__":
    main()
