"""Test réel d'écriture MCP (phase 2) : appelle l'outil journaliser_recherche.

Usage : python scripts/test_mcp_ecriture.py [port]
Prérequis : l'application arbre-gpui tourne avec une base ouverte et le
fichier arbre-gpui.mcp-token existe à côté de la base.

L'appel reste en attente jusqu'à ce que l'utilisateur clique Approuver ou
Refuser dans la modale « Approbation MCP requise » de l'application
(180 s max, au-delà l'écriture est abandonnée). Le script affiche le
résultat puis vérifie par une recherche dans research_log que l'entrée
a bien été écrite (ou non, en cas de refus).

L'entrée de test est préfixée « TEST MCP phase 2 » pour être repérable
et supprimable dans la base.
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
MARQUEUR = "TEST MCP phase 2"


def post(corps: dict, session: str | None = None, delai: int = 200) -> tuple[int, dict, dict]:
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


def main() -> int:
    print(f"Serveur MCP : {URL}")
    statut, entetes, corps = post({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "test-mcp-ecriture", "version": "0.1"}},
    })
    session = entetes.get("Mcp-Session-Id") or entetes.get("mcp-session-id")
    assert statut == 200, f"initialize échoué : HTTP {statut}"
    post({"jsonrpc": "2.0", "method": "notifications/initialized"}, session=session)

    print("\n1. Appel de journaliser_recherche — en attente de la décision")
    print("   dans la modale d'arbre-gpui (Approuver / Refuser, 180 s max)…")
    statut, _, corps = post({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "journaliser_recherche", "arguments": {
            "requete": f"{MARQUEUR} : appel d'outil d'écriture via MCP",
            "resultat": f"{MARQUEUR} : entrée créée pour tester le circuit "
                        "approbation UI + verrou + sauvegarde + transaction",
            "prochaine_etape": "Supprimer cette entrée de test dans la base",
        }},
    }, session=session)
    print(f"   HTTP {statut}")
    texte = texte_de_resultat(corps)
    print(f"   Réponse : {texte}")

    # Vérification par l'outil de lecture search_research_log.
    statut, _, corps = post({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "search_research_log", "arguments": {
            "texte": MARQUEUR, "limite": 10}},
    }, session=session)
    print(f"\n2. search_research_log « {MARQUEUR} » : HTTP {statut}")
    print(texte_de_resultat(corps))
    return 0


if __name__ == "__main__":
    sys.exit(main())
