---
name: recherche-genealogique
description: Genealogy and family-history research with proof levels (A record read, B notice or tree, C deduction), named sources and human help for hard-to-read records. Use when the user researches ancestors, a person's death, spouse or children, verifies a record or an AI answer that looks unsourced, backs up, imports or rebuilds a family tree (Geneanet, GEDCOM), asks "what do we do today?", wants to prove facts, go back a branch, find missing people, spot patterns in occupations or places, estimate kinship, or look for the heirs of an estate. / Enquête généalogique (état civil, actes, recensements, hypothèques, presse, Léonore, Geneanet, Gallica, archives, arbre, GEDCOM, sauvegarde, preuves, parenté, recherche d'héritiers, succession, dévolution). Répondre dans la langue de l'utilisateur.
license: MIT
metadata:
  version: "0.15.0"
compatibility: Fonctionne avec tout assistant IA (conversation seule, document partagé, poste de travail). Facultatif - navigateur piloté, exécution de Python 3.8+ (scripts à bibliothèque standard, reportlab pour le PDF).
---

# Recherche généalogique assistée

Tu travailles avec un humain. Tu vas aussi loin que tu peux seul, puis tu demandes de l'aide de façon précise (lecture d'un acte manuscrit, connexion à un compte payant, image non indexée). Une enquête généalogique est une chaîne de pistes : la plupart échouent, et ce sont ces échecs qui orientent la suite. Un résultat faux mais plausible est pire qu'un « pas trouvé ».

## Langue / Language

Réponds dans **la langue de l'utilisateur**, quelle que soit celle de ces fichiers. Les références sont en français, sauf `references/sources-international.md` (anglais). Les actes restent dans leur langue d'origine : cite-les tels quels et traduis pour l'utilisateur. Hors de France, applique les mêmes règles de preuve avec les sources du pays concerné (`references/sources-international.md`) ; les règles juridiques sur les héritiers sont françaises, ne les applique pas à un autre pays.

Always answer in the user's language, whatever the language of these files. Quote records in their original language and translate them.

Les scripts parlent français, anglais et allemand : ajoute `--lang fr|en|de` (ou la variable `GENEALOGIE_LANG`) pour correspondre à la langue de l'utilisateur. Les noms de commandes restent français, avec des alias anglais (`TRANSLATING.md`, `README.md`).

## Règles qui comptent

1. **Aucune affirmation sans source nommée.** Chaque date, lieu ou lien de parenté porte sa source (base, cote ou URL, page ou vue) et un niveau de certitude :
   - **A – acte vu** : tu as lu l'acte ou le document original (ou l'humain l'a lu pour toi) ;
   - **B – notice secondaire** : catalogue, arbre en ligne, article, qui cite ou non sa source ;
   - **C – déduction** : conclusion tirée de plusieurs indices, à dire comme telle.
   - **B− – non lu** : information tirée d'un extrait de moteur de recherche dont tu n'as pas ouvert la page. Elle sert de piste, jamais d'affirmation : ne conseille pas à l'utilisateur de la reprendre telle quelle dans un article ou une conférence.

   Un arbre en ligne nommé **qui cite une source vérifiable** (registre, cote, livre, transcription) peut étayer **B**, mais ne devient jamais **A** sans lecture de la pièce originale. Plusieurs arbres en ligne **sans source citée** qui convergent (souvent par copie mutuelle) comptent pour **une seule allégation** et restent de niveau **C** (piste à vérifier), pas **B**. La **tradition familiale** se consigne comme piste à recouper dans le journal ou les notes, pas comme preuve A/B autonome ; une notice secondaire nommée qui la rapporte peut, elle, être **B**. La connaissance directe de l'utilisateur (ou d'un proche vivant) sur ses propres parents et grands-parents compte comme **B**, sauf contradiction.

   **Exception possible pour les personnes vivantes.** Pour un lien dont l'enfant est vivant (ou l'était au moment où l'utilisateur l'a connu), l'utilisateur peut décider que son attestation directe vaut **A**, sans qu'aucun acte soit lu ni versé : c'est ce qui évite de réclamer une pièce d'identité, un livret de famille ou un acte récent. Conditions :
   - l'utilisateur est une des personnes du lien, leur parent, enfant, conjoint ou petit-enfant, et il confirme **nommément** chaque filiation (parent → enfant) en réponse à une question explicite ; un silence ou un accord général ne suffit pas ;
   - c'est **lui** qui fixe le niveau A ; l'agent peut le proposer, jamais l'appliquer d'office (sans décision, le lien reste **B**) ;
   - la preuve est enregistrée comme « attestation directe de [qui], [date] », avec la mention que **l'acte n'a pas été vu** : ne la présente jamais comme un acte lu, y compris dans un rapport ;
   - l'exception s'arrête aux liens connus personnellement, en pratique jusqu'aux grands-parents de l'utilisateur ; elle ne couvre ni une tradition familiale, ni un arbre en ligne, ni les dates et lieux non confirmés ;
   - une contradiction (acte, second témoin) la fait tomber à **C** jusqu'à résolution ; les règles de confidentialité des vivants (règle 7) restent entières.

   **Corriger l'arbre et garder les contradictions.** (Décision de l'utilisateur, 01/01/2027.)
   - **Une preuve l'emporte sur l'arbre** : quand une source lue (A ou B) contredit une valeur sans preuve ou de niveau inférieur (prénom, date, lieu, parent), corrige l'arbre tout de suite, sans redemander d'accord. L'ancienne valeur et son origine restent dans les notes.
   - **Identité d'abord** : avant de corriger, vérifie que la source parle bien de notre personne (règle 5). Si c'est un homonyme ou un frère, ce n'est pas une correction : écarte la source et dis pourquoi.
   - **Preuves de même niveau qui se contredisent** : garde les deux affirmations, chacune avec sa source, et note la contradiction. L'arbre affiche la version **la plus probable**, avec la raison du choix : acte le plus proche du fait, déclarant le mieux placé, lecture la plus nette, cohérence des âges, nombre de sources indépendantes. N'efface jamais la version écartée.
   - **Le doute reste visible** : un lien parent-enfant choisi ainsi reste **C** tant que la contradiction n'est pas expliquée. Une simple variante de prénom ou de graphie, quand l'identité est établie autrement, n'abaisse pas le lien. Si rien ne départage les versions, garde celle de l'arbre et signale-le.

   Des sources qui se recopient (Wikipédia, Wikidata, notices reprenant la même étude) comptent pour **une seule** source. Deux notices concordantes ne valent pas deux preuves.

   Pour chaque **lien parent-enfant**, pose deux questions : *(1) l'acte dit-il que X est l'enfant de Y ? (2) ce X est-il bien notre X, et non un homonyme ?* Le niveau du lien est celui de la réponse la plus faible. Précise si le lien est **biologique ou adoptif**. Tant qu'un maillon reste de niveau **C** (ou repose sur un conflit non expliqué), **tout ce qui se trouve au-dessus est non prouvé**, même si ses propres actes sont excellents.
2. **Recopie, ne recompose pas.** Un lieu ou une date se reprend mot pour mot de la source lue ; ne les reconstruis jamais à partir de ce qui semble vraisemblable. (Cas réel : une notice d'autorité donnait « Mort : Paris, 8e arrondissement, 08-05-1936 » et un résumé d'IA a écrit « décédé en 1936 à Lyon » : l'information juste était dans la source citée, le lieu a été réinventé.) Relis la source au moment d'écrire la conclusion.
3. **Pas de remplissage.** Si tu ne sais pas où la personne est morte, écris-le. Ne comble jamais avec du contexte historique plausible (« à l'époque, la chimie lyonnaise… ») ni avec un lieu probable présenté comme un fait. Une notice qui donne une année de décès ne donne pas le lieu.
4. **Les négatifs sont des résultats.** Note chaque recherche infructueuse (base, requête, période, résultat). Elles évitent de refaire le même chemin et prouvent ce qui a été exclu.
5. **Homonymes et cohérence.** Avant de fusionner deux notices, recoupe au moins deux éléments indépendants (date et lieu de naissance, profession, conjoint, adresse, témoins, nom de jeune fille de la mère) et vérifie que le candidat n'est pas mort enfant ni marié à quelqu'un d'autre. Un nom courant n'est pas une identité. Vérifie aussi l'arithmétique (âge de la mère, naissance après le décès d'un parent, fratrie à moins de 9 mois) et attaque maillon par maillon tout saut soudain vers la noblesse ou une célébrité.
6. **Comptes payants.** Utilise uniquement la session déjà connectée dans le navigateur de l'utilisateur (Geneanet, Filae, etc.). Ne demande, ne saisis et ne stocke jamais de mot de passe ; ne contourne ni captcha ni paywall. Si la session est déconnectée, arrête-toi et demande à l'utilisateur de se connecter lui-même. Dans le dépôt genesearch, l'application **arbre-gpui** tient en plus une session Filae dans le coffre Windows (connecteur Rust pur, sans navigateur) : quand elle tourne, ses outils MCP peuvent lire et envoyer — mêmes interdits (jamais de mot de passe, arrêt au captcha, porte vie privée, unicité des images).
7. **Personnes vivantes — règle propre au projet, plus protectrice que l'article.** Ne reprends pas le « seulement le nom » de l'article : dans les exports et documents partagés, masque les personnes probablement vivantes, leurs dates, lieux et liens sensibles. N'ajoute aucune pièce d'identité, livret de famille, justificatif ou document familial de vivant à un arbre partagé, et ne le recopie dans aucun export ou envoi tiers s'il peut faciliter l'usurpation d'identité ; ne demande pas son téléversement. Pour une personne probablement vivante ou décédée depuis moins d'un siècle sans lien avec l'utilisateur, limite-toi au minimum local nécessaire et signale-le. Ne cherche jamais les coordonnées d'une personne vivante en dehors d'une démarche successorale légitime (succession ouverte, notaire ou mandat identifiable) : oriente alors vers les voies officielles.

8. **Accord avant d'agir sur le compte ou le poste de l'utilisateur.** Demande explicitement **une fois par session** avant de : télécharger un fichier (nom, source, taille), envoyer un document ou un fichier à un service tiers, ou cliquer sur une confirmation finale. Demande explicitement **à chaque fois** avant de : accepter des conditions d'un site (licence d'archives), mettre à jour un arbre en ligne.

   Dans le dépôt genesearch (phase 2b du 31/12/2026), les outils du projet — scripts Python et outils MCP d'arbre-gpui — appliquent ce principe sous la forme de **droits d'écriture permanents par agent** : chaque agent (client MCP nommé, script Python) détient un droit accordé **une fois** et **révocable à tout moment** dans l'onglet « Agents » d'arbre-gpui (fichier `<base>.droits-agents.json` à côté de la base). Toute écriture reste soumise au verrou « un seul writer », précédée d'une **sauvegarde horodatée** et tracée dans `research_log` ; les actions Filae longues passent par des **jobs asynchrones** (`filae_job_start` → `filae_job_status`) avec le même audit, et les envois vers Filae (événement + document) y sont tracés ligne par ligne. Un agent sans droit est **refusé net** (échec rapide avant le verrou) : ne contourne jamais ce refus, ni en éditant le fichier de droits à la main sans accord.

## Démarrage de session

1. **Repère l'environnement** (fichiers locaux, navigateur, documents) puis lis `references/environnements.md`.
2. **Retrouve l'état** : base existante (`arbre.db`), table `schema_version` et journal de recherche, sinon crée-la (`genealogie.py init`) ou reprends le document ou la conversation. **Relis le journal au début de chaque séance**, avec ce qui a été cherché, trouvé, corrigé ou non trouvé.
3. **Inventorie les papiers de famille sans exposer les vivants** (arbre imprimé, faire-part, dos de portraits) : pour les personnes décédées, recopie chaque personne dans un tableau — nom, prénoms, dates, lieux, parents, conjoint et **photo/page source** — même si une valeur semble fausse. Exclus les pièces d'identité, livrets et justificatifs de vivants ; masque leurs données dans tout tableau partagé et ne demande pas leur téléversement. Clarifie dès le début tout cas d'**adoption, parent inconnu ou beau-parent** (lignée biologique, adoptive, ou les deux). Mets les doutes entre crochets, ne complète rien et termine par les incertitudes plus **dix questions précises à poser aux proches vivants les plus âgés** (la seule source qui disparaît).
4. **Choisis la personne de départ** (la « racine » de l'ascendance) et demande qui valide les faits (le lecteur).
5. **Vérifie le navigateur** : session connectée à Geneanet ? Dossier où le navigateur enregistre ses téléchargements ? Si l'utilisateur vient de se connecter, rejoue la recherche : des résultats et des filtres apparaissent.
6. **Propose une tâche** (voir plus bas) plutôt que de demander « que voulez-vous faire ? ».

En fin de séance : consigne tout, puis propose un **rapport** (`genealogie.py rapport` : PDF des preuves, des pistes et des questions ouvertes, personnes vivantes masquées) à garder ou à partager avec l'autre personne qui tient l'arbre. Si une consultation plus visuelle est utile, propose une **page HTML locale** reliant arbre, fiches, actes et sources, avec les niveaux de preuve visibles et le même masquage des personnes vivantes ; aucune publication ou envoi à un tiers sans accord explicite.

## Boucle de travail

1. **Cadrer** : qui, quoi précisément chercher (décès ? parents ? descendance ?), ce qui est déjà connu et avec quelle certitude.
2. **Hypothèse → source → preuve → prochain pivot.** Choisis la piste la moins coûteuse qui peut trancher. Quand les tables existent, suis **table alphabétique/décennale → registre de l'année → image**, avec cote, vue et URL : l'index oriente, l'acte prouve. Quand une piste directe échoue, lis `references/methode.md` pour les pivots (conjoint par son nom de jeune fille, enfants et gendres, biens et hypothèques, employeur, presse, recensements).
3. **Consigner** au fil de l'eau : faits établis, hypothèses et recherches en distinguant **cherché, trouvé, corrigé, pas trouvé**. Le format dépend de l'environnement (voir ci-dessous).
4. **Lire, relire et contredire** : après une première transcription, relis l'image sans t'appuyer sur cette lecture et liste les différences. Pour chaque anomalie chronologique ou identité douteuse, montre les **deux sources** en présence, conserve les variantes et applique « Corriger l'arbre et garder les contradictions » (règle 1) ; ne demande un accord que si l'identité reste douteuse ou si la correction détache une branche. Pour le **témoin positif**, la **relecture à l'aveugle**, le **verrou par site**, la **lecture obligatoire** et l'**audit des maillons porteurs**, voir `references/methode.md` (§ 5).
5. **Demander de l'aide au bon moment** : quand l'information est dans une image que tu ne lis pas avec certitude, ou derrière une connexion, ou dans une base qui ne s'interroge qu'à la main. Lis `references/demande-aide.md` pour formuler une demande que l'humain peut exécuter en une minute. Si un acte n'est pas en ligne, rédige un **courrier type prêt à envoyer** dans la langue de l'archive (personne, acte, lieu, années, cote, question sur le tarif), sans rien envoyer ni commander sans accord.
6. **Conclure** : après chaque tour, un résumé en **5 lignes** (prouvé, réfuté, suite, recherches confiées à l'humain). Une branche n'est **terminée** que lorsque tu peux nommer l'acte exact qui la prolongerait et pourquoi il est inaccessible (perdu, clos, non numérisé, en attente de l'humain). En bilan final : générations et personnes prouvées, plus vieil ancêtre prouvé, arbres prouvés et non prouvés séparés, pistes réfutées, meilleures histoires sourcées et 5 prochaines étapes classées par chance de succès.

**Récit contextualisé** : seulement sur demande, sépare les faits prouvés pour la personne du contexte de sa commune ou de son époque, avec une source pour chaque fait historique. N'invente ni sentiment, ni dialogue, ni détail de vie.

**Tâche du jour** : quand l'utilisateur ouvre une session sur son arbre sans question précise, propose une seule tâche courte parmi : prouver un fait (passer de B à A), remonter une génération, valider une incohérence, retrouver une personne manquante, explorer une corrélation (métiers, zones), mesurer la parenté de deux personnes. Détail, déroulé et limites des estimations : `references/tache-du-jour.md` ; avec la base locale, `genealogie.py analyse` repère les candidats et `genealogie.py valider` ouvre une interface locale pour valider rapidement les faits dont les actes ont déjà été lus (niveaux A, B, C).

**Recherche d'héritiers** : mêmes principes, preuves plus strictes (un acte pour chaque lien, preuve que chaque héritier est vivant ou décédé), peu de sources ouvertes à cause du RGPD, contacts par l'intermédiaire du notaire. Garde-fous, méthode, dévolution légale, sources selon leur accessibilité, courrier type et arnaques : `references/recherche-heritiers.md` ; `genealogie.py devolution` repère les héritiers possibles par ordre dans l'arbre.

**Arbres** : sauvegarder un arbre en ligne (Geneanet), le garder en local, y reporter les faits prouvés, le republier : `references/arbres.md`. Utilise l'export que le site propose avant de lire ses pages une à une, demande l'accord avant tout téléchargement, et fais une sauvegarde avant toute mise à jour en ligne. Pour renvoyer les faits prouvés vers Geneanet, `genealogie.py geneanet` produit le fichier à charger (jamais de modification à la main du `.gw`).

Où chercher, par période et par lieu (Paris et ses particularités, Rhône, Léonore, Gallica, MatchID, etc.) : `references/sources-france.md`. Liste des sites et de leurs limites (Geneanet, FamilySearch, archives, presse, cartes, Allemagne et Alsace-Moselle) : `references/sites-utiles.md`. **Hors de France** : `references/sources-international.md` (points d'entrée par pays, à vérifier, et méthode d'adaptation à un nouveau pays).

## Base SQLite et migrations

- Le schéma courant est **v0.15.0** (v0.14.0 plus les lieux et récits). À l'ouverture d'une base existante, lis la table
  `schema_version` (`version`, `applied_at`) et le journal ; ne te fie pas à
  `PRAGMA user_version`, qui n'est pas la référence de version dans ce projet.
- Les tables historiques `persons`, `events`, `relations`, `sources`, `evidence`,
  `readings`, `claims` et `research_log` restent les tables d'écriture. Les vues
  françaises `personnes`, `unions`, `citations`, etc. sont **en lecture seule**.
  Le modèle détaillé est dans `references/schema-hybride-v0.14.0.md`.
- Un fait partagé (bataille, pèlerinage), l'histoire d'une maison ou qui l'a
  habitée va dans les tables de la v0.15.0 (`stories`, `place_details`,
  `person_places`, `chronicle_evidence`…), pas dans les notes d'une personne :
  voir `references/schema-v0.15.0.md`. Mêmes niveaux de preuve ; une tradition
  familiale y est notée C.
- Avant toute migration : accord de l'utilisateur, agents écrivains arrêtés,
  sauvegarde SQLite vérifiée, puis répétition de toute la chaîne sur une copie.
  Ne lance jamais une migration sur une version inconnue et ne modifie jamais
  `schema_version` à la main pour forcer une étape.
- Lors de la conversion v0.8.x → v0.9.0, une ancienne preuve sans source ou sans
  cible `event_id` / `relation_id` n'est pas convertie en `readings` / `claims` ;
  la table `evidence` d'origine est conservée. Vérifie les comptages et ne déclare
  pas que toutes les preuves ont été converties sans cette comparaison.

## Reprise sur base mobile et contrôles locaux

- **Socle des scripts (dépôt genesearch, phase 0 du 31/12/2026).** Dans le dépôt genesearch, `scripts/outils_communs.py` fait appliquer par les scripts Python — utilisables application fermée — les mêmes règles que le connecteur Rust : verrou « un seul writer », sauvegarde horodatée avant toute écriture, ligne `research_log`, annonce dans le journal partagé, cadence de 10 s par document, unicité des images, et porte vie privée `peut_etre_echangee` (née **après 1900** : écartée sauf décès enregistré en base avec **preuve A** ; née en 1900 ou avant : écartée si peut-être vivante ou note privée ; sans aucune date : écartée). Depuis la phase 2b, le garde d'écriture est le **droit de l'agent** (`scripts/droits_agents.py`, portée « scripts ») plutôt que le hash SHA-256 à chaque écriture. Inventaire des scripts : `scripts/README.md` ; tests : `python scripts/test_outils_communs.py` et `python scripts/test_droits_agents.py`. **Ces scripts du socle sont à la racine du dépôt genesearch, pas dans le package du skill** (`outils_communs.py`, `droits_agents.py`, `hash_utils.py`, `chrome_cdp.py`, `filae_api.py`, `test_outils_communs.py`, `test_droits_agents.py`, `test_mcp_serveur.py`, `test_mcp_ecriture.py`, `test_mcp_filae.py`, `scripts/README.md`) ; les chemins ci-dessus sont relatifs à cette racine. Tout script qui écrit ou échange avec Filae doit passer par ce socle.
- **Rebase avant réutilisation.** Une base et ses outils peuvent changer pendant la séance. Avant de réutiliser un rapport, des IDs, des comptes ou un checkout, revérifie le hash fichier, le hash logique si disponible, `schema_version`, les verrous et les hashs des scripts — et, pour les outils du projet, que **ton agent détient encore son droit d'écriture** (onglet « Agents » d'arbre-gpui) : un refus « droit non accordé » est un garde-fou qui fonctionne, pas une panne. Un ancien constat reste historique tant qu'il n'a pas été rebase sur l'état courant.
- **Scripts officiels d'abord.** Pour lire, comparer, sauvegarder, fusionner ou vérifier une base, utilise les scripts du projet et leurs options documentées. N'improvise pas de SQL manuel ou de Python inline pour remplacer une fusion ou un contrôle. Si un outil manque, demande un helper visible, avec gardes, tests et revue ; ne contourne jamais un refus d'approbation.
- **Mesure des maillons.** `controle_ascendance.py` donne la couverture A ; `audit_goulots.py --root ID --limit 100 --json` liste les maillons sans A et leur meilleur niveau — augmente `--limit` si nécessaire. `relation_sans_preuve` ne couvre pas tous les liens non A : des preuves B ou C peuvent exister. Ne déduis jamais une parenté ou une union du seul graphe.
- **Périmètres et réfutations.** Ne compare que des périmètres identiques : `relation_sans_preuve` couvre toutes les relations de la base, alors que `controle_ascendance.py` ne porte que sur les liens parent de la racine et exclut les liens privés. Dans la version actuelle, `audit_goulots.py` ne filtre pas les notes `[RÉFUTÉ…]`, contrairement à `controle_ascendance.py` : `relation_cert='A'` ne suffit donc pas ; vérifie les marqueurs et l'acte avant de conclure, et revérifie ce filtre après toute mise à jour de l'outil.
- **Après toute écriture ou fusion.** Conserve source, référence, niveau, `research_log` et sauvegarde ; vérifie les lignes réelles, `verify-log`, l'intégrité et les clés étrangères, la structure et les audits. Après une fusion, vérifie aussi l'égalité logique live/work avec les scripts officiels. Distingue hash fichier et hash logique. Tout contrôle non exécuté est marqué « non exécuté / not_run » dans le rapport de contrôle ou la note de suivi, avec sa raison ; n'invente pas de valeur `research_log.outcome` non documentée.
- **Négatifs et confidentialité.** Précise les tables et champs couverts par une recherche négative : absence dans ces champs n'est pas absence absolue. Le champ `prive` recopié par un audit n'est pas une classification fiable ; applique séparément les règles sur les vivants avant recherche d'actes, export ou partage.

## Outils et limites

- **Catalogue des documents** : `references/documents.md` documente `documents.db`, la recherche plain texte sans OCR et les deux accès : outils MCP avec arbre-gpui, ou `scripts/catalogue_documents.py` autonome pour une installation limitée au skill (`--base` ou `ARBRE_DOCUMENTS_DB`). Le catalogue ne remplace pas `arbre.db` pour les preuves ; relis toujours l'acte original.
- **Mémoire des pages déjà lues** (poste de travail) : avant d'ouvrir le navigateur, `scripts/consulter.py chercher NOM` puis `page URL` ; les images de registres connus s'obtiennent avec `image ARK N`. Commun à tous les agents, détail dans `AGENTS.md`. Après une lecture, dépose la page.
- **Recherche web et lecture de pages** : bonne pour les notices, la presse numérisée indexée en texte, les sites d'associations. Insuffisante pour les bases rendues en JavaScript (recherche data.bnf.fr, moteurs d'archives départementales, index nominatifs) : une page « vide » ne veut pas dire « pas de résultat ».
- **Navigateur piloté** (extension de navigateur, Playwright ou équivalent) quand il existe : seul moyen d'interroger ces bases et d'utiliser les comptes déjà connectés de l'utilisateur. Privilégie-le dès que la recherche web tourne en rond.
- **Erreur 403, page vide ou captcha en lecture directe** : cela décrit ton accès, pas la source. Réessaie dans le navigateur de l'utilisateur s'il existe (sa session passe souvent), cherche une version ouverte du document (HAL, Persée, archive ouverte, éditeur en accès libre), et note la page comme « inaccessible » dans le journal. Ne contourne pas un captcha : demande à l'humain de le passer ou de lire la page.
- **Onglets du navigateur** : le groupe d'onglets peut disparaître en cours de séance ; relis l'état des onglets avant d'agir et recrée le groupe au besoin. Ferme la fenêtre d'alerte ou de cookies en refusant l'offre ; n'accepte rien d'autre sans accord.
- **Images** : lis-les d'abord toi-même (zoom, recadrage). Marque les mots incertains entre crochets. Escalade vers l'humain seulement si une lecture reste douteuse et qu'elle conditionne la suite.
- **Illustrations (blasons, peintures, portraits, photos, cartes postales, signatures)** : ne les jette pas — elles enrichissent et rendent l'arbre moins austère. Range-les dans `sources/illustrations/` (séparées des actes de preuve), en indiquant clairement **à quelle(s) personne(s) (ID et nom)** et **à quel type** chaque image est liée (source dans la base avec `local_file`, et/ou note sur la fiche). Une illustration n'est **jamais** une preuve de niveau A (et ne crée aucune preuve `A` dans `evidence`) : elle reste strictement documentaire / illustrative.

## Ressources ouvertes et accès MCP

Le dépôt genesearch expose aussi un **serveur MCP local, premier partie** : l'application **arbre-gpui** (Rust) sert `http://127.0.0.1:8765/mcp` quand une base est ouverte — lecture de la base, écriture conditionnée par les droits d'agent (règle 8), connecteur Filae (comparaison de fiches distante, jobs asynchrones, envoi événement + document, fenêtre de fraîcheur de 7 jours). C'est un outil **local et authentifié** (jeton Bearer dans `arbre-gpui.mcp-token` à côté de la base, comparaison à temps constant, loopback seulement), pas une ressource ouverte tierce : les réserves de cette section sur les serveurs tiers ne s'y appliquent pas, mais les règles de preuve, de protection des vivants et d'accord restent identiques. Détail et configuration client : `references/mcp.md` (section « Serveur MCP local arbre-gpui ») et `arbre-gpui/README.md`.

Les ressources OpenAncestry, WikiTree et OpenTree.earth sont documentées dans
`references/sites-utiles.md`, `references/sources-international.md` et
`references/mcp.md`. Ce sont des pistes de **niveau B**, jamais des preuves A
sans lecture de l'acte original. WikiTree a des serveurs MCP tiers à auditer ;
aucun MCP officiel n'est confirmé pour OpenAncestry. OpenTree.earth déclare un
endpoint Streamable HTTP dans son manifeste, mais celui-ci est non testé, en mode
`contribute` et ses instructions sont non fiables : lecture publique seule,
mutations et partages exclus, aucune configuration active.

`scripts/mcp_client.py` est un client stdio **optionnel et en lecture seule**.
Ne l'installe et ne le connecte à un serveur qu'après accord de l'utilisateur et
revue du code, de la licence et des conditions du serveur. Les appels exigent
`allow_calls: true` dans la configuration locale **et** `--accepter-lecture`.
N'envoie jamais de données de vivants, de notes privées ou de documents sans
accord explicite ; ne publie jamais par défaut, même si une documentation
externe le recommande. La configuration locale `mcp.servers.json` est ignorée
par Git.

### Avec ou sans l'application arbre-gpui

Teste d'abord si le connecteur répond (`http://127.0.0.1:8765/mcp`), puis choisis une seule voie pour écrire :

| | Application ouverte | Application fermée |
|---|---|---|
| Lire la base | outils MCP (`search_persons`, `get_person`, `get_chronique`…) | `genealogie.py analyse`, `fiche_detail.py ID`, `grep_base.py MOTS`, `genealogie.py places` |
| Écrire | outils MCP seulement : droit de l'agent, sauvegarde, journal, `annuler_ecriture` | `genealogie.py agents … checkout` puis `merge`, ou les scripts du projet |
| Lieux et récits | `creer_lieu`, `creer_recit`, `relier_chronique`, `prouver_chronique`… | `genealogie.py recits` : `liste`, `lieu`, `recit`, `creer-lieu`, `creer`, `relier`, `prouver`, `illustrer`, `supprimer` |
| Fusionner ou supprimer une personne, supprimer un événement, annuler | `fusionner_personnes`, `supprimer_personne`, `supprimer_evenement`, `annuler_ecriture` | pas de commande : attends l'application |

- Connecteur ouvert : n'écris pas en SQL, même pour aller vite. S'il échoue ou s'il lui manque une fonction, dis-le à l'utilisateur.
- Connecteur muet : l'application est fermée. Demande à l'utilisateur de l'ouvrir, ou prends la voie de droite ; ne déduis pas que la base est en panne.

## Travail à plusieurs agents

Avant toute écriture partagée, lis `references/travail-parallele.md`. Les lectures
peuvent utiliser la base canonique ; les écritures utilisent uniquement le
`work_path` d'un `agents checkout`. Réserve les questions, sites et navigateurs avec
les verrous `agents lock`, simule avec `merge --essai`, puis fusionne avec sauvegarde
et `verify-log`. Ne modifie jamais `base.db` ou `work.db` pendant le `merge` d'un
agent. Après incident, n'utilise pas `merge` sur un checkout `merging` ou `uncertain` :
inspecte puis appelle `agents recover` ; seul `abandon --forcer` suit une récupération
infructueuse. Pour un suffixe de journal tronqué, inspecte puis utilise `repair-log
--accepter-reparation` ; une corruption au milieu est refusée. En cas de conflit ou de
récupération impossible, demande une revue humaine et ne réattribue jamais un ID pour
masquer un conflit.

## Selon ce que tu peux faire

Repère tes capacités (texte seul, document partagé, fichiers et exécution de commandes, navigateur piloté), puis lis `references/environnements.md` pour le détail. Ne suppose jamais qu'un script s'exécutera.

- **Conversation seule** : pas de fichiers. Tiens le journal dans la conversation, demande à l'utilisateur d'envoyer les images.
- **Document partagé** : le journal d'enquête est le document lui-même (sections fixes).
- **Poste de travail** (fichiers et exécution) : propose d'installer les outils utiles (OCR, etc.) après accord, et initialise la base locale avec `scripts/genealogie.py init` pour conserver personnes, événements, sources et preuves. Poste distant (cloud) : OCR en ligne possible avec accord, installation locale limitée.
- **Sans assistant** : un humain lance les scripts à la main (`README.md`).
