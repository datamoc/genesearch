# film-papier

Raconter une histoire de famille en papier découpé, avec Blender. Ce dossier contient une bibliothèque de costumes, de drapeaux, de signes religieux, d'objets et de décors, et les principes suivis pour s'en servir honnêtement.

Tout s'ouvre **directement dans Blender**. Python est facultatif : il sert à fabriquer beaucoup de scènes d'un coup.

| Fichier | Contenu | Planche |
|---|---|---|
| `bibliotheque/costumes.blend` | 44 costumes de 1769 à 2002, 19 coiffures, 2 plumes à mettre en main | [costumes](planches/costumes.jpg), [coiffures](planches/coiffures.jpg) |
| `bibliotheque/symboles.blend` | 6 drapeaux, 11 signes religieux | [symboles](planches/symboles.jpg) |
| `bibliotheque/objets.blend` | 17 objets : plumes, encriers, registre, valise, outils… | [objets](planches/objets.jpg) |
| `bibliotheque/decors.blend` | maisons, arbres, église, sacristie, mairie, prêtre, maire | [décors](planches/decors.jpg) |
| `papier/scenes.py` (par script seulement) | atelier de charron, rue et fiacre, maison de pierre, berceau, charrette, accordéon, confettis, lignée, arbre en éventail | [scènes](planches/scenes.jpg) |

![Costumes](planches/costumes.jpg)

## S'en servir dans Blender

1. *Édition > Préférences > Chemins de fichiers > Bibliothèques d'assets* : ajouter le dossier `bibliotheque`.
2. Ouvrir un éditeur *Navigateur d'assets*, choisir la bibliothèque, puis glisser un élément dans la scène.
3. Pour animer un personnage, l'ajouter en décochant l'option d'instance de collection, puis sélectionner son armature et passer en *mode Pose*. Tous les personnages ont le même squelette : une animation passe de l'un à l'autre.

Un costume se retouche dans `costumes.blend`. Les scènes construites ensuite avec `papier` reprennent la retouche ; celles déjà enregistrées gardent leur copie.

Les fichiers ont été faits et essayés avec Blender 5.3.1, sous Windows seulement.

## S'en servir par script

```
blender -b -P exemples/mariage_1843.py
blender -b mariage_1843.blend -P outils/rendu.py -- t images 50 1 30 90
```

```python
personnage('Marié', 'h1843', x=-1.6)                       # le costume tel quel
personnage('Frère', 'h1843/4f5a45/353d2f/6b6250', x=-1)    # recoloré : haut, ombre, bas
personnage('Témoin', 'b1843', x=1.6, flip=True, chap=False) # tête nue, tourné vers la gauche
```

![Scènes](planches/scenes.jpg)

`exemples/rue_et_ateliers.py` montre ces décors. L'arbre en éventail (`eventail`) prend un simple dictionnaire `{personne: [père, mère]}` ; il fait ressortir une ou deux lignes et estompe le reste.

### Marcher sans glisser

```python
p = personnage('Passant', 'h1874', x=-2.6)
vit(p, 0, 6); marche(p, 0, 6, -2.6, 2.2)          # jupe=True pour une robe : pas plus courts
```

- **La distance commande les jambes.** Le pied posé ne bouge pas par rapport au sol, le corps passe au-dessus. Le fiacre suit la même règle : roues et sabots avancent avec lui.
- **Pas de marche à reculons :** le script s'arrête si le personnage ne va pas là où il regarde.
- **Trop loin pour le temps donné ?** Il part de plus près, plutôt que de courir.
- **Vérifier avant le rendu :** `blender -b scene.blend -P outils/controle_pieds.py` mesure les semelles dans le fichier et signale chaque marche « OK » ou « A REVOIR ».

### Retoucher en SVG, sans ouvrir Blender

```
blender -b scene.blend -P outils/exporter_svg.py -- svg     un dessin par plan
blender -b -P outils/exporter_svg.py -- svg                 un dessin par élément de la bibliothèque
python outils/comparer_svg.py svg                           la liste des retouches
```

1. Ouvrir un dessin de `svg/a_modifier` dans Inkscape, le retoucher, l'enregistrer sous le même nom.
2. `comparer_svg.py` dit ce qui a changé : « avant-bras : tournée de -42.7° autour de (626, 585) », couleur, texte, ordre des pièces…
3. Reporter ces changements dans le script de la scène. Ce report se fait à la main, ou par un assistant : un plan est une image arrêtée, il ne dit pas comment le geste commence ni finit.

Le papier, les ombres et la police exacte n'apparaissent pas dans le SVG. Les dessins contiennent les images de la scène, actes et photos compris : ne pas les partager sans y penser.

## Principes

### 1. Dire ce que l'on sait
- **Trois niveaux, jamais mélangés :** ce que dit l'acte, le contexte historique vérifié, les hypothèses. Une hypothèse s'annonce à voix haute (« l'acte ne le dit pas »).
- **Le papier découpé montre que la scène est reconstituée.** Les visages restent simples et inventés. Seuls les actes, les signatures et les photos sont authentiques, et on les montre tels quels.
- **On ne retouche pas le visage d'une personne réelle.** Recadrer ou zoomer suffit.
- **Une gravure ou une carte postale ancienne est datée et créditée à l'écran.** Si elle ne montre pas le lieu exact, on le dit.

### 2. Habiller juste
- **Partir de la personne :** métier, âge, deuil, saison, ville ou village. Une mode de Paris n'arrive pas la même année au village.
- **Chercher une source avant de dessiner,** et noter ce qui reste supposé (tableau ci-dessous).
- **Garder une couleur par personne ou par branche.** Le spectateur suit ainsi quelqu'un d'une scène à l'autre, même quand la mode change.
- **Tête nue à l'intérieur** pour les hommes, coiffées pour les femmes jusqu'au début du XXe siècle.
- **Les objets datent autant que les habits :** plume d'oie, puis porte-plume, puis stylo.

### 3. Drapeaux et signes religieux
- **Un drapeau a des dates.** Celui de 1871 ne convient pas en 1940.
- **Changer le drapeau, pas les gens,** suffit à montrer une frontière qui se déplace.
- **Pas de croix gammée dans la bibliothèque.** Un mât nu et une date disent l'annexion. C'est un choix, chacun peut en faire un autre.
- **Le signe religieux suit l'acte.** La bibliothèque est catholique parce que les registres utilisés l'étaient. Pour une famille protestante, juive ou d'une autre confession, il faut ajouter les signes justes, pas adapter ceux-ci.

### 4. Construire le film
- **La voix est l'horloge.** Une phrase par fichier son ; les images se calent dessus. On peut alors changer de voix sans refaire le film.
- **Une idée par plan,** et un texte à l'écran que l'on ne lit pas à voix haute.
- **Les étiquettes ne cachent ni un visage ni un autre nom.** On le vérifie sur des planches d'images avant le rendu complet.
- **Les images animées d'époque restent courtes,** au service du papier découpé.

### 5. Protéger les personnes
- **Rien de familial dans ce dossier :** ni nom, ni acte, ni photo, ni film.
- **Accord des personnes vivantes** avant de montrer leur image ou leur nom.
- **Un fichier Blender garde des chemins de votre ordinateur,** donc souvent votre nom. Lancer `blender -b -P fabrique/nettoyer.py` avant de partager la bibliothèque.

### 6. Dessiner un nouvel élément
- Des formes simples, à plat, de face ou de profil, en cinq à dix pièces.
- La profondeur vient de l'écart entre les feuilles : un centimètre entre deux pièces, et une vraie ombre.
- Une matière par couleur, nommée `papier_` suivi du code de la couleur.
- Un personnage regarde vers la droite ; on le retourne au besoin.
- Un élément = une collection marquée comme *asset*, avec une description et un catalogue.

## Ce qui est vérifié, ce qui ne l'est pas

| Élément | État | Source |
|---|---|---|
| Mariées en couleur au village ; le blanc vient des villes au XIXe siècle | appuyé par une synthèse | [Universalis](https://www.universalis.fr/encyclopedie/mariage-histoire-du-costume/) |
| Plume métallique à la place de la plume d'oie, second tiers du XIXe siècle | appuyé par une étude | [Études touloises](https://etudes-touloises.fr/archives/159/ET159art4.pdf) |
| Infanterie française de 1914 : képi rouge sous un manchon bleu ; bleu horizon répandu dans le courant de 1915 | appuyé, dates exactes discutées | [Musée de l'Armée](https://www.musee-armee.fr/fileadmin/user_upload/Ressources_pedagogiques/2025/FicheObjet_FantassinVF.pdf) |
| Écharpe tricolore à glands d'or (décret de 1852) | appuyé | [Protocole à l'usage des maires](https://www.doubs.gouv.fr/index.php/contenu/telechargement/35391/220642/file/Protocole%20%C3%A0%20l'usage%20des%20maires%20-%20Minist%C3%A8re%20de%20l'Int%C3%A9rieur%20-%20Septembre%202015.pdf) |
| Costumes de village en Moselle et en Aveyron, XVIIIe et XIXe siècles | **supposés** : aucune source régionale trouvée | à chercher : Musée lorrain, inventaires après décès |
| Uniformes allemands, 1870, chemin de fer, garçon d'hôtel, sidérurgie | **à vérifier** : dessinés de mémoire | – |

Ces sources ont été repérées par recherche et lues en extrait, pas étudiées en entier. Les silhouettes sont des évocations, pas des reconstitutions de musée. Les corrections sont bienvenues, avec leur source.

## Contenu du dossier

- `bibliotheque/` : les fichiers Blender, qui font référence.
- `papier/` : le module Python (plans, gestes, décors, encre, chargement des éléments).
- `outils/` : `rendu.py`, rendu par lots qui reprend où il s'est arrêté, et `controle_pieds.py`, qui vérifie les marches.
- `exemples/` : deux scènes complètes, avec des personnes fictives.
- `fabrique/` : les scripts qui ont créé la bibliothèque. Ils refusent d'écraser un fichier existant, pour protéger vos retouches.

Licence MIT, comme le reste du dépôt.
