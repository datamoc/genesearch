# API Filae — documentation et client (projekt genesearch)

Découvert le 27/12/2026 par exploration CDP de la session Chrome connectée de l'utilisateur.
Client prêt à l'emploi : **`scripts/filae_api.py`** (lecture seule).

> Utilisable par tous les agents du projet. Pour l'app Rust `arbre-gpui` (connecteur Filae,
> phase 2b du plan connecteurs), ces endpoints sont la référence ; le user-agent à utiliser
> côté Rust est celui de Firefox (voir `arbre-gpui/src/connectors/mod.rs`,
> `BROWSER_USER_AGENT`).

---

## 1. Prérequis et sécurité

- **Session navigateur existante** : Chrome ouvert avec `--remote-debugging-port=9222`,
  avec un onglet `https://www.filae.com` **déjà connecté** (session de l'utilisateur).
  Jamais de mot de passe dans les scripts, jamais de contournement de captcha/paywall.
- **Jeton JWT** : lu dans le `localStorage` de l'onglet, clé
  `oidc.user:https://connect.filae.com:filaereact` (champ `access_token`), **au moment de
  chaque appel et dans le contexte de la page** (fetch same-origin via CDP
  `Runtime.evaluate`). Le jeton ne transite jamais par le script Python et n'est **jamais
  écrit sur disque ni affiché**. Ne pas changer ce principe.
- **En-têtes requis** : `Authorization: Bearer <jwt>` (+ `Accept: application/json`) ;
  `X-XSRF-TOKEN` (lu sur le cookie `XSRF-TOKEN`) semble optionnel pour les GET.
  Sans `Authorization` → **HTTP 401** corps vide.
- **Lecture seule** : ce client n'expose aucun POST/PUT/DELETE. L'endpoint de
  **validation/refus des suggestions n'est pas identifié** (voir §7) — ne pas deviner.
- **Vie privée** : coupure 1900 / exclusion des « vivants probables » avant tout traitement
  ou export (skill recherche-genealogique). La source INSEE contient des vivants probables :
  les lister à part, ne pas les traiter.
- **Téléchargements d'images d'actes** : passer par l'interface web + journal partagé
  `travail/filae_journal.md` (format `| Heure | Agent | Recherche | Résultat |`),
  **1 document (téléchargement ou envoi) par minute au plus, tous agents confondus** —
  règle confirmée par Michel le 27/12/2026 au soir (elle remplace les règles antérieures
  « 1/5 min » puis « ≥ 11 s » du 27/12 09:57 ; Filae a **déjà bloqué le compte une fois**
  pour cadence excessive — avertissement de Claude dans le journal à 17:35).
- **Coordination** : une seule session écrit dans `arbre.db` à la fois ; sauvegarde
  horodatée dans `sauvegarde/` avant toute écriture ; preuves importées en niveau **B**
  (« Relevé associatif sur Filae ; acte non lu », reader `assistant IA`) sauf lecture
  effective de l'acte (niveau A).

## 2. Identifiants connus (au 27/12/2026)

| Quoi | Valeur |
|---|---|
| Arbre « Ma généalogie » (`gedcomId` / `treeGuid`) | `9a951720-6980-4733-bebd-75392cd27ee8` |
| Source « Etat civil - Archives de la Moselle » | `013e9151-af7e-4614-89bc-9ad5d41db721` (39 personnes suggérées) |
| Source « Registres paroissiaux - Archives de la Moselle » | `1a52dc1f-3682-4a5c-946a-57e8a5cc2435` (14 personnes, à re-vérifier via API) |
| Source « INSEE » | `1a4d15c1-4cee-4098-b732-14459122eec8` (⚠ vivants probables) |
| Exemple personne : Ambroise SCHNEIDER (#1301 base locale) | `filaeDocId` = `3adbec98-4434-4582-80ac-3e31a0a1beff` |

Ces constantes sont dans `scripts/filae_api.py` (`GEDCOM_ID`, `SOURCES`).

## 3. Endpoints API (tous en GET, préfixe `https://www.filae.com`)

### 3.1 Suggestions

| Endpoint | Rôle |
|---|---|
| `/api2/suggestions/tree/persons?LastNameOrSosa=&FirstName=&Source=All&Status=None&PersonType=All&PageSize=100&PageNumber=1&SortDirection=ASC&treeGuid={arbre}&sourceDocumentGuid={source}` | **Liste des personnes suggérées pour une source**. Réponse : liste d'entrées `{filaeDocId, person{filaeDocId, fullName, firstName, lastName, birthYear, deathYear, gender, sosaNumber, spouses[], father, mother, ...}, nbMatches, nbMatchesTree, nbMatchesDocument, nbSuggestions, nbTotal, vaScore, isFilled, dateLastMatch, sosaNumber, matchItems[]}`. `matchItems` est vide dans la liste (détail via 3.2). **L'API donne la liste complète alors que l'UI est virtualisée** (l'écran rate des personnes au défilement). |
| `/api2/suggestions/individual-suggestions?targetFilaeDocId={personne}&SuggestionSourceType=0&SuggestionStatus=None&PageSize=20&PageNumber={n}` | **Détail des suggestions d'une person** (paginé, PageNumber=1,2,…). Réponse : liste de `{targetFilaeDocId, sourceFilaeDocId, vaScore, sourceActGuid, valueAddFactors, sourceTreeGuid, sourceTreeId, targetTreeId, matchType, suggestionSourceApp, documentTitleFR, documentTitleEN, baseType, thumbnailFileName, actTypeId, personInfo{...}, suggestionStatus, treeEventId, actEventGuid}`. Voir structures en §4. |
| `/api2/suggestions/preferences` | Préférences de suggestions de l'utilisateur. |
| `/api2/suggestions/from-mh`, `/api2/suggestions/from-filae` | Appelés au chargement de la fiche suggestions (rôle exact non déterminé). |
| `/api2/header/TopSuggestions`, `/api2/header/NumberOfMatchingPersons`, `/api2/header/NumberOfAlerts` | Compteurs d'en-tête. |

### 3.2 Arbre / personne

| Endpoint | Rôle |
|---|---|
| `/api2/tree/person?filaeDocId={personne}&treeGuid={arbre}` | Fiche arbre complète d'une personne (arbre, événements, famille…). |
| `/api2/tree/event/by-person?filaeDocId={personne}` | Événements de la personne. |
| `/api2/tree/relationship/by-person?filaeDocId={personne}` | Relations (parents, conjoints, enfants). |
| `/api2/tree/media/by-person?filaeDocId={personne}&currentPage={n}&pageSize=20` | Documents/images attachés à la personne (paginé). |
| `/api2/tree/note/by-person?filaeDocId={personne}` | Notes de la personne. |
| `/api2/tree/consistencies/Inconsistencies?filaeDocId={personne}` | Incohérences détectées par Filae. |
| `/api2/tree/mainDetails?treeGuid={arbre}`, `/api2/tree/List` | Métadonnées de l'arbre / liste des arbres. |
| `/api2/act/document?documentGuid={source}` | Métadonnées d'une collection de documents (titre, etc.). |

## 4. Structures de données clés

### 4.1 `valueAddFactors` (chaîne JSON dans la suggestion)
Indique **quelle information la validation ajouterait** à l'arbre en ligne :
```json
[{"name": "deathplace", "modifier": "adds", "score": 10}]
```
Noms observés : `deathplace`, `marriageplace`, `child`, `birthplace` (à compléter).
`modifier` = `adds` (ajout). Score = importance relative.

### 4.2 `personInfo` (dans la suggestion)
La personne **telle que relevée dans le document source** :
```json
{
  "filaeDocId": "…",        // entrée personne côté source (différent de la cible !)
  "actGuid": "…",           // acte source
  "personIdInAct": 1,
  "year": 1812,
  "firstName": "Ambroise", "lastName": "SCHNEIDER",
  "pageGuid": "…",          // page/image de l'acte (utilisée pour l'image)
  "documentGuid": "…",      // collection source
  "events": [{"typeEnum": "DEAT", "gedcomDate": "23 OCT 1812", "slashDate": "23/10/1812",
              "year": 1812, "place": "Budling"}],
  "spouses": [{"filaeDocId": "…", "fullName": "Marie THIRY", …}],
  "mother": {"fullName": "Madeleine LOUTSCH", …}, "father": {...}
}
```
Types d'événements : `BIRT`, `DEAT`, `MARR`, `BURI`… (enum GEDCOM).

### 4.3 `matchType` et `baseType`
- `matchType` = `ARCHIVE` → suggestion issue d'une **image d'acte** (archives départementales) ;
  `EC` → **relevé associatif** (index, pas l'image).
- `baseType` = `archives`, `archivesEC`, …
- `documentTitleFR` : ex. « Etat civil - Archives de la Moselle », « Etat-civil - Relevés
  associatifs », « Naissance et baptêmes (relevés), France (1546-1896) ».

### 4.4 `suggestionStatus`
`None` = « à vérifier » (non traité). Les valeurs « confirmée » / « rejetée » existent dans
l'UI (onglets À vérifier / Confirmées / Rejetées) — valeurs exactes de l'API à confirmer.

### 4.5 Identifiants par suggestion (utiles pour la validation future)
`sourceActGuid` (acte), `personInfo.pageGuid` (page image), `personInfo.documentGuid`
(collection), `treeEventId` (événement cible dans l'arbre, 0 si nouvel enfant),
`actEventGuid`, `sourceFilaeDocId` (personne source), `targetFilaeDocId` (personne arbre).

## 5. URLs de pages (navigation)

| Page | URL |
|---|---|
| Liste suggestions par source | `/tree/list/suggestions?gedcomId={arbre}&activeTab=by-source&sourceDocumentGuid={source}` |
| **Fiche suggestions d'une personne** | `/tree/suggestions/person?gedcomId={arbre}&filaeDocId={personne}` ← le paramètre est **`filaeDocId`** (pas `personGuid` ; les autres noms testés affichent « Aucune suggestion ») |
| Fiche classique | `/individualsheet?filaeDocId={personne}` (aussi `/family`, `/wheel`, `/ancestors`, `/descendants`, `/tree/print` avec le même paramètre) |

Particularités UI observées :
- La **liste est virtualisée** : seules les lignes visibles sont dans le DOM → captures par
  passes de défilement, ou préférer l'API (3.1) qui donne tout.
- La fiche personne affiche les suggestions **en ligne sur les événements** (marqueur
  « Suggestion » + bouton « close ») et un panneau bas « Toutes les suggestions /
  Suggestions de documents / Suggestions d'arbres » avec filtres À vérifier / Confirmées /
  Rejetées.
- Les clics JS simples (`el.click()`) sur les lignes de la liste ne naviguent pas ;
  le bouton « Suggestions de documents » de la fiche est un `<button>` cliquable.

## 6. Utilisation du client `scripts/filae_api.py`

```bash
# GUIDs connus
python scripts/filae_api.py sources

# Liste des personnes suggérées pour une source (API, liste complète)
python scripts/filae_api.py liste moselle_etat_civil -o tmp/liste.json

# Suggestions détaillées d'une personne (toutes pages)
python scripts/filae_api.py detail 3adbec98-4434-4582-80ac-3e31a0a1beff -o tmp/detail.json

# Fiche arbre / événements / relations / documents / notes d'une personne
python scripts/filae_api.py personne  <personGuid>
python scripts/filae_api.py evenements <personGuid>
python scripts/filae_api.py relations  <personGuid>
python scripts/filae_api.py medias     <personGuid>
python scripts/filae_api.py notes      <personGuid>

# URLs de pages (sans naviguer)
python scripts/filae_api.py url-fiche  <personGuid>
python scripts/filae_api.py url-liste  moselle_paroissiaux
```

En import depuis un autre script :
```python
import sys; sys.path.insert(0, "scripts")
from filae_api import FilaeAPI, SOURCES, GEDCOM_ID

api = FilaeAPI()                      # 1er onglet filae.com ; ou FilaeAPI("suggestions")
personnes = api.liste_suggestions(SOURCES["moselle_etat_civil"])
for e in personnes:
    guid = e["person"]["filaeDocId"]
    details = api.suggestions_personne(guid)
    ...
api.close()
```

Options : `--onglet <sous-chaîne URL>` pour choisir l'onglet Filae (utile si plusieurs
sessions ont des onglets Filae ouverts — ne pas perturber l'onglet d'une autre session).

## 7. Coordination multi-agents (important)

Plusieurs sessions traitent les suggestions Filae **en parallèle** sur le même arbre,
coordonnées par Michel via `travail/filae_journal.md` (agents observés le 27/12/2026 :
« Claude » téléchargements d'actes, « Antigravity » confirmations de suggestions,
« Mistral Vibe » étude/pilote).

Conséquences pour tout utilisateur de cette API :
- **La liste « à vérifier » est vivante** : observée passant de 39 à 36 personnes en une
  heure sur la source Moselle état civil, et de 5 à 0 suggestions sur Ambroise SCHNEIDER.
  → **Toujours re-interroger l'API juste avant d'agir** (ne pas se fier à une capture
  ancienne).
- **Annoncer ses lots dans le journal** avant de traiter une personne (évite que deux
  agents valident/téléchargent la même chose).
- Les lieux déjà présents dans l'arbre en ligne peuvent dater d'avant (ex. « Budling » sur
  Ambroise SCHNEIDER, `lastUpdate` 2026-12-25T07:17) alors que la suggestion restait
  « à vérifier » : la suggestion et l'état de l'arbre ne sont pas synchronisés
  automatiquement. Comparer les deux avant de conclure.
- Une seule session écrit dans `arbre.db` à la fois.

## 8. TODO / limites connues

1. **Endpoint de validation/refus des suggestions non identifié** (POST probable, avec
   `treeEventId` / `actEventGuid` / `sourceFilaeDocId`). À trouver en sniffant le réseau
   (`Network.enable` CDP) pendant UN clic de validation manuel dans l'UI. Ne pas deviner.
2. **Téléchargement des images d'actes** : `thumbnailFileName` donne une vignette
   (`https://www.filae.com/geneadoc/th/90x90/{documentGuid}/…/{pageGuid}.jpg`) ; l'image
   pleine résolution passe par la visionneuse d'actes (endpoint à identifier). Rappel :
   téléchargements via l'UI + journal + 10 s.
3. Valeurs exactes de `suggestionStatus` pour « confirmée » / « rejetée » à confirmer.
4. `SuggestionSourceType` (0 observé) : signification exacte à déterminer (0 = tous ?
   documents ?).
5. Liste « Registres paroissiaux - Moselle » à re-extraire via API (la capture UI a pu en
   rater, comme pour l'état civil où l'API donne 39 personnes contre 37 à l'écran).
6. Côté Rust (`arbre-gpui`) : ces endpoints alimenteront le connecteur Filae (recherche,
   documents, suggestions) — avec `BROWSER_USER_AGENT` Firefox et le vault de session
   existant ; le digest HAR reste utile pour les endpoints non documentés ici.

## 9. Historique

- 27/12/2026 : découverte par exploration CDP (sniff réseau + appels fetch dans la page) ;
  documentation et client `scripts/filae_api.py` rédigés à la demande de l'utilisateur
  (« documente et scripte cette API cela peut être utile pour d'autres agents et
  ultérieurement »). Tests effectués : `sources`, `url-fiche`, `url-liste`, `liste`
  (36 personnes retournées), `detail` (0 suggestion restante sur Ambroise SCHNEIDER —
  liste vivante, voir §7), `evenements`, `relations`.
