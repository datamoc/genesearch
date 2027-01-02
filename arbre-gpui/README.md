# Arbre généalogique avec GPUI

Application de bureau Rust qui affiche et parcourt localement une base généalogique SQLite existante avec [GPUI](https://gpui.rs/). Elle utilise GPUI 0.3, `gpui-component` pour la recherche et `rusqlite` pour la lecture de la base.

## L’interface

- **Navigation latérale** : les quinze vues, groupées en Arbre, Éventails, Explorer, En ligne et Outils, avec affichage permanent du nom et du dossier de la base courante en bas.
- **Barre supérieure** : menu **Fichier** (ouvrir, créer, recharger, sauvegarder une copie, définir la personne racine, bases récentes), précédent et suivant, personne choisie, recherche avec résultats flottants, affichage du panneau de détails.
- **Panneau de détails** : identité, événements et liens de famille de la personne, chacun avec ses preuves.
- Thème sombre prune, titres à empattements ; le jaune est réservé à la personne choisie et à ce qui demande attention.

| Raccourci | Action |
| --- | --- |
| Ctrl + O | Ouvrir une base SQLite |
| Ctrl + N | Créer une base |
| F5 | Recharger la base |
| Ctrl + F | Rechercher |
| Échap | Fermer le menu, la fenêtre de racine, la recherche ou l’acte ouvert |
| Alt + ← / → | Précédent / suivant |
| Ctrl + = / − / 0 | Agrandir / réduire / ajuster |
| Ctrl + D | Afficher ou masquer les détails |
| Maj + molette | Défiler horizontalement |

## Filae et Geneanet

La vue **Filae** (`--vue filae`) met la fiche en ligne à côté de la fiche locale. Chaque échange part d’un clic, pour une personne et un événement à la fois.

- **Connexion** : adresse et mot de passe vont directement à `connect.filae.com`. Le mot de passe n’est pas gardé ; le gestionnaire d’identification de Windows conserve la session.
- **Relier** : copier l’adresse d’une fiche Filae, puis « Coller l’adresse de la fiche ». Les proches reconnus se relient ensuite d’un clic. Les liens sont dans la table `parametres` (`filae.personne.N`).
- **Base → Filae** : l’application montre l’ancienne et la nouvelle valeur, envoie après confirmation, puis relit la fiche. Rien ne part pour une personne née depuis 1900 ou peut-être vivante.
- **Filae → base** : la valeur entre avec une preuve de niveau B. L’ancienne valeur est notée dans `research_log`.
- **Arrêt** : au premier avertissement, refus ou captcha, la session est oubliée et plus rien n’est envoyé. Le client envoie le user-agent de Firefox (identité partagée par tous les connecteurs, `connectors::BROWSER_USER_AGENT`).

La **synchro par lot** (phase 2b, `src/filae/sync.rs`, câblée dans la vue Filae) compare toutes les personnes reliées à leur fiche en ligne — rapport seulement, les copies restent au clic — et télécharge les documents attachés **à raison d’un document toutes les 10 secondes** (`filae::client::DOCUMENT_PACE`, cadence confirmée le 31/12/2026, voir `scripts/filae-api.md` §1). Dans la vue, la carte **Synchronisation** porte les boutons « Comparer les fiches reliées » et « Télécharger les documents » (arrivée dans `travail/sources/filae` à côté de la base) ; chaque ligne de comparaison dont l’événement existe sur Filae propose « Document → Filae » (choix du fichier, envoi lié à l’événement distant), et la carte de confirmation propose « Envoyer avec un document… » (la valeur de l’événement puis le document, par `send_event_and_document`). Les actes sont téléchargés **en pleine résolution** par la chaîne viewer identifiée le 31/12/2026 (`ViewerDetails` → `documentPageDetails` → export IIP `/iipsrv?FIF=…&CVT=jpeg`, voir `scripts/filae-api.md` §3.3). Chaque image est enregistrée sur disque et dans les tables `sources`/`media`/`media_people`, avec une ligne `research_log` ; les documents déjà synchronisés (`parametres` `filae.media.<id>`) sont ignorés, l’**unicité des images** est vérifiée dans les deux sens (règle du 31/12/2026, `scripts/filae-api.md` §1) : une image déjà en base n’est jamais retéléchargée ni stockée en double (média, identité page/acte, puis sha256), et aucune image n’est envoyée à Filae sans vérifier d’abord qu’il ne l’a pas déjà (`filae_has_image`, appelé par `send_document`). L’**envoi vers Filae** existe désormais (`scripts/filae-api.md` §3.4) : `send_event_and_document` envoie la valeur d’un événement puis son document lié (upload multipart cadencé 10 s, porte vie privée, journal `research_log`). La même porte vie privée (né depuis 1900 ou peut-être vivant) s’applique. L’état de la synchro suit la machine à états `connectors::SiteSession` (`parametres` `connecteur.filae.*`). **Fenêtre de fraîcheur** (règle de Michel du 31/12/2026) : une personne dont la fiche a été comparée (resp. les documents synchronisés) il y a **moins de 7 jours glissants** n’est pas resynchronisée — deux horodatages indépendants par personne dans `parametres` (`filae.vue.<id>`, `filae.docs.<id>`), seules les exécutions réussies sont horodatées (un échec est retenté au lot suivant) ; le bouton **« Forcer (ignorer les 7 jours) »** de la carte Synchronisation désactive la fenêtre pour les deux lots. Les rapports comptent les personnes écartées par fraîcheur (« récentes ignorées »). Les chemins `scripts/…` cités dans cette section sont relatifs à la **racine du dépôt genesearch**.

Les conditions de Filae prévoient un accès par navigateur : l’usage de ce connecteur est un choix de l’abonné. Geneanet protège ses arbres par un contrôle anti-robot ; l’échange passe par le presse-papiers ou par GEDCOM.

Hors de cette vue, l’application n’utilise pas le réseau.

## Ouvrir, créer et choisir la base

L’application fonctionne avec une base SQLite au schéma `data/schema.sql` et `data/schema_v0150.sql` pour les lieux et récits (embarqués dans le binaire et synchronisés avec `recherche-genealogique/scripts/`). Une base plus ancienne s’ouvre aussi ; il lui manque alors les lieux et récits, ajoutés par `migrate_v0140_to_v0150.py` :

- **Fichier › Ouvrir une base…** (`Ctrl + O`) : ouvre un dialogue natif (`*.db`, `*.sqlite`, `*.sqlite3`), vérifie la présence des tables du schéma et conserve la base courante en cas d’erreur. Une base ancienne sans table `parametres` est acceptée.
- **Glisser-déposer** : déposer un fichier `.db`, `.sqlite` ou `.sqlite3` sur la fenêtre l’ouvre directement.
- **Bases récentes (MRU)** : les **10 dernières bases** ouvertes sont mémorisées dans `arbre-gpui.json` (à côté de l’exécutable en mode portable, sinon dans `%APPDATA%/arbre-gpui/` ou `$XDG_CONFIG_HOME/arbre-gpui/`), avec option **Épingler** pour garder une base en tête de liste. L’écriture du fichier de configuration est atomique ; un fichier illisible est gardé sous le nom `arbre-gpui.illisible.json` et signalé.
- **Fichier › Nouvelle base…** : crée une base vide à partir du schéma embarqué en une transaction unique (extension `.db` ajoutée si absente, trace dans `research_log`) et l’ouvre aussitôt sur l’écran **Base vide — 0 personne**. Remplacer un fichier existant demande une confirmation, et l’ancien est gardé à côté sous le nom `nom.avant-remplacement-AAAAMMJJ-HHMMSS.db`. La base ouverte ne peut pas être remplacée.
- **Fichier › Recharger la base** (`F5`) : relit la base en gardant la personne, la vue et le zoom. Si un autre programme l’a modifiée, un bandeau le propose au retour sur la fenêtre.
- **Fichier › Sauvegarder une copie…** : copie cohérente faite par SQLite, même si un autre programme écrit, puis contrôlée avant d’être mise en place.
- **Fichier › Importer un GEDCOM…** : ouvre un fichier `.ged` (UTF-8, UTF-16 BOM, repli Latin-1) dans la base courante ou dans une nouvelle base `.db`, avec option de restauration d’un export maison (`_ROOT`, `_CERT`, `_REL`, `_FOR`, `_EVID`), fusion sur base non vide (sauvegarde automatique préalable), transaction unique et rapport final (compteurs, tags non repris, avertissements).
- **Fichier › Exporter un GEDCOM…** : exporte en GEDCOM 5.5.1 (UTF-8) avec choix complet / simple (`QUAY` A→3, B→2, C→1, réfutée→0), masquage des vivants actif par défaut en mode partage (111 ans, textes nommant un vivant anonymisés et seconde passe anti-fuite avant remplacement du fichier), option **avec journal** (`_LOG` / `_HELP`) et inclusion des documents (`OBJE FILE`, signalement des fichiers absents).
- **Fichier › Exporter un Atlas HTML…** : génère un fichier HTML statique autonome (ouvrable depuis le disque sans serveur ni réseau) avec livrets factuels (personnes + sources, puis lieux), masquage des vivants obligatoire et seconde passe anti-fuite.
- **Éventail des ancêtres** : option **Dates complètes**, export **SVG…** vectoriel où les personnes probablement en vie apparaissent « Masqué », sans nom ni date (le bouton **SVG : vivants masqués** permet de les montrer, dans un fichier nommé `…_PRIVE.svg` à ne pas partager) et persistance du nombre de générations dans `arbre-gpui.json`.
- **Statistiques** : âge au décès calculé sur dates exactes uniquement (médiane masquée si `n < 5`, rappel du biais des ancêtres directs) et regroupement en **familles de métiers** avec effectifs `(x/N)`.
- **Sauvegardes** : rotation GFS (`src/services.rs`, mêmes règles que `recherche-genealogique/scripts/rotation_sauvegardes.py`) signalée après **Sauvegarder une copie…**.
- **Fichier › Définir la personne racine…** : recherche une personne et enregistre `parametres.racine_person_id` dans la base (transaction unique + trace dans `research_log`). La base fait seule foi : rien n’est gardé dans `arbre-gpui.json`.
- **Chargement initial** : un splash screen avec le logo de l’application reste affiché pendant la lecture de la base SQLite, puis l’application existante prend sa place dans la même fenêtre. Aucun texte ni barre de progression factice n’est affiché.
- **Écran d’accueil** : affiché lorsqu’aucune base n’est trouvée au démarrage (actions Ouvrir / Nouvelle base, liste des bases récentes et rappel CLI/Python).

Ordre de résolution du chemin au démarrage :

1. argument positionnel `CHEMIN_DB` ;
2. variable d’environnement `CHEMIN_DB` ;
3. dernière base ouverte enregistrée dans `arbre-gpui.json` (si le fichier existe encore) ;
4. `arbre.db` dans le dossier courant, à côté de l’exécutable ou dans les dossiers parents ;
5. sinon, ouverture de l’écran d’accueil.

Des barres de défilement apparaissent dès qu’un contenu dépasse la fenêtre. Sur la **carte**, un clic sur un point ou sur un lieu de la liste ouvre à droite la commune et les personnes publiques qui y sont liées. Les boutons au-dessus de la carte la filtrent par période (avant 1700, XVIIIᵉ, XIXᵉ, depuis 1900) ; les événements sans date ne figurent que sous « Toutes dates ». Les commandes de zoom et de générations restent fixées au-dessus de chaque dessin.

## Les douze représentations de l’arbre

| Vue | Contenu |
| --- | --- |
| **Famille** | Personne sélectionnée, parents, conjoint(s) et enfants ; couples reliés horizontalement lorsque la relation est enregistrée, avec descente vers les enfants et preuves liées. |
| **Ascendance** | Arbre multi-générations vers les parents, groupé par sous-arbres avec connecteurs orthogonaux. |
| **Descendance** | Arbre multi-générations vers les enfants, avec chaque parent centré au-dessus de ses branches. |
| **Sablier** | Ascendance et descendance alignées sur la même racine, avec connecteurs orthogonaux. |
| **Anneau ancêtres** | Éventail des ancêtres, un anneau par génération, au style « papier » : cellules claires avec nom et dates, arc coloré par branche de grands-parents dont l'opacité porte le niveau de preuve du lien, disque central sombre pour la racine ; application locale, les personnes privées y sont affichées comme les autres (le masquage s'applique aux exports) ; étiquettes réduites sur les anneaux externes pour afficher plus de générations ; père à gauche et mère à droite, parent inconnu en pointillé ; mode Preuves ou Branches et compteur des liens lus sur un acte. |
| **Anneau descendants** | Même représentation pour la descendance (arc coloré par génération). |
| **Frise** | Événements de la famille immédiate, dates sources conservées et tri approximatif par année extraite. |
| **Actes** | Mur des actes lus (niveau A), du plus ancien au plus récent, avec leur image ; filtres par type et par personne, règle des décennies, page de l’acte zoomable. |
| **Lieux et récits** | Maisons, châteaux, batailles, pèlerinages… (`--vue recits`) : texte, images, preuves, participants et habitants, chronique d’un lieu dans l’ordre des dates. Les liens d’une personne figurent aussi dans son panneau de détails. |
| **Statistiques** | Totaux de la base et barres pour les noms, lieux, professions et types d’événements. |
| **Preuves** | Couverture A/B/C/sans preuve des personnes, événements et relations, avec alertes de cohérence sourcées. |
| **Parenté / graphe** | Chemin de relations le plus court, libellé de parenté et frères/sœurs déduits. |
| **Carte** | Lieux et routes indicatives sur un fond Natural Earth, avec correspondance GeoNames hors ligne. Chaque ville va du bleu (1 événement) au rouge (le maximum) en passant par le blanc, sur une échelle logarithmique et pour la période choisie. Quelques événements sur un autre continent ne changent pas le cadre : un bouton permet de les voir aussi. **Exporter SVG…** enregistre cette carte sans les événements des personnes probablement en vie. |

Les boutons **− / +** règlent de 2 à 12 générations pour les arbres et les anneaux. Un clic sur une personne la sélectionne dans toutes les vues ; les flèches **← / →** reprennent l’historique de navigation.

Les vues **Famille**, arbres, anneaux, **Parenté / graphe** et **Carte** ont des commandes **− / pourcentage / + / Ajuster** pour zoomer de 50 à 250 %. **Ctrl + molette** ou le pincement zoom également, sans ajouter le défilement natif de la molette, et le zoom conserve autant que possible le centre du viewport. Le **bouton du milieu** ou **Maj + glisser** déplace le contenu ; un glisser avec Maj ne déclenche pas le clic de navigation de la carte au relâchement. Quitter le conteneur pendant le déplacement annule le geste et les deltas sont plafonnés pour éviter les sauts. La molette sans modificateur et les barres de défilement conservent leur comportement normal. Le zoom et la position sont propres à chaque onglet. **Ajuster** revient à 100 % et à l’origine du défilement ; dans les arbres, la racine est aussi recentrée.

Les vues arbre recentrent la racine à leur première ouverture, lorsque la racine change ou après un changement de générations. Revenir sur une vue sans changement conserve sa position de défilement, indépendante pour chaque vue.

Dans **Parenté / graphe**, l’extrémité suit la personne actuelle tant qu’elle n’est pas mémorisée : elle ne reste donc pas obsolète après navigation. **Mémoriser cette personne** fige l’autre bout du chemin pour rechercher ensuite une seconde personne ; **Suivre la personne actuelle** désactive cette mémorisation.

### Limites de lisibilité assumées

- Dans la vue Famille, les unions multiples restent verticales car la base ne contient pas d’identifiant d’union. Si le lien parent avec le conjoint manque pour un enfant, la descente graphique depuis le couple est signalée comme indicative (C).
- Chaque branche est limitée à 1 023 nœuds. Dans les arbres, chaque personne n’apparaît qu’une fois ; dans l’anneau des ancêtres, un ancêtre commun est dessiné à chacune de ses places, avec le signe « = ». Les cycles sont ignorés.
- Dans les arbres larges, un défilement horizontal est nécessaire. Dans les anneaux, les étiquettes qui se chevaucheraient sont omises ; la liste sous le graphique donne accès à toutes les personnes.
- La frise affiche au maximum 250 événements. La liste de la carte affiche les 60 lieux les plus fréquents et les routes sont limitées à 500.
- Les statistiques normalisent la casse, les accents et les espaces pour regrouper les valeurs, sans modifier les libellés sources affichés dans les détails.
- L’onglet Preuves affiche au maximum 50 alertes, avec le total réel. Les contrôles comparent des années issues de dates exactes et valides ; les dates partielles, approximatives, textuelles ou impossibles sont ignorées.

## Mur des actes

Les textes des fiches, preuves, actes, lieux et récits se sélectionnent à la souris, même à cheval sur plusieurs blocs ; **Ctrl + C** les copie.

L’onglet **Actes** montre une vignette par source qui porte au moins une preuve A non réfutée. Un clic ouvre l’acte : image à gauche (zoom, glisser pour déplacer), cote, personnes citées, transcription et faits prouvés à droite. **Échap** ou **Retour au mur** revient à la même position. Dans le panneau de détails, **Voir l’acte** ouvre directement l’acte d’une preuve.

- Les images sont cherchées dans le dossier de la base, sans aucun accès réseau : d’abord `sources.local_file` (plusieurs fichiers séparés par « ; »), puis `cache_web/images/<registre>/NNN.jpg` d’après l’adresse `ark:` et la cote. Un acte sans image locale reste affiché, avec la mention « Image non conservée ».
- L’image est celle de la page entière : le passage exact n’est pas repéré, car la base ne contient pas ses coordonnées.
- L’année et le type viennent du libellé de la source, sinon de l’événement prouvé. Ils servent au classement et ne sont pas des preuves.
- Le mur affiche 24 actes par page, pour limiter la mémoire occupée par les images.

## Éventail des ancêtres

L’onglet **Anneau ancêtres** donne une couleur à chacune des quatre branches de grands-parents (les parents prennent la couleur de leur première branche). Deux modes :

- **Preuves** (par défaut) : la couleur est pleine quand le lien vers l’enfant a été lu sur un acte (A), puis de plus en plus pâle pour B, C et sans preuve ;
- **Branches** : toutes les couleurs sont pleines.

**Père à gauche, mère à droite**, à chaque génération. Un parent inconnu garde sa place, en pointillé avec « ? » : on voit où chercher. Le bouton **Cases manquantes** les cache. Une date approchée ne ressemble jamais à une date sûre : « v. 1749 », « av. 1766 », « ap. 1807 ».

Le jaune est réservé à la personne choisie. Les noms sont écrits directement sur les secteurs ; un clic sélectionne la personne. Ils sont omis quand le secteur est trop étroit : la liste sous l’éventail donne accès à tout le monde.

Le compteur porte sur **toutes** les générations, au-delà de celles qui sont dessinées, et compte chaque lien parent-enfant une seule fois (implexes compris). `cargo run -- --check --racine ID` affiche les mêmes nombres. L’anneau des descendants est inchangé.

## Preuves et déductions

Les niveaux reprennent la convention du projet :

- **A** : acte vu ;
- **B** : notice secondaire ;
- **C** : déduction.

L’onglet **Preuves** distingue trois lectures : les personnes sont classées selon leurs **propres événements**, les événements selon leurs preuves directes, et les relations parent/conjoint selon leurs preuves directes. Les catégories A, B, C, niveau non reconnu et sans preuve courante sont mutuellement exclusives.

Dans les arbres et anneaux, le badge **« lien A/B/C/?/— »** représente uniquement la preuve de la relation parent-enfant qui rattache la carte à sa branche. **« Union »** concerne un conjoint et **« racine »** n’hérite d’aucun lien. Une preuve de naissance ou de décès ne prouve donc pas une filiation. Les cartes utilisent A vert, B ocre, C bleu, niveau non reconnu violet, absence de preuve courante gris, toujours avec un libellé textuel.

Les preuves dont les notes commencent par **[RÉFUTÉ** — y compris les variantes de casse ou sans accent — sont exclues des niveaux courants. Elles restent dans l’historique du panneau de détails, explicitement étiquetées, et les cartes n’affichent que le niveau. La normalisation A/B/C est identique dans l’indice, les détails et `--check`.

Les dates et les lieux sont recopiés tels quels : l’application ne transforme pas un baptême en naissance, une inhumation en décès ou une date partielle en date certaine. Les événements et relations sans preuve courante sont signalés.

Les calculs suivants sont explicitement présentés comme des **déductions de niveau C** :

- tri de la frise par année extraite ;
- frères et sœurs déduits d’un parent commun ;
- chemin de parenté et libellé de cousinage ou d’alliance ;
- correspondance entre un libellé de lieu et une localisation GeoNames ;
- routes entre les lieux successifs d’une personne ;
- alertes de cohérence calculées à partir de dates suffisamment exactes.

Les alertes signalent une naissance après le décès du parent, un parent né après l’enfant ou un écart **entre années de naissance** hors des seuils de 16 à 60 ans. Elles conservent les dates brutes et les identifiants des événements et de la relation pour retrouver les sources ; les paires d’événements distinctes ne sont pas fusionnées. Elles ne corrigent rien automatiquement et ne déduisent ni fratries rapprochées, ni remariages, ni âges exacts.

Les homonymes géographiques ambigus ne sont **pas** placés arbitrairement. Les lieux non trouvés restent non localisés. Une coordonnée affichée n’est donc pas une preuve généalogique.

## Prérequis et lancement

- Rust 1.100 ou plus récent ;
- sous Windows, les outils de compilation MSVC C++ et le SDK Windows ;
- sous Linux, les dépendances graphiques indiquées dans la [documentation GPUI](https://gpui.rs/docs/installation/).

### Créer la base

Le dépôt ne contient aucune base : `arbre.db` reste chez vous (il est exclu par `.gitignore`). Vous pouvez créer une base vide directement depuis l’application (**Fichier › Nouvelle base…**), ou depuis la racine du dépôt avec Python 3.8 ou plus :

```bash
python recherche-genealogique/scripts/genealogie.py init arbre.db                      # base vide
python recherche-genealogique/scripts/genealogie.py importer mon_arbre.ged arbre.db    # export GEDCOM de votre arbre
```

Une base vide s’ouvre désormais sans erreur (écran **Base vide — 0 personne** et `--check` vert) ; pour parcourir les vues, importez ensuite un GEDCOM ou saisissez vos personnes avec les outils du dossier `recherche-genealogique`.

### Télécharger les lieux GeoNames

L’extrait français (environ 25 Mo) n’est pas versionné. Depuis ce dossier :

```bash
curl -L -o data/FR.zip https://download.geonames.org/export/dump/FR.zip
unzip -o data/FR.zip -d data        # PowerShell : Expand-Archive -Force data/FR.zip data
```

Sans lui, seule la carte est indisponible.

### Version Windows prête à l’emploi

La page des [versions](https://github.com/datamoc/genesearch/releases) propose un paquet `…-windows-x64.zip` avec le skill, l’exécutable et les lieux GeoNames. Décompressez-le, placez `arbre.db` dans le dossier et double-cliquez sur `arbre-gpui.exe`. Pour le construire vous-même : `python arbre-gpui/empaqueter.py`, depuis la racine du dépôt. Pousser une étiquette `vX.Y.Z` fait la même chose sur GitHub Actions et prépare une release en brouillon.

### Lancer

Depuis ce dossier :

```bash
cargo run --release
```

Sans chemin, l’application suit l’ordre de résolution indiqué plus haut (variable `CHEMIN_DB`, dernière base ouverte dans `arbre-gpui.json`, `arbre.db` à côté de l’exécutable ou dans les dossiers au-dessus, sinon écran d’accueil). Le chemin de la base et la personne initiale sont facultatifs :

```bash
cargo run --release -- ../arbre.db --racine 1
```

Dans la recherche, les huit premiers résultats sont proposés. **Entrée** sélectionne le premier ; un clic sur un résultat ou une carte ouvre cette personne.

## Icône de l’application

L’exécutable embarque un petit **arbre de V** (1, puis 2, puis 4 : une personne et ses parents, sur trois générations) aux couleurs de l’arc-en-ciel : `assets/logo.ico`, source vectorielle `assets/logo.svg`. Le `build.rs` l’insère dans les ressources Windows via `embed-resource` (compilateur `llvm-rc`) : barre de titre, barre des tâches et explorateur l’affichent au lieu de l’icône Rust par défaut. Pour le redessiner : modifier la géométrie dans `scripts/generer_logo_arbre.py` (script à la **racine du dépôt**) puis relancer `python scripts/generer_logo_arbre.py` (Pillow), qui régénère le SVG, les PNG et l’ICO multi-tailles.

## Carte entièrement hors ligne

L’application n’envoie aucune donnée familiale à un service de géocodage ; la carte n’effectue aucun accès réseau. Elle utilise une **projection Mercator avec échelle uniforme sur les deux axes** et centre le contenu au lieu de l’étirer ; le zoom agrandit ensuite l’ensemble sans déformer les formes. Les longitudes sont normalisées et les routes qui franchissent l’antiméridien sont scindées au lieu de tracer un trait à travers toute la carte. La carte lit uniquement :

- `data/FR.txt` : lieux habités et sites GeoNames de classes `P` et `S` ;
- `data/{CC}.txt` : autres pays cités par l’arbre, téléchargés à la demande ; pour les États-Unis, seules les localités (classe `P`) sont gardées ;
- `data/ne_110m_admin_0_countries.geojson` : frontières Natural Earth.

Si ces fichiers sont absents ou illisibles, les autres vues restent utilisables et la carte affiche l’erreur de chargement. `FR.zip` et `readme.txt` conservent la source et la notice de l’extrait ; ils ne sont pas nécessaires au rendu.

Sources et licences :

- **GeoNames**, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) : attribution requise, « Données géographiques : GeoNames, CC BY 4.0 » ;
- **Natural Earth**, [domaine public](https://www.naturalearthdata.com/about/terms-of-use/).

Les URL, tailles, modifications techniques et limites sont documentées dans [`data/ATTRIBUTION.md`](data/ATTRIBUTION.md).

## Lecture seule et écritures explicites

Pour toute la navigation, la base est ouverte avec `SQLITE_OPEN_READ_ONLY`, chargée en mémoire, puis la connexion est fermée. Seules deux actions utilisateur explicites (`src/services.rs`) ouvrent une connexion en écriture, dans une transaction unique journalisée dans `research_log` : la création d’une nouvelle base (**Fichier › Nouvelle base…**) et la définition de la personne racine (**Fichier › Définir la personne racine…**). **Sauvegarder une copie…** ne modifie pas la base d’origine.

Pour lire la base et afficher ses compteurs sans ouvrir de fenêtre :

```bash
cargo run -- --check
```

Le contrôle indique les totaux de toutes les lignes, puis les sous-ensembles réellement analysés : événements rattachés à une personne et relations parent/conjoint aux extrémités valides. Chaque couverture distingue A/B/C, niveau non reconnu et sans preuve courante. Il affiche aussi les alertes de cohérence, les géodonnées hors ligne et les correspondances de lieux. Ces compteurs sont des instantanés et dépendent du contenu de la base au moment de l’exécution.

## Serveur MCP (lecture, écriture à droits permanents et connecteur Filae)

Quand l’application tourne avec une base ouverte, un serveur **MCP** (Model Context
Protocol) démarre en tâche de fond sur `http://127.0.0.1:8765/mcp` (port modifiable par
la variable d’environnement `ARBRE_MCP_PORT`). Il s’arrête avec l’application ; un échec
de démarrage (port occupé…) ne bloque pas l’interface.

- **Authentification** : en-tête `Authorization: Bearer <jeton>`. Le jeton (32 octets
  aléatoires, hexadécimal) est généré au démarrage, conservé dans le coffre Windows
  (Credential Manager, service `arbre-gpui`, clé `mcp-token`) et dans le fichier
  `arbre-gpui.mcp-token` à côté de la base (non commité, voir `.gitignore`). La
  comparaison est à temps constant ; sans jeton valide, le serveur répond **401**.
- **Lecture seule structurelle** : chaque outil ouvre la base avec
  `SQLITE_OPEN_READ_ONLY`, requêtes paramétrées, entrées validées et bornées
  (textes ≤ 200 caractères, limites ≤ 100 lignes). Les recherches par nom ou lieu
  ignorent accents, majuscules et ordre des mots.
  Le serveur n’écoute que sur le loopback et rmcp filtre les hôtes (anti-DNS-rebinding).
- **Outils exposés** : lieux et récits (`get_chronique`), lecture de base (`base_stats`,
  `search_persons`, `get_person`, `search_full_text` (index FTS5),
  `list_events_at_place`, `get_source` (enrichie : lectures, affirmations et
  images), `get_affirmation`, `get_lecture`, `search_research_log`), parcours du
  graphe (`get_family`, `get_ancestors`, `get_descendants`,
  `find_relationship_path`, `audit_lignee`, `liens_a_prouver`), rapports
  (`list_affirmations` avec pagination et texte complet, `bilan_preuves`,
  `verifier_identite`, `controler_coherence`), outils Filae (`filae_sync_state` —
  machine à états de synchronisation, dernier rapport, progression —
  `filae_linked_persons` — personnes liées, GUID distants — et
  `filae_compare_person` — comparaison d'une personne liée avec sa fiche
  distante, réseau, session reprise du coffre Windows ; refus propre si une
  synchronisation tourne dans l'application ou si la session est absente),
  plus les outils d'**écriture à droit d'agent** (édition du graphe et des
  affirmations, jobs Filae asynchrones). La liste exhaustive et le détail de
  chaque outil sont dans `../recherche-genealogique/references/mcp.md`.
  Test réel : `python scripts/test_mcp_filae.py` (script à la racine du dépôt).
- **Catalogue des documents en ligne** : `chercher_documents`, `documents_a_lire`,
  `documents_etat`, `document_details` et `documents_journal`
  lisent `travail/documents.db` en `READ_ONLY` (chemin par défaut
  `<dossier de arbre.db>/travail/documents.db`, surcharge `ARBRE_DOCUMENTS_DB`).
  La recherche plain texte porte sur les textes déjà enregistrés dans `vues.texte`
  et ne lance aucun OCR ; un indice OCR ou index reste une piste, et la relecture
  de l’acte reste nécessaire pour la preuve. `enregistrer_document` met à jour
  les métadonnées ou une page lue, y compris
  `resultat=aucun_resultat`, sans déduire de niveau de preuve ; `importer_documents` fait de même par lot. Une
  image peut rester dans son archive (`F:/registre.zip!/image.jpg`) et `archive` note
  l'archive du document entier : voir `../recherche-genealogique/references/documents.md`. Cette écriture
  utilise le droit d’agent de l’application, mais son verrou, sa copie horaire et
  son journal `journal_documents` restent dans `documents.db`, séparé de `arbre.db`.
- **Jobs Filae asynchrones** (phase 3d, règle de Michel du 31/12/2026) : une
  action Filae longue ne bloque jamais un appel MCP. `filae_job_start`
  (écriture, droit d'agent requis) enfile un travail sur le tableau de jobs
  partagé et rend immédiatement un `job_id` ; le travail s'exécute sur un
  thread de fond (un seul worker par site). Opérations : `comparer_fiches` et
  `telecharger_documents` (option `force` pour ignorer la fenêtre de 7 jours),
  `envoyer_evenement_document` (phase 3c : `personne_id` + `evenement_id`
  local + `fichier` ; réutilise `send_event_and_document` — porte vie privée,
  unicité `filae_has_image`, cadence 10 s, audit `research_log`),
  `marquer_source` (phase 3c : `personne_id` + `media_guid` + `titre`,
  `evenement_id` local optionnel ; marque un média DÉJÀ présent chez Filae
  comme source inSource via `sync::marquer_source` — porte vie privée,
  appartenance du média vérifiée, liaisons et description conservées,
  audit `research_log`). 
  `filae_job_status` (lecture) donne la progression et le message de résultat ;
  `filae_job_cancel` (écriture) annule un job en file ou demande l'arrêt
  coopératif d'un job en cours. `sync_state` (lecture) donne l'état de Filae ou
  Geneanet, et `sync_control` (écriture) suspend (`suspend`), reprend (`resume`)
  ou arrête (`stop`) une synchro d'un site au prochain point de contrôle réseau,
  sans déconnexion. Garde-fous
  anti-chevauchement dans les deux sens : un job ne démarre pas pendant une
  synchro de l'application, et les boutons de la vue Filae refusent de lancer
  une synchro pendant qu'un job MCP tourne.

Exemple de configuration client (fichier `mcp.json` de type « streamable HTTP ») :

```json
{
  "mcpServers": {
    "arbre": {
      "url": "http://127.0.0.1:8765/mcp",
      "headers": { "Authorization": "Bearer COLLER_ICI_LE_JETON" }
    }
  }
}
```

Le jeton se lit dans le fichier `arbre-gpui.mcp-token` à côté de `arbre.db`.

### Phases 2/2b : outils d’écriture avec droits permanents par agent

Les outils d'**écriture** (32 au total) exigent un droit permanent par agent :
`enregistrer_lecture` (source + lecture + cibles person/events),
`ajouter_affirmation` (claim, certitude A/B/C — la certitude **A** « acte lu »
est refusée sans `lecture_id` liée) et `journaliser_recherche` (entrée
`research_log`) pour la base ; `detacher_branche`, `rattacher_branche`,
`valider_affirmation` (unique ou par lot), `contrer_affirmation`,
`rattacher_image`, `modifier_source`, `remplacer_lecture`, `ajouter_relation`, `creer_personne`,
`modifier_personne`, `ajouter_evenement`, `modifier_evenement`,
`supprimer_evenement`, `supprimer_personne`, `fusionner_personnes` et
`annuler_ecriture` pour les éditions ; `creer_lieu`, `modifier_lieu`,
`creer_recit`, `modifier_recit`, `relier_chronique`, `prouver_chronique`,
`illustrer_chronique` et `supprimer_chronique` pour les lieux et récits ; `filae_job_start` et
`filae_job_cancel` pour les jobs Filae et `sync_control` pour suspendre, reprendre
ou arrêter une synchro Filae/Geneanet ; `enregistrer_document` et
`importer_documents` pour le catalogue documents séparé.

Un nouvel outil d'écriture n'est pas couvert par un accord donné avant lui :
l'application redemande l'accord au premier appel.

Le flux d’une écriture est le suivant :

1. **Préparation sans effet de bord** : les paramètres sont validés et bornés
   (textes bornés, listes ≤ 50 identifiants, exactement une source…) ; aucun
   accès à la base n’a lieu à cette étape.
2. **Droit de l’agent** : l’agent est identifié par son `clientInfo.name`
   (handshake MCP). S’il détient un **droit permanent** pour l’outil,
   l’écriture s’exécute directement. Sinon, une modale « Autoriser un agent à
   écrire » s’ouvre une **seule fois** : l’utilisateur autorise l’agent (tous
   les outils MCP ou les scripts Python) ou refuse ; sans décision sous 180 s, la demande est refusée.
   Une notification MCP signale immédiatement cette attente à l’agent.
3. **Exécution sécurisée** (dans tous les cas) : verrou Windows « un seul
   writer » sur la base (miroir du verrou Python du socle, refus si un autre
   processus écrit), **au plus une sauvegarde par heure** dans
   `tmp/<base>_AAAAMMJJ_HHMMSS_avant-mcp-<outil>.db`, transaction unique, validation explicite des références, puis entrée `research_log` traçant l’écriture. Le chemin de
   la sauvegarde est retourné au client. Pour `enregistrer_document`, ces trois
   mécanismes (verrou, copie et journal) sont appliqués à `documents.db`, sans
   transaction entre les deux bases.

**Gestion des droits — onglet « Agents »** : les droits sont stockés dans
`<stem>.droits-agents.json` à côté de la base (format JSON partagé avec les
scripts Python, voir `scripts/droits_agents.py`, script à la **racine du dépôt**). L’onglet liste chaque agent
(nom, portées, date d’octroi, dernière utilisation) avec un bouton **Révoquer**
à effet immédiat, et permet d’autoriser un agent par son nom (portées « Outils
MCP » et/ou « Scripts Python »). Les scripts Python writers exigent la portée
« scripts » (nom d’agent : variable `ARBRE_AGENT` ou nom du script) — c’est le
remplacement du hash SHA-256 demandé à chaque écriture. Limites : les noms
d’agents sont **déclarés par les agents eux-mêmes** ; n’autorisez que des
agents que vous avez vous-mêmes lancés, et révoquez tout agent inconnu.

## Tests et vérifications

```bash
cargo fmt -- --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -- --check
```

Les **tests unitaires** (`cargo test`) couvrent notamment la lecture SQLite en lecture seule, la configuration atomique, le MRU (plafonné à 10 avec épinglage), la résolution du chemin au démarrage, la synchronisation de `data/schema.sql`, la création et la validation de base, la rotation GFS des sauvegardes, l’enregistrement de `racine_person_id`, l’import/export GEDCOM (`CONC`/`CONT`, aller-retour complet avec `_ROOT`/`QUAY`, masquage des vivants et notes, refus des `@xref@` en double sans écriture, fusion avec sauvegarde préalable), l’export Atlas HTML autonome et son masquage, l’export SVG de l’éventail, les chiffres honnêtes et familles de métiers, ainsi que les modèles historiques de vues, preuves, carte, actes et parenté. Ils vérifient les modèles et algorithmes ; le rendu, les dialogues natifs, les modales, le glisser-déposer et les gestes GPUI doivent aussi être contrôlés visuellement.

## Confidentialité

L’application est **locale** : elle affiche toutes les personnes de la base, y compris les personnes probablement vivantes (naissance récente ou marqueur `[PRIVÉ…]` / `#apriv`), sans masquage ni style distinct — frise, alertes, parenté, statistiques, carte et mur des actes compris. Le masquage des personnes probablement vivantes s’applique aux **exports et documents partagés** (scripts Python, règle 7 du skill `recherche-genealogique`), pas à cet écran.

Aucune vue partagée n’est fournie ; les captures et exports peuvent contenir des données familiales : ne les partagez pas sans anonymisation et autorisation.

## Organisation

- `src/config.rs` : configuration `arbre-gpui.json`, bases récentes (MRU) et résolution du chemin au démarrage ;
- `src/loading.rs` : splash screen statique pendant le chargement ;
- `src/startup.rs` : lecture SQLite en arrière-plan et reprise des connecteurs ;
- `src/services.rs` : validation, copie, rotation GFS et création de base à partir de `data/schema.sql` embarqué, écriture de `parametres.racine_person_id` et horodatage ISO ;
- `src/gedcom.rs` : import/export GEDCOM 5.5.1 (parseur `CONC`/`CONT`, restauration des niveaux, masquage des vivants et contrôle anti-fuite indépendant) ;
- `src/atlas.rs` : export Atlas HTML statique autonome et livrets factuels avec masquage obligatoire des vivants ;
- `src/model.rs` : chargement SQLite en lecture seule, `parametres.racine_person_id`, relations, recherche et preuves ;
- `src/mcp/` : serveur MCP — `auth.rs` (jeton), `tools.rs` (outils de lecture), `server.rs` (handler rmcp), `http.rs` (axum + transport), `preparation.rs` + `ecriture.rs` (outils d’écriture validés puis exécutés sous verrou avec sauvegarde), `droits.rs` (droits permanents par agent, phase 2b), `approbation.rs` (file de demandes d’autorisation UI), `verrou.rs` (verrou Windows un seul writer) ;
- `src/ui/agents_ui.rs` : onglet « Agents » (autorisation et révocation des droits d’écriture) ;
- `src/view_model.rs` : branches, placement par sous-arbres, indice de preuves, alertes de cohérence, frise, statistiques, fratries, chemins et parenté ;
- `src/records.rs` : actes lus, année, type et images locales ;
- `src/geo.rs` : géodonnées locales et correspondances de lieux ;
- `src/ui.rs` : état, vue Famille, zoom et déplacement ;
- `src/ui/database.rs` : menu Fichier, dialogues natifs ouvrir/créer, glisser-déposer, écran d’accueil, base vide et sélection de la personne racine ;
- `src/ui/gedcom_ui.rs` : modales et rapports d’import/export GEDCOM ;
- `src/ui/shell.rs` : mise en page, navigation, recherche et raccourcis ;
- `src/ui/details.rs` : panneau de détails et preuves ;
- `src/ui/theme.rs` : couleurs, polices et composants communs ;
- `src/ui/views.rs` : arbres et anneau des descendants ;
- `src/ui/views/place.rs` : lieux de la carte et panneau d’un lieu ;
- `src/ui/views/records.rs` : mur des actes et page d’un acte ;
- `src/ui/views/fan.rs` : éventail des ancêtres ;
- `src/ui/views/tools.rs` : frise, statistiques, preuves et alertes, parenté et carte Mercator ;
- `src/portable.rs` : recherche des fichiers autour de l’exécutable et messages sous Windows ;
- `empaqueter.py` : paquets d’une version ;
- `src/main.rs` : arguments, contrôle `--check` et création de la fenêtre.
