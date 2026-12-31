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
- **Vie privée** : exclusion des « vivants probables » avant tout traitement
  ou export (skill recherche-genealogique). La source INSEE contient des vivants probables :
  les lister à part, ne pas les traiter.
- **Vie privée, porte du connecteur (règle de Michel, mise à jour le 31/12/2026)** :
  une personne **née après 1900** est écartée **sauf si un décès est enregistré dans la
  base avec une preuve de niveau A** (acte lu) — un mort prouvé peut être lu, téléchargé,
  envoyé, relié ou mis en base. Née **en 1900 ou avant** (ou sans date de naissance) :
  écartée si peut-être vivante (fenêtre de 111 ans) ou si une note privée le demande.
  Sans aucune date : écartée. Appliquée partout (`may_be_sent` : lecture, téléchargement,
  envoi, appariement, copie en base ; `eligible_remote` côté Filae : né après 1900 écarté
  sauf décès déclaré, la preuve A étant exigée côté base).
- **Vie privée, énumération de l'arbre (décision de Michel, 31/12/2026)** : l'appariement
  en masse énumère la liste complète `tree/person/list`, qui inclut les vivants (nom +
  année). Accord donné pour cette lecture transitoire en mémoire : les personnes vivantes,
  privées ou nées après 1900 sans décès déclaré sont **écartées dès la réception** — jamais
  stockées, jamais affichées, jamais envoyées. Côté base, la porte `may_be_sent`
  s'applique comme partout.
- **Téléchargements d'images d'actes** : journal partagé
  `travail/filae_journal.md` (format `| Heure | Agent | Recherche | Résultat |`),
  **1 document (téléchargement ou envoi) toutes les 10 secondes** — règle confirmée
  par Michel le 31/12/2026 (elle remplace la règle « 1 par minute, tous agents
  confondus » du 27/12/2026 au soir, elle-même remplaçant « 1/5 min » puis « ≥ 11 s »
  du 27/12 09:57 ; Filae a **déjà bloqué le compte une fois** pour cadence excessive —
  avertissement de Claude dans le journal à 17:35). Le connecteur Rust `arbre-gpui`
  applique cette cadence (`filae::client::DOCUMENT_PACE`, 10 s entre deux transferts
  de documents) ; la coordination multi-agents reste assurée par le journal —
  **attention** : plusieurs agents téléchargeant à 10 s chacun multiplient la cadence
  globale, d'où l'annonce des lots dans le journal.
- **Coordination** : une seule session écrit dans `arbre.db` à la fois ; sauvegarde
  horodatée dans `sauvegarde/` avant toute écriture ; preuves importées en niveau **B**
  (« Relevé associatif sur Filae ; acte non lu », reader `assistant IA`) sauf lecture
  effective de l'acte (niveau A).
- **Unicité des images (règle du 31/12/2026, dans les deux sens)** :
  - *Téléchargement* — ne jamais retélécharger une image déjà en base. Le connecteur
    Rust vérifie trois couches (`src/filae/sync.rs`) : le média (`parametres`
    `filae.media.<guid>`), puis l'identité page/acte (`filae.page.<pageId>`,
    `filae.acte.<acteId>`, enregistrés à chaque stockage et vérifiés après résolution
    des métadonnées, **avant** tout transfert d'image), puis le contenu (`media.sha256`)
    en filet de sécurité. **Limite connue** : une image importée manuellement sans
    identité enregistrée ni ligne `media` n'est détectée qu'après transfert (par le
    sha256, si une ligne `media` existe) — d'où l'importance d'enregistrer les
    identités lors de tout import.
  - *Envoi* — ne jamais envoyer à Filae une image qu'il a déjà : avant tout upload
    d'image, `filae_has_image` (même `acteId`, même page ou même événement lié dans les
    médias de la personne) est appelé par `send_document` / `send_event_and_document`
    (§3.4) — l'upload existe désormais dans le connecteur Rust. Tout envoi (événement
    ou document) passe aussi par la porte vie privée et la cadence 10 s
    (`wait_document` pour les documents).

## 2. Identifiants connus (au 27/12/2026)

| Quoi | Valeur |
|---|---|
| Arbre « Ma généalogie » (`gedcomId` / `treeGuid`) | `9a951720-6980-4733-bebd-75392cd27ee8` |
| Source « Etat civil - Archives de la Moselle » | `013e9151-af7e-4614-89bc-9ad5d41db721` (39 personnes suggérées) |
| Source « Registres paroissiaux - Archives de la Moselle » | `1a52dc1f-3682-4a5c-946a-57e8a5cc2435` (14 personnes, à re-vérifier via API) |
| Source « INSEE » | `1a4d15c1-4cee-4098-b732-14459122eec8` (⚠ vivants probables) |
| Exemple personne : Ambroise SCHNEIDER (#1301 base locale) | `filaeDocId` = `3adbec98-4434-4582-80ac-3e31a0a1beff` |

Ces constantes sont dans `scripts/filae_api.py` (`GEDCOM_ID`, `SOURCES`).

## 3. Endpoints API (préfixe `https://www.filae.com` ; GET sauf mention POST)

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
| `/api2/tree/person/list?treeGuid={arbre}&LastNameOrSosa=&FirstName=&EventTags=&PersonTags=&Index=AZ&PersonType=All&PageSize={n}&PageNumber={p}&SortDirection=ASC&SortBy=LastName` | **Liste paginée des personnes de l'arbre** (validée en live le 31/12/2026, sonde `tmp/probe_person_list.py` ; dump complet : `tmp/filae_tree_persons.json`, 3940 personnes en 20 pages). Sert à l'appariement en masse (`arbre-gpui/src/filae/matching.rs`). |

Constats `tree/person/list` (31/12/2026) :
- **Paramètre `treeGuid`** (pas `gedcomId` → HTTP 400). **Les filtres par défaut sont
  nécessaires** : sans `Index=AZ&PersonType=All&SortDirection=ASC` la réponse est `[]`
  (filtres relevés dans le bundle, chunk `AntiTheftDialogProvider` : `{LastNameOrSosa:'',
  FirstName:'', EventTags:'', PersonTags:'', Index:'AZ', PersonType:'All', PageSize:20,
  PageNumber:1, SortDirection:'ASC', SortBy:void 0}`).
- **PageSize plafonné à 200** par le site (500 demandé → 200 rendu). Fin de liste : une
  page plus courte que PageSize.
- **Filtre par nom fonctionnel** : `LastNameOrSosa=PERQUIN&FirstName=Simon` → 1 item,
  le `filaeDocId` exact de la fiche.
- Item : `{id, filaeDocId, mediaId, gender, firstName?, lastName?, fullName, nickName,
  birthYear?, deathYear?, isPrivate, isAlive, sosaNumber, generation, personTags[],
  eventTags[], numberOfUnions, hasPicture, isModifiedRecently, spouses:[{filaeDocId,
  firstName, lastName, fullName, gender, birthYear, deathYear, confidentiality}]}`.
  Années à 0 ou absentes = inconnues. `firstName`/`lastName` absents quand le nom est
  masqué (~37 % des items, confidentialité Filae) — inappariables par nom.
- **La liste inclut les vivants avec nom et année de naissance** (`isAlive: true`).
  Décision de Michel du 31/12/2026 : énumération en bloc acceptée pour l'appariement,
  les vivants/privés/nés après 1900 sans décès déclaré sont écartés dès la réception
  (jamais stockés, jamais affichés, jamais envoyés) — voir §1.

### 3.3 Viewer d'acte et image pleine résolution (identifiés le 31/12/2026)

Chaîne complète validée de bout en bout le 31/12/2026 sur la page attachée au média
« Décès » d'Ambroise SCHNEIDER (Budling) — scripts `tmp/viewer_details.py`,
`tmp/viewer_details.json`, `tmp/page_details.json`. **Attention** : la page résolue
est celle que le média pointe (`pageId`), qui peut être une **table décennale** et non
l'acte lui-même (cas constaté ici, confirmé par Michel : la page montre une table avec
des mariages). La chaîne télécharge fidèlement la page attachée au média ; pour viser
l'acte du registre, il faut naviguer dans le viewer (previousPageId/nextPageId).

| Étape | Requête | Rôle |
|---|---|---|
| 1 | `POST /api2/searchResult/ViewerDetails` corps JSON `{"ActGuid": acteId, "FilaeDocId": linkedPersonGuid, "BaseType": baseTypeId}` | Détails de l'acte : `act.pageId`, `act.hasImage`, `act.civilRecordRef`, `act.place`, métadonnées `document` (titre, copyright…). **POST en lecture** (c'est l'appel que fait le navigateur à l'ouverture du viewer). |
| 2 | `GET /api2/searchResult/documentPageDetails?pageId={act.pageId}&goTo=-1` | Détails de la page : `details.image` (chemin IIP de l'image, ex. `R/u/v/MUVoghJXT_FYASJUSBmbipS8.jp2`), `currentPage`, `nbPages`, `previousPageId`, `nextPageId`, `permaLink`. `goTo=-1` = page courante. |
| 3 | `GET https://www.filae.com/iipsrv?FIF={details.image}&CVT=jpeg` | **L'image pleine résolution en UN seul GET** : JPEG natif (testé : 2500×1775, 1085 Ko, magic `ffd8ffe0`). Le paramètre `WID` est facultatif (sans lui, résolution native). C'est **le téléchargement du document**, soumis à la cadence 10 s. |
| (info) | `GET https://www.filae.com/iipsrv?DeepZoom={details.image}.dzi` | Descripteur DeepZoom (XML) : `TileSize`, `Format`, `Size Width/Height`. Le viewer web assemble des tuiles 256 px via OpenSeadragon ; inutile pour le connecteur puisque l'étape 3 donne le JPEG entier. |

L'URL du viewer web se construit depuis les champs du média (§4.6) :
`/viewer?filaeDocId={linkedPersonGuid}&idActe={acteId}&baseType={baseTypeId}&withImage=true`.

Constats du 31/12/2026 (matin, sur la suggestion ARCHIVE de Simon PERQUIN #48) :
- `documentPageDetails` renvoie aussi **`zones`** : les lignes indexées de la page, chacune avec
  son `acteId`, son `filaeDocId` (personne dans l'acte), nom/prénom et boîte englobante.
- **Une suggestion ARCHIVE ne pointe pas forcément vers l'acte du registre** : son
  `sourceActGuid`/`pageGuid` peuvent désigner une **ligne de table décennale** (l'`acteId` de la
  suggestion est celui de la zone de la table). Télécharger « l'acte suggéré » par `pageGuid`
  donne donc la page de table — à vérifier visuellement avant tout usage comme preuve ou envoi.
- Recherche de personnes par nom dans les suggestions :
  `GET /api2/suggestions/tree/persons?LastNameOrSosa={nom}&FirstName={prénom}&Status={statut}&...&treeGuid={gedcomId}`.
  `Status=None` = suggestions en attente seulement ; `Status=Accepted` retrouve les personnes
  déjà traitées (utile pour retrouver un `filaeDocId` connu) ; toute autre valeur → HTTP 400.
- archives57.com est derrière **Anubis** (anti-bot « Making sure you're not a bot ») : les images
  des registres AD Moselle ne se téléchargent que par le navigateur de l'utilisateur ; ne jamais
  contourner (règle du skill).

Autres endpoints du viewer repérés dans le bundle (non testés) :
`/api2/searchResult/resolveViewToken` (GET), `/api2/searchResult/guestViewerDetails` (GET),
`/api2/searchResult/pagePreviewImage` (GET), `/api2/searchResult/ActDetails` (POST),
`/api2/searchResult/AddActToArchive` (POST), `/api2/searchResult/RemoveActFromArchive` (POST).

### 3.4 Envoi vers Filae : événement et document (identifiés le 31/12/2026)

| Endpoint | Rôle |
|---|---|
| `POST /api2/tree/event/event` | Écrire UN événement (date/lieu) — déjà implémenté (`filae::write_event`, création si absent, sauf mariage qui exige la famille). Corps préparé par `prepare_change` : `FilaeDocId`, `EventType`, `GedcomDate`, `PlaceName`, `Description`, `Tags`, `Participants`, + `EventGuid`/`FamilyGuid`/`GeonameId` si l'événement existe. |
| `POST /api2/tree/media/content?filaeDocId={personne}&linkedEventId={événement}&isProfilePhoto={bool}` | **Upload d'une image de document** : `multipart/form-data`, champ **`files`** (le fichier). **`linkedEventId` = identifiant NUMÉRIQUE de l'événement** (champ `id` de `tree/event/by-person`) — un guid y est refusé (HTTP 400, erreur de validation .NET nommant le paramètre) ; validé en réel le 31/12/2026 (naissance de Simon PERQUIN #48, événement 5555147724). Réponse réelle : `{"items":[{"outputId":"<mediaGuid>","inputId":"<nom du fichier>","ok":true}],"ok":true}` ; le média créé lie l'événement par `events:[{"eventId":<id numérique>}]`. Implémenté (`Client::upload_media`, cadencé `wait_document`). Les erreurs 4xx expliquent leur refus dans le corps JSON — le client l'affiche désormais dans le message d'erreur. |
| `POST /api2/tree/media/media?filaeDocId={personne}` | `addMedia` — métadonnées d'un média (titre, source, liaison événements). **Corps relevé dans le bundle `ViewIndividualSheet` le 31/12/2026** (dialogue « Documents » de la fiche individuelle) : `{mediaId, mediaGuid, title, description, webAddress, isSource, events:[{eventId:<id numérique>}], personGuid, mediaTypeId, isProfilePhoto}`. Le dialogue l'utilise après l'upload pour donner un titre lisible et cocher « source » ; implémenté (`Client::add_media`, helper `sync::mark_media_source`). `GET /tree/media/media?mediaGuid={guid}` renvoie le média complet ; `DELETE` sur le même endpoint supprime (`deleteMedia`). À noter : l'upload seul (`media/content`) met déjà `isSource: true` quand le média est lié à un événement (constaté en réel) — `addMedia` le pose explicitement et donne le titre. |
| `POST /api2/searchResult/AddActToArchive` | Attacher un acte Filae **existant** à une personne. Corps découvert : `{filaeDocIdPerson, isSource, isForCensus, mergeMode, actId?, baseType?}`. |
| `POST /api2/searchResult/RemoveActFromArchive` | Retirer un acte de l'archive d'une personne. |
| `POST /api2/suggestions/confirm` / `POST /api2/suggestions/reject` | Valider / refuser une suggestion — endpoints découverts dans la carte du bundle, **corps inconnus** (TODO §8.1). |
| `POST /api2/gedcom/import` | Upload GEDCOM (`gedcomUpload`). |

Côté scripts Python (`tmp/`) : les uploads existants (`tmp/upload_via_top_btn.py`, utilisé par
`tmp/fix_1837_real_upload.py`) passent par **l'automation UI** (CDP `DOM.setFileInputFiles` +
clics sur « Photos ou fichiers », case « source », « Enregistrer », vérification dans « Docs »),
pas par l'API directe. Le dialogue UI comporte un champ titre (`name="content"`) et une case
« source » — le marquage `isSource` se fait par `addMedia` (corps relevé le 31/12/2026,
voir la ligne ci-dessus) ; l'upload lié à un événement le met déjà à vrai tout seul.
Les confirmations de suggestions des autres agents passaient aussi par l'UI.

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

### 4.6 Item de `tree/media/by-person` (capture réelle du 31/12/2026, `tmp/media_ambroise.json`)

```json
{
  "mediaId": 1271595622,
  "mediaGuid": "aa35a9a7-cdb9-4572-ba8d-890799f99288",   // identifiant du média (dédup)
  "personGuid": "3adbec98-…",                            // personne de l'arbre
  "linkedPersonGuid": "e8197ad6-…",                      // personne liée (paramètre du viewer)
  "mediaType": "Archive",                                // « Archive » (image) ou « Releve » (index, SANS image)
  "description": "Etat civil - Archives de la Moselle",
  "title": "Décès",
  "fileName": "/013e9151-…/81/5d/815de047-….jpg",        // chemin relatif ; dernier segment = pageId
  "mediaUrl": "https://www.filae.com/geneadoc/th/90x90/013e9151-…/81/5d/815de047-….jpg",  // vignette 90×90
  "acteId": "81fb47e9-…",                                // ActGuid pour ViewerDetails
  "baseTypeId": 4,                                       // BaseType pour ViewerDetails
  "thumbnail": "/013e9151-…/81/5d/815de047-….jpg"
}
```
Un item « Releve » porte aussi `acteId`/`linkedPersonGuid`/`baseTypeId` mais **ni `fileName`
ni `mediaUrl`** : pas d'image — la chaîne ViewerDetails répond `hasImage = false` (§3.3).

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

1. **Validation/refus des suggestions** : endpoints découverts le 31/12/2026
   (`POST /api2/suggestions/confirm`, `POST /api2/suggestions/reject`, §3.4) mais
   **corps inconnus** — à capturer en sniffant UN clic de validation manuel dans l'UI
   (`Network.enable` CDP). Ne pas deviner.
2. **Téléchargement des images d'actes — RÉSOLU le 31/12/2026** (voir §3.3) : chaîne
   `ViewerDetails` (POST) → `documentPageDetails` (GET) → `iipsrv?FIF={image}&CVT=jpeg`
   (GET, JPEG pleine résolution en une requête). Implémentée dans le connecteur Rust
   (`arbre-gpui/src/filae/sync.rs`, fonction `resolve_image_url`) à 1 document toutes
   les 10 s (`DOCUMENT_PACE`). Rappel : journal + 10 s.
3. Valeurs exactes de `suggestionStatus` pour « confirmée » / « rejetée » à confirmer.
4. `SuggestionSourceType` (0 observé) : signification exacte à déterminer (0 = tous ?
   documents ?).
5. Liste « Registres paroissiaux - Moselle » à re-extraire via API (la capture UI a pu en
   rater, comme pour l'état civil où l'API donne 39 personnes contre 37 à l'écran).
6. Formes de réponses encore à capturer en session live : ~~réponse de
   `tree/list/persons?gedcomId=…`~~ : **résolu le 31/12/2026** — la route validée est
   `/api2/tree/person/list?treeGuid=…` (§3.2 ; la constante bundle `TREE_PERSONS_LIST_URL`
   `/tree/list/persons` semble être un reste inutilisé) ; ~~Items de `tree/media/by-person`~~ : capturés le 31/12/2026
   (§4.6, `tmp/media_ambroise.json`) ; ~~image pleine résolution~~ : résolue (§3.3).
7. Côté Rust (`arbre-gpui`) : le connecteur Filae (session, fiches, échanges d'événements)
   existe dans `src/filae/` ; la synchro par lot (arbre + documents) est dans
   `src/filae/sync.rs`, l'appariement en masse dans `src/filae/matching.rs` — les deux
   câblés dans la vue Filae (`src/ui/filae_ui.rs`, cartes « Synchronisation » et
   « Appariement »).

## 9. Historique

- 27/12/2026 : découverte par exploration CDP (sniff réseau + appels fetch dans la page) ;
  documentation et client `scripts/filae_api.py` rédigés à la demande de l'utilisateur
  (« documente et scripte cette API cela peut être utile pour d'autres agents et
  ultérieurement »). Tests effectués : `sources`, `url-fiche`, `url-liste`, `liste`
  (36 personnes retournées), `detail` (0 suggestion restante sur Ambroise SCHNEIDER —
  liste vivante, voir §7), `evenements`, `relations`.
- 29/12/2026 : règle de cadence portée à 1 document par minute (commit 9c1ffb1).
- 31/12/2026 : règle de cadence portée à **1 document toutes les 10 secondes**, confirmée
  par Michel ; connecteur Rust : téléchargement binaire cadencé (`DOCUMENT_PACE`) et
  synchro par lot arbre + documents (`src/filae/sync.rs`, phase 2b). **Image pleine
  résolution identifiée** (§3.3) par inspection du bundle JS (`tmp/filae_main.js`, carte
  d'endpoints dans le chunk `AntiTheftDialogProvider`) + appels en session live :
  capture de `tree/media/by-person` (§4.6), `ViewerDetails`, `documentPageDetails` et
  test de l'export IIP `FIF`+`CVT=jpeg` (2 téléchargements de test journalisés, non
  persistés).
- 31/12/2026 (suite) : **règle d'unicité des images dans les deux sens** (§1) — ne pas
  retélécharger une image déjà en base, ne pas envoyer à Filae une image qu'il a déjà.
  Implémentée dans `src/filae/sync.rs` : 3 couches côté téléchargement (média →
  identité page/acte avant transfert → sha256 en filet de sécurité) et `filae_has_image`
  côté envoi (à appeler avant tout futur upload). Correctif de doc : la page résolue par
  la chaîne viewer est celle que le média pointe, qui peut être une table décennale et
  non l'acte (constaté sur Ambroise SCHNEIDER, confirmé par Michel).
- 31/12/2026 (suite) : **envoi vers Filae implémenté** (§3.4) — `Client::upload_media`
  (POST `/api2/tree/media/content`, multipart champ `files`, params `filaeDocId` /
  `linkedEventId` / `isProfilePhoto`, cadencé 10 s), `send_document` (porte vie privée +
  unicité + journal) et `send_event_and_document` (valeur de l'événement puis document
  lié, avec relecture pour obtenir le guid). Endpoints découverts dans le bundle :
  `mediaUpload`, `addMedia`, `AddActToArchive` (corps connu), `suggestions/confirm` et
  `reject` (corps inconnus). L'inspection supplémentaire du bundle a été bloquée par le
  garde-fou de session : restent à capturer le corps d'`addMedia`, le marquage
  `isSource` d'un média uploadé, la forme de `media.events` et les corps de
  confirm/reject. **Aucun envoi réel n'a été fait** : tout test réel exigera ton feu
  vert, le journal et la cadence.
- 31/12/2026 (matin, **validation en réel** avec l'accord de Michel, journal 10:25-10:50) :
  envoi complet réussi sur la naissance de Simon PERQUIN #48 — valeur 21 SEP → 21 AUG 1834
  (`tree/event/event`) puis image de l'acte n° 38 du 21/08/1834 uploadée liée à l'événement.
  Leçons : `linkedEventId` exige l'**id numérique** de l'événement (un guid → HTTP 400 avec
  corps JSON explicite) ; la réponse d'upload porte `outputId` (mediaGuid), `inputId`
  (nom du fichier) et `ok` ; le média créé lie l'événement par `events:[{"eventId":<id>}]` ;
  les erreurs 4xx expliquent leur refus dans le corps (le client Rust l'affiche désormais).
  Reste inconnu : corps de confirm/reject (`addMedia` résolu, voir §3.4).
- 31/12/2026 (fin de matinée, accord de Michel) : **actes en plusieurs vues** — l'acte de
  mariage n° 1 du 07/01/1860 de Simon PERQUIN #48 span deux vues (198 + 197) ; les deux ont
  été uploadées liées au même événement (nbMedia:2). L'unicité côté envoi est assouplie de
  façon **opt-in** : paramètre `additional_page` sur `send_document` (défaut strict inchangé),
  qui saute le contrôle « l'événement a déjà un média » quand l'utilisateur assume une page
  supplémentaire d'un même acte. `RemoteEvent::event_guid()` retiré (plus utilisé).
- 31/12/2026 (midi, à la demande de Michel) : **corps d'`addMedia` résolu** en lisant le
  chunk lazy `ViewIndividualSheet-Ck3e8b_2.js` (téléchargé depuis /assets/) : POST
  `/tree/media/media?filaeDocId={personGuid}` avec le formulaire complet du dialogue
  (mediaId, mediaGuid, title, description, webAddress, isSource, events:[{eventId}],
  personGuid, mediaTypeId, isProfilePhoto). Constats en réel : l'upload `media/content`
  lié à un événement met déjà `isSource: true` (un upload non lié reste à false) ;
  `GET /tree/media/media?mediaGuid=…` renvoie le média complet (200) ; un mauvais nom de
  paramètre répond 403 « pas l'autorisation ». Implémenté : `Client::add_media` +
  `sync::mark_media_source` (titre lisible + isSource explicite).
- 31/12/2026 (soir, phases 3a→3d, règles de Michel) : **couche outils MCP au-dessus du
  connecteur** — l'application arbre-gpui expose `http://127.0.0.1:8765/mcp` (jeton
  Bearer, loopback). Outils Filae : `filae_sync_state`, `filae_linked_persons`,
  `filae_compare_person` (lecture distante d'une fiche, refus si synchro en cours ou
  session absente), et **jobs asynchrones** `filae_job_start` / `filae_job_status` /
  `filae_job_cancel` (un seul worker par site, progression live, anti-chevauchement
  dans les deux sens avec la vue). Opérations de job : `comparer_fiches`,
  `telecharger_documents` (paramètre `force`), `envoyer_evenement_document`
  (`personne_id` + `evenement_id` local + `fichier` ; réutilise
  `send_event_and_document` : porte vie privée, `filae_has_image`, cadence 10 s,
  research_log), `marquer_source` (`personne_id` + `media_guid` + `titre` +
  `evenement_id` local optionnel ; marque un média déjà présent comme source
  inSource via `sync::marquer_source` : porte vie privée, appartenance du média
  vérifiée, liaisons et description conservées, research_log ; forme de
  `GET /tree/media/media?mediaGuid=…` capturée en réel le 31/12/2026 :
  `tmp/sonde_media_filae.json` — `mediaId`, `mediaTypeId`, `personGuid`,
  `linkedPersonGuid`, `title`, `description`, `isSource`, `events[].eventId`). **Fenêtre de fraîcheur de 7 jours glissants** (règle de Michel) :
  horodatages `parametres` `filae.vue.<id>` / `filae.docs.<id>`, seules les exécutions
  réussies marquées, option « Forcer » (bouton vue Filae ou paramètre `force`).
  Écritures MCP conditionnées par les **droits d'agent** (onglet « Agents »,
  `<base>.droits-agents.json`, portées `mcp:*` et `scripts`). Détails :
  `arbre-gpui/README.md` et `recherche-genealogique/references/mcp.md`.
