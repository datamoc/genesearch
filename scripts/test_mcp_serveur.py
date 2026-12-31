"""Test du serveur MCP d'arbre-gpui (phases 1 et 2 : lecture + écriture approuvée).

Usage : python scripts/test_mcp_serveur.py [port]
Prérequis : l'application arbre-gpui tourne avec une base ouverte
(le serveur écoute sur 127.0.0.1:8765 par défaut) et le fichier
arbre-gpui.mcp-token existe à côté de la base.

Séquence testée : 401 sans jeton, initialize, tools/list (7 outils de
lecture + 3 outils d'écriture), puis appels d'outils en lecture seule sur
la base réelle (base_stats, search_persons). Ce script n'appelle aucun
outil d'écriture : ceux-ci exigent une approbation cliquée dans l'UI
(voir scripts/test_mcp_ecriture.py pour le test réel d'écriture).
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


def post(corps: dict, jeton: str | None = JETON, session: str | None = None) -> tuple[int, dict, dict]:
    """POST JSON-RPC ; retourne (statut HTTP, en-têtes, corps décodé)."""
    requete = urllib.request.Request(
        URL,
        data=json.dumps(corps).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "MCP-Protocol-Version": "2025-06-18",
        },
        method="POST",
    )
    if jeton:
        requete.add_header("Authorization", f"Bearer {jeton}")
    if session:
        requete.add_header("Mcp-Session-Id", session)
    try:
        with urllib.request.urlopen(requete, timeout=15) as reponse:
            brut = reponse.read().decode("utf-8")
            entetes = dict(reponse.headers)
            statut = reponse.status
    except urllib.error.HTTPError as erreur:
        return erreur.code, dict(erreur.headers), {}
    # Le transport streamable répond en SSE : lignes « data: {...} ».
    # Une notification reçoit un 202 avec corps vide.
    dados = [l[6:] for l in brut.splitlines() if l.startswith("data: ")]
    if dados:
        corps_json = json.loads(dados[-1])
    elif brut.strip():
        corps_json = json.loads(brut)
    else:
        corps_json = {}
    return statut, entetes, corps_json


def texte_de_resultat(corps: dict) -> str:
    """Extrait le texte du contenu d'un tools/call."""
    for bloc in corps.get("result", {}).get("content", []):
        if bloc.get("type") == "text":
            return bloc["text"]
    return json.dumps(corps, ensure_ascii=False)[:400]


def main() -> int:
    print(f"Serveur MCP : {URL}")
    print(f"Jeton       : {JETON[:12]}… (fichier arbre-gpui.mcp-token)")

    statut, _, _ = post({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}, jeton=None)
    print(f"\n1. Sans jeton          : HTTP {statut} (401 attendu)")
    assert statut == 401, "le serveur doit refuser sans jeton"

    statut, entetes, corps = post({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "test-mcp", "version": "0.1"}},
    })
    session = entetes.get("Mcp-Session-Id") or entetes.get("mcp-session-id")
    info = corps.get("result", {}).get("serverInfo", {})
    print(f"2. Initialize          : HTTP {statut}, serveur {info.get('name')} {info.get('version')}, session {session}")
    assert statut == 200 and info.get("name") == "arbre-gpui"

    post({"jsonrpc": "2.0", "method": "notifications/initialized"}, session=session)

    statut, _, corps = post({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}, session=session)
    outils = [o["name"] for o in corps.get("result", {}).get("tools", [])]
    print(f"3. tools/list          : HTTP {statut}, {len(outils)} outils : {', '.join(outils)}")
    attendus_lecture = {"base_stats", "search_persons", "get_person", "search_full_text",
                        "list_events_at_place", "get_source", "search_research_log",
                        "filae_sync_state", "filae_linked_persons", "filae_compare_person",
                        "filae_job_status"}
    attendus_ecriture = {"enregistrer_lecture", "ajouter_affirmation", "journaliser_recherche",
                         "filae_job_start", "filae_job_cancel"}
    assert statut == 200 and attendus_lecture <= set(outils) and attendus_ecriture <= set(outils)

    statut, _, corps = post({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "base_stats", "arguments": {}},
    }, session=session)
    print(f"4. base_stats          : HTTP {statut}")
    print(texte_de_resultat(corps))
    assert statut == 200

    statut, _, corps = post({
        "jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": {"name": "search_persons", "arguments": {"nom": "NOIRJEAN", "limite": 5}},
    }, session=session)
    print(f"\n5. search_persons NOIRJEAN : HTTP {statut}")
    print(texte_de_resultat(corps)[:600])
    assert statut == 200

    print("\nTous les tests sont passés.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
