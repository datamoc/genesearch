# Schéma v0.15.0 : lieux, faits partagés et récits

Extension additive de la v0.14.0 (`scripts/schema_v0150.sql`). Aucune table ni
colonne existante n'est modifiée ; `schema.sql` reste en v0.14.0 et identique à la
copie embarquée dans arbre-gpui.

## Où ranger une information

| Information | Table |
|---|---|
| Fait d'une seule personne (naissance, mariage, décès, métier) | `events`, comme avant |
| Fait partagé, fait d'un lieu, récit (bataille, pèlerinage, incendie) | `stories` |
| Qui y a pris part, et à quel titre | `story_people` |
| Où cela s'est passé, étapes comprises | `story_places` |
| Événement déjà saisi, cité par un récit | `story_events` |
| Maison, château, hameau, commune | `places` + `place_details` |
| Qui a habité, possédé ou construit un lieu | `person_places` |
| Images d'un lieu ou d'un récit | `media_places`, `media_stories` |
| Preuves de tout ce qui précède | `chronicle_evidence` |

Lecture : `chronique_lieux` (histoire d'un lieu) et `chronique_personnes` (vie
d'une personne), à trier par `date_min`.

## Règles

- Niveau A : lecture (`reading_id`) obligatoire. Niveau B : source ou lecture
  obligatoire. Une tradition familiale non prouvée se note C, type `tradition`.
- Types de lieux, types de récits et rôles sur un lieu : listes fermées, à étendre
  par une ligne dans `place_kinds`, `story_kinds` ou `place_roles`.
- Supprimer une personne ou un lieu encore cité est refusé. Une fusion doit
  d'abord reporter `story_people.person_id` et `person_places.person_id`.
- `published` vaut 0 par défaut. Avant tout export, exclure les personnes vivantes
  et l'adresse (`place_details.address`) des lieux qu'elles occupent.

## Écrire un récit

Application ouverte : outils MCP (`mcp.md`). Application fermée :

```
python scripts/genealogie.py recits arbre.db creer-lieu --nom "Moulin du Bas" --type moulin
python scripts/genealogie.py recits arbre.db creer --titre "L'incendie du moulin" --type incendie --date 1783 --fichier-texte recit.txt
python scripts/genealogie.py recits arbre.db relier --recit 1 --lieu 1
python scripts/genealogie.py recits arbre.db relier --recit 1 --personne 12 --role meunier
python scripts/genealogie.py recits arbre.db prouver recit 1 --affirmation "Incendie en 1783" --certitude B --source 4
python scripts/genealogie.py recits arbre.db lieu 1
```

Les deux voies appliquent les mêmes refus (preuve A sans lecture, lieu encore
cité, type inconnu…). À plusieurs agents, lance `recits` sur le `work.db` d'un
`checkout`, puis fusionne.

## Migration

```
python scripts/genealogie.py migrer7 arbre.db --essai
python scripts/genealogie.py migrer7 arbre.db
```

Arrêter d'abord les agents qui écrivent. Une sauvegarde est faite avant écriture.

## Limites connues

- Dans arbre-gpui, la vue « Lieux et récits » est en lecture ; l'écriture passe
  par le connecteur MCP ou par `recits`.
- Une écriture de `recits` ne s'annule pas par `annuler_ecriture` : il reste la
  copie faite avant `modifier` et `supprimer`.
- Les dates au format GEDCOM sans ligne dans `event_date_bounds` n'ont pas de
  `date_min` : les vues SQL `chronique_*` ne les trient pas. arbre-gpui, lui,
  lit la date écrite.
- Un export GEDCOM ne contient pas les récits.
- L'index plein texte ne contient ni lieux ni récits. L'outil MCP
  `search_full_text` les cherche à part ; les scripts, non.
