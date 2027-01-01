#!/usr/bin/env python3
"""Harnais minimal pour les evals du skill recherche-genealogique.

Le dataset evals.json est une spécification : chaque eval associe un prompt
à une sortie attendue décrite en français. Ce script ne juge pas les réponses
(aucun appel réseau, aucune clé API) ; il valide le dataset et prépare des
dossiers de travail pour un juge LLM ou humain (voir README.md).

Usage :
  python evals/run_evals.py valider
  python evals/run_evals.py preparer DOSSIER
"""
import json
import sys
from pathlib import Path

RACINE = Path(__file__).resolve().parent
DATASET = RACINE / "evals.json"
CHAMPS = ("id", "name", "prompt", "expected_output", "files")


def charger() -> dict:
    with open(DATASET, encoding="utf-8") as f:
        return json.load(f)


def valider(data: dict) -> list:
    """Retourne la liste des problèmes (vide si le dataset est valide)."""
    problemes = []
    if data.get("skill_name") != "recherche-genealogique":
        problemes.append("skill_name absent ou incorrect")
    if data.get("version") != 1:
        problemes.append("version absente ou différente de 1")
    evals = data.get("evals")
    if not isinstance(evals, list) or not evals:
        return problemes + ["evals absent ou vide"]
    ids = set()
    for e in evals:
        tag = "eval {}".format(e.get("id", "?"))
        for champ in CHAMPS:
            if champ not in e:
                problemes.append("{} : champ {} manquant".format(tag, champ))
        if e.get("id") in ids:
            problemes.append("{} : id dupliqué".format(tag))
        ids.add(e.get("id"))
        for f in e.get("files", []):
            if not (RACINE / f).exists():
                problemes.append("{} : fichier {} introuvable".format(tag, f))
    return problemes


def preparer(data: dict, dossier: Path) -> int:
    dossier.mkdir(parents=True, exist_ok=True)
    for e in data["evals"]:
        d = dossier / "{:02d}-{}".format(e["id"], e["name"])
        d.mkdir(exist_ok=True)
        (d / "prompt.md").write_text(e["prompt"] + "\n", encoding="utf-8")
        (d / "criteres.md").write_text(e["expected_output"] + "\n", encoding="utf-8")
    print("{} evals préparées dans {}".format(len(data["evals"]), dossier))
    return 0


def main() -> int:
    args = sys.argv[1:]
    if not args or args[0] not in ("valider", "preparer"):
        print(__doc__)
        return 2
    data = charger()
    problemes = valider(data)
    if problemes:
        print("Dataset invalide :")
        for p in problemes:
            print(" -", p)
        return 1
    if args[0] == "valider":
        print("Dataset valide : {} evals, version 1.".format(len(data["evals"])))
        return 0
    if len(args) != 2:
        print("Usage : python evals/run_evals.py preparer DOSSIER", file=sys.stderr)
        return 2
    return preparer(data, Path(args[1]))


if __name__ == "__main__":
    sys.exit(main())
