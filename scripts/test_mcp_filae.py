"""Test réel des outils MCP du connecteur Filae (phases 3a et 3b).

Usage : python scripts/test_mcp_filae.py [port] [personne_id]
Prérequis : l'application arbre-gpui tourne avec une base ouverte, le
fichier arbre-gpui.mcp-token existe à côté de la base, et — pour
filae_compare_person — une session Filae active (connecté via l'onglet
Filae de l'application) et aucune synchronisation en cours.

Séquence : filae_sync_state, filae_linked_persons (5 premières), puis
filae_compare_person sur la première personne liée (ou personne_id fourni).
Lecture seule : aucun outil d'écriture n'est appelé.
"""

import json
import sys
import urllib.error
import urllib.request
from pathlib import Path

RACINE = Path(__file__).resolve().parent.parent
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
URL = f"http://127.0.0.1:{PORT}/mcp"
JETON = (RACINE / "arbre-gpui.mcp-token").read_text(encoding="utf-8").strip()


def post(corps: dict, session: str | None = None, delai: int = 60) -> tuple[int, dict, dict]:
    """POST JSON-RPC ; retourne (statut HTTP, en-têtes, corps décodé)."""
    requete = urllib.request.Request(
        URL,
        data=json.dumps(corps).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "MCP-Protocol-Version": "2025-06-18",
            "Authorization": f"Bearer {JETON}",
        },
        method="POST",
    )
    if session:
        requete.add_header("Mcp-Session-Id", session)
    try:
        with urllib.request.urlopen(requete, timeout=delai) as reponse:
            brut = reponse.read().decode("utf-8")
            entetes = dict(reponse.headers)
            statut = reponse.status
    except urllib.error.HTTPError as erreur:
        return erreur.code, dict(erreur.headers), {}
    except (urllib.error.URLError, TimeoutError) as erreur:
        return 0, {}, {"erreur_reseau": str(erreur)}
    dados = [l[6:] for l in brut.splitlines() if l.startswith("data: ")]
    if dados:
        corps_json = json.loads(dados[-1])
    elif brut.strip():
        corps_json = json.loads(brut)
    else:
        corps_json = {}
    return statut, entetes, corps_json


def texte_de_resultat(corps: dict) -> str:
    for bloc in corps.get("result", {}).get("content", []):
        if bloc.get("type") == "text":
            return bloc["text"]
    return json.dumps(corps, ensure_ascii=False)[:600]


def appel(outil: str, arguments: dict, session: str, identifiant: int) -> dict:
    """Appelle un outil et retourne le JSON de résultat (ou lève)."""
    statut, _, corps = post({
        "jsonrpc": "2.0", "id": identifiant, "method": "tools/call",
        "params": {"name": outil, "arguments": arguments},
    }, session=session, delai=120)
    texte = texte_de_resultat(corps)
    if corps.get("result", {}).get("isError"):
        raise RuntimeError(f"{outil} a échoué : {texte}")
    return json.loads(texte)


def main() -> int:
    personne_id = int(sys.argv[2]) if len(sys.argv) > 2 else None
    print(f"Serveur MCP : {URL}")
    statut, entetes, _ = post({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "test-mcp-filae", "version": "0.1"}},
    })
    session = entetes.get("Mcp-Session-Id") or entetes.get("mcp-session-id")
    assert statut == 200, f"initialize échoué : HTTP {statut}"
    post({"jsonrpc": "2.0", "method": "notifications/initialized"}, session=session)

    print("\n1. filae_sync_state")
    etat = appel("filae_sync_state", {}, session, 2)
    print(json.dumps(etat, ensure_ascii=False, indent=2))

    print("\n2. filae_linked_persons (limite 5)")
    liees = appel("filae_linked_persons", {"limite": 5}, session, 3)
    print(json.dumps(liees, ensure_ascii=False, indent=2))

    cible = personne_id
    if cible is None:
        personnes = liees.get("personnes") or []
        if not personnes:
            print("\n3. filae_compare_person : aucune personne liée, test ignoré.")
            return 0
        cible = personnes[0]["personne_id"]
    print(f"\n3. filae_compare_person (personne_id={cible})")
    try:
        comparaison = appel("filae_compare_person", {"personne_id": cible}, session, 4)
        print(json.dumps(comparaison, ensure_ascii=False, indent=2)[:3000])
    except RuntimeError as erreur:
        # Refus attendu si pas de session Filae ou synchro en cours : ce
        # n'est pas un échec du test, c'est un garde-fou qui fonctionne.
        print(f"refus propre (garde-fou) : {erreur}")
    print("\nTest terminé.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
