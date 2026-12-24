#!/usr/bin/env python3
"""Generate local Geneanet/archive research leads from the tree frontier.

No network request is made. URLs are printed or written to a local JSON file so
the user can open them in an already authenticated browser. Only people who are
probably deceased are included by default.

Usage: python geneanet_pistes.py <base.db> [--racine "Nom"] [--limite N]
       [--json pistes.json]
"""
import json
import sqlite3
import sys
from datetime import date
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple
from urllib.parse import urlencode

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
import export_compare as ec  # noqa: E402


GENEANET = "https://www.geneanet.org/fonds/individus/"


def commune(place: Optional[str]) -> str:
    return (place or "").split(",")[0].strip().replace("_", " ")


def event_year(person: ec.Person, kinds: Tuple[str, ...]) -> Optional[int]:
    years = [ec.year_of(event.date) for event in person.events if event.kind in kinds]
    years = [year for year in years if year is not None]
    return min(years) if years else None


def birth_year(person: ec.Person) -> Optional[int]:
    return event_year(person, ("naissance", "baptême"))


def death_year(person: ec.Person) -> Optional[int]:
    return event_year(person, ("décès", "inhumation"))


def birth_place(person: ec.Person) -> Optional[str]:
    return next((event.place for event in person.events
                 if event.kind in ("naissance", "baptême") and event.place), None)


def probably_living(person: ec.Person, today: date) -> bool:
    """Conservative privacy filter; unknown dates are not treated as deceased."""
    if death_year(person) is not None:
        return False
    born = birth_year(person)
    return born is None or born > today.year - 100


def generator_url(person: ec.Person) -> Optional[str]:
    """Build a Geneanet index URL without asserting that a result exists."""
    if not person.surname or not person.given_names:
        return None
    parameters = [("nom", person.surname), ("prenom", person.given_names)]
    place = commune(birth_place(person))
    if place:
        parameters.append(("place__0__", place))
    parameters.append(("go", "1"))
    return GENEANET + "?" + urlencode(parameters)


def archive_hint(person: ec.Person) -> str:
    place = birth_place(person) or ""
    normalized = place.casefold()
    if "aveyron" in normalized:
        archive = "Archives départementales de l’Aveyron"
    elif "moselle" in normalized:
        archive = "Archives départementales de la Moselle"
    elif "cantal" in normalized:
        archive = "Archives départementales du Cantal"
    else:
        archive = "Archives départementales du lieu de naissance"
    return "%s — registres paroissiaux/état civil et tables de %s (à consulter)" % (
        archive, commune(place) or "la commune")


def ancestor_generations(root: int, parent_links: set) -> Dict[int, int]:
    parents: Dict[int, List[int]] = {}
    for parent, child in parent_links:
        parents.setdefault(child, []).append(parent)
    generations = {root: 0}
    queue = [root]
    for child in queue:
        for parent in parents.get(child, []):
            if parent not in generations:
                generations[parent] = generations[child] + 1
                queue.append(parent)
    return generations


def find_root(people: Sequence[ec.Person], motif: Optional[str]) -> Optional[int]:
    if not motif:
        return None
    if motif.isdigit():
        identifier = int(motif)
        if any(person.id == identifier for person in people):
            return identifier
    matches = [person for person in people if person.full_name == motif]
    if len(matches) != 1 or matches[0].id is None:
        raise ValueError("Racine introuvable ou ambiguë : %s" % motif)
    return matches[0].id


def build_leads(people: Sequence[ec.Person], parent_links: set, root: Optional[str] = None,
                today: Optional[date] = None, limit: int = 50) -> Dict[str, object]:
    today = today or date.today()
    root_id = find_root(people, root)
    generations = (ancestor_generations(root_id, parent_links)
                   if root_id is not None else {person.id: 0 for person in people if person.id is not None})
    parents = {child for _, child in parent_links}
    candidates: List[Tuple[float, int, ec.Person, int]] = []
    for person in people:
        if person.id is None or person.id not in generations or person.id in parents:
            continue
        if probably_living(person, today) or not person.full_name or person.full_name == "?":
            continue
        born = birth_year(person)
        place = birth_place(person)
        generation = generations[person.id]
        score = (4 if born and 1792 <= born <= 1920 else 2 if born and born >= 1600 else 1)
        score += 2 if place else 0
        score += 1 if any(event.kind == "mariage" for event in person.events) else 0
        score -= 0.3 * generation
        candidates.append((score, born or 9999, person, generation))
    candidates.sort(key=lambda item: (-item[0], item[1], item[2].id or 0))
    leads: List[Dict[str, object]] = []
    for score, born, person, generation in candidates[:max(1, limit)]:
        leads.append({
            "id": person.id, "name": person.full_name, "birth_year": birth_year(person),
            "death_year": death_year(person), "birth_place": birth_place(person),
            "generation": generation, "score": round(score, 2),
            "geneanet_url": generator_url(person), "archive_hint": archive_hint(person),
            "status": "piste — à vérifier dans les sources",
        })
    return {"total": len(candidates), "shown": len(leads), "leads": leads}


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = i18n.init(list(sys.argv[1:] if argv is None else argv))
    if not args or args[0] in ("-h", "--help"):
        print(tr("pistes.help"))
        return 0 if args else 2
    root: Optional[str] = None
    limit = 50
    json_path: Optional[Path] = None
    positional: List[str] = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg == "--racine" and i + 1 < len(args):
            root = args[i + 1]
            i += 2
        elif arg == "--limite" and i + 1 < len(args):
            try:
                limit = max(1, int(args[i + 1]))
            except ValueError:
                print(tr("pistes.bad_limit"), file=sys.stderr)
                return 2
            i += 2
        elif arg == "--json" and i + 1 < len(args):
            json_path = Path(args[i + 1])
            i += 2
        else:
            positional.append(arg)
            i += 1
    if len(positional) != 1:
        print(tr("pistes.help"), file=sys.stderr)
        return 2
    try:
        people, parent_links, _ = ec.load_database(Path(positional[0]))
        report = build_leads(people, parent_links, root=root, limit=limit)
        print(tr("pistes.summary", total=report["total"], shown=report["shown"]))
        print(tr("pistes.privacy"))
        for lead in report["leads"]:
            print(tr("pistes.row", id=lead["id"], name=lead["name"],
                     birth=lead["birth_year"] or "?", place=lead["birth_place"] or "?",
                     url=lead["geneanet_url"] or "-", archives=lead["archive_hint"]))
        if not report["leads"]:
            print(tr("pistes.none"))
        if json_path:
            json_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
            print(tr("pistes.json", path=str(json_path)))
        return 0
    except (OSError, sqlite3.Error, ValueError) as error:
        print(tr("pistes.error", error=str(error)), file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
