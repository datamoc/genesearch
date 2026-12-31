#!/usr/bin/env python3
"""Droits d'écriture permanents par agent (miroir du connecteur Rust arbre-gpui).

But (règle du 31/12/2026) : remplaçant l'approbation par hash SHA-256 à
chaque écriture, chaque agent détient des droits STANDING, révocables dans
l'onglet « Agents » d'arbre-gpui. Le fichier de droits vit À CÔTÉ de la base :
<stem>.droits-agents.json (base arbre.db -> arbre.droits-agents.json).

Structure JSON (doit correspondre EXACTEMENT à l'implémentation Rust) :
  { "version": 1,
    "agents": { "<agent>": { "portees": ["scripts", "mcp:journaliser_recherche"],
                             "accorde_le": "2026-12-31T18:00:00Z",
                             "derniere_utilisation": "2026-12-31T18:05:00Z" } } }

- derniere_utilisation est optionnelle (absente ou null acceptée).
- Portées connues : « scripts » (scripts Python writers) et « mcp:... ».
- Horodatages : UTC ISO 8601 YYYY-MM-DDTHH:MM:SSZ.
- Écritures ATOMIQUES : fichier temporaire dans le même dossier puis os.replace.
- Fichier absent ou JSON corrompu : traité comme { "version": 1, "agents": {} }
  (ne plante jamais).

Usage : `from droits_agents import ...` ou via le socle `outils_communs`.
Tests : `python scripts/test_droits_agents.py`.
"""
import json
import os
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

PORTEES_CONNUES = (
    "scripts",
    "mcp:enregistrer_lecture",
    "mcp:ajouter_affirmation",
    "mcp:journaliser_recherche",
    "mcp:filae_job_start",
    "mcp:filae_job_cancel",
)


def _horodatage():
    """Horodatage UTC ISO 8601 YYYY-MM-DDTHH:MM:SSZ."""
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def chemin_droits(base):
    """Chemin du fichier de droits : <stem>.droits-agents.json à côté de la base."""
    base = Path(base)
    return base.with_name(base.stem + ".droits-agents.json")


def _droits_vides():
    """Structure vide de référence (fichier absent ou corrompu)."""
    return {"version": 1, "agents": {}}


def charger_droits(base):
    """Charge le fichier de droits ; absent ou corrompu -> structure vide."""
    chemin = chemin_droits(base)
    try:
        with chemin.open(encoding="utf-8") as fichier:
            droits = json.load(fichier)
    except (OSError, ValueError):
        return _droits_vides()
    if not isinstance(droits, dict) or not isinstance(droits.get("agents"), dict):
        return _droits_vides()
    return droits


def _ecrire_droits(base, droits):
    """Écriture atomique : fichier temporaire dans le même dossier, os.replace."""
    chemin = chemin_droits(base)
    descripteur, temporaire = tempfile.mkstemp(
        dir=chemin.parent, prefix=chemin.name + ".", suffix=".tmp"
    )
    try:
        with os.fdopen(descripteur, "w", encoding="utf-8") as fichier:
            json.dump(droits, fichier, ensure_ascii=False, indent=2)
            fichier.write("\n")
        os.replace(temporaire, chemin)
    except BaseException:
        try:
            os.unlink(temporaire)
        except OSError:
            pass
        raise


def _valider_agent(agent):
    """Nom d'agent : chaîne nettoyée de 1 à 100 caractères, sans contrôle."""
    if not isinstance(agent, str):
        raise ValueError(f"nom d'agent invalide (chaîne attendue) : {agent!r}")
    agent = agent.strip()
    if not 1 <= len(agent) <= 100:
        raise ValueError(
            f"nom d'agent invalide (1 à 100 caractères requis) : {agent!r}"
        )
    if any(ord(c) < 32 or ord(c) == 127 for c in agent):
        raise ValueError(
            f"nom d'agent invalide (caractère de contrôle interdit) : {agent!r}"
        )
    return agent


def _valider_portee(portee):
    """Portée connue, sinon ValueError."""
    if portee not in PORTEES_CONNUES:
        raise ValueError(f"portée inconnue : {portee!r}")
    return portee


def droit_accorde(base, agent, portee):
    """True si l'agent détient la portée sur cette base."""
    entree = charger_droits(base)["agents"].get(agent)
    return entree is not None and portee in (entree.get("portees") or [])


def accorder_droit(base, agent, portees):
    """Accorde des portées à un agent (union avec l'existant), accorde_le=now.

    Lève ValueError sur nom d'agent invalide ou portée inconnue.
    """
    agent = _valider_agent(agent)
    portees = [_valider_portee(p) for p in portees]
    droits = charger_droits(base)
    agents = droits["agents"]
    entree = agents.get(agent) or {}
    existantes = list(entree.get("portees") or [])
    for portee in portees:
        if portee not in existantes:
            existantes.append(portee)
    entree["portees"] = existantes
    entree["accorde_le"] = _horodatage()
    agents[agent] = entree
    droits["version"] = 1
    _ecrire_droits(base, droits)


def revoquer_droit(base, agent):
    """Révoque l'entrée de l'agent ; True si l'entrée existait."""
    droits = charger_droits(base)
    if agent not in droits["agents"]:
        return False
    del droits["agents"][agent]
    _ecrire_droits(base, droits)
    return True


def liste_agents(base):
    """Liste des agents triée par nom (agent, portees, accorde_le, derniere_utilisation)."""
    agents = charger_droits(base)["agents"]
    return [
        {
            "agent": nom,
            "portees": list(entree.get("portees") or []),
            "accorde_le": entree.get("accorde_le"),
            "derniere_utilisation": entree.get("derniere_utilisation"),
        }
        for nom, entree in sorted(agents.items())
    ]


def nom_agent_defaut():
    """Nom d'agent par défaut : variable ARBRE_AGENT, sinon le stem de sys.argv[0]."""
    valeur = os.environ.get("ARBRE_AGENT")
    if valeur and valeur.strip():
        return valeur.strip()
    return Path(sys.argv[0]).stem


def marquer_utilisation(base, agent):
    """Met à jour derniere_utilisation ; best effort, ne lève JAMAIS d'erreur."""
    try:
        droits = charger_droits(base)
        entree = droits["agents"].get(agent)
        if entree is None:
            return
        entree["derniere_utilisation"] = _horodatage()
        _ecrire_droits(base, droits)
    except Exception:
        pass


def exiger_droit_ecriture(base, agent=None, portee="scripts"):
    """Exige le droit d'écriture de l'agent ; retourne son nom ou abandonne.

    Sans le droit : message sur stderr puis SystemExit(2) (échec rapide,
    à appeler AVANT de prendre le verrou d'écriture).
    """
    agent = (agent if agent is not None else nom_agent_defaut()).strip()
    if droit_accorde(base, agent, portee):
        return agent
    print(
        f"Droit d'écriture non accordé à l'agent « {agent} » (portée « {portee} »). "
        "Ouvrez l'onglet « Agents » d'arbre-gpui avec cette base pour l'autoriser, "
        "puis relancez le script.",
        file=sys.stderr,
    )
    raise SystemExit(2)
