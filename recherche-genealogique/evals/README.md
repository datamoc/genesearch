# Evals du skill recherche-genealogique

`evals.json` est un **dataset de spécification** (version 1) : chaque eval
associe un `prompt` à une `expected_output` décrite en français. Les evals
testent la méthode du skill (niveaux de preuve, confidentialité des vivants,
rebase, contrôles post-fusion) — les evals 8 à 10 décrivent des mécanismes du
dépôt genesearch au-delà du package.

## Harnais minimal

`run_evals.py` (bibliothèque standard, aucun appel réseau) :

```
python evals/run_evals.py valider           # vérifie la structure du dataset
python evals/run_evals.py preparer DOSSIER  # écrit prompt.md + criteres.md par eval
```

## Usage d'une eval

1. `valider` le dataset, puis `preparer` un dossier de travail.
2. Soumettre `prompt.md` à un assistant (ou le lire à un juge humain).
3. Comparer la réponse à `criteres.md` : un **juge LLM** ou un humain note si
   la réponse satisfait la sortie attendue. Le harnais ne juge pas lui-même.

Les evals ne sont pas des tests unitaires : elles ne s'exécutent pas sans
assistant ni juge.
