#!/usr/bin/env python3
"""Read-only consistency checks for evidence levels and local source files.

Usage: python controle_preuves.py <base.db> [--limite N] [--json rapport.json]

The database is opened with SQLite mode=ro. No issue is corrected automatically.
Details of unsupported facts are local and sensitive; only their counts are printed.
"""
import json
import re
import sqlite3
import sys
import unicodedata
from collections import Counter, defaultdict
from datetime import date as calendar_date
from pathlib import Path
from typing import Dict, FrozenSet, List, Optional, Sequence, Tuple

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402


DEDUCTION = re.compile(r"^\s*(?:déduit|déduction|deduit|deduction)\b", re.IGNORECASE)
TRANSCRIPTION = re.compile(r"«[^»\r\n]+»|“[^”\r\n]+”|„[^“\r\n]+“|\"[^\"\r\n]+\"")


def deduction_note(notes: Optional[str]) -> bool:
    """Only a leading deduction is flagged; mentions of trees later are not enough."""
    return bool(DEDUCTION.match(notes or ""))


def transcription_note(notes: Optional[str]) -> bool:
    """Require an actual quoted transcription, not merely a nonempty comment."""
    return bool(TRANSCRIPTION.search(notes or ""))


APPROXIMATE = re.compile(
    r"\b(?:ABT|BEF|AFT|EST|CAL|BET|VERS|CIRCA|CA|AVANT|APRÈS|APRES|ENTRE)\b|[?~]",
    re.IGNORECASE)
DATE_ISO = re.compile(r"(?<!\d)(\d{4})-(\d{1,2})-(\d{1,2})(?!\d)")
DATE_NUMERIC = re.compile(r"(?<!\d)(\d{1,2})([/-])(\d{1,2})\2(\d{4})(?!\d)")
DATE_TEXT = re.compile(
    r"(?<!\d)(\d{1,2})(?:\s*(?:er|re|\.))?\s+([A-Za-zÀ-ÿ]+)\.?\s+(\d{4})(?!\d)",
    re.IGNORECASE)
DATE_RANGE = re.compile(
    r"(?<!\d)\d{1,2}\s*[-–]\s*\d{1,2}\s+[A-Za-zÀ-ÿ]+\.?\s+\d{4}(?!\d)",
    re.IGNORECASE)
MONTHS = {
    "jan": 1, "janv": 1, "janvier": 1, "january": 1, "januar": 1,
    "feb": 2, "fev": 2, "fevrier": 2, "february": 2, "februar": 2,
    "mar": 3, "mars": 3, "march": 3, "marz": 3,
    "apr": 4, "avr": 4, "avril": 4, "april": 4,
    "may": 5, "mai": 5,
    "jun": 6, "juin": 6, "june": 6, "juni": 6,
    "jul": 7, "juil": 7, "juillet": 7, "july": 7, "juli": 7,
    "aug": 8, "aout": 8, "august": 8,
    "sep": 9, "sept": 9, "september": 9,
    "oct": 10, "octobre": 10, "october": 10, "oktober": 10,
    "nov": 11, "novembre": 11, "november": 11,
    "dec": 12, "decembre": 12, "december": 12, "dezember": 12,
}
KIND_WORDS = {
    "naissance": ("naissance", "ne", "nee", "birth", "birt"),
    "bapteme": ("bapteme", "baptise", "baptisee", "baptism", "bapt"),
    "deces": ("deces", "mort", "morte", "death", "deat"),
    "inhumation": ("inhumation", "sepulture", "burial", "buri"),
    "mariage": ("mariage", "marie", "maries", "marriage", "marr"),
}


def fold(text: Optional[str]) -> str:
    decomposed = unicodedata.normalize("NFKD", text or "")
    return "".join(char for char in decomposed
                   if unicodedata.category(char) != "Mn").casefold()


def date_candidates(text: Optional[str]) -> List[Tuple[int, Tuple[int, int, int]]]:
    """Return valid full dates and their offsets; partial dates are ignored."""
    text = text or ""
    found = []
    for match in DATE_ISO.finditer(text):
        found.append((match.start(), tuple(int(match.group(i)) for i in (1, 2, 3))))
    for match in DATE_NUMERIC.finditer(text):
        found.append((match.start(), (int(match.group(4)), int(match.group(3)),
                                      int(match.group(1)))))
    for match in DATE_TEXT.finditer(text):
        month = MONTHS.get(fold(match.group(2)))
        if month:
            found.append((match.start(), (int(match.group(3)), month, int(match.group(1)))))
    valid = []
    for start, (year, month, day) in sorted(set(found)):
        try:
            calendar_date(year, month, day)
        except ValueError:
            continue
        valid.append((start, (year, month, day)))
    return valid


def exact_event_date(text: Optional[str]) -> Optional[Tuple[int, int, int]]:
    if not text or APPROXIMATE.search(text) or DATE_RANGE.search(text):
        return None
    values = {value for _, value in date_candidates(text)}
    return next(iter(values)) if len(values) == 1 else None


def kind_mentioned(claim: Optional[str], kind: Optional[str]) -> bool:
    folded_claim, folded_kind = fold(claim), fold(kind)
    words = KIND_WORDS.get(folded_kind, (folded_kind,))
    return any(re.search(r"(?<![a-z])" + re.escape(word) + r"(?![a-z])", folded_claim)
               for word in words if word)


def exact_claim_date(claim: Optional[str], kind: Optional[str]) -> Optional[Tuple[int, int, int]]:
    """Accept one unambiguous full date in a claim of the same event kind.

    Every full-date occurrence must represent the same date and have no
    approximate prefix. ``?`` and ``~`` anywhere make the claim approximate.
    Multiple distinct dates are all ignored, even when only one is approximate:
    this prevents a burial or mention date from becoming the event date.
    """
    if (not kind_mentioned(claim, kind) or DATE_RANGE.search(claim or "")
            or re.search(r"[?~]", claim or "")):
        return None
    candidates = date_candidates(claim)
    distinct = {value for _, value in candidates}
    if len(distinct) != 1:
        return None
    for start, _ in candidates:
        prefix = (claim or "")[:start]
        if " : " in prefix:
            prefix = prefix.split(" : ", 1)[1]
        if APPROXIMATE.search(prefix):
            return None
    return next(iter(distinct))


def iso_date(value: Tuple[int, int, int]) -> str:
    return "%04d-%02d-%02d" % value


def date_divergence(event_date: Optional[str], kind: Optional[str],
                    claim: Optional[str]) -> Optional[Tuple[str, str]]:
    event = exact_event_date(event_date)
    proof = exact_claim_date(claim, kind)
    if event and proof and event != proof:
        return iso_date(event), iso_date(proof)
    return None


def divergent_a_proof_dates(proofs: Sequence[Dict[str, object]], kind: Optional[str]
                            ) -> List[Dict[str, object]]:
    """Return dated A proofs only when one event has distinct exact claim dates.

    Approximate dates, free-form claims and claims containing several distinct
    full dates are ignored by ``exact_claim_date``. This is a private review
    hint, never an automatic correction or a choice between the proofs.
    """
    grouped = defaultdict(list)
    for proof in proofs:
        claim = proof.get("claim")
        proof_id = proof.get("proof_id")
        certainty = proof.get("certainty")
        if certainty is not None and str(certainty).upper() != "A":
            continue
        if not isinstance(claim, str) or not isinstance(proof_id, int):
            continue
        value = exact_claim_date(claim, kind)
        if value is None:
            continue
        normalized = iso_date(value)
        grouped[normalized].append({
            "id": proof_id, "claim": claim,
            "source_id": proof.get("source_id"),
            "date_normalisee": normalized})
    if len(grouped) < 2:
        return []
    ordered = []
    for normalized in sorted(grouped):
        ordered.extend(sorted(grouped[normalized], key=lambda proof: proof["id"]))
    return ordered


YEAR = re.compile(r"(?<!\d)(\d{4})(?!\d)")
BOUNDED_DATE = re.compile(
    r"\b(?:BEF|AFT|BET|ENTRE|AVANT|APRÈS|APRES|ANTÉRIEUR|ANTERIEUR|"
    r"POSTÉRIEUR|POSTERIEUR)\b",
    re.IGNORECASE)


def canonical_claim_tail(claim: Optional[str], kind: Optional[str]) -> Optional[str]:
    """Return the text after ``name : kind`` only for canonical event claims."""
    if not claim or not kind or " : " not in claim:
        return None
    value = claim.split(" : ", 1)[1].strip()
    match = re.match(re.escape(kind.strip()) + r"(?![\w])", value, re.IGNORECASE)
    return value[match.end():].strip() if match else None


# Forme canonique « [RÉFUTÉ PAR A n°ID] » et forme à barre oblique
# « [RÉFUTÉ/CORRIGÉ PAR A n°ID] », toutes deux documentées dans l'aide ;
# la strictité (un seul marqueur, ID cite, dates distinctes) est inchangée.
_SLASH_VARIANT = r"(?:\s*/\s*(?:RÉFUTÉ|REFUTÉ|CORRIGÉ|CORRIGE))?"

B_ARBITRATION = re.compile(
    r"\[(RÉFUTÉ|REFUTÉ|CORRIGÉ|CORRIGE|COMPATIBLE)" + _SLASH_VARIANT
    + r"\s+(?:PAR|AVEC)\s+A\b",
    re.IGNORECASE)


def b_variant_arbitration(notes: Optional[str]) -> Optional[str]:
    """Return explicit human arbitration metadata, never infer it from [ECART]."""
    match = B_ARBITRATION.search(notes or "")
    if not match:
        return None
    if fold(match.group(1)) == "compatible":
        return "compatible_avec_A"
    return "refutee_ou_corrigee_par_A"


A_ARBITRATION_REF = re.compile(
    r"\[(?:RÉFUTÉ|REFUTÉ|CORRIGÉ|CORRIGE)" + _SLASH_VARIANT
    + r"\s+PAR\s+A\s+n°\s*(\d+)\b",
    re.IGNORECASE)
A_ARBITRATION_ANY = re.compile(
    r"\[(?:RÉFUTÉ|REFUTÉ|CORRIGÉ|CORRIGE)" + _SLASH_VARIANT
    + r"\s+PAR\s+A\b",
    re.IGNORECASE)


def arbiter_date(target: Optional[Dict[str, object]], kind: Optional[str]) -> Optional[Tuple[int, int, int]]:
    """Date exacte d'une preuve arbitre ; None si elle n'en a pas ou porte elle-même une marque."""
    if not target:
        return None
    claim, notes = target.get("claim"), target.get("notes")
    if A_ARBITRATION_ANY.search(notes if isinstance(notes, str) else ""):
        return None
    return exact_claim_date(claim if isinstance(claim, str) else None, kind)


def a_arbitration_target_proof(proof_id: int, claim: Optional[str], notes: Optional[str],
                               proofs: Sequence[Dict[str, object]], kind: Optional[str]
                               ) -> Optional[Dict[str, object]]:
    """Return the cited A proof only for an explicit, different-date arbitration.

    The marker must name another A proof of the same event. Both claims need one
    unambiguous exact date and those dates must differ; ambiguous markers stay open.
    """
    any_markers = A_ARBITRATION_ANY.findall(notes or "")
    matches = A_ARBITRATION_REF.findall(notes or "")
    if len(any_markers) != 1 or len(matches) != 1:
        return None
    target_id = int(matches[0])
    if target_id == proof_id:
        return None
    source = next((proof for proof in proofs
                   if proof.get("proof_id") == proof_id), None)
    target = next((proof for proof in proofs
                   if proof.get("proof_id") == target_id), None)
    if source is None or target is None:
        return None
    for proof in (source, target):
        certainty = proof.get("certainty")
        if certainty is not None and str(certainty).upper() != "A":
            return None
    source_date = exact_claim_date(claim, kind)
    target_claim = target.get("claim")
    target_date = exact_claim_date(target_claim if isinstance(target_claim, str) else None, kind)
    if source_date is None or target_date is None or source_date == target_date:
        return None
    return target


def year_divergence(event_date: Optional[str], kind: Optional[str], claim: Optional[str]
                    ) -> Optional[Tuple[Tuple[int, ...], Tuple[int, ...]]]:
    """Compare years in unbounded dates; bounded intervals need human review."""
    tail = canonical_claim_tail(claim, kind)
    if not event_date or tail is None:
        return None
    if BOUNDED_DATE.search(event_date) or BOUNDED_DATE.search(tail):
        return None
    event_years = {int(value) for value in YEAR.findall(without_parenthetical(event_date))}
    claim_years = {int(value) for value in YEAR.findall(without_parenthetical(tail))}
    if event_years and claim_years and event_years != claim_years:
        return tuple(sorted(event_years)), tuple(sorted(claim_years))
    return None


PLACE_STOPWORDS = frozenset({
    "le", "la", "les", "du", "de", "des", "d", "l", "cimetiere",
    "eglise", "paroisse", "commune", "france",
})
PARENTHETICAL = re.compile(r"\([^)]*\)")
DATE_LIKE_AT_START = re.compile(r"^(?:\d{4}|\d{1,2}[\s./-])", re.IGNORECASE)


def without_parenthetical(text: Optional[str]) -> str:
    """Ignore act references and other notes in parentheses before comparing places."""
    return PARENTHETICAL.sub(" ", text or "")


def place_tokens(text: Optional[str]) -> FrozenSet[str]:
    cleaned = without_parenthetical(text)
    return frozenset(token for token in re.findall(r"\w+", fold(cleaned), re.UNICODE)
                     if token not in PLACE_STOPWORDS)


def first_place_tokens(text: Optional[str]) -> FrozenSet[str]:
    # Clean first: a parenthetical act note may itself contain a comma.
    cleaned = without_parenthetical(text)
    return place_tokens(cleaned.split(",", 1)[0])


def canonical_claim_place(claim: Optional[str], kind: Optional[str],
                          event_date: Optional[str]) -> Optional[str]:
    """Extract a place only from the canonical ``name : kind date place`` form."""
    if not claim or " : " not in claim:
        return None
    tail = claim.split(" : ", 1)[1].strip()
    prefix = " ".join(part for part in (kind, event_date) if part).strip()
    if not prefix or len(tail) <= len(prefix):
        return None
    if fold(tail[:len(prefix)]) != fold(prefix) or not tail[len(prefix)].isspace():
        return None
    place = tail[len(prefix):].strip()
    if not place:
        return None
    # A richer claim may add a date missing from the event; do not mistake it for a place.
    if not event_date and DATE_LIKE_AT_START.match(place):
        return None
    return place


def place_divergence(event_place: Optional[str], kind: Optional[str],
                     event_date: Optional[str], claim: Optional[str]) -> Optional[Tuple[str, str]]:
    """Flag clear locality conflicts, ignoring free claims and compatible precision.

    Parenthetical notes are ignored. A locality contained in the other place is
    considered compatible; different hamlets or communes remain reviewable.
    """
    claim_place = canonical_claim_place(claim, kind, event_date)
    if not event_place or not claim_place:
        return None
    event_first = first_place_tokens(event_place)
    claim_first = first_place_tokens(claim_place)
    if (not event_first or not claim_first or event_first == claim_first
            or event_first <= claim_first or claim_first <= event_first):
        return None
    if (event_first <= place_tokens(claim_place)
            or claim_first <= place_tokens(event_place)):
        return None
    return event_place.strip(), claim_place


PARENTAL_MENTION = re.compile(
    r"\b(?:fils|fille)\s+(?:legitime|légitime|legitimes|légitimes|naturel|naturelle)\b"
    r"|\b(?:filius\s+legitimus|filia\s+legitima)\b",
    re.IGNORECASE)
ALIVE_MENTION = re.compile(
    r"\b(?:vivoit|vivait|vivant|vivante|vivoient|vivants|vivantes)\b",
    re.IGNORECASE)
DEAD_MENTION = re.compile(r"\b(?:feu|feue|defunct|défunct)\b", re.IGNORECASE)
BEF_BOUND = re.compile(r"\bBEF\b", re.IGNORECASE)
AFT_BOUND = re.compile(r"\bAFT\b", re.IGNORECASE)
CLAIM_PERSON_ID = re.compile(r"(?<![\w])(?:n[°º]|#)\s*(\d+)(?!\d)", re.IGNORECASE)
NON_PERSON_ID_PREFIX = re.compile(
    r"\b(?:acte|actes|registre|image|vue|source|cote|reference|réf|folio|page)\s*$",
    re.IGNORECASE)


def claim_person_ids(claim: Optional[str]) -> List[int]:
    """Extract explicit person IDs, excluding act/image/source reference numbers."""
    ids = []
    for match in CLAIM_PERSON_ID.finditer(claim or ""):
        if NON_PERSON_ID_PREFIX.search((claim or "")[:match.start()]):
            continue
        identifier = int(match.group(1))
        if identifier not in ids:
            ids.append(identifier)
    return ids


def parental_union_review(relation_kind: Optional[str], notes: Optional[str]) -> bool:
    """Ask for review of an A union whose note mentions legitimate parentage.

    This is intentionally not an A/C verdict: the same act may explicitly say
    that the parents were married, or only name them as parents of the spouses.
    """
    return fold(relation_kind) == "epoux" and bool(PARENTAL_MENTION.search(notes or ""))


def death_bound_review(event_kind: Optional[str], claim: Optional[str],
                       notes: Optional[str]) -> Optional[str]:
    """Flag a short note that appears to contradict a BEF/AFT death bound.

    Long transcriptions are ignored because they may mention several people.
    """
    if fold(event_kind) != "deces" or len(notes or "") > 160:
        return None
    claim, notes = claim or "", notes or ""
    if BEF_BOUND.search(claim) and ALIVE_MENTION.search(notes):
        return "BEF_avec_mention_de_vie"
    if AFT_BOUND.search(claim) and DEAD_MENTION.search(notes):
        return "AFT_avec_mention_de_deces"
    return None


YEAR_ONLY = re.compile(r"^\s*(\d{4})\s*$")
AGE_PATTERNS = (
    re.compile(r"\bâg[ée]e?\s+(?:de\s+)?(\d{1,3})\s+ans?\b", re.IGNORECASE),
    re.compile(r"\b(\d{1,3})\s+ans?\b", re.IGNORECASE),
    re.compile(r"\baged?\s+(\d{1,3})\s+years?\b", re.IGNORECASE),
    re.compile(r"\b(\d{1,3})\s+Jahre\b", re.IGNORECASE),
    re.compile(r"\berat\s+(\d{1,3})\s*\.?\s+annorum\b", re.IGNORECASE),
    re.compile(r"\bætatis\s+su[æa]e?\s+(\d{1,3})\s*\.?\s+ann?\b", re.IGNORECASE),
)


def declared_age(claim: Optional[str]) -> Optional[int]:
    """Return one unambiguous plausible age from a claim, never from notes.

    Restricting extraction to the claim avoids assigning a spouse's, parent's
    or witness's age from a long transcription to the deceased person.
    """
    values = set()
    for pattern in AGE_PATTERNS:
        for match in pattern.finditer(claim or ""):
            values.add(int(match.group(1)))
    if len(values) != 1:
        return None
    age = values.pop()
    return age if 0 <= age <= 110 else None


def age_range_at_death(death_date: Optional[str],
                       birth_date: Optional[str]) -> Optional[Tuple[int, int]]:
    """Return the possible age range, or None when dates are not precise enough."""
    death = exact_event_date(death_date)
    if death is None or not birth_date:
        return None
    birth = exact_event_date(birth_date)
    if birth is not None:
        years = death[0] - birth[0] - ((death[1], death[2]) < (birth[1], birth[2]))
        possible = (years, years)
    else:
        match = YEAR_ONLY.match(birth_date)
        if not match:
            return None
        year = int(match.group(1))
        possible = (death[0] - year - 1, death[0] - year)
    if possible[1] < 0:
        return None
    return possible


def declared_age_divergence(death_date: Optional[str], birth_date: Optional[str],
                            claim: Optional[str]) -> Optional[Tuple[int, Tuple[int, int]]]:
    """Flag only a raw gap of at least two years beyond the possible range.

    A one-year tolerance accounts for birthday and declared-age conventions.
    This is a review hint, not proof that either date or the declared age is wrong.
    """
    age = declared_age(claim)
    possible = age_range_at_death(death_date, birth_date)
    if age is None or possible is None:
        return None
    if age < possible[0] - 1 or age > possible[1] + 1:
        return age, possible
    return None


NAME_PARTICLES = frozenset({
    'de', 'du', 'des', 'la', 'le', 'les', 'del', 'della', 'di', 'van',
    'von', 'der', 'den', 'ten', 'ter',
})
URL_IN_TEXT = re.compile(r'(?:https?://|www\.)[^\s]+', re.IGNORECASE)
PERSON_ID_MENTION = re.compile(
    r'\bpersonnes?\s*(?:n[°º]|#)\s*(\d+)(?!\d)', re.IGNORECASE)
MARITAL_WORDS = re.compile(r'\b(?:marié|mariée|mariés|mariées)\b', re.IGNORECASE)


def text_words(text: Optional[str]) -> List[str]:
    return re.findall(r'[a-z0-9]+', fold(text))


def distinctive_words(text: Optional[str]) -> FrozenSet[str]:
    return frozenset(word for word in text_words(text)
                     if word not in NAME_PARTICLES and len(word) > 1)


def proof_text(proof: Dict[str, object], include_source: bool) -> str:
    keys = ['evidence_claim', 'notes']
    if include_source:
        keys += ['source_label', 'reference']
    text = ' '.join(str(proof.get(key) or '') for key in keys)
    text = MARITAL_WORDS.sub(' ', text)
    return URL_IN_TEXT.sub(' ', text)


def proof_mentions_person(person_id: int, person: Dict[str, object],
                          proof: Dict[str, object], include_source: bool) -> bool:
    """Conservative spouse match: explicit person ID or given name + surname.

    Act numbers such as ``mariage n°12`` are not person IDs. A surname alone
    never suffices; if structured given names are NULL, they are derived from
    ``full_name`` when possible. Marital words are removed so ``marié`` does
    not become the given name ``Marie`` after accent folding.
    """
    text = proof_text(proof, include_source)
    if any(int(match.group(1)) == person_id for match in PERSON_ID_MENTION.finditer(text)):
        return True
    tokens = set(text_words(text))
    full = distinctive_words(person.get('full_name'))
    surname = distinctive_words(person.get('surname'))
    given = distinctive_words(person.get('given_names'))
    if not surname:
        full_words = [word for word in text_words(person.get('full_name')) if word in full]
        if full_words:
            surname = frozenset((full_words[-1],))
    if not given:
        given = full - surname
    return bool(surname) and bool(given) and surname <= tokens and bool(given & tokens)


def union_indices(row: sqlite3.Row, candidates: List[Dict[str, object]],
                  persons: Dict[int, Dict[str, object]]) -> Tuple[List[Dict[str, object]], List[int]]:
    """Filter only A union leads; preserve every B/C lead as before.

    An A lead must explicitly name/identify the other spouse in its claim or
    notes. Filtering B/C as well was rejected after a real impact audit moved
    592 relations to ``sans_indice``; those lower-level leads remain review
    hints and are not direct relation proofs.
    """
    person_a, person_b = row['person_a'], row['person_b']
    fallback = {
        person_a: {'full_name': row['person_a_name']},
        person_b: {'full_name': row['person_b_name']},
    }
    selected, excluded = [], []
    for proof in candidates:
        certainty = str(proof.get('certainty') or '').upper()
        if certainty != 'A':
            selected.append(proof)
            continue
        other_id = person_b if proof['person_id'] == person_a else person_a
        person = persons.get(other_id, fallback[other_id])
        if proof_mentions_person(other_id, person, proof, include_source=False):
            selected.append(proof)
        else:
            excluded.append(proof['evidence_id'])
    return selected, sorted(set(excluded))


def audit_connection(conn: sqlite3.Connection, project_root: Path) -> Dict[str, object]:
    conn.row_factory = sqlite3.Row
    issues: List[Dict[str, object]] = []
    arbitrated_a: List[Dict[str, object]] = []
    arbitrated_a_a: List[Dict[str, object]] = []
    arbitrated_b: List[Dict[str, object]] = []
    rows = conn.execute(
        "SELECT e.id, e.claim, e.certainty, e.notes, e.source_id, e.event_id, e.relation_id, e.reader, "
        "s.id AS source_row_id, s.label, s.local_file, s.url, s.reference, "
        "ev.id AS event_row_id, ev.date AS event_date, ev.kind AS event_kind, "
        "ev.person_id AS event_person_id, ev.place AS event_place, "
        "r.id AS relation_row_id, r.kind AS relation_kind, "
        "r.person_a AS relation_person_a, r.person_b AS relation_person_b "
        "FROM evidence e LEFT JOIN sources s ON s.id=e.source_id "
        "LEFT JOIN events ev ON ev.id=e.event_id LEFT JOIN relations r ON r.id=e.relation_id ORDER BY e.id"
    )
    existing_person_ids = {row[0] for row in conn.execute("SELECT id FROM persons")}
    a_by_event = defaultdict(list)
    a_by_person = defaultdict(list)
    for proof in conn.execute(
            "SELECT e.id AS proof_id, e.event_id, e.claim, e.notes, e.source_id, e.certainty, "
            "ev.person_id, ev.kind, ev.date "
            "FROM evidence e JOIN events ev ON ev.id=e.event_id "
            "WHERE e.certainty='A' ORDER BY e.id"):
        context = {key: proof[key] for key in (
            "proof_id", "event_id", "kind", "date", "claim", "notes", "source_id", "certainty")}
        a_by_event[proof["event_id"]].append(context)
        a_by_person[proof["person_id"]].append(context)
    birth_proof_levels = defaultdict(set)
    for proof in conn.execute(
            "SELECT event_id, certainty FROM evidence WHERE event_id IS NOT NULL"):
        if proof["certainty"]:
            birth_proof_levels[proof["event_id"]].add(proof["certainty"])
    births_by_person = defaultdict(list)
    for birth in conn.execute("SELECT id, person_id, kind, date FROM events ORDER BY id"):
        if fold(birth["kind"]) not in ("naissance", "birth", "geburt"):
            continue
        births_by_person[birth["person_id"]].append({
            "id": birth["id"], "date": birth["date"],
            "proof_levels": sorted(birth_proof_levels.get(birth["id"], set()))})
    for row in rows:
        cited_ids = claim_person_ids(row["claim"])
        obsolete_ids = [identifier for identifier in cited_ids
                        if identifier not in existing_person_ids]
        relation_ids = {row["relation_person_a"], row["relation_person_b"]}
        unexpected_ids = [identifier for identifier in cited_ids
                          if row["relation_row_id"] is not None
                          and identifier not in relation_ids]
        if obsolete_ids or unexpected_ids:
            issues.append({"type": "claim_id_a_verifier", "id": row["id"],
                           "claim": row["claim"], "relation_id": row["relation_id"],
                           "cited_person_ids": cited_ids,
                           "obsolete_person_ids": obsolete_ids,
                           "unexpected_relation_person_ids": unexpected_ids,
                           "relation_person_ids": sorted(
                               identifier for identifier in relation_ids
                               if identifier is not None),
                           "prive": True})
        if row["source_row_id"] is None:
            issues.append({"type": "preuve_sans_source", "id": row["id"],
                           "claim": row["claim"], "source_id": row["source_id"],
                           "certainty": row["certainty"], "event_id": row["event_id"],
                           "relation_id": row["relation_id"], "reader": row["reader"],
                           "notes": row["notes"]})
        for column, target_type in (("event_id", "event"), ("relation_id", "relation")):
            target_id = row[column]
            if target_id is not None and row[target_type + "_row_id"] is None:
                issues.append({"type": "cible_orpheline", "id": row["id"], "claim": row["claim"],
                               "target_type": target_type, "target_id": target_id})
        if row["certainty"] == "B" and row["event_row_id"] is not None:
            exact_gap = date_divergence(row["event_date"], row["event_kind"], row["claim"])
            years_gap = year_divergence(row["event_date"], row["event_kind"], row["claim"])
            if exact_gap or years_gap:
                same_event_a = a_by_event.get(row["event_id"], [])
                related_a = [proof for proof in a_by_person.get(row["event_person_id"], [])
                             if proof["event_id"] != row["event_id"]]
                issue = {"type": "date_B_divergente", "id": row["id"],
                         "event_id": row["event_id"], "claim": row["claim"],
                         "event_date": row["event_date"], "source_id": row["source_id"],
                         "event_date_normalisee": exact_gap[0] if exact_gap else None,
                         "preuve_date_normalisee": exact_gap[1] if exact_gap else None,
                         "event_years": years_gap[0] if years_gap else [],
                         "preuve_years": years_gap[1] if years_gap else [],
                         "preuves_A_meme_evenement": same_event_a,
                         "preuves_A_autres_evenements_personne": related_a,
                         "a_proche": bool(same_event_a or related_a),
                         "prive": True}
                arbitration = b_variant_arbitration(row["notes"])
                if arbitration:
                    issue["type"] = "date_B_variante_arbitree"
                    issue["arbitration"] = arbitration
                    issue["notes"] = row["notes"]
                    arbitrated_b.append(issue)
                else:
                    issues.append(issue)
        if row["certainty"] != "A":
            continue
        if deduction_note(row["notes"]):
            issues.append({"type": "deduction_en_A", "id": row["id"],
                           "claim": row["claim"], "source_id": row["source_id"],
                           "notes": row["notes"], "event_id": row["event_id"],
                           "relation_id": row["relation_id"], "reader": row["reader"],
                           "event_date": row["event_date"], "event_kind": row["event_kind"],
                           "source_label": row["label"], "local_file": row["local_file"],
                           "url": row["url"], "reference": row["reference"]})
        elif not transcription_note(row["notes"]):
            issues.append({"type": "A_sans_transcription", "id": row["id"],
                           "claim": row["claim"], "source_id": row["source_id"],
                           "notes": row["notes"], "event_id": row["event_id"],
                           "relation_id": row["relation_id"], "reader": row["reader"],
                           "event_date": row["event_date"], "event_kind": row["event_kind"],
                           "source_label": row["label"], "local_file": row["local_file"],
                           "url": row["url"], "reference": row["reference"]})
        if row["event_id"] is None and row["relation_id"] is None:
            issues.append({"type": "A_sans_cible", "id": row["id"], "claim": row["claim"]})
        if not (row["reader"] or "").strip():
            issues.append({"type": "A_sans_lecteur", "id": row["id"], "claim": row["claim"]})
        if row["source_row_id"] is not None and not any(
                (row[column] or "").strip() for column in ("local_file", "url", "reference")):
            issues.append({"type": "A_source_sans_reference", "id": row["id"],
                           "claim": row["claim"], "source_id": row["source_id"], "label": row["label"]})
        if row["relation_row_id"] is not None and parental_union_review(
                row["relation_kind"], row["notes"]):
            issues.append({"type": "union_A_parental_a_verifier", "id": row["id"],
                           "relation_id": row["relation_id"], "claim": row["claim"],
                           "notes": row["notes"], "source_id": row["source_id"],
                           "mention_maries": "maries" in fold(row["notes"]),
                           "prive": True})
        if row["event_row_id"] is not None:
            death_reason = death_bound_review(row["event_kind"], row["claim"], row["notes"])
            if death_reason:
                issues.append({"type": "sens_deces_A_a_verifier", "id": row["id"],
                               "event_id": row["event_id"], "claim": row["claim"],
                               "event_date": row["event_date"], "notes": row["notes"],
                               "reason": death_reason, "source_id": row["source_id"],
                               "prive": True})
            if fold(row["event_kind"]) in ("deces", "death", "tod"):
                births = births_by_person.get(row["event_person_id"], [])
                if len({birth["date"] for birth in births}) == 1:
                    age_gap = declared_age_divergence(
                        row["event_date"], births[0]["date"], row["claim"])
                    if age_gap:
                        declared, possible = age_gap
                        issues.append({
                            "type": "age_A_a_verifier", "id": row["id"],
                            "event_id": row["event_id"], "claim": row["claim"],
                            "event_date": row["event_date"],
                            "declared_age": declared, "possible_ages": possible,
                            "birth_event_ids": [birth["id"] for birth in births],
                            "birth_date": births[0]["date"],
                            "birth_proof_levels": sorted({
                                level for birth in births
                                for level in birth["proof_levels"]}),
                            "tolerance_years": 1,
                            "reason": "age_hors_fourchette_avec_tolerance_1_an",
                            "source_id": row["source_id"], "prive": True})
            divergence = date_divergence(row["event_date"], row["event_kind"], row["claim"])
            if divergence:
                issue = {"type": "date_A_divergente", "id": row["id"],
                         "event_id": row["event_id"], "claim": row["claim"],
                         "event_date": row["event_date"],
                         "event_date_normalisee": divergence[0],
                         "preuve_date_normalisee": divergence[1], "prive": True}
                target = a_arbitration_target_proof(
                    row["id"], row["claim"], row["notes"],
                    a_by_event.get(row["event_id"], []), row["event_kind"])
                event_date = exact_event_date(row["event_date"])
                if event_date and arbiter_date(target, row["event_kind"]) == event_date:
                    issue.update({"type": "date_A_variante_arbitree",
                                  "arbitration": "refutee_ou_corrigee_par_A",
                                  "arbitre_par_preuve_id": target["proof_id"],
                                  "notes": row["notes"]})
                    arbitrated_a.append(issue)
                else:
                    issues.append(issue)
            place_gap = place_divergence(row["event_place"], row["event_kind"],
                                         row["event_date"], row["claim"])
            if place_gap:
                issues.append({"type": "lieu_A_divergent", "id": row["id"],
                               "event_id": row["event_id"], "claim": row["claim"],
                               "event_place": place_gap[0], "preuve_place": place_gap[1],
                               "prive": True})
    for event_id, proofs in sorted(a_by_event.items()):
        kind = proofs[0].get("kind") if proofs else None
        divergent = divergent_a_proof_dates(proofs, kind)
        if not divergent:
            continue
        issue = {
            "type": "date_A_A_divergente", "id": event_id,
            "event_id": event_id, "event_kind": kind,
            "event_date": proofs[0].get("date"),
            "dates_normalisees": sorted({
                proof["date_normalisee"] for proof in divergent}),
            "preuves": divergent,
            "reason": "dates_exactes_A_distinctes_meme_evenement",
            "prive": True}
        references = []
        for proof in proofs:
            proof_id = proof.get("proof_id")
            claim = proof.get("claim")
            notes = proof.get("notes")
            if not isinstance(proof_id, int):
                continue
            target = a_arbitration_target_proof(
                proof_id, claim if isinstance(claim, str) else None,
                notes if isinstance(notes, str) else None, proofs, kind)
            if target:
                references.append((proof_id, target["proof_id"]))
        dates = issue["dates_normalisees"]
        target_ids = {target_id for _, target_id in references}
        covered = False
        if len(dates) == 2 and len(target_ids) == 1:
            target_id = next(iter(target_ids))
            target = next(proof for proof in proofs if proof.get("proof_id") == target_id)
            target_date = arbiter_date(target, kind)
            if target_date is not None:
                accepted_date = iso_date(target_date)
                referenced = {proof_id for proof_id, cited_id in references
                              if cited_id == target_id}
                covered = all(proof["date_normalisee"] == accepted_date or proof["id"] in referenced
                              for proof in divergent)
        if covered:
            issue.update({"type": "date_A_A_variante_arbitree",
                          "arbitration": "refutee_ou_corrigee_par_A",
                          "arbitrations": [{"preuve_id": proof_id,
                                            "arbitre_par_preuve_id": cited_id}
                                           for proof_id, cited_id in sorted(references)]})
            if len(references) == 1:
                issue.update({"preuve_id": references[0][0],
                              "arbitre_par_preuve_id": references[0][1]})
            arbitrated_a_a.append(issue)
        else:
            issues.append(issue)
    source_rows = conn.execute(
        "SELECT DISTINCT s.id, s.label, s.local_file FROM sources s "
        "JOIN evidence e ON e.source_id=s.id "
        "WHERE e.certainty='A' AND coalesce(s.local_file, '')<>'' ORDER BY s.id"
    )
    for row in source_rows:
        for raw in (row["local_file"] or "").split(";"):
            raw = raw.strip()
            if not raw:
                continue
            path = Path(raw.replace("\\", "/"))
            if not path.is_absolute():
                path = project_root / path
            if not path.exists():
                issues.append({"type": "fichier_manquant", "source_id": row["id"],
                               "label": row["label"], "path": raw, "prive": True})
    unsupported_events = conn.execute(
        "SELECT e.id, e.person_id, e.kind, e.date, e.place FROM events e "
        "WHERE NOT EXISTS (SELECT 1 FROM evidence v WHERE v.event_id=e.id) ORDER BY e.id"
    )
    for row in unsupported_events:
        detail = "personne n°%s · %s · %s · %s" % (
            row["person_id"], row["kind"], row["date"] or "?", row["place"] or "?")
        issues.append({"type": "evenement_sans_preuve", "id": row["id"],
                       "claim": detail, "prive": True})
    proof_rows = conn.execute(
        "SELECT ev.id AS event_id, ev.person_id, ev.kind, ev.date, ev.place, "
        "v.id AS evidence_id, v.certainty, v.claim AS evidence_claim, v.notes, "
        "v.source_id, s.label AS source_label, s.local_file, s.url, s.reference "
        "FROM events ev JOIN evidence v ON v.event_id=ev.id "
        "LEFT JOIN sources s ON s.id=v.source_id ORDER BY ev.id, v.id"
    ).fetchall()
    proofs_by_event = defaultdict(list)
    for proof in proof_rows:
        proofs_by_event[(proof["person_id"], proof["kind"])].append(dict(proof))
    events_by_person = defaultdict(list)
    for event in conn.execute("SELECT id, person_id, kind, date, place FROM events ORDER BY id"):
        events_by_person[event["person_id"]].append({key: event[key] for key in (
            "id", "kind", "date", "place")})
    person_columns = {row[1] for row in conn.execute("PRAGMA table_info(persons)")}
    name_columns = ["id", "full_name"] + [column for column in ("given_names", "surname")
                                         if column in person_columns]
    persons = {row["id"]: dict(row) for row in conn.execute(
        "SELECT %s FROM persons" % ", ".join(name_columns))}
    unsupported_relations = conn.execute(
        "SELECT r.id, r.person_a, r.person_b, r.kind, "
        "pa.full_name AS person_a_name, pb.full_name AS person_b_name FROM relations r "
        "LEFT JOIN persons pa ON pa.id=r.person_a LEFT JOIN persons pb ON pb.id=r.person_b "
        "WHERE NOT EXISTS (SELECT 1 FROM evidence v WHERE v.relation_id=r.id) ORDER BY r.id"
    )
    for row in unsupported_relations:
        excluded_indices = []
        if row["kind"] == "parent":
            person_ids, kinds = (row["person_b"],), ("naissance", "baptême")
            indices = [proof for person_id in dict.fromkeys(person_ids) for kind in kinds
                       for proof in proofs_by_event.get((person_id, kind), [])]
        elif row["kind"] == "époux":
            candidates = [proof for person_id in dict.fromkeys(
                (row["person_a"], row["person_b"]))
                for proof in proofs_by_event.get((person_id, "mariage"), [])]
            indices, excluded_indices = union_indices(row, candidates, persons)
        else:
            indices = []
        levels = Counter(str(proof["certainty"] or "").upper() for proof in indices)
        if levels.get("A"):
            priority = "A_a_relire"
        elif levels.get("B"):
            priority = "B_a_recouper"
        elif levels:
            priority = "C_seul"
        else:
            priority = "sans_indice"
        indices_a = [{key: proof[key] for key in (
            "event_id", "evidence_id", "person_id", "kind", "date", "place",
            "certainty", "evidence_claim", "notes", "source_id", "source_label",
            "local_file", "url", "reference")} for proof in indices
            if str(proof["certainty"] or "").upper() == "A"]
        issue = {"type": "relation_sans_preuve", "id": row["id"],
                 "claim": "personnes n°%s / n°%s · %s" % (
                     row["person_a"], row["person_b"], row["kind"]),
                 "person_a": row["person_a"], "person_b": row["person_b"],
                 "person_a_name": row["person_a_name"], "person_b_name": row["person_b_name"],
                 "kind": row["kind"], "priority": priority,
                 "indice_niveaux": dict(levels), "indices_A": indices_a,
                 "prive": True}
        if row["kind"] == "époux":
            issue["indices_ecartes_conjoint_non_etabli"] = excluded_indices
        if priority == "sans_indice":
            issue["person_a_events"] = events_by_person.get(row["person_a"], [])
            issue["person_b_events"] = events_by_person.get(row["person_b"], [])
        issues.append(issue)
    direct_by_relation = defaultdict(list)
    direct_rows = conn.execute(
        "SELECT r.id, r.person_a, r.person_b, r.kind, "
        "pa.full_name AS person_a_name, pb.full_name AS person_b_name, "
        "v.id AS evidence_id, v.claim, v.certainty, v.notes, v.source_id, "
        "s.label AS source_label, s.local_file, s.url, s.reference "
        "FROM relations r JOIN evidence v ON v.relation_id=r.id "
        "LEFT JOIN persons pa ON pa.id=r.person_a "
        "LEFT JOIN persons pb ON pb.id=r.person_b "
        "LEFT JOIN sources s ON s.id=v.source_id ORDER BY r.id, v.id"
    )
    for proof in direct_rows:
        direct_by_relation[proof["id"]].append(dict(proof))
    for relation_id, proofs in sorted(direct_by_relation.items()):
        if not proofs or any(str(proof["certainty"] or "").upper() != "C"
                             for proof in proofs):
            continue
        first = proofs[0]
        issues.append({
            "type": "relation_C_a_verifier", "id": relation_id,
            "claim": "personnes n°%s / n°%s · %s" % (
                first["person_a"], first["person_b"], first["kind"]),
            "person_a": first["person_a"], "person_b": first["person_b"],
            "person_a_name": first["person_a_name"],
            "person_b_name": first["person_b_name"], "kind": first["kind"],
            "preuves_C": [{key: proof[key] for key in (
                "evidence_id", "claim", "notes", "source_id", "source_label",
                "local_file", "url", "reference")} for proof in proofs],
            "prive": True,
        })
    counts = Counter(issue["type"] for issue in issues)
    priorities = Counter(issue["priority"] for issue in issues
                         if issue["type"] == "relation_sans_preuve")
    relations_a = [issue for issue in issues
                   if issue["type"] == "relation_sans_preuve" and issue["priority"] == "A_a_relire"]
    dates_a = [issue for issue in issues if issue["type"] == "date_A_divergente"]
    dates_a_a = [issue for issue in issues if issue["type"] == "date_A_A_divergente"]
    dates_b = [issue for issue in issues if issue["type"] == "date_B_divergente"]
    dates_b_with_a = [issue for issue in dates_b if issue["a_proche"]]
    dates_b_without_a = [issue for issue in dates_b if not issue["a_proche"]]
    places_a = [issue for issue in issues if issue["type"] == "lieu_A_divergent"]
    parental_unions_a = [issue for issue in issues
                         if issue["type"] == "union_A_parental_a_verifier"]
    death_bounds_a = [issue for issue in issues
                      if issue["type"] == "sens_deces_A_a_verifier"]
    ages_a = [issue for issue in issues if issue["type"] == "age_A_a_verifier"]
    claim_ids = [issue for issue in issues if issue["type"] == "claim_id_a_verifier"]
    relations_sans_indice = [issue for issue in issues
                             if issue["type"] == "relation_sans_preuve"
                             and issue["priority"] == "sans_indice"]
    relations_c = [issue for issue in issues if issue["type"] == "relation_C_a_verifier"]
    return {"issues": issues, "counts": dict(counts), "total": len(issues),
            "priorites_relations": dict(priorities), "relations_priorite_A": relations_a,
            "relations_sans_indice": relations_sans_indice,
            "relations_C_a_verifier": relations_c,
            "dates_A_divergentes": dates_a, "dates_A_A_divergentes": dates_a_a,
            "dates_A_variantes_arbitrees": arbitrated_a,
            "dates_A_A_variantes_arbitrees": arbitrated_a_a,
            "dates_B_divergentes": dates_b,
            "dates_B_avec_A_proche": dates_b_with_a,
            "dates_B_sans_A_proche": dates_b_without_a,
            "dates_B_variantes_arbitrees": arbitrated_b,
            "lieux_A_divergents": places_a,
            "unions_A_parentales": parental_unions_a, "sens_deces_A": death_bounds_a,
            "ages_A_a_verifier": ages_a, "claims_ids_a_verifier": claim_ids}


def default_project_root(db_path: Path) -> Path:
    """Racine confirmée par arbre.db + un marqueur, trois parents maximum.

    Marqueurs acceptés : sources/, cache_web/ (avant la migration du 2026-12-25)
    et tmp/, travail/ (après) ; le repli reste le dossier de la base.
    """
    db_path = db_path.resolve()
    candidates = (db_path.parent, *list(db_path.parent.parents)[:3])
    for candidate in candidates:
        confirmed = (candidate / "arbre.db").is_file() and any(
            (candidate / nom).is_dir()
            for nom in ("sources", "cache_web", "tmp", "travail"))
        if confirmed:
            return candidate
    return db_path.parent


def audit_database(db_path: Path, project_root: Optional[Path] = None) -> Dict[str, object]:
    db_path = db_path.resolve()
    if project_root is None:
        project_root = default_project_root(db_path)
    else:
        project_root = project_root.resolve()
        if not project_root.is_dir():
            raise OSError(f"Racine de projet invalide : {project_root}")
    conn = sqlite3.connect(db_path.as_uri() + "?mode=ro", uri=True)
    try:
        # Keep every query on the same snapshot when another agent writes concurrently.
        conn.execute("BEGIN")
        return audit_connection(conn, project_root)
    finally:
        conn.rollback()
        conn.close()


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = i18n.init(list(sys.argv[1:] if argv is None else argv))
    if not args or args[0] in ("-h", "--help"):
        print(tr("preuves.help"))
        return 0 if args else 2
    limit = 50
    json_path: Optional[Path] = None
    project_root: Optional[Path] = None
    positional: List[str] = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg == "--limite" and i + 1 < len(args):
            try:
                limit = max(1, int(args[i + 1]))
            except ValueError:
                print(tr("preuves.bad_limit"), file=sys.stderr)
                return 2
            i += 2
        elif arg == "--json" and i + 1 < len(args):
            json_path = Path(args[i + 1])
            i += 2
        elif arg in ("--racine", "--root") and i + 1 < len(args):
            project_root = Path(args[i + 1])
            i += 2
        else:
            positional.append(arg)
            i += 1
    if len(positional) != 1:
        print(tr("preuves.help"), file=sys.stderr)
        return 2
    try:
        report = audit_database(Path(positional[0]), project_root)
        print(tr("preuves.summary", total=report["total"], counts=json.dumps(report["counts"], ensure_ascii=False)))
        if report["priorites_relations"]:
            print(tr("preuves.priorities", counts=json.dumps(
                report["priorites_relations"], ensure_ascii=False)))
        if not report["issues"]:
            print(tr("preuves.ok"))
        public_issues = [issue for issue in report["issues"] if not issue.get("prive")]
        private_count = len(report["issues"]) - len(public_issues)
        for issue in public_issues[:limit]:
            print(tr("preuves.issue", type=issue["type"],
                     target=issue.get("id", issue.get("source_id", "?")),
                     detail=issue.get("claim", issue.get("path", issue.get("label", "")))))
        if len(public_issues) > limit:
            print(tr("preuves.more", n=len(public_issues) - limit))
        if private_count:
            print(tr("preuves.private", n=private_count))
        if json_path:
            json_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
            print(tr("preuves.json", path=str(json_path)))
        return 0
    except (OSError, sqlite3.Error) as error:
        print(tr("preuves.error", error=str(error)), file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
