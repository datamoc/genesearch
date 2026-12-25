# Arbres : sauvegarder, garder en local, republier

Table des matières : 1. Principe · 2. Sauvegarder un arbre Geneanet (méthode officielle) · 3. Importer dans la base locale · 4. Republier · 5. Site sans export : lecture page à page · 6. Vie privée

## 1. Principe

La base locale est la maison de l'enquête : personnes, événements, relations, et pour chaque fait sa source et son niveau (A/B/C). Le site (Geneanet, etc.) en est un miroir pratique. **GEDCOM** est le format d'échange, et `.gw` celui de Geneanet, plus complet. Toujours préférer la méthode d'export que le site propose lui-même ; ne lis page à page que s'il n'y en a pas (§5).

Un arbre importé arrive au niveau **B** : c'est la transcription de quelqu'un, pas un acte vu. Les enquêtes qui suivent promeuvent les faits en A quand l'acte est lu.

## 2. Sauvegarder un arbre Geneanet (méthode officielle, testée)

1. **Vérifier le compte et l'arbre.** L'utilisateur est connecté à son compte (ne demande jamais de mot de passe). Sur `https://gw.geneanet.org/my-tree/operations/export`, le bandeau montre le nom de l'arbre (par exemple « Famille X ») et le compte. Si le nom ne correspond pas à l'arbre voulu, demande à l'utilisateur de changer de compte ou d'arbre lui-même.
2. **La page « Exports et sauvegardes »** propose deux choix : « Mon arbre en ligne » (export complet) ou « Une branche de mon arbre en ligne » (ascendante, descendante ou les deux), puis le format : **GEDCOM** (.ged, pour échanger avec d'autres logiciels) ou **Geneweb** (.gw, sauvegarde fidèle du logiciel de Geneanet). Pour une sauvegarde complète, fais les deux.
   **Fais toujours les deux formats** : le `.gw` (Geneweb) est le plus fidèle et garde la **source de chaque fait** (« Livret de famille », « Rédacteur de l'arbre »), que le GEDCOM d'export perd en grande partie. Le `.ged` sert à l'échange et à l'import dans la base locale. Dans la liste déroulante du format, choisis « Format GeneWeb (*.gw) » puis relance « Télécharger ».
3. **Demande l'accord avant de télécharger** : indique le nom du fichier attendu, la source (l'arbre et le compte) et, si connu, la taille. Un téléchargement n'est jamais fait sans accord.
   Options affichées après avoir choisi « Mon arbre en ligne » : format (GEDCOM par défaut), « Liens web vers les photos principales des individus » (n'ajoute que des liens, utile pour récupérer les photos plus tard) et « Images de la chronique familiale » (ajoute des images, peut alourdir beaucoup le fichier). Après « Télécharger », la page affiche un indicateur de chargement puis revient à l'état initial : c'est normal.
   **Vérifier que le fichier est arrivé** : demande d'abord à l'utilisateur dans quel dossier son navigateur enregistre (ce n'est pas toujours « Téléchargements » ; ici un autre lecteur), puis liste ce dossier. S'il n'y a rien de nouveau (les extensions de navigateur ne peuvent pas ouvrir `chrome://downloads`), ne relance pas l'export en boucle : demande à l'utilisateur d'ouvrir ses téléchargements (Ctrl+J dans Chrome) et de dire où le fichier a atterri, ou de le déplacer dans le dossier de sauvegarde.
4. **Range le fichier** dans un dossier daté, hors du dépôt de code (par exemple `sauvegardes/AAAA-MM-JJ_nom-arbre/`), et note sa taille et son empreinte SHA-256 dans le journal.
5. **Limites connues** : le GEDCOM ne contient pas les photos et documents joints ; les notes et sources sont conservées inégalement selon le logiciel. Les abonnés Premium ont des sauvegardes automatiques et une restauration en ligne (« Restauration de l'arbre ») ; sans Premium, l'export manuel régulier est la sauvegarde.
6. **Fréquence** : proposer un rappel périodique (par exemple tous les trois mois, et avant toute grosse modification).

## 3. Importer dans la base locale (poste de travail)

```
python scripts/init_db.py arbre.db
python scripts/gedcom_import.py sauvegardes/…/arbre.ged arbre.db --label "Arbre Famille X, export du AAAA-MM-JJ"
```
Crée personnes, événements (naissance, baptême, décès, inhumation, mariage, profession, résidence…), relations (époux, parent) et une source « import GEDCOM » de niveau B. Pas de script (Chat, Docs) : lis le GEDCOM comme un texte, produis un tableau personnes / événements / relations dans le journal, avec les mêmes niveaux.

**Limite connue de l'export** (mesurée sur un arbre de 3 271 personnes) : `gedcom_export.py` ne recrée pas les familles d'un seul conjoint sans enfant ni relation (5 sur 1 582 dans ce cas, avec leur événement de mariage). Les personnes, elles, sont toutes conservées. Le fichier `.ged` d'origine reste donc la sauvegarde de référence ; l'export depuis la base sert à republier ou à échanger, et son contenu se compare toujours à l'original avant usage.

### Comparer le GeneWeb à la base sans modification automatique

```
python scripts/genealogie.py comparer arbre.db sauvegardes/…/arbre.gw --limite 50 --details
python scripts/genealogie.py comparer arbre.db sauvegardes/…/arbre.gw --json sauvegardes/comparaison.json
```

`export_compare.py` lit la base en mode `ro` et propose seulement des liens parent/enfant ou conjoints absents, à vérifier humainement. Un nom seul ne suffit pas : une date ou un lieu concordant est requis ; les homonymes, informations insuffisantes et contradictions sont listés séparément avec `--details` et dans le JSON. Les noms composés et les noms explicites des enfants GeneWeb sont reconnus prudemment. **Aucune relation n'est importée et aucune personne n'est fusionnée automatiquement.** Une proposition est une piste de niveau B, pas un acte lu. Le rapport contient des données personnelles : le garder local et le masquer avant tout partage. Les tests synthétiques se lancent avec :

```
PYTHONPATH=scripts python -m unittest -v scripts/test_export_compare.py
```

### Préparer des recherches dans le Chrome déjà connecté

```
python scripts/genealogie.py pistes arbre.db --limite 20 --json sauvegardes/pistes.json
python scripts/genealogie.py pistes arbre.db --racine "Prénom NOM" --limite 20
```

`geneanet_pistes.py` sélectionne les ancêtres sans parents connus, exclut par défaut les personnes probablement vivantes ou sans date suffisante, et produit des URL d’index Geneanet ainsi qu’un renvoi vers les archives départementales correspondant au lieu **recopié** de la base. Il ne fait **aucune requête réseau** et n’envoie aucune donnée : ouvrez les URL vous-même dans la session Chrome déjà connectée. Une URL ou un extrait d’index est une piste, pas une preuve ; complétez avec les registres, tables, recensements et autres sources, puis lisez l’acte avant de passer au niveau A. Le JSON est local et sensible. Tests : `PYTHONPATH=scripts python -m unittest -v scripts/test_geneanet_pistes.py`.

### Contrôler les niveaux de preuve sans correction automatique

```
python scripts/genealogie.py preuves arbre.db --json sauvegardes/controle-preuves.json
```

`controle_preuves.py` ouvre SQLite en mode `ro` et signale les notes commençant par une déduction mais marquées A, les preuves A sans transcription entre guillemets, source, lecteur ou cible, les références orphelines, les fichiers locaux manquants et les événements ou relations sans preuve. Il priorise les relations sans preuve directe selon les événements pertinents : naissance/baptême de l’enfant pour une filiation, mariage pour une union ; un décès ou un autre événement sans rapport ne suffit pas. Pour une union, un indice A n’est retenu que si l’autre conjoint est nommé ou identifié explicitement comme « personne n°… » dans la claim ou la note ; les indices B/C restent des pistes et un numéro d’acte ne suffit pas. Les relations ayant uniquement des preuves directes C sont listées séparément dans `relation_C_a_verifier`, sans devenir des liens prouvés ni des `relation_sans_preuve`. La liste `relations_priorite_A` et les transcriptions à relire sont dans le JSON, sans conclure automatiquement qu’un lien est prouvé. La liste `dates_A_divergentes` signale seulement les divergences entre deux dates complètes exactes du même type d’événement : année seule, date approximative, claim ambigu ou type différent sont ignorés, et les notes ne sont pas analysées. Il ne corrige rien : toute modification demande une revue humaine, une annonce de coordination et une sauvegarde. Les noms et détails des faits non étayés peuvent concerner des personnes vivantes : ils ne sont pas affichés dans la console et restent dans le JSON local sensible. Tests : `PYTHONPATH=scripts python -m unittest -v scripts/test_controle_preuves.py`.

## 4. Republier vers un site

À faire seulement sur demande explicite, car cela peut **remplacer** l'arbre en ligne.
1. **Sauvegarde d'abord** (§2), toujours, même si l'utilisateur dit qu'il en a une.
2. **Pour mettre à jour un arbre Geneanet**, produis un fichier `.gw` (GeneWeb) à partir des deux exports du même jour :
   ```
   python scripts/genealogie.py geneanet arbre.db sauvegardes/…/arbre.gw sauvegardes/…/arbre_maj.gw --rapport sauvegardes/…/rapport.json
   ```
   `geneanet_maj.py` lit l'arbre téléchargé (`arbre.gw`, et `arbre.ged` du même dossier ou `--ged`), applique ce qui a changé dans la base et recopie le reste à l'identique : confidentialité, numéros d'homonymes (donc adresses des fiches), notes, images. Il relit ensuite le résultat et n'écrit rien s'il diffère de la base. N'édite pas un `.gw` à la main. **Préfère ce format au GEDCOM** : un `.ged` ne porte pas les marques « privé », que l'envoi ferait donc perdre.
   Les niveaux de preuve deviennent une mention après la source (« acte lu », « arbre ou notice », « déduction »). Les transcriptions, les notes de recherche et le journal restent dans la base.
   Pour un autre logiciel ou un autre site : `python scripts/gedcom_export.py arbre.db arbre_exporte.ged` (GEDCOM 5.5.1 UTF-8). Les personnes probablement vivantes y sont **masquées**, comme dans l'export complet.
   **Export complet** : ajoute `--complet` pour emporter sources (records SOUR, image OBJE FILE), preuves en citations (SOUR + PAGE + QUAY, niveau A→3 / B→2 / C→1, transcription en NOTE/CONT), tous les types d'événements (inconnus en EVEN/TYPE), détails, nom de naissance (NICK) et identifiants GEDCOM d'origine. Les personnes probablement vivantes sont **masquées par défaut** (nom remplacé, sans dates/lieux/liens, textes les nommant masqués) ; `--vivants` désactive le masquage — backup local uniquement, jamais de partage. `--journal` ajoute le journal de recherche et les demandes d'aide en records `_LOG`/`_HELP`. Le fichier est relu avant d'être mis en place : s'il nomme encore un vivant, rien n'est écrit.
   **Relire son propre export** : `gedcom_import.py fichier.ged base_neuve.db --restaurer` remet les niveaux A/B/C, les lecteurs et les sources d'un export `--complet`. Sans cette option, tout import reste au niveau B. Pour une sauvegarde complète, copier plutôt la base elle-même.
   **Remariages** : jusqu'au 25 décembre 2026, l'export pouvait donner à un couple la date du mariage d'une autre union. Un fichier plus ancien est à refaire avant tout envoi.
   **Essai facultatif avant l'envoi**, si GeneWeb est installé (version compilée des publications officielles, décompressée dans un dossier fixe ; accord avant de télécharger) : `gwc -f -o essai essai.gw`, puis `gwu essai -o essai.re.gw`, sur une copie et depuis le dossier de cette copie. N'utilise pas `-bd` avec un chemin absolu Windows : `gwc` 7.1.0-beta2 boucle jusqu'à saturer la mémoire. GeneWeb public refuse aussi les lignes `comm` répétées des exports Geneanet : réunis-les dans la copie d'essai seulement. Compare le nombre de personnes et lis les avertissements d'âge.
3. Relis le rapport avec l'utilisateur : personnes ajoutées et retirées, faits corrigés, quelques fiches.
4. L'envoi se fait sur la page « Mise à jour GEDCOM » (`gw.geneanet.org/my-tree/operations/update`), qui accepte `.ged` et `.gw`, par l'utilisateur ou avec son accord explicite à chaque étape. Choix **« Remplacer l'arbre »** : les données en ligne sont effacées et remplacées, les photos conservées ; toute saisie en ligne faite après l'export serait perdue, et la liste des doublons ignorés est effacée. « Ajouter une branche » créerait des doublons à fusionner un par un. Ne clique pas sur la confirmation finale sans accord.
5. Rouvre l'arbre ensuite et compare le nombre de personnes avec la base.

## 5. Site sans export : lecture page à page

Seulement si : (a) le site ne propose aucune export, (b) les données sont celles de l'utilisateur ou qu'il a le droit de copier, (c) il a vérifié les conditions du site. Méthode :
- Utilise la **session déjà connectée** du propriétaire, en lecture seule. Aucun mot de passe, aucun contournement de captcha ou de blocage.
- **Une page à la fois, à un rythme lent** (quelques secondes à une dizaine de secondes entre pages, avec un peu de variation), jamais en parallèle : l'objectif est de ne pas charger le site, pas de passer inaperçu.
- **Arrête-toi et préviens l'utilisateur** au premier captcha, code 429, page de blocage ou connexion perdue.
- Enregistre la page brute (texte ou HTML) avant de l'analyser, avec l'URL et l'heure, pour pouvoir reprendre sans tout refaire. Garde une liste des pages faites.
- Dépouille ensuite en local vers la base, au niveau B.
Si le volume est grand (des centaines de pages), propose plutôt à l'utilisateur de demander l'export au support du site.

## 6. Vie privée

Un arbre contient des personnes vivantes. Garde les fichiers en local ; ne les envoie à aucun service tiers (OCR en ligne, assistant en ligne) sans accord explicite. Dans le journal, ne reproduis les données de personnes vivantes que si la question l'exige.
