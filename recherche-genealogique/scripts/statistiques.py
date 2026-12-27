#!/usr/bin/env python3
"""Statistiques généalogiques complètes d'une base SQLite (parité avec arbre-gpui).

Toutes les moyennes et médianes démographiques portent uniquement sur des dates
exactes et sont masquées lorsque l'effectif est strictement inférieur à 5.

Usage :
  python statistiques.py [--base arbre.db] [--root ID] [--top 10] [--json]
"""
import argparse
import json
import re
import sqlite3
import sys
import unicodedata
from collections import Counter, defaultdict, deque
from pathlib import Path

MONTH_NAMES = {
    "JAN": 1, "FEB": 2, "MAR": 3, "APR": 4, "MAY": 5, "JUN": 6,
    "JUL": 7, "AUG": 8, "SEP": 9, "OCT": 10, "NOV": 11, "DEC": 12,
}
MONTH_LABELS = ["Janv.", "Févr.", "Mars", "Avr.", "Mai", "Juin", "Juil.", "Août", "Sept.", "Oct.", "Nov.", "Déc."]
APPROX_RE = re.compile(r"\b(ABT|EST|CAL|BEF|AFT|BET|FROM|TO|VERS|AVANT|APR[ÈE]S)\b", re.IGNORECASE)
YEAR_RE = re.compile(r"\b(\d{4})\b")
ANY_YEAR_RE = re.compile(r"\b(1[0-9]{3}|[5-9]\d{2}|20\d{2})\b")

TRADE_FAMILIES = (
    ("Agriculture", ("laboureur", "cultivateur", "agriculteur", "vigneron", "berger", "fermier", "journalier", "manoeuvre", "jardinier", "bucheron")),
    ("Artisanat", ("menuisier", "charpentier", "macon", "forgeron", "cordonnier", "tailleur", "tisserand", "boulanger", "boucher", "charron", "tonnelier", "serrurier", "meunier", "couturier")),
    ("Commerce", ("commercant", "marchand", "negociant", "epicier", "aubergiste", "cabaretier", "hotelier", "banquier")),
    ("Industrie & mines", ("mineur", "ouvrier", "metallurg", "usine", "mecanicien", "verrier")),
    ("Administration, santé & service", ("fonctionnaire", "instituteur", "professeur", "notaire", "avocat", "maire", "employe", "secretaire", "militaire", "gendarme", "domestique", "servante", "medecin", "infirmier")),
    ("Transport", ("voiturier", "cocher", "marin", "batelier", "cheminot", "chauffeur")),
)


def fold(text: str) -> str:
    norm = unicodedata.normalize("NFD", (text or "").strip())
    return "".join(c for c in norm if unicodedata.category(c) != "Mn").lower()


def exact_year(text):
    if not text or APPROX_RE.search(text):
        return None
    m = YEAR_RE.search(text)
    return int(m.group(1)) if m else None


def exact_month(text):
    if not text or APPROX_RE.search(text):
        return None
    s = text.strip()
    m_iso = re.match(r"^(\d{4})-(\d{1,2})(?:-\d{1,2})?$", s)
    if m_iso:
        month = int(m_iso.group(2))
        return month if 1 <= month <= 12 else None
    parts = s.upper().split()
    if len(parts) in (2, 3) and re.fullmatch(r"\d{4}", parts[-1]):
        return MONTH_NAMES.get(parts[-2])
    return None


def any_year(text):
    if not text:
        return None
    m = ANY_YEAR_RE.search(text)
    return int(m.group(1)) if m else None


def summary(values):
    if not values:
        return {"count": 0, "mean": None, "median": None, "min": None, "max": None}
    vals = sorted(values)
    n = len(vals)
    if n >= 5:
        mean = round(sum(vals) / n, 1)
        med = (vals[(n - 1) // 2] + vals[n // 2]) // 2
    else:
        mean = None
        med = None
    return {"count": n, "mean": mean, "median": med, "min": vals[0], "max": vals[-1]}


def fmt_summary(s, unit="ans"):
    if s["count"] == 0:
        return "— (n = 0)"
    if s["mean"] is None:
        return f"effectif insuffisant (n = {s['count']}, masqué si < 5)"
    mean_fr = f"{s['mean']:.1f}".replace(".", ",")
    return f"moy. {mean_fr} {unit} · méd. {s['median']} {unit} (de {s['min']} à {s['max']}, n = {s['count']})"


def primary_first_name(given_names, full_name):
    src = (given_names or "").strip() or ((full_name or "").split()[0] if (full_name or "").split() else "")
    for tok in re.split(r"[\s,]+", src):
        clean = tok.strip("()[]\"'.,;:-0123456789")
        if len(clean) >= 2:
            return fold(clean)
    return None


def resolve_root(cur, root_arg):
    if root_arg is not None:
        return root_arg
    try:
        row = cur.execute("SELECT valeur FROM parametres WHERE cle='racine_person_id'").fetchone()
        if row and str(row[0]).isdigit():
            return int(row[0])
    except sqlite3.OperationalError:
        pass
    row = cur.execute("SELECT id FROM persons ORDER BY id LIMIT 1").fetchone()
    return row[0] if row else None


def compute(db_path: Path, root_id=None, top: int = 10):
    con = sqlite3.connect(f"{db_path.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()

    persons = {}
    for pid, full_name, given, surname, sex in cur.execute(
        "SELECT id, full_name, given_names, surname, sex FROM persons"
    ):
        sx = (sex or "").strip().upper()
        persons[pid] = {
            "id": pid, "name": full_name, "given": given, "surname": surname,
            "sex": sx if sx in ("M", "F") else "?",
        }

    events_by_p = defaultdict(list)
    event_count = 0
    for eid, pid, kind, date, place, details in cur.execute(
        "SELECT id, person_id, kind, date, place, details FROM events"
    ):
        event_count += 1
        events_by_p[pid].append((eid, kind or "", date, place, details))

    # Non-refuted A-level event ids
    a_events = set()
    for eid, cert, notes in cur.execute("SELECT event_id, certainty, notes FROM evidence WHERE event_id IS NOT NULL"):
        if (cert or "").strip().upper() == "A" and not fold(notes or "").startswith("[refute"):
            a_events.add(eid)

    parents_of = defaultdict(list)
    children_of = defaultdict(list)
    spouses = set()
    rel_count = 0
    for pa, pb, kind in cur.execute("SELECT person_a, person_b, kind FROM relations"):
        rel_count += 1
        if kind == "parent":
            if pa not in parents_of[pb]:
                parents_of[pb].append(pa)
            if pb not in children_of[pa]:
                children_of[pa].append(pb)
        elif kind == "époux":
            spouses.add((min(pa, pb), max(pa, pb)))

    # Birth / death exact years & marriages
    birth_y, death_y, first_marr_y = {}, {}, {}
    births_m, marriages_m, deaths_m = [0] * 12, [0] * 12, [0] * 12
    names, places, professions, first_m, first_f = Counter(), Counter(), Counter(), Counter(), Counter()
    event_types = Counter()
    sex_counts = Counter()

    for pid, p in persons.items():
        sex_counts[p["sex"]] += 1
        skey = fold(p["surname"] if (p["surname"] or "").strip() else p["name"])
        if skey:
            names[skey] += 1
        fn = primary_first_name(p["given"], p["name"])
        if fn:
            if p["sex"] == "M":
                first_m[fn] += 1
            elif p["sex"] == "F":
                first_f[fn] += 1

        for _, kind, date, place, details in events_by_p.get(pid, ()):
            kf = fold(kind)
            if kf:
                event_types[kf] += 1
            if place and place.strip():
                places[fold(place)] += 1
            if kf in ("profession", "occupation", "metier") and details and details.strip():
                professions[fold(details)] += 1
            if date:
                m = exact_month(date)
                y = exact_year(date)
                if kf in ("naissance", "bapteme"):
                    if m:
                        births_m[m - 1] += 1
                    if y and (pid not in birth_y or kf == "naissance"):
                        birth_y[pid] = y
                elif kf in ("deces", "inhumation"):
                    if m:
                        deaths_m[m - 1] += 1
                    if y and (pid not in death_y or kf == "deces"):
                        death_y[pid] = y
                elif kf == "mariage":
                    if m:
                        marriages_m[m - 1] += 1
                    if y:
                        first_marr_y[pid] = min(first_marr_y.get(pid, 9999), y)

    # Demographics
    death_all, death_m, death_f = [], [], []
    brackets = Counter()
    oldest_people = []
    centuries = Counter()
    for pid, p in persons.items():
        by = birth_y.get(pid)
        if by is not None:
            cent = "Avant XVIe" if by < 1600 else ("XVIe s." if by < 1700 else ("XVIIe s." if by < 1800 else ("XVIIIe s." if by < 1900 else ("XIXe s." if by < 2000 else "XXe s. et +"))))
            centuries[cent] += 1
        dy = death_y.get(pid)
        if by is not None and dy is not None and 0 <= dy - by <= 120:
            age = dy - by
            death_all.append(age)
            if p["sex"] == "M":
                death_m.append(age)
            elif p["sex"] == "F":
                death_f.append(age)
            br = "< 15 ans" if age < 15 else ("15–39 ans" if age < 40 else ("40–59 ans" if age < 60 else ("60–79 ans" if age < 80 else "80 ans et +")))
            brackets[br] += 1
            oldest_people.append((age, f"{p['name']} ({by}–{dy})"))

    ch_m, ch_f, largest_fam = [], [], []
    fc_m, fc_f = [], []
    for pid, chs in children_of.items():
        if pid not in persons or not chs:
            continue
        p = persons[pid]
        if p["sex"] == "F":
            ch_f.append(len(chs))
        elif p["sex"] == "M":
            ch_m.append(len(chs))
        largest_fam.append((len(chs), p["name"]))
        if pid in birth_y:
            c_years = [birth_y[c] for c in chs if c in birth_y]
            if c_years:
                age = min(c_years) - birth_y[pid]
                if 12 <= age <= 85:
                    (fc_f if p["sex"] == "F" else fc_m if p["sex"] == "M" else []).append(age)

    ma_all, ma_m, ma_f = [], [], []
    for pid, my in first_marr_y.items():
        if pid in birth_y:
            age = my - birth_y[pid]
            if 12 <= age <= 95:
                ma_all.append(age)
                if persons[pid]["sex"] == "M":
                    ma_m.append(age)
                elif persons[pid]["sex"] == "F":
                    ma_f.append(age)

    gaps, longest_m = [], []
    for a, b in spouses:
        if a not in persons or b not in persons:
            continue
        pa, pb = persons[a], persons[b]
        if a in birth_y and b in birth_y:
            g = (birth_y[b] - birth_y[a]) if (pa["sex"] == "M" and pb["sex"] == "F") else ((birth_y[a] - birth_y[b]) if (pa["sex"] == "F" and pb["sex"] == "M") else None)
            if g is not None and -50 <= g <= 50:
                gaps.append(g)
        my = first_marr_y.get(a) or first_marr_y.get(b)
        if my and a in death_y and b in death_y:
            end = min(death_y[a], death_y[b])
            if 0 <= end - my <= 85:
                longest_m.append((end - my, f"{pa['name']} × {pb['name']} ({my}–{end})"))

    oldest_people.sort(reverse=True)
    largest_fam.sort(reverse=True)
    longest_m.sort(reverse=True)

    # Trade families
    trade_counts = Counter()
    for label, cnt in professions.items():
        fam = next((name for name, kws in TRADE_FAMILIES if any(w in label for w in kws)), "Autre")
        trade_counts[fam] += cnt

    # Depth & completeness
    root = resolve_root(cur, root_id)
    depth = None
    if root is not None and root in persons:
        gen_map = {root: 0}
        q = deque([root])
        oldest_any = None
        oldest_a = None
        while q:
            pid = q.popleft()
            g = gen_map[pid]
            e_any, e_a = None, None
            for eid, _, date, _, _ in events_by_p.get(pid, ()):
                y = any_year(date)
                if y is not None:
                    e_any = y if e_any is None else min(e_any, y)
                    if eid in a_events:
                        e_a = y if e_a is None else min(e_a, y)
            if e_any is not None and (oldest_any is None or e_any < oldest_any[1]):
                oldest_any = (persons[pid]["name"], e_any, g)
            if e_a is not None and (oldest_a is None or e_a < oldest_a[1]):
                oldest_a = (persons[pid]["name"], e_a, g)
            for par in parents_of.get(pid, ()):
                if par in persons and par not in gen_map:
                    gen_map[par] = g + 1
                    q.append(par)

        level = [root]
        gens = []
        highest_full = 0
        full_broken = False
        for g in range(13):
            if not level:
                break
            theo = 2 ** g
            filled = len(level)
            uniq = len(set(level))
            gens.append((g, theo, filled, uniq))
            if not full_broken and filled == theo:
                highest_full = g
            else:
                full_broken = True
            nxt = []
            for pid in level:
                for par in parents_of.get(pid, ())[:2]:
                    if par in persons:
                        nxt.append(par)
            level = nxt

        depth = {
            "root_id": root,
            "root_name": persons[root]["name"],
            "direct_ancestors": len(gen_map) - 1,
            "max_gen": max(gen_map.values()),
            "highest_full_gen": highest_full,
            "oldest_any": oldest_any,
            "oldest_record_a": oldest_a,
            "generations": gens,
        }

    con.close()
    return {
        "totals": {"persons": len(persons), "events": event_count, "relations": rel_count, "male": sex_counts["M"], "female": sex_counts["F"], "unknown_sex": sex_counts["?"]},
        "depth": depth,
        "death_age_all": summary(death_all),
        "death_age_male": summary(death_m),
        "death_age_female": summary(death_f),
        "death_age_brackets": [(k, brackets[k]) for k in ("< 15 ans", "15–39 ans", "40–59 ans", "60–79 ans", "80 ans et +")],
        "children_per_mother": summary(ch_f),
        "children_per_father": summary(ch_m),
        "first_child_age_mother": summary(fc_f),
        "first_child_age_father": summary(fc_m),
        "marriage_age_all": summary(ma_all),
        "marriage_age_male": summary(ma_m),
        "marriage_age_female": summary(ma_f),
        "spouse_age_gap": summary(gaps),
        "oldest_people": oldest_people[:5],
        "largest_families": largest_fam[:5],
        "longest_marriages": longest_m[:5],
        "births_by_month": births_m,
        "marriages_by_month": marriages_m,
        "deaths_by_month": deaths_m,
        "births_by_century": [(k, centuries[k]) for k in ("Avant XVIe", "XVIe s.", "XVIIe s.", "XVIIIe s.", "XIXe s.", "XXe s. et +")],
        "trade_families": trade_counts.most_common(),
        "first_names_male": first_m.most_common(top),
        "first_names_female": first_f.most_common(top),
        "names": names.most_common(top),
        "places": places.most_common(top),
        "professions": professions.most_common(top),
    }


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--base", type=Path, default=Path("arbre.db"))
    p.add_argument("--root", type=int, default=None)
    p.add_argument("--top", type=int, default=10)
    p.add_argument("--json", action="store_true")
    o = p.parse_args(argv)

    data = compute(o.base, o.root, o.top)
    if o.json:
        print(json.dumps(data, ensure_ascii=False, indent=2))
        return 0

    t = data["totals"]
    print(f"=== Totaux ===\n  {t['persons']} personnes ({t['male']} H / {t['female']} F / {t['unknown_sex']} ?) · {t['events']} événements · {t['relations']} relations")
    if data["depth"]:
        d = data["depth"]
        print(f"\n=== Profondeur & complétude (depuis #{d['root_id']} {d['root_name']}) ===")
        print(f"  Génération complète max : G{d['highest_full_gen']} | Profondeur max : G{d['max_gen']} ({d['direct_ancestors']} ancêtres uniques)")
        if d["oldest_any"]:
            print(f"  Plus ancien (toutes preuves) : {d['oldest_any'][0]} — {d['oldest_any'][1]} (G{d['oldest_any'][2]})")
        if d["oldest_record_a"]:
            print(f"  Plus ancien (preuve A lue)   : {d['oldest_record_a'][0]} — {d['oldest_record_a'][1]} (G{d['oldest_record_a'][2]})")
        for g, theo, filled, uniq in d["generations"]:
            print(f"    G{g:<2} : {filled:>4}/{theo:<4} ({100*filled/theo:5.1f} %) · {uniq} unique(s)")

    print("\n=== Démographie (dates exactes uniquement) ===")
    for label, key, unit in (
        ("Âge au décès (tous)", "death_age_all", "ans"),
        ("Âge au décès (H)", "death_age_male", "ans"),
        ("Âge au décès (F)", "death_age_female", "ans"),
        ("Enfants par femme", "children_per_mother", "enf."),
        ("Enfants par homme", "children_per_father", "enf."),
        ("Âge au 1er mariage (tous)", "marriage_age_all", "ans"),
        ("Âge au 1er mariage (H)", "marriage_age_male", "ans"),
        ("Âge au 1er mariage (F)", "marriage_age_female", "ans"),
        ("Écart d'âge mari − femme", "spouse_age_gap", "ans"),
        ("Âge au 1er enfant (mère)", "first_child_age_mother", "ans"),
        ("Âge au 1er enfant (père)", "first_child_age_father", "ans"),
    ):
        print(f"  {label:<26} : {fmt_summary(data[key], unit)}")

    print("\n=== Palmarès ===")
    for title, key, unit in (
        ("Doyen(ne)s", "oldest_people", "ans"),
        ("Familles nombreuses", "largest_families", "enf."),
        ("Mariages les plus longs", "longest_marriages", "ans"),
    ):
        print(f"  {title} : " + " | ".join(f"{name} ({val} {unit})" for val, name in data[key]))

    print("\n=== Prénoms les plus courants ===")
    print("  Hommes : " + ", ".join(f"{k.capitalize()} ({v})" for k, v in data["first_names_male"]))
    print("  Femmes : " + ", ".join(f"{k.capitalize()} ({v})" for k, v in data["first_names_female"]))
    print("\n=== Noms les plus fréquents ===")
    print("  " + ", ".join(f"{k.upper()} ({v})" for k, v in data["names"]))
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
