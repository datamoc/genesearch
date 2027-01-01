# Travail parallèle avec plusieurs agents

La commande `agents` permet à des agents **coopératifs et locaux** de lire la même
base tout en préparant leurs écritures dans des copies séparées. Elle ne contacte
aucun service externe et ne change pas les règles de preuve, de confidentialité,
de téléchargement ou de publication.

## Modèle de sécurité

- Les lectures partagées se font directement sur la base canonique.
- Tout outil qui écrit doit recevoir le `work_path` d'un checkout, jamais la base
  canonique.
- Une fusion compare l'instantané de base, la copie de l'agent et la base actuelle,
  puis applique seulement les changements non contradictoires dans une transaction
  `BEGIN IMMEDIATE`.
- Une sauvegarde SQLite est créée avant toute fusion réelle.
- Les conflits, contraintes SQL et changements de schéma provoquent un rollback.
  Il n'y a **aucune réattribution automatique d'identifiant** et aucune fusion
  automatique d'homonymes.
- Les verrous coordonnent des agents coopératifs sur le même système de fichiers.
  Ce ne sont pas une barrière contre un processus local malveillant.

Les copies, sauvegardes et journaux sont dans `agents/.coordination/`, déjà ignoré
par Git. Ils contiennent des données familiales : ne les publiez et ne les envoyez
pas à un tiers. Le masquage des personnes vivantes reste obligatoire dans tout
export ou document partagé.

## Workflow complet

### 1. Réserver le travail

Les ressources acceptées sont `question:ID`, `site:hote` et `browser:profil`.
Le TTL est en secondes, 900 par défaut.

```sh
python scripts/genealogie.py agents arbre.db lock acquire alice question:12 --reason "Vérifier le décès"
python scripts/genealogie.py agents arbre.db lock acquire alice site:archives.aveyron.fr
python scripts/genealogie.py agents arbre.db lock acquire alice browser:chrome-profile
python scripts/genealogie.py agents arbre.db locks
```

Une seconde acquisition immédiate sur une ressource fraîche est refusée. Pendant
un long travail, renouveler le verrou avant son expiration :

```sh
python scripts/genealogie.py agents arbre.db lock heartbeat alice question:12 --ttl 900
```

Un verrou expiré peut être récupéré par la prochaine acquisition. Seul le proprié-
taire nommé peut le renouveler ou le libérer normalement. À la fin :

```sh
python scripts/genealogie.py agents arbre.db lock release alice question:12
python scripts/genealogie.py agents arbre.db lock release alice site:archives.aveyron.fr
python scripts/genealogie.py agents arbre.db lock release alice browser:chrome-profile
```

Ces verrous ne donnent aucune permission d'accès. Les robots.txt, captchas,
comptes, cadences et accords humains restent applicables. En particulier, la
cadence IIIF partagée de `consulter.py` et la limite Filae d'un document toutes les 10 secondes
ne sont pas remplacées par ce mécanisme.

### 2. Créer une copie de travail

```sh
python scripts/genealogie.py agents arbre.db checkout alice --json
python scripts/genealogie.py agents arbre.db status alice --json
```

La sortie JSON contient `checkout_id`, `base_path` et `work_path`. `base.db` est
l'instantané immuable de comparaison ; `work.db` est la copie dans laquelle
l'agent travaille. Si plusieurs checkouts sont actifs, ajouter `--checkout ID`
aux commandes `status` et `merge`.

### 3. Travailler sur la copie

Utiliser le `work_path` affiché avec les outils existants, par exemple :

```sh
python scripts/research.py /chemin/affiche/work.db journal --base "AD test" --requete "Martin" --operateur alice
python scripts/claims.py /chemin/affiche/work.db lire 1 --scan 17 --transcription "Texte lu" --lecteur alice
```

Les autres agents peuvent pendant ce temps lire la base canonique et travailler
dans leurs propres copies. Les verrous de question évitent aussi de dupliquer une
même recherche.

### 4. Simuler puis fusionner

```sh
python scripts/genealogie.py agents arbre.db merge alice --essai --json
python scripts/genealogie.py agents arbre.db merge alice --json
python scripts/genealogie.py agents arbre.db verify-log --json
```

`--essai` calcule les insertions, mises à jour, suppressions et conflits sans
écrire dans la base, sans sauvegarde et sans événement de journal. La fusion
réelle crée une sauvegarde dans `agents/.coordination/.../backups/`. Un chemin
explicite peut être fourni avec `--backup COPIE.db` ; il ne doit pas exister.

Le journal `merge-log.jsonl` est en ajout pendant le fonctionnement normal. Une
fusion écrit d'abord `prepared` avant l'application, enregistre le hash
`expected_after_hash` avant le commit, puis écrit `merged` après le commit. Les deux
événements partagent le `merge_id` mais ont des `event_id` distincts. Chaque
événement est chaîné au précédent par SHA-256 ; `verify-log` détecte une corruption
accidentelle, une ligne tronquée ou une rupture de chaîne. Une réécriture malveillante
avec hashes recalculés n'est pas un modèle de menace couvert. Les opérations
journalisées contiennent la table, l'action et la clé, pas une seconde copie complète
des valeurs familiales.

Chaque ajout revalide toute la chaîne sous le registre global : c'est volontaire pour
ne jamais prolonger un journal invalide, mais le coût croît avec la taille du journal.
Le verrou de thread est en outre commun à toutes les bases du processus. Sur un très
long historique, prévoyez une maintenance humaine plutôt que de désactiver cette
vérification.

Après chaque fusion réussie, une purge automatique libère le disque :

- `base.db` et `work.db` du checkout fusionné sont supprimés ; `meta.json` et le
  journal restent ;
- parmi les sauvegardes automatiques (`*.avant-merge-*.bak`), sont gardées les 3 plus
  récentes, la dernière de chacun des 7 derniers jours, et celles dont dépend un
  checkout non fusionné (`merging`, `uncertain`).

Les checkouts non fusionnés ou abandonnés et les copies faites avec `--backup` ne sont
jamais purgés : leur suppression reste à la charge de l'utilisateur. Le résultat JSON
donne le bilan dans `purge` ; un échec de purge n'annule pas la fusion. Sur Unix, le remplacement atomique ne fait pas de `fsync` du répertoire :
pour une durabilité physique après crash du système, conservez aussi une sauvegarde
externe adaptée à votre politique de confidentialité.

### 5. Libérer les ressources

Après une fusion réussie ou un abandon, libérer les verrous de question, site et
navigateur encore détenus. Le verrou interne `@merge` est géré automatiquement :
les fusions coopératives attendent jusqu'à 60 secondes avant d'échouer. L'attente du
registre technique est bornée séparément (60 secondes par défaut) : une forte
contention peut donc retarder même une acquisition de ressource demandée sans attente,
sans créer de deadlock.

## Règles de fusion

La comparaison se fait **par ligne entière**, avec la clé primaire ou, à défaut,
un index unique dont les colonnes sont non nulles.

| Situation | Résultat |
|---|---|
| Seul l'agent a changé la ligne | changement appliqué |
| Seul la base actuelle a changé | changement distant conservé |
| Les deux ont produit la même ligne | aucune opération supplémentaire |
| Les deux ont changé la ligne différemment | conflit, rollback |
| Deux insertions différentes réutilisent la même clé | conflit, aucun remapping d'ID |
| Collision d'une contrainte UNIQUE avec une autre clé | erreur SQL, rollback |
| Violation de clé étrangère ou d'intégrité | erreur, rollback |
| Schéma différent entre base, copie et canonique | refus, nouveau checkout requis |
| Table modifiée sans clé fiable | refus, fusion manuelle requise |

`readings` et `claims` protègent les lignes déjà présentes dans l'instantané de
base : leurs modifications et suppressions, locales ou distantes hors coordination,
sont des conflits. Une correction utilise un nouvel ID avec `supersedes`, comme
dans les outils `claims.py`. Les insertions de nouvelles lectures et de nouveaux
claims restent possibles.

Toute modification locale ou distante de `schema_version` est également un conflit. Les
migrations se font manuellement, agents arrêtés et verrous libérés, puis chaque
agent crée un nouveau checkout. Ne migrez pas une copie pendant qu'elle doit être
fusionnée.

`recherche_fts` et ses tables ombre ne sont pas fusionnées ligne par ligne : l'index
est reconstruit après l'application. Une autre table virtuelle n'est pas prise en
charge. Les instantanés `base`/`work` utilisent chacun une transaction de lecture ;
leurs hashes sont revérifiés juste avant le commit. Si la copie change pendant la
fusion, la transaction est annulée. **Aucun agent ne doit modifier `base.db` ou
`work.db` pendant `merge`** : la petite fenêtre entre la dernière revérification et
le commit repose sur cette discipline coopérative, pas sur un verrou SQLite retenu
sur ces deux fichiers. Les instantanés sont lus en mémoire ; une base exceptionnellement
grande peut nécessiter une sérialisation manuelle. Un arrêt brutal pendant `checkout`
peut laisser un répertoire sans `meta.json` ; il est ignoré par `status` et ne doit
être supprimé manuellement qu'après vérification qu'aucun checkout n'y est actif.

## Conflits et incidents

### Conflit ordinaire

La base canonique reste inchangée et le checkout reste `active`. Le résultat donne
la table, la clé et la raison (`concurrent`, `immutable` ou `schema_version`).
Une collision UNIQUE/FK peut aussi être signalée comme erreur SQLite ; la
sauvegarde créée avant l'application est conservée.

1. Conserver la copie et lire le conflit dans le journal.
2. Comparer les sources et décider humainement de la version ou des deux versions.
3. Ne jamais fusionner deux personnes sur le seul nom.
4. Abandonner l'ancien checkout après inspection, en créer un nouveau et réappliquer
   seulement le changement validé, avec un ID distinct si nécessaire.

### États d'un checkout

- `active` : travail ou nouvelle fusion possible ;
- `merging` : fusion en cours, ou interruption pendant la préparation/le commit ;
- `uncertain` : erreur pendant ou après une tentative de commit ; la canonique a
  pu changer ;
- `merged` : fusion terminée, bases du checkout purgées ;
- `abandoned` : copie conservée mais fusion interdite.

**Ne lancez pas `merge` directement sur un checkout `merging` ou `uncertain`.**
Après un arrêt brutal ou une erreur post-commit :

1. arrêtez les autres écrivains et relevez les verrous ;
2. lancez `verify-log` et inspectez `status`, la sauvegarde, `base.db` et `work.db`
   en lecture seule ;
3. demandez la récupération explicite :

```sh
python scripts/genealogie.py agents arbre.db recover alice CHECKOUT_ID --json
```

`recover` compare le journal et les hashes. `resolution: "reset"` signifie que la
canonique est restée exactement au hash `before` : le checkout redevient `active`
et la fusion peut être rejouée. `resolution: "merged"` signifie que le commit est
prouvé par le hash `expected_after_hash` ou par un événement `merged` : le journal est
complété si nécessaire et le checkout devient `merged`, sans rejouer les écritures.
Dans le cas `merged`, le hash actuel doit aussi correspondre à l'état final reconstruit
par toute la chaîne, y compris d'éventuelles fusions légitimes postérieures. Une
modification externe fait échouer la récupération tant qu'aucune tentative journalisée
ne l'a ensuite observée et résolue ; si une fusion ultérieure l'observe, ce nouvel état
devient la référence, sans masquer les conflits `immutable_remote` ou `schema_version`.
Dans cette reconstruction, un
nouveau `prepared` réancre la chaîne sur le hash qu'il a réellement observé. Les
récupérations peuvent se terminer dans un ordre différent : chaque `merged` ou
`aborted` réancre aussi le hash observé, mais seul un événement au même `merge_id`
clôt le `prepared` en attente. Un `prepared` orphelin en fin de journal reste incertain.
Un crash entre commit et `merged` ne peut donc plus empoisonner définitivement les
récupérations ultérieures, sans deviner le résultat du crash.
Si les hashes ne prouvent rien, `agents.recovery_required` impose une inspection humaine
et marque qu'une tentative de récupération a eu lieu. Un propriétaire dont le PID est
mort est détecté ; un verrou orphelin sans `owner.json` devient récupérable après 60
secondes. Toute récupération réussie (`reset` ou `merged`) efface ce marqueur : un
nouvel incident exigera une nouvelle tentative avant `abandon --forcer`.

En cas de doute persistant après cette tentative, seul un `abandon --forcer` explicite
est possible ; repartez ensuite d'un checkout neuf. Ne supprimez ni sauvegarde ni
journal. Une restauration de la canonique reste une opération humaine séparée. La base
SQLite et les métadonnées locales ne forment pas une transaction unique ;
`prepared`/`merged` et `recover` évitent justement de rejouer une écriture incertaine.

### Réparer un suffixe de journal tronqué

Un journal invalide bloque les ajouts et les fusions. Après avoir inspecté le fichier
et conservé une copie externe si nécessaire, la réparation explicite est :

```sh
python scripts/genealogie.py agents arbre.db repair-log --accepter-reparation --json
python scripts/genealogie.py agents arbre.db verify-log --json
```

`repair-log` prend le verrou `@merge`, refuse toute corruption au milieu suivie
d'événements valides, et ne tronque que le **suffixe final invalide**. Sans
`--accepter-reparation`, il n'écrit rien. Avant la réparation, le fichier corrompu
complet est copié dans `backups/merge-log.jsonl.avant-reparation-...bak`, ou vers le
chemin neuf fourni avec `--backup`. Le préfixe valide est remplacé atomiquement, puis
un événement chaîné `repair` indique la ligne invalide, le nombre d'octets retirés et
la sauvegarde. La copie corrompue doit être conservée pour l'audit ; ne réinjectez pas
son suffixe sans revue humaine.

## Abandon et commandes

```sh
python scripts/genealogie.py agents arbre.db abandon alice CHECKOUT_ID
python scripts/genealogie.py agents arbre.db abandon alice CHECKOUT_ID --forcer
python scripts/genealogie.py agents arbre.db recover alice CHECKOUT_ID --json
python scripts/genealogie.py agents arbre.db status alice --json
python scripts/genealogie.py agents arbre.db locks --json
python scripts/genealogie.py agents arbre.db verify-log --json
python scripts/genealogie.py agents arbre.db repair-log --accepter-reparation --json
```

L'abandon conserve les copies et ajoute un événement au journal. L'état `abandoned`
est enregistré **avant** l'événement : un crash peut donc perdre l'événement d'audit,
mais ne peut pas laisser le checkout réactivable. Un checkout `active` peut être
abandonné directement. Pour `merging` ou `uncertain`, il faut d'abord exécuter
`recover` ; si celle-ci échoue avec `agents.recovery_required`, seul `abandon --forcer`
est ensuite accepté. L'ancien checkout ne peut jamais être rejoué.

Aliases : `coordonne` et `parallel`. Toutes les commandes acceptent `--json` pour
un autre agent ou un script. Codes de sortie : 0 = succès, 1 = erreur, 2 = usage,
3 = conflit de fusion. Les noms d'agents sont limités à `[A-Za-z0-9._-]` et les
`checkout_id` à 32 caractères hexadécimaux, sans traversée de répertoire.

## Vérification

```sh
python scripts/test_coordination.py
```

Les 48 tests hors ligne couvrent notamment les fusions disjointes, les conflits,
les courses entre threads **et entre processus**, les doubles ID, les changements de
classe de clé, les contraintes UNIQUE/FK, les lectures et claims immuables locales et
distantes, les verrous orphelins et leur expiration, le heartbeat, le timeout du
registre, les erreurs Windows de partage fichier, les journaux tronqués ou altérés,
leur réparation avec sauvegarde, les traversées de chemin, les abandons incertains,
les `prepared` orphelins, les récupérations entrelacées et quatre crash réels de
processus avec `os._exit` autour du commit et de l'abandon. Ils utilisent uniquement des bases temporaires.
