# Catalogue des documents — manuel pour les agents

## Rôle et limites

`travail/documents.db` est le catalogue local des documents en ligne : registres,
cahiers, vues, copies images, textes lus et statut de lecture. Le dossier `travail/`
est ignoré par Git ; la base et les images restent locales et confidentielles.

**Le catalogue ne remplace pas `arbre.db`.** Les preuves A/B/C, les sources, les
lectures et les affirmations restent dans `arbre.db`. Le champ facultatif
`vues.source_id` peut uniquement renvoyer à une source de cette base ; il ne
contient pas lui-même la preuve et ne porte pas de certitude A/B/C.

La recherche plain texte porte sur les titres, les cotes et les textes déjà
enregistrés dans `vues.texte`. **Elle ne lance aucun OCR et ne refait aucune
lecture d'image.** Un indice `ocr`, `index` ou `resume` reste une piste : la
relecture de l'acte original est toujours nécessaire pour une preuve A.

## Deux voies d'accès, sans dépendance obligatoire à arbre-gpui

### Avec arbre-gpui : connecteur MCP

Quand l'application est ouverte, le serveur MCP expose :

- `chercher_documents` : recherche plain texte dans les titres et textes stockés,
  avec extraits bornés et pagination ;
- `documents_a_lire` : documents `a_lire` ou `partiel`, filtres `depot`, `serie`
  et `annee`, pagination ;
- `enregistrer_document` : métadonnées ou page lue, y compris une page consultée
  sans résultat. Cette écriture exige le droit d'agent, un verrou, une copie
  horaire et un journal local `journal_documents` dans `documents.db` ;
- `importer_documents` : la même chose par lot de 1 à 200 lignes, tout ou rien ;
- `document_details` : fiche complète, archive locale et textes intégraux ;
- `documents_etat` et `documents_journal` : totaux, et qui a écrit quoi.

Le chemin par défaut est `<dossier de arbre.db>/travail/documents.db`. La variable
`ARBRE_DOCUMENTS_DB` peut le remplacer. Les deux bases restent séparées : aucune
transaction ne traverse `arbre.db` et `documents.db`.

### Sans arbre-gpui : script autonome du skill

Le script `scripts/catalogue_documents.py` du package du skill utilise uniquement
la bibliothèque standard Python. Il ne demande ni l'application, ni ses droits
MCP. Choisis la base avec `--base`, ou avec `ARBRE_DOCUMENTS_DB` (ou
`DOCUMENTS_DB`) ; sans indication, il cherche `travail/documents.db` depuis le
dossier courant.

Depuis la racine du skill installé :

```sh
python scripts/catalogue_documents.py --base /chemin/travail/documents.db etat
python scripts/catalogue_documents.py --base /chemin/travail/documents.db chercher NOM
python scripts/catalogue_documents.py --base /chemin/travail/documents.db a-lire --depot AD12 --annee 1703
python scripts/catalogue_documents.py --base /chemin/travail/documents.db --accepter-ecriture --agent NOM importer FICHIER.jsonl
```

Le point d'entrée commun est aussi disponible :

```sh
python scripts/genealogie.py documents --base /chemin/travail/documents.db etat
```

Dans le dépôt genesearch, le même script se lance avec
`python recherche-genealogique/scripts/catalogue_documents.py …`. L'ancien
`scripts/catalogue_documents.py` à la racine du dépôt reste un point d'entrée
historique ; le script du skill est la référence pour les installations sans dépôt genesearch.

Les lectures `etat`, `chercher` et `a-lire` ouvrent SQLite en `mode=ro` : elles ne
créent ni schéma ni fichier. Seul `importer` écrit, sur une commande explicite.
L'option `--json`, placée avant la commande du script direct, fournit une sortie
machine lisible par un agent.

**Écritures du script :** dans le dépôt, le socle Python et le droit `scripts` de
l'agent sont exigés. Hors dépôt, `--accepter-ecriture` et `--agent NOM` sont
requis. L'import prend un verrou inter-processus, fait une copie SQLite avant
l'écriture et inscrit chaque ligne dans `journal_documents` dans la même
transaction. Cette confirmation autonome ne dispense pas de coordonner les agents
ni de préserver une sauvegarde ; pour les écritures MCP, les garde-fous de
l'application s'appliquent.

## Source narrative locale

`travail/2027-01-01_inventaire_documents_en_ligne.md` est la vue d'ensemble
initiale des dépôts et des pistes. C'est un Markdown narratif, pas un fichier
JSONL : il ne peut pas être importé tel quel. Il peut servir à établir des lignes
JSONL après vérification manuelle des champs. Ce fichier est ignoré par Git et
contient des données familiales ; ne le versionne pas et ne le publie pas.

## Commandes du script

- `etat` donne les totaux par dépôt, série et statut.
- `chercher MOT [MOT...]` recherche dans les titres, cotes et textes de vues
  déjà stockés, sans accents ni majuscules et sans OCR.
- `a-lire` liste les documents `a_lire` ou `partiel`, avec filtres facultatifs
  `--depot`, `--serie` et `--annee`.
- `importer FICHIER.jsonl` fait un upsert des documents et des vues, sans doublon,
  avec verrou, copie et journal `journal_documents`.

Vérifie d'abord que la base est bien `documents.db`. Ne la déplace pas et ne la
modifie jamais avec du SQL improvisé. Le mode import peut créer le schéma s'il est
absent ; ne l'utilise pas sur une base inconnue.

## Avant d'ouvrir un document

1. Recherche un nom, une cote ou un mot dans `chercher` ou `chercher_documents`.
2. Vérifie le statut, l'URL, le numéro de vue et la copie locale éventuelle.
3. Lis l'image originale, avec zoom si nécessaire ; ne te contente pas d'un index,
   d'un résumé ou d'un résultat OCR pour conclure.
4. Note les recherches infructueuses : « absent du catalogue » ne signifie pas
   « absent des archives ».

## Après une lecture, même sans résultat

Avec le script, importe une ligne JSONL par document ou par vue. Une vue sans
`texte` consigne une page consultée sans résultat ; conserve `lecteur` et, si
nécessaire, une note dans le document. Avec le MCP, utilise
`resultat=aucun_resultat` pour la même intention. Ne déduis jamais un statut global
ou une preuve A/B/C de cette seule mention.

Exemple de document (valeurs fictives) :

```json
{"cle":"EXEMPLE","depot":"AD…","serie":"…","titre":"…","cote":"…","debut":"…","fin":"…","url":"…","nb_vues":10,"statut":"a_lire"}
```

Exemple de vue (valeurs fictives) :

```json
{"cle":"EXEMPLE","vue":1,"fichier":"travail/documents/EXEMPLE/001.jpg","texte":"…","nature":"transcription","lecteur":"agent","source_id":123}
```

Champs principaux :

- `cle` : identifiant stable du document ; `vue` : numéro dans ce document.
- `statut` : `a_lire`, `partiel`, `lu` ou `inaccessible`.
- `nature` : `transcription`, `index`, `resume` ou `ocr`.
- `fichier` : chemin d'un fichier local existant, absolu — y compris sur un
  autre disque — ou relatif à la racine du catalogue. Le
  script calcule alors son SHA-256, **sans le limiter à `travail/`**. Les
  chemins de lecteur relatifs (`C:image.jpg`) sont refusés : utiliser `C:/...`.
  Les chemins réseau (`\\serveur\partage`) aussi : passer par une lettre de lecteur.
- Image **dans une archive** : `fichier` = `F:/registre.zip!/image_0082.jpg`.
  Un zip est ouvert pour vérifier l'image et calculer son empreinte ; pour 7z,
  rar et tar, le nom est noté sans être vérifié. Inutile d'extraire.
- Images **sans numéro** (photos, livret) : `vue` = leur rang dans l'archive, le
  nom reste dans `fichier` et la recherche le trouve.
- `archive` (ligne d'un document, sans `vue`) : archive locale qui contient tout
  le document, même si aucune page n'est lue. Elle va dans `document_acces`
  (`type='archive'`). Après un déplacement, réenregistrer la même archive met
  son chemin à jour.
- `url` et `url_image` : ressource en ligne. L'import ne la télécharge pas et ne
  lance aucun OCR ; un `sha256` fourni séparément reste accepté sans fichier
  local.
- `source_id` : facultatif, lien vers `arbre.db.sources`.

Un champ présent dans un import remplace la valeur existante ; un champ absent
ne l'efface pas. Les écritures MCP refusent de transformer une transcription
existante en résultat négatif.

## Fournisseurs, accès et formats

**Version catalogue 0.1.0.** Les tables `fournisseurs` et `document_acces` sont
présentes dans la base migrée. Le script et le MCP écrivent `document_acces`
pour les archives locales (`archive`) ; `fournisseurs` et les autres types
d'accès ne sont pas encore pris en charge. Les colonnes `documents.fournisseur_cle` et
`vues.format_fichier` ne sont pas ajoutées.

```sql
CREATE TABLE fournisseurs (
  cle  TEXT PRIMARY KEY,
  nom  TEXT NOT NULL,
  type TEXT NOT NULL,
  url  TEXT,
  note TEXT
);

CREATE TABLE document_acces (
  cle          TEXT PRIMARY KEY,
  cle_document TEXT NOT NULL REFERENCES documents(cle),
  type         TEXT NOT NULL,
  url          TEXT,
  fichier      TEXT,
  note         TEXT
);

-- Ajouts ultérieurs, uniquement après migration validée :
-- documents.fournisseur_cle TEXT REFERENCES fournisseurs(cle)
-- vues.format_fichier TEXT
```

- `fournisseurs` regroupe les archives, plateformes et institutions qui
  fournissent les documents. Ne stocke pas de coordonnées personnelles de
  personnes vivantes.
- `document_acces.type` peut valoir `archive`, `url`, `iiif`, `local` ou
  `utilisateur`.
  Ne stocke jamais de mot de passe, cookie ou session : l'accès par l'utilisateur
  passe par sa propre session.
- `vues.format_fichier` décrit le fichier (`jpg`, `png`, `pdf`, `txt`…), et non
  la nature du texte (`transcription`, `index`, `resume`, `ocr`).
- `documents.depot` est conservé pour compatibilité. `vues.source_id` reste le
  lien vers les preuves de `arbre.db` ; aucun fournisseur ne crée lui-même une
  preuve A/B/C.
- Hormis `archive`, le script `catalogue_documents.py` ne prend pas encore en
  charge ces tables et champs. Ne pas ajouter ces champs aux JSONL avant sa mise à jour,
  ses tests et une migration avec sauvegarde sur copie.

## Preuves et confidentialité

- `index`, `ocr` et `resume` sont des pistes, jamais une preuve A. Une preuve A
  exige la lecture de l'acte ou du document original.
- Conserve les contradictions et les versions ; ne réécris pas l'historique pour
  faire disparaître un doute.
- N'ajoute pas de personnes vivantes, de pièces d'identité ou de documents
  sensibles au catalogue. Masque les données des vivants dans tout document
  partagé et ne publie rien sans accord explicite.

## Travail parallèle

Lis `references/travail-parallele.md` avant toute écriture partagée. Le catalogue
est séparé d'`arbre.db`, mais plusieurs agents peuvent le modifier : utilise le
script officiel ou le connecteur MCP, coordonne les écritures et ne touche pas à
une base pendant une fusion. Les copies, images et transcriptions restent locales.
