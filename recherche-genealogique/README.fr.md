# Recherche généalogique assistée

English: [README.md](README.md) (version pour GitHub) · Deutsch : [README.de.md](README.de.md)

Méthode et outils pour mener une enquête généalogique **avec ou sans IA** : sources nommées, niveaux de certitude (A acte lu · B notice ou arbre · C déduction), base locale, validation rapide des preuves, rapport PDF, sauvegarde et republication d'arbres (Geneanet et logiciels via GEDCOM).

*Method and tools for genealogy research, with or without an AI assistant. The guide is written in French for French and Alsace-Moselle sources; the scripts and the evidence model work for any country.*

## Avec un assistant IA

| Votre outil | Comment l'utiliser |
|---|---|
| Un assistant qui lit le format `SKILL.md` (par exemple Claude Code et d'autres assistants de code) | Copier ce dossier dans le dossier des skills de l'outil (voir sa documentation pour l'emplacement) |
| Un assistant qui lit `AGENTS.md` | Garder ce dossier dans le projet : `AGENTS.md` renvoie vers les autres fichiers |
| ChatGPT, Gemini, Mistral, Copilot ou un modèle local, en conversation | Coller `PROMPT-UNIVERSEL.md` (version complète ou version courte) dans les instructions personnalisées, un GPT, un Gem ou le message système |
| Claude.ai | Importer le paquet `.skill` (Paramètres, capacités) |

Ce que l'assistant peut faire dépend de ses capacités : conversation seule, document partagé, ou poste de travail avec exécution de commandes. Il s'adapte (`references/environnements.md`).

## Sans IA : les scripts seuls

Prérequis : Python 3.8 ou plus récent (testé avec 3.13). Aucune installation, sauf `pip install reportlab` si vous voulez le PDF.

```
python scripts/genealogie.py init arbre.db                      # crée la base
python scripts/genealogie.py importer mon_arbre.ged arbre.db    # charge un export GEDCOM
python scripts/genealogie.py analyse arbre.db stats             # état de l'arbre
python scripts/genealogie.py analyse arbre.db tache --racine "Prénom NOM"   # tâche du jour
python scripts/genealogie.py analyse arbre.db parente "A" "B"   # lien de parenté entre deux personnes
python scripts/genealogie.py valider arbre.db --racine "Prénom NOM" --lecteur "Votre prénom"   # validation des preuves dans le navigateur
python scripts/genealogie.py rapport arbre.db rapport.pdf       # PDF des preuves et des questions ouvertes
python scripts/genealogie.py devolution arbre.db "Défunt" # héritiers possibles par ordre (droit français, indicatif)
python scripts/genealogie.py exporter arbre.db arbre_exporte.ged     # personnes probablement vivantes masquées
python scripts/genealogie.py geneanet arbre.db sauvegarde.gw arbre_maj.gw   # fichier à charger dans Geneanet (sauvegarde.ged à côté)
python scripts/genealogie.py comparer arbre.db sauvegarde.gw --limite 50 --details  # liens GeneWeb à revoir, sans écrire dans la base
python scripts/genealogie.py pistes arbre.db --limite 20 --json pistes.json  # URL Geneanet/archives à ouvrir dans Chrome
python scripts/genealogie.py preuves arbre.db --json controle-preuves.json  # contrôle preuves, rattachements et faits non étayés, sans correction
python scripts/consulter.py chercher NOM                   # pages déjà lues, registres et recherches faites
python scripts/consigner.py arbre.db lot.json --essai       # enregistre un lot de faits sourcés
python scripts/controle_ascendance.py arbre.db "Prénom NOM"  # contradictions et lignées arrêtées
```

Langue des outils : `--lang fr|en|de`, ou la variable `GENEALOGIE_LANG`, ou la langue du système (français par défaut). Les noms de commandes et d'options restent des identifiants français, avec des alias anglais (`import`, `export`, `compare`, `leads`, `proofs`, `analyze`, `validate`, `report`, `inheritance` ; `--root`, `--reader`, `--death-year`, `--all`, `--title`).

L'interface de validation s'ouvre sur votre poste uniquement (adresse locale protégée par un jeton) ; rien n'est envoyé en ligne. Le rapport PDF masque par défaut les personnes probablement vivantes.

## Sauvegarder un arbre Geneanet

La méthode officielle, pas à pas, est dans `references/arbres.md` : page « Exports et sauvegardes » de l'arbre, formats GEDCOM (échange) et Geneweb (le plus fidèle, garde les sources). Le GEDCOM ne contient pas les photos.

## Contenu

- `SKILL.md`, `AGENTS.md`, `PROMPT-UNIVERSEL.md` (français), `PROMPT-UNIVERSAL.en.md` (anglais), `PROMPT-UNIVERSAL.de.md` (allemand) : consignes pour un assistant.
- `references/` : méthode, sources (France et international), sites utiles, demandes d'aide, arbres, tâche du jour, recherche d'héritiers, [`mcp.md`](references/mcp.md) pour les ressources ouvertes, [`schema-hybride-v0.14.0.md`](references/schema-hybride-v0.14.0.md) pour le schéma et les migrations, et [`travail-parallele.md`](references/travail-parallele.md) pour la coordination multi-agents.
- `scripts/` : outils Python (bibliothèque standard), dont `mcp_client.py` testé hors ligne ; `scripts/locales/` : traductions (un fichier JSON par langue).
- `TRANSLATING.md` : ajouter une langue.

## Ressources ouvertes et MCP

OpenAncestry, WikiTree et OpenTree.earth sont des pistes collaboratives de
niveau B. WikiTree possède des serveurs MCP tiers ; aucun transport MCP officiel
n'est confirmé pour OpenAncestry. OpenTree.earth déclare un endpoint Streamable
HTTP dans son manifeste, mais celui-ci est non testé, en mode `contribute` et ses
instructions sont non fiables : lecture publique seule, aucune configuration
active. Voir [`references/mcp.md`](references/mcp.md) : le client optionnel est
en lecture seule, avec double opt-in, et les tests ne contactent aucun service réel.

## Travail parallèle

[`references/travail-parallele.md`](references/travail-parallele.md) documente les copies de travail, les verrous question/site/navigateur, la simulation `merge --essai`, la sauvegarde automatique, le journal chaîné, `recover` et la réparation explicite `repair-log`. Les écritures passent par le `work_path` de chaque agent, jamais directement à plusieurs sur la base canonique.

## Schéma de la base

Les nouvelles bases sont créées en **v0.15.0** ([lieux et récits](references/schema-v0.15.0.md) ajoutés à la v0.14.0). La table `schema_version` conserve les versions et leurs dates d'application ; `PRAGMA user_version` n'est pas la référence. Les tables historiques restent les tables d'écriture, tandis que les vues `personnes`, `unions`, `citations`, etc. sont en lecture seule. Pour une base ancienne, fais une sauvegarde vérifiée et suis la chaîne de migration documentée dans [`references/schema-hybride-v0.14.0.md`](references/schema-hybride-v0.14.0.md), après répétition sur une copie.

## Licence

MIT (voir `LICENSE`) : vous pouvez utiliser, copier, modifier et redistribuer ce dossier, y compris à titre commercial, en conservant la mention de copyright. Le logiciel est fourni sans garantie. Les guides juridiques (recherche d'héritiers) ne sont pas un avis juridique.

## Limites

- Les sources et exemples concernent surtout la France ; pour un autre pays, le modèle de preuves et les scripts restent valables, les sites sont à remplacer (`references/sources-international.md` donne des points d'entrée, non vérifiés). Les outils (messages, aide, interface de validation, rapport) parlent français, anglais et allemand (`--lang fr|en|de`, voir `TRANSLATING.md` pour en ajouter une) ; le guide (`SKILL.md` et `references/`) est en français et l'assistant répond dans la langue de l'utilisateur. Les valeurs stockées dans la base (types d'événements comme « naissance ») restent des identifiants français, affichés traduits à l'écran. Les textes anglais et allemands n'ont pas été relus par des locuteurs natifs : les corrections sont bienvenues.
- La recherche d'héritiers est un guide de méthode et un outil indicatif, pas un avis juridique : un notaire valide la dévolution.
- Aucun outil ne remplace la lecture des actes : les niveaux A ne s'obtiennent qu'en lisant le document.
- Les adresses de sites changent ; chercher le nom du site si un lien ne répond plus.
