# genesearch

A genealogy-research skill and toolkit that works with **any AI assistant, or none**.

- Evidence discipline: named sources, levels A (record read) / B (notice or tree) / C (deduction), no invented places or dates.
- A human stays in the loop: the assistant goes as far as it can, then asks precisely for help.
- Local tools (Python standard library): SQLite evidence database, GEDCOM import and export, analysis, a local validation interface, a PDF report that hides living people, tree backup (Geneanet export), indicative French heir devolution.
- Assistants should answer **in the user's language**. The tools speak **French, English and German** (one JSON file per language, easy to extend: see [TRANSLATING.md](recherche-genealogique/TRANSLATING.md)). The guide is in French; international entry points are in English.

**Create your own database** (none is shipped; `*.db` and family files stay on your machine):

```
python recherche-genealogique/scripts/genealogie.py init arbre.db                    # empty database
python recherche-genealogique/scripts/genealogie.py importer my_tree.ged arbre.db    # load a GEDCOM export
```

[`arbre-gpui/`](arbre-gpui/) is a desktop viewer (Rust, French interface) for that database.

**Start here:** [`recherche-genealogique/`](recherche-genealogique/) holds the skill, with an [English README](recherche-genealogique/README.md) ([français](recherche-genealogique/README.fr.md), [Deutsch](recherche-genealogique/README.de.md)), instructions for assistants (`SKILL.md`, `AGENTS.md`, [universal prompts](recherche-genealogique/PROMPT-UNIVERSAL.en.md)), references and scripts.

Licence: MIT.

## Repository layout (working tree)

Personal data never enters Git: `tmp/`, `travail/`, `tools/`, `sauvegarde/` and `*.db` are gitignored.

| Path | Role | In Git? |
|---|---|---|
| `arbre.db` | the SQLite evidence database | no (`*.db`) |
| `scripts/` | clean scripts of any language, meant to be versioned | **yes** |
| `tools/` | scripts containing personal data (lots, corrections, transcriptions) + clean modules kept for their imports | no |
| `tmp/` | temporary files: web cache, working copies, browser profile | no |
| `travail/` | work results: reports (`rapports/`), notes (`notes/`), logs (`journaux/`), record images (`sources/`), reading notes (`lectures/`), agent journals (`agents/`) | no |
| `sauvegarde/` | timestamped database backups, GFS rotation (max 1/hour today, 1/day this week, 1/week this month, 1/month this year, then 1/year) via `python recherche-genealogique/scripts/rotation_sauvegardes.py backup` / `nettoyer` | no |
| `recherche-genealogique/` | the skill package (SKILL.md manifest, `scripts/`, `references/`) | yes |
| `arbre-gpui/` | the Rust desktop viewer (its assets live in `data/`) | yes |
| `dist/` | build artifacts (skill packages, Windows zip) | no |

Status: used on one French family tree; other countries' sources are leads collected from other projects, not verified. Personal data (family trees, backups, databases, reports) is kept out of the repository by `.gitignore`.
