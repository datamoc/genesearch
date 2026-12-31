# Scripts Python du projet

Scripts utilisables **application arbre-gpui fermée** — le skill
`recherche-genealogique` est le point d'entrée principal. Depuis la phase 0
(31/12/2026), les scripts qui touchent à la base ou à Filae appliquent les
**mêmes règles que le connecteur Rust** via le socle `outils_communs.py`.

## Socle : `outils_communs.py`

| Outil | Règle appliquée (miroir du connecteur Rust) |
|---|---|
| `ouvrir_lecture(base)` | Ouverture SQLite en lecture seule (`mode=ro`). |
| `verrou_ecriture(base)` | **Un seul writer** : verrou inter-processus (`<base>.verrou`), `RuntimeError` si déjà pris. |
| `sauvegarder(base, motif)` | **Sauvegarde horodatée avant toute écriture** dans `tmp/` (`<stem>_<AAAAMMJJ_HHMMSS>_avant-<motif>.db`), intégrité vérifiée. |
| `journaliser(conn, ...)` | Une ligne **research_log** par opération (dans la transaction appelante). |
| `annoncer_journal(agent, ...)` | Ligne dans **`travail/filae_journal.md`** — annonce AVANT d'agir (coordination multi-agents). |
| `peut_etre_echangee(conn, person_id)` | **Porte vie privée** (règle de Michel du 31/12/2026) : née **après 1900** → écartée sauf décès en base avec **preuve A** (acte lu) ; née en 1900 ou avant → écartée si peut-être vivante (fenêtre 111 ans) ou note privée ; sans aucune date → écartée. Miroir de `may_be_sent`. |
| `CadenceDocument` | **1 document toutes les 10 s** (téléchargement ou envoi) — règle du 31/12/2026. |
| `media_connu` / `page_connue` / `acte_connu` / `contenu_connu` / `enregistrer_identite` | **Unicité des images** : paramètres `filae.media./page./acte.<guid>` + sha256 des `media`. |
| `extraire_annee` | Extraction d'année (miroir de `extract_year`). |

Tests : `python scripts/test_outils_communs.py` (10 tests, base jetable).

## Règles pour tout script qui écrit ou échange avec Filae

1. **Accord explicite de Michel avant toute écriture** — depuis la phase 2b
   (31/12/2026), matérialisé par un **droit permanent par agent** : le script
   appelle `exiger_droit_ecriture(base, agent)` (échec rapide **avant** le
   verrou) ; le droit (portée « scripts ») s'accorde et se révoque dans
   l'onglet « Agents » d'arbre-gpui. Pattern `essai` / `appliquer BASE.db`
   (le mode `essai` travaille sur une copie, sans droit requis).
2. Verrou `verrou_ecriture` pendant toute l'écriture.
3. `sauvegarder` avant d'écrire ; `journaliser` dans la même transaction ;
   `annoncer_journal` avant et après.
4. Porte vie privée `peut_etre_echangee` avant tout lien, lecture Filae,
   téléchargement ou envoi concernant une personne.
5. Cadence `CadenceDocument` (10 s) pour tout transfert de document.
6. Unicité : ne jamais retélécharger ni renvoyer une image déjà connue.
7. Jamais de mot de passe dans les scripts ; session Filae = session Chrome
   de l'utilisateur (`filae_api.py` via CDP, jeton lu dans le localStorage de
   l'onglet, jamais écrit sur disque). Jamais de contournement d'Anubis,
   captcha ou paywall.

## Inventaire

### Socle et clients

| Script | Rôle |
|---|---|
| `outils_communs.py` | Socle commun (ci-dessus) — phase 0. |
| `test_outils_communs.py` | Tests du socle. |
| `hash_utils.py` | SHA-256 de fichier (streamé). |
| `droits_agents.py` | Droits d'écriture permanents par agent (phase 2b) — fichier `<stem>.droits-agents.json` à côté de la base, format partagé avec le connecteur Rust ; remplace le hash SHA-256 à chaque écriture. Tests : `python scripts/test_droits_agents.py` (24 tests). |
| `test_droits_agents.py` | Tests du module de droits. |
| `chrome_cdp.py` | Aide CDP limitée à une page Chrome visible (lecture/évaluation). |
| `filae_api.py` | Client API Filae via la session Chrome déjà connectée (lecture seule). |

### Scripts qui écrivent dans la base (alignés sur le socle)

| Script | Rôle |
|---|---|
| `rattrapage_media_filae.py` | Crée les lignes `media` (sha256), liens `media_people` (porte vie privée appliquée) et identités `filae.acte./page.` pour les images Filae importées manuellement. Pattern `essai` / `appliquer`. |
| `rewrite_local_file_migration.py` | Migration du 25/12/2026 : réécrit `sources.local_file`. Pattern `essai` / `appliquer`. |

### Copie et audit

| Script | Rôle |
|---|---|
| `copier_base_audit.py` | Copie de cohérence (backup SQLite vérifié + empreintes) pour les contrôles longs — lecture seule sur la source. |

### Inspections en lecture seule (extraits, synthèses, vérifications)

`analyse_dates_b_v14.py`, `classer_scripts_perso.py`,
`compare_annesso_exports.py` (base synthétique de test, jamais arbre.db),
`comparer_revue_c_only.py`, `comparer_skill_versions.py`,
`extraire_article_html.py`, `extraire_preuves.py`,
`extraire_preuves_recentes.py`, `extraire_preuves_relations.py`,
`extraire_zip_ad12.py`, `inspecter_cache_registre.py`,
`inspecter_marqueurs_preuves_A.py`, `inspecter_preuves_A_reserves.py`,
`inspecter_preuves_a_transcription.py`,
`inspecter_preuves_a_transcription_post.py`,
`inspecter_schema_evidence.py`, `inspecter_structure_controle.py`,
`inspecter_unions_evenements.py`, `inspecter_usage_sources.py`,
`inspecter_zip_ad12.py`, `inventaire_local_file.py`,
`inventaire_marqueurs.py`, `lire_journal.py`, `rechercher_journal.py`,
`rechercher_registres_locaux.py`, `resumer_rapport_controle.py`,
`synthese_a_sans_transcription.py`, `synthese_comparaison_controle.py`,
`verifier_correction_notes.py`, `verifier_correction_oldest_A.py`,
`verifier_formats_dates_A.py`, `verifier_relations_c.py`.

### Utilitaires

| Script | Rôle |
|---|---|
| `generer_logo_arbre.py` | Génère le logo vectoriel de l'application. |

## Sondes one-shot

Les sondes jetables vivent dans `tmp/` (gitignoré) : `probe_*.py`,
`dump_tree_persons.py`, `prematch.py`, etc. Elles ne sont pas documentées ici ;
_celles qui touchent Filae doivent respecter les règles ci-dessus_
(lecture seule, porte vie privée, cadence).
