# Schéma hybride v0.14.0

Cette version fusionne le modèle de preuve de **genesearch** avec les apports de la
proposition `personnes` / `unions` / `citations` / `suggestions_ia`. Elle est
**additive** : les tables et les identifiants de la v0.13.0 sont conservés.

## Principe directeur

Les tables historiques restent la référence pour les outils existants :

- `persons`, `events`, `relations`, `sources`, `evidence` ;
- `readings`, `claims`, `claim_readings` pour les lectures et contradictions ;
- `research_log`, `questions`, `tasks` pour la recherche ;
- `places`, `media` et les drapeaux `published`.

Les objets français ajoutés sont des **vues de compatibilité en lecture seule**.
Il n'y a donc pas deux copies à synchroniser entre `relations` et `unions`, ni
entre `readings` et `citations`.

`PRAGMA foreign_keys = ON` doit être exécuté **par chaque connexion** : SQLite ne
l'active pas globalement dans le fichier de schéma. Sans ce pragma, les FK et les
`ON DELETE CASCADE` ne sont pas appliqués. `init_db.py` et les migrations le font ;
une connexion SQL directe doit le faire également.

| Objet de la proposition | Implémentation hybride |
|---|---|
| `personnes` | vue sur `persons` + `events` + `event_date_bounds` |
| `unions` | vue sur `relations` + `union_details` ; l'ID d'union est l'ID de la relation de couple |
| `union_conjoints` | vue sur la relation de couple |
| `union_enfants` | vue agrégée ; `union_parent_links` conserve le détail de chaque lien |
| type de filiation | `parentage_details`, une ligne par relation parent/enfant |
| bornes de dates | `event_date_bounds` et colonnes `date_min` / `date_max` de `union_details` |
| `citations` | vue sur `readings` + `citation_details` + `media` |
| `liens_citations` | vue sur `reading_targets`, qui possède de vraies FK explicites |
| `suggestions_ia` | table avec cibles typées et FK explicites |
| `recherche_fts` | extension FTS5 facultative dans `scripts/schema_fts_v0140.sql` |

Les niveaux **A/B/C** de `evidence` et la qualité `primaire` / `secondaire` /
`derivee` / `douteuse` / `inconnue` de `citation_details` sont deux axes
différents : une source primaire non lue ne devient pas une preuve A.

## Où écrire

Les vues ne sont pas des tables de saisie.

```sql
-- Métadonnées d'une union dont la relation de couple existe déjà (ID 1).
INSERT INTO union_details(relation_id, type_union, date_texte, date_min, date_max, lieu)
VALUES (1, 'mariage', '1925', '1920-01-01', '1930-12-31', 'Lyon');

-- Type de filiation d'un lien parent/enfant existant (ID 2).
INSERT INTO parentage_details(relation_id, lien_type)
VALUES (2, 'biologique');

-- Bornes de recherche d'un événement, sans modifier sa date originale.
INSERT INTO event_date_bounds(event_id, date_min, date_max, bound_basis)
VALUES (1, '1900-01-01', '1900-12-31', 'manuel');

-- Une lecture reste immuable ; une correction utilise une nouvelle lecture
-- avec supersedes, comme en v0.9.0.
INSERT INTO readings(source_id, locator_type, locator_value, transcription, reader)
VALUES (1, 'scan', '17', 'Décédé le 4 mars 1980', 'Marie');

-- Qualité et média de cette lecture.
INSERT INTO citation_details(reading_id, qualite, media_id)
VALUES (1, 'primaire', 1);

-- Rattachement direct à une personne. target_key est contrôlé par un CHECK.
INSERT INTO reading_targets(reading_id, target_key, person_id, field_name)
VALUES (1, 'person:1', 1, 'deces');
```

Pour une union, les preuves historiques restent rattachées à `relations.id` ;
cela préserve `evidence.relation_id` et les claims existants. Une citation peut
aussi cibler explicitement une union avec `union_relation_id` et
`target_key = 'union:<id>'`. Les colonnes `date_texte` et `lieu` de la vue
`unions` viennent uniquement de `union_details` : un événement personnel de
mariage n'est jamais attribué automatiquement à un couple.

## Suggestions IA

`suggestions_ia` enregistre une proposition, sa justification, son modèle, son
niveau de confiance et son statut de revue. Pour une création, `cible_id` et les
FK de cible sont NULL. Pour une modification, une seule FK est renseignée et
`cible_type` / `cible_id` doivent correspondre à cette FK.

**Aucune suggestion n'est appliquée automatiquement.** `payload_json` doit être
validé par l'application, puis relu et accepté par un humain avant toute
écriture dans les tables de référence.

## Identifier le schéma d'une base

La table `schema_version` conserve l'historique des migrations :

```sql
SELECT version, applied_at
FROM schema_version
ORDER BY applied_at, version;
```

Une base courante contient notamment la version `0.14.0`. `PRAGMA user_version`
**n'est pas utilisé** comme numéro de schéma dans ce projet et peut rester à zéro.
Ne modifie jamais `schema_version` à la main pour faire accepter une migration.

Les tables historiques restent les tables d'écriture. Les objets français
`personnes`, `unions`, `union_conjoints`, `union_enfants`, `citations` et
`liens_citations` sont des vues en lecture seule, pas des tables de saisie.

## Migration depuis v0.8.x

Une base v0.8.x n'a pas de table `schema_version`. Il faut appliquer **dans l'ordre**
les six étapes suivantes, sans en sauter une :

```sh
python scripts/migrate_v084_to_v090.py copie.db
python scripts/migrate_v090_to_v0100.py copie.db
python scripts/migrate_v0100_to_v0110.py copie.db
python scripts/migrate_v0110_to_v0120.py copie.db
python scripts/migrate_v0120_to_v0130.py copie.db
python scripts/migrate_v0130_to_v0140.py copie.db
```

Procédure de sécurité :

1. obtenir l'accord de l'utilisateur et arrêter les agents écrivains ;
2. créer une sauvegarde SQLite de l'original et vérifier `integrity_check`,
   `foreign_key_check` et la stabilité de la source pendant la copie ;
3. créer une **copie de répétition** et exécuter toute la chaîne sur cette copie ;
4. comparer les tables historiques, les comptages, les versions, l'intégrité et les
   clés étrangères, puis seulement répéter la chaîne sur l'original avec une
   sauvegarde vérifiée avant chaque étape.

Les cinq premières migrations vérifient leur version source et refusent une base
plus récente, une version inconnue ou des objets cibles déjà présents. La sixième
refuse également les versions inconnues ; une relance simple sur une base v0.14.0
reste un no-op. Une relance n'est donc pas une méthode de réparation : en cas
d'interruption, comparer la sauvegarde et demander une revue avant de continuer.

Un `--essai` annule les écritures de **l'étape courante**. Enchaîner six `--essai`
sur le même fichier ne simule donc pas une migration complète : chaque essai repart
de l'état initial. La répétition sur une copie est nécessaire pour valider la chaîne.

### Limites de la conversion v0.8.x → v0.9.0

- La table `evidence` d'origine est conservée sans modification.
- Une preuve sans `source_id` est ignorée par la conversion.
- Une preuve sans `event_id` ni `relation_id` est ignorée : `claims.subject_id`
  exige une cible et l'ancienne table ne permet pas de deviner une personne.
- Si les deux cibles sont renseignées, la nouvelle claim retient l'événement ;
  les deux liens restent néanmoins dans `evidence`.
- Les identifiants des tables historiques sont conservés. Les nouveaux IDs de
  `readings` et `claims` sont créés par SQLite ; aucun homonyme n'est fusionné.

Il faut donc comparer les comptages et les empreintes des tables historiques et
rapporter le nombre de preuves non converties, sans prétendre que toute la table
`evidence` a été reproduite dans le nouveau modèle.

## Migration depuis v0.13.0

Depuis le dossier `recherche-genealogique` :

```sh
# Simulation : aucune écriture, aucune sauvegarde créée.
python scripts/migrate_v0130_to_v0140.py arbre.db --essai

# Migration réelle : verrou d'écriture, copie SQLite horodatée, puis transaction.
python scripts/migrate_v0130_to_v0140.py arbre.db

# Variante sans index plein texte.
python scripts/migrate_v0130_to_v0140.py arbre.db --sans-fts

# Installation ou réparation FTS sur une base déjà en v0.14.0.
# L'essai ne crée pas de sauvegarde ; l'écriture réelle en crée une.
python scripts/migrate_v0130_to_v0140.py arbre.db --fts-only --essai
python scripts/migrate_v0130_to_v0140.py arbre.db --fts-only

# Commande équivalente via le point d'entrée unique.
python scripts/genealogie.py migrer6 arbre.db --essai
```

La migration :

1. exige la version `0.13.0` et les colonnes de cette version ;
2. refuse les conflits de noms, par exemple une table `unions` là où le schéma
   hybride attend une vue ;
3. verrouille les autres écrivains et crée une sauvegarde avant l'écriture réelle ;
4. conserve les IDs, les preuves, les journaux et les lectures existants ;
5. initialise le type des unions à `mariage` / `autre` selon la relation, et la
   filiation ou la citation à `inconnu` lorsque nécessaire ;
6. dérive seulement des bornes sûres (dates ISO exactes et intervalles
   explicites) ; `before:` et `after:` excluent le jour, le mois ou l'année de
   référence, et une date `about:` n'est pas transformée en intervalle arbitraire ;
7. reconstruit FTS5 si le module est disponible, sans rendre le noyau dépendant
   de FTS5.

Une relance simple sur une base v0.14.0 est un no-op, même si FTS est absent.
`--fts-only` exige au contraire une base v0.14.0 avec les objets hybrides attendus,
puis recrée les déclencheurs et reconstruit l'index avec les mêmes verrou,
sauvegarde et mode `--essai`. Il ne rejoue pas le backfill des tables d'extension.
Les options `--sans-fts` et `--fts-only` sont incompatibles.

Une base plus ancienne doit d'abord recevoir les migrations précédentes selon la
section « Migration depuis v0.8.x ». Le script ne devine pas une version absente et
ne migre pas silencieusement une base inconnue.

## Limites assumées

- `union_enfants` agrège les liens par union et enfant ; pour des sexes inconnus,
  des parents multiples ou des types contradictoires, utiliser
  `union_parent_links` qui conserve chaque ligne.
- Les vues ne gèrent pas les insertions. Les outils actuels continuent d'écrire
  dans les tables historiques ; les nouveaux outils doivent écrire dans les
  tables d'extension documentées ci-dessus.
- FTS5 dépend de la compilation de SQLite. Sans lui, toutes les tables et vues
  restent utilisables, seule la recherche plein texte est absente. Sur une base
  v0.14.0 ultérieure, `--fts-only` permet de l'installer ou de le réparer sans
  refaire la migration du noyau.
- La validation du JSON et l'application des suggestions restent des contrôles
  applicatifs et humains, pas des déclencheurs SQL.

## Vérification

```sh
python scripts/test_hybrid_v0140.py
```

La suite couvre les vues, les contraintes d'intégrité, les bornes exclusives et
leurs limites ISO, le rollback `--essai`, la sauvegarde, la conservation des
données, l'idempotence, la réparation `--fts-only` et les déclencheurs FTS5 avec
clés étrangères activées.
