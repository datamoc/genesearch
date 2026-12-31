#!/usr/bin/env python3
"""Client de l'API Filae (https://www.filae.com/api2/...) via la session Chrome déjà connectée.

Projet genesearch — utilise la session navigateur de l'utilisateur (Chrome ouvert avec
--remote-debugging-port=9222), jamais de mot de passe, jamais de contournement de captcha.

RÈGLES DE SÉCURITÉ (à lire avant toute utilisation) :
- Le jeton JWT (Bearer) est lu dans le localStorage de l'onglet Filae AU MOMENT de l'appel,
  dans le contexte de la page : il ne transite jamais par ce script et n'est jamais écrit
  sur disque ni affiché. Ne pas modifier ce principe.
- Ce module est LECTURE SEULE. L'endpoint de validation/refus des suggestions n'a pas été
  identifié : ne pas deviner d'endpoints POST/PUT/DELETE.
- Personnes vivantes : appliquer la coupure 1900 / exclusions « vivants probables » avant
  tout traitement ou export (règle du skill recherche-genealogique).
- Téléchargements de documents (images d'actes) : journal partagé
  travail/filae_journal.md, avec **1 document (téléchargement ou envoi) toutes les
  10 secondes** — règle confirmée par Michel le 31/12/2026 (elle remplace la règle
  « 1 par minute » du 27/12/2026 au soir ; Filae a déjà bloqué le compte une fois pour
  cadence excessive ; voir avertissement de Claude 17:35 dans le journal). Ce module ne
  télécharge pas d'images ; le connecteur Rust arbre-gpui (src/filae/sync.rs) applique
  cette cadence (DOCUMENT_PACE = 10 s) et télécharge les actes en pleine résolution par
  la chaîne viewer documentée dans filae-api.md §3.3.
- Coordination multi-agents : plusieurs sessions traitent les suggestions Filae en
  parallèle (journal partagé). **La liste des suggestions « à vérifier » est vivante** :
  elle diminue au fil du traitement par les autres agents — toujours re-interroger l'API
  juste avant d'agir, et annoncer ses lots dans le journal pour éviter les doublons.
- Coordination : une seule session écrit dans arbre.db à la fois ; journaliser les actions
  Filae dans travail/filae_journal.md (format : | HH:MM | Agent (action) | description | N images |).

Dépendances déjà présentes sur ce poste : requests, websocket-client.
Documentation complète : scripts/filae-api.md

Exemples :
    python scripts/filae_api.py sources
    python scripts/filae_api.py liste moselle_etat_civil -o /tmp/liste.json
    python scripts/filae_api.py detail 3adbec98-4434-4582-80ac-3e31a0a1beff
    python scripts/filae_api.py personne 3adbec98-4434-4582-80ac-3e31a0a1beff
    python scripts/filae_api.py url-fiche 3adbec98-4434-4582-80ac-3e31a0a1beff
"""
import argparse
import json
import sys

import requests
import websocket

DEVTOOLS = "http://127.0.0.1:9222"
ORIGIN = "https://www.filae.com"

# Arbre « Ma généalogie » de l'utilisateur (gedcomId / treeGuid).
GEDCOM_ID = "9a951720-6980-4733-bebd-75392cd27ee8"

# GUIDs de sources (sourceDocumentGuid) identifiés le 27/12/2026.
SOURCES = {
    "moselle_etat_civil": "013e9151-af7e-4614-89bc-9ad5d41db721",   # Etat civil - Archives de la Moselle
    "moselle_paroissiaux": "1a52dc1f-3682-4a5c-946a-57e8a5cc2435",  # Registres paroissiaux - Archives de la Moselle
    "insee": "1a4d15c1-4cee-4098-b732-14459122eec8",                # INSEE (contient des vivants probables : exclus)
}

CLE_OIDC = "oidc.user:https://connect.filae.com:filaereact"


class Onglet:
    """Client CDP minimal sur un onglet Chrome (pattern éprouvé, cf. scripts/chrome_cdp.py)."""

    def __init__(self, match_substr=None):
        onglets = [t for t in requests.get(DEVTOOLS + "/json/list", timeout=5).json()
                   if t.get("type") == "page" and t.get("url", "").startswith(("https://", "http://"))]
        if match_substr:
            filtrés = [t for t in onglets if match_substr in t.get("url", "")]
        else:
            filtrés = [t for t in onglets if "filae.com" in t.get("url", "")]
        if not filtrés:
            raise RuntimeError(
                "Aucun onglet Filae ouvert dans Chrome (debug 9222). "
                "Ouvrir https://www.filae.com et se connecter, puis réessayer. "
                "Onglets vus : " + str([t.get("url", "")[:80] for t in onglets]))
        self.tab = filtrés[0]
        self.ws = websocket.create_connection(self.tab["webSocketDebuggerUrl"],
                                              timeout=30, suppress_origin=True)
        self.next_id = 0

    def close(self):
        self.ws.close()

    def call(self, method, params=None):
        self.next_id += 1
        ident = self.next_id
        self.ws.send(json.dumps({"id": ident, "method": method, "params": params or {}}))
        while True:
            msg = json.loads(self.ws.recv())
            if msg.get("id") != ident:
                continue
            if "error" in msg:
                raise RuntimeError(msg["error"])
            return msg.get("result", {})

    def evaluate(self, expression):
        res = self.call("Runtime.evaluate", {
            "expression": expression, "returnByValue": True, "awaitPromise": True})
        if "exceptionDetails" in res:
            raise RuntimeError(res["exceptionDetails"])
        return res.get("result", {}).get("value")


class FilaeAPI:
    """Appels API Filae exécutés DANS le contexte de l'onglet (fetch same-origin).

    Le jeton est lu dans le localStorage de la page au moment de l'appel ; seules les
    réponses reviennent dans Python.
    """

    def __init__(self, match_onglet=None):
        self.onglet = Onglet(match_onglet)

    def close(self):
        self.onglet.close()

    def _fetch_brut(self, chemin):
        """GET authentifié ; retourne (status, corps_texte). Chemin = '/api2/...'."""
        url = ORIGIN + chemin
        expr = f"""
        (async () => {{
          const oidc = JSON.parse(localStorage.getItem({CLE_OIDC!r}) || '{{}}');
          if (!oidc.access_token) return JSON.stringify({{status: 0, body: 'PAS_DE_JETON'}});
          const headers = {{'Authorization': 'Bearer ' + oidc.access_token,
                            'Accept': 'application/json'}};
          const xsrf = document.cookie.split('; ').find(c => c.startsWith('XSRF-TOKEN='));
          if (xsrf) headers['X-XSRF-TOKEN'] = decodeURIComponent(xsrf.split('=').slice(1).join('='));
          try {{
            const r = await fetch({url!r}, {{credentials: 'include', headers}});
            const t = await r.text();
            return JSON.stringify({{status: r.status, body: t}});
          }} catch (e) {{ return JSON.stringify({{status: -1, body: String(e)}}); }}
        }})()
        """
        res = json.loads(self.onglet.evaluate(expr))
        if res["status"] == 0:
            raise RuntimeError("Jeton Filae absent du localStorage : se connecter à filae.com "
                               "dans le navigateur puis réessayer.")
        return res["status"], res["body"]

    def get(self, chemin):
        """GET authentifié ; retourne le JSON parsé ; lève une erreur si non-200."""
        status, corps = self._fetch_brut(chemin)
        if status != 200:
            raise RuntimeError(f"GET {chemin} -> HTTP {status} : {corps[:300]}")
        try:
            return json.loads(corps)
        except json.JSONDecodeError:
            raise RuntimeError(f"GET {chemin} -> réponse non JSON : {corps[:300]}")

    # ---- Endpoints documentés (voir scripts/filae-api.md) ----

    def liste_suggestions(self, source_guid, page_size=100):
        """Personnes suggérées pour une source : GET /api2/suggestions/tree/persons.

        Retourne la liste brute (chaque entrée : person{filaeDocId, fullName, birthYear,
        deathYear, ...}, nbMatches, nbMatchesDocument, nbSuggestions, matchItems, ...).
        """
        chemin = (f"/api2/suggestions/tree/persons?LastNameOrSosa=&FirstName=&Source=All"
                  f"&Status=None&PersonType=All&PageSize={page_size}&PageNumber=1"
                  f"&SortDirection=ASC&treeGuid={GEDCOM_ID}&sourceDocumentGuid={source_guid}")
        return self.get(chemin)

    def suggestions_personne(self, person_guid, statut=None, page_size=20):
        """Suggestions détaillées d'une personne (toutes pages) :
        GET /api2/suggestions/individual-suggestions?targetFilaeDocId=...

        statut : None = « à vérifier » (défaut), ou valeur de suggestionStatus.
        Chaque entrée : valueAddFactors (info ajoutée), personInfo.events (dates/lieux
        proposés), sourceActGuid, pageGuid, documentGuid, documentTitleFR, matchType
        (ARCHIVE = image d'acte, EC = relevé associatif), suggestionStatus, treeEventId,
        actEventGuid, sourceFilaeDocId.
        """
        resultat = []
        page = 1
        while True:
            s = f"&SuggestionStatus={statut}" if statut else "&SuggestionStatus=None"
            chemin = (f"/api2/suggestions/individual-suggestions?targetFilaeDocId={person_guid}"
                      f"&SuggestionSourceType=0{s}&PageSize={page_size}&PageNumber={page}")
            lot = self.get(chemin)
            if not lot:
                break
            resultat.extend(lot)
            if len(lot) < page_size:
                break
            page += 1
        return resultat

    def personne(self, person_guid):
        """Fiche arbre d'une personne : GET /api2/tree/person?filaeDocId=...&treeGuid=..."""
        return self.get(f"/api2/tree/person?filaeDocId={person_guid}&treeGuid={GEDCOM_ID}")

    def evenements(self, person_guid):
        """Événements : GET /api2/tree/event/by-person?filaeDocId=..."""
        return self.get(f"/api2/tree/event/by-person?filaeDocId={person_guid}")

    def relations(self, person_guid):
        """Relations : GET /api2/tree/relationship/by-person?filaeDocId=..."""
        return self.get(f"/api2/tree/relationship/by-person?filaeDocId={person_guid}")

    def medias(self, person_guid, page_size=20):
        """Documents attachés : GET /api2/tree/media/by-person?filaeDocId=... (paginé)."""
        resultat = []
        page = 1
        while True:
            lot = self.get(f"/api2/tree/media/by-person?filaeDocId={person_guid}"
                           f"&currentPage={page}&pageSize={page_size}")
            items = lot if isinstance(lot, list) else lot.get("items") or lot.get("results") or []
            if not items:
                break
            resultat.extend(items)
            if len(items) < page_size:
                break
            page += 1
        return resultat

    def notes(self, person_guid):
        """Notes : GET /api2/tree/note/by-person?filaeDocId=..."""
        return self.get(f"/api2/tree/note/by-person?filaeDocId={person_guid}")

    def document(self, document_guid):
        """Métadonnées d'une source/collection : GET /api2/act/document?documentGuid=..."""
        return self.get(f"/api2/act/document?documentGuid={document_guid}")

    # ---- URLs de pages (pour navigation manuelle ou CDP) ----

    @staticmethod
    def url_fiche_suggestions(person_guid):
        """Page « Fiche individuelle » des suggestions d'une personne."""
        return f"{ORIGIN}/tree/suggestions/person?gedcomId={GEDCOM_ID}&filaeDocId={person_guid}"

    @staticmethod
    def url_liste_suggestions(source_guid):
        """Page liste des suggestions filtrée par source."""
        return (f"{ORIGIN}/tree/list/suggestions?gedcomId={GEDCOM_ID}"
                f"&activeTab=by-source&sourceDocumentGuid={source_guid}")

    @staticmethod
    def url_fiche_classique(person_guid):
        return f"{ORIGIN}/individualsheet?filaeDocId={person_guid}"


def _guid_source(arg):
    """Accepte un nom symbolique (SOURCES) ou un GUID brut."""
    return SOURCES.get(arg, arg)


def main():
    p = argparse.ArgumentParser(description="Client API Filae en lecture seule (session Chrome connectée).")
    p.add_argument("--onglet", help="sous-chaîne d'URL pour choisir l'onglet Filae (défaut : 1er onglet filae.com)")
    sub = p.add_subparsers(dest="cmd", required=True)

    sub.add_parser("sources", help="affiche les GUIDs de sources connus")

    pl = sub.add_parser("liste", help="personnes suggérées pour une source")
    pl.add_argument("source", help="nom symbolique (moselle_etat_civil, moselle_paroissiaux, insee) ou GUID")
    pl.add_argument("-o", "--output", help="fichier JSON de sortie (défaut : stdout)")

    pd = sub.add_parser("detail", help="suggestions détaillées d'une personne (toutes pages)")
    pd.add_argument("person_guid")
    pd.add_argument("--statut", default=None, help="filtre suggestionStatus (défaut : None = à vérifier)")
    pd.add_argument("-o", "--output")

    for nom, aide in [("personne", "fiche arbre (tree/person)"),
                      ("evenements", "événements (event/by-person)"),
                      ("relations", "relations (relationship/by-person)"),
                      ("medias", "documents attachés (media/by-person)"),
                      ("notes", "notes (note/by-person)")]:
        pp = sub.add_parser(nom, help=aide)
        pp.add_argument("person_guid")
        pp.add_argument("-o", "--output")

    pu = sub.add_parser("url-fiche", help="affiche l'URL de la fiche suggestions (sans naviguer)")
    pu.add_argument("person_guid")
    pul = sub.add_parser("url-liste", help="affiche l'URL de la liste par source (sans naviguer)")
    pul.add_argument("source")

    args = p.parse_args()

    if args.cmd == "sources":
        print(f"Arbre (gedcomId/treeGuid) : {GEDCOM_ID}")
        for nom, guid in SOURCES.items():
            print(f"  {nom:22s} {guid}")
        return 0
    if args.cmd == "url-fiche":
        print(FilaeAPI.url_fiche_suggestions(args.person_guid))
        return 0
    if args.cmd == "url-liste":
        print(FilaeAPI.url_liste_suggestions(_guid_source(args.source)))
        return 0

    api = FilaeAPI(args.onglet)
    try:
        if args.cmd == "liste":
            data = api.liste_suggestions(_guid_source(args.source))
        elif args.cmd == "detail":
            data = api.suggestions_personne(args.person_guid, statut=args.statut)
        elif args.cmd == "personne":
            data = api.personne(args.person_guid)
        elif args.cmd == "evenements":
            data = api.evenements(args.person_guid)
        elif args.cmd == "relations":
            data = api.relations(args.person_guid)
        elif args.cmd == "medias":
            data = api.medias(args.person_guid)
        elif args.cmd == "notes":
            data = api.notes(args.person_guid)
        else:
            p.error("commande inconnue")
            return 2
    finally:
        api.close()

    texte = json.dumps(data, ensure_ascii=False, indent=1)
    if getattr(args, "output", None):
        with open(args.output, "w", encoding="utf-8") as f:
            f.write(texte)
        print(f"{len(texte)} octets écrits -> {args.output}", file=sys.stderr)
    else:
        print(texte)
    return 0


if __name__ == "__main__":
    sys.exit(main())
