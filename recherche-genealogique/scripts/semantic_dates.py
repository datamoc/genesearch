#!/usr/bin/env python3
"""Semantic date parsing and formatting for genealogy events.

Supports forms inspired by GEDCOM and ourfamily.md:
  1936                  exact year
  1936-05               exact year-month
  1936-05-08            exact civil date
  about:1936            approximately (ABT, VERS, CIRCA, CA)
  before:1900           upper bound (BEF, AVANT)
  after:1850            lower bound (AFT, APRES)
  between:1900:1910     bounded interval (BET, ENTRE)
  from:1940:1945        period/duration (FROM...TO)
  alt:1936:1937         competing alternatives
  1936|1937             shorthand for alternatives

Stdlib only.
"""
import re
from typing import Optional, Tuple

# Patterns for parsing semantic dates
RE_EXACT_YEAR = re.compile(r"^(\d{4})$")
RE_EXACT_MONTH = re.compile(r"^(\d{4})-(\d{2})$")
RE_EXACT_DAY = re.compile(r"^(\d{4})-(\d{2})-(\d{2})$")
RE_ABOUT = re.compile(r"^(?:about|abt|vers|circa|ca|est|cal)[: ]?(\d{4}(?:-\d{2})?(?:-\d{2})?)$", re.IGNORECASE)
RE_BEFORE = re.compile(r"^(?:before|bef|avant|anterieur)[: ]?(\d{4}(?:-\d{2})?(?:-\d{2})?)$", re.IGNORECASE)
RE_AFTER = re.compile(r"^(?:after|aft|apres|posterieur)[: ]?(\d{4}(?:-\d{2})?(?:-\d{2})?)$", re.IGNORECASE)
RE_BETWEEN = re.compile(r"^(?:between|bet|entre)[: ]?(\d{4})[: ]?(?:and|et|:)?[: ]?(\d{4})$", re.IGNORECASE)
RE_FROM_TO = re.compile(r"^(?:from|du)[: ]?(\d{4})[: ]?(?:to|au|:)?[: ]?(\d{4})$", re.IGNORECASE)
RE_ALT = re.compile(r"^(?:alt|ou)[: ]?(\d{4})(?:[: |]+(\d{4}))+$", re.IGNORECASE)
RE_PIPE_ALT = re.compile(r"^(\d{4})(?:\|(\d{4}))+$")


def parse_semantic_date(text: Optional[str]) -> Optional[dict]:
    """Parse a semantic date string into a structured dict.

    Returns None if the text is not a recognized semantic date form.
    Returns a dict with keys: type, value(s), original.
    """
    if not text:
        return None
    text = text.strip()

    # Exact forms
    m = RE_EXACT_DAY.match(text)
    if m:
        return {"type": "exact", "value": text, "year": int(m.group(1)),
                "month": int(m.group(2)), "day": int(m.group(3)), "original": text}

    m = RE_EXACT_MONTH.match(text)
    if m:
        return {"type": "exact", "value": text, "year": int(m.group(1)),
                "month": int(m.group(2)), "original": text}

    m = RE_EXACT_YEAR.match(text)
    if m:
        return {"type": "exact", "value": text, "year": int(m.group(1)), "original": text}

    # About/approximately
    m = RE_ABOUT.match(text)
    if m:
        return {"type": "about", "value": m.group(1), "original": text}

    # Before
    m = RE_BEFORE.match(text)
    if m:
        return {"type": "before", "value": m.group(1), "original": text}

    # After
    m = RE_AFTER.match(text)
    if m:
        return {"type": "after", "value": m.group(1), "original": text}

    # Between
    m = RE_BETWEEN.match(text)
    if m:
        return {"type": "between", "from": m.group(1), "to": m.group(2), "original": text}

    # From...to (period)
    m = RE_FROM_TO.match(text)
    if m:
        return {"type": "period", "from": m.group(1), "to": m.group(2), "original": text}

    # Alternatives (alt: or pipe)
    m = RE_ALT.match(text)
    if m:
        years = [g for g in m.groups() if g]
        return {"type": "alternatives", "values": years, "original": text}

    m = RE_PIPE_ALT.match(text)
    if m:
        years = [g for g in m.groups() if g]
        return {"type": "alternatives", "values": years, "original": text}

    return None


def format_semantic_date(parsed: dict) -> str:
    """Format a parsed semantic date back to canonical string form."""
    t = parsed["type"]
    if t == "exact":
        return parsed["value"]
    if t == "about":
        return f"about:{parsed['value']}"
    if t == "before":
        return f"before:{parsed['value']}"
    if t == "after":
        return f"after:{parsed['value']}"
    if t == "between":
        return f"between:{parsed['from']}:{parsed['to']}"
    if t == "period":
        return f"from:{parsed['from']}:{parsed['to']}"
    if t == "alternatives":
        return "alt:" + ":".join(parsed["values"])
    return parsed.get("original", "")


def year_range(parsed: dict) -> Optional[Tuple[int, int]]:
    """Return the (min_year, max_year) range covered by a semantic date.

    Returns None for open bounds (before/after without both ends).
    """
    t = parsed["type"]
    if t == "exact":
        y = parsed.get("year")
        return (y, y) if y else None
    if t == "about":
        m = re.match(r"(\d{4})", parsed["value"])
        if m:
            y = int(m.group(1))
            return (y - 2, y + 2)  # ±2 years tolerance for "about"
        return None
    if t == "before":
        m = re.match(r"(\d{4})", parsed["value"])
        return (None, int(m.group(1))) if m else None
    if t == "after":
        m = re.match(r"(\d{4})", parsed["value"])
        return (int(m.group(1)), None) if m else None
    if t in ("between", "period"):
        return (int(parsed["from"]), int(parsed["to"]))
    if t == "alternatives":
        years = [int(y) for y in parsed["values"]]
        return (min(years), max(years))
    return None


def contains_year(parsed: dict, year: int) -> bool:
    """Check if a given year falls within the semantic date range."""
    rng = year_range(parsed)
    if rng is None:
        return False
    lo, hi = rng
    if lo is not None and year < lo:
        return False
    if hi is not None and year > hi:
        return False
    return True


def normalize_date_input(text: str) -> Tuple[Optional[str], Optional[str]]:
    """Normalize a date input into (date, date_semantic, date_original).

    Returns (date_column_value, date_semantic_value, date_original_value).
    If the input is a recognized semantic form, date_semantic is set.
    If the input is free text, date_original is set.
    """
    parsed = parse_semantic_date(text)
    if parsed:
        semantic = format_semantic_date(parsed)
        # For exact dates, also set the date column
        if parsed["type"] == "exact":
            return (parsed["value"], semantic, text)
        return (None, semantic, text)
    # Free text: keep as date_original
    return (None, None, text)
