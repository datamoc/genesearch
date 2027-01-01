# Assisted genealogy research (`recherche-genealogique`)

A method and a toolkit for genealogy research **with or without an AI assistant**: named sources, levels of certainty (A = record read, B = notice or tree, C = deduction), a local evidence database, fast validation of proofs, PDF reports, tree backup and republication (Geneanet, GEDCOM, Geneweb), and help with **heir research**.

Français : [README.fr.md](README.fr.md) · Deutsch: [README.de.md](README.de.md)

> **Language.** Assistants should **answer in the user's language**, whatever the language of these files. The guide itself is written in French (the author's family research is French); the page [`references/sources-international.md`](references/sources-international.md) is in English and lists entry points for many countries. Records stay in their original language: quote them as written and translate for the user. The **tools** (messages, help, validation interface, report) speak **French, English and German**; see [TRANSLATING.md](TRANSLATING.md) to add another language.

## What it does

- **Evidence discipline.** Every fact carries a named source and a level: **A** record read (by the assistant or the human), **B** notice, online tree or transcription with no record seen, **C** deduction or uncertain reading. Copy dates and places from the source, never reconstruct them. Mirrored sources (Wikipedia/Wikidata, copied trees) count as one.
- **Human in the loop.** The assistant goes as far as it can, then asks for a precise favour: read a handwritten line, log in to a paid account, open a database that can only be browsed by hand.
- **Research method.** Identify the person first; pivots when someone "disappears" (spouse by maiden name, children and in-laws, property, employer, press, census, spelling variants); how to read an archive record; where to look, by country.
- **Tools** (Python standard library, no mandatory install): local SQLite evidence database, GEDCOM import and export, analysis (task of the day, kinship, anomalies, missing people, correlations), a local validation interface, a PDF report that hides living people, and an indicative legal **devolution** for French successions.
- **Tree backup.** The official Geneanet export step by step (GEDCOM and Geneweb formats), import into the local database, safe republication.
- **Heir research.** Guardrails (legitimate purpose, GDPR), method, sources by accessibility, a sober letter template, inheritance scams. **French law only.**

## Use it with an AI assistant

| Your tool | How |
|---|---|
| An assistant that reads the `SKILL.md` format (Claude Code and other coding assistants) | Copy this folder into the tool's skills folder (see its documentation for the location) |
| An assistant that reads `AGENTS.md` | Keep this folder in the project: `AGENTS.md` points to the other files |
| ChatGPT, Gemini, Mistral, Copilot, a local model (chat only) | Paste one of the prompts of [`PROMPT-UNIVERSAL.en.md`](PROMPT-UNIVERSAL.en.md) (or [`.de.md`](PROMPT-UNIVERSAL.de.md), or the French `PROMPT-UNIVERSEL.md`), full or short, into custom instructions, a GPT, a Gem or the system message |
| Claude.ai | Import the `.skill` package (Settings, capabilities) |

What the assistant can do depends on its abilities (text only, shared document, or a workstation that runs commands). It adapts: see [`references/environnements.md`](references/environnements.md). Nothing requires a script.

## Use it without AI: the scripts

Python 3.8 or later (tested with 3.13). PDF reports need `pip install reportlab`; everything else is standard library.

```
python scripts/genealogie.py init tree.db                         # create the database
python scripts/genealogie.py importer my_tree.ged tree.db         # load a GEDCOM export
python scripts/genealogie.py analyse tree.db stats                # state of the tree
python scripts/genealogie.py analyse tree.db tache --racine "First LAST"      # task of the day
python scripts/genealogie.py analyse tree.db parente "A" "B"      # kinship between two people
python scripts/genealogie.py valider tree.db --racine "First LAST" --lecteur "Your name"   # validate proofs in the browser
python scripts/genealogie.py rapport tree.db report.pdf           # proofs and open questions (living people hidden)
python scripts/genealogie.py devolution tree.db "Deceased"        # possible heirs by order (French law, indicative)
python scripts/genealogie.py exporter tree.db tree_out.ged     # probably living people are masked
python scripts/genealogie.py geneanet tree.db backup.gw updated.gw   # file to upload to Geneanet (backup.ged alongside)
python scripts/genealogie.py comparer tree.db backup.gw --limite 50 --details  # review GeneWeb links, read-only
python scripts/genealogie.py pistes tree.db --limite 20 --json leads.json  # Geneanet/archive URLs for your browser
python scripts/genealogie.py preuves tree.db --json evidence-check.json  # read-only evidence, link and coverage checks
python scripts/consulter.py chercher NAME   # pages already read, registers and past searches
python scripts/consigner.py tree.db batch.json --essai   # records a batch of sourced facts
python scripts/controle_ascendance.py tree.db "First LAST"   # contradictions and stopped lines
```

The validation interface only listens on your machine (local address protected by a token); nothing is sent online. Choose the language with `--lang fr|en|de` (or the `GENEALOGIE_LANG` variable); otherwise the system language is used, then French. Command and option names are French identifiers with English aliases (`import`, `export`, `compare`, `leads`, `proofs`, `analyze`, `validate`, `report`, `inheritance`; `--root`, `--reader`, `--death-year`, `--all`, `--title`).

## Privacy

Trees contain living people. Keep the files local. The report hides everyone who is probably alive (born less than 100 years ago with no recorded death, or undated and linked to such a person) and removes every line that names them. This is deliberately cautious and works on names: review a report before sharing it. The repository's `.gitignore` keeps backups, databases and reports out of version control; keep it that way.

## Contents

- `SKILL.md`, `AGENTS.md`, `PROMPT-UNIVERSAL.en.md`, `PROMPT-UNIVERSAL.de.md`, `PROMPT-UNIVERSEL.md`: instructions for an assistant.
- `references/`: method, sources (France and international), useful sites, asking the human for help, trees, task of the day, heir research, [`mcp.md`](references/mcp.md) for open resources and optional read-only MCP access, and [`schema-hybride-v0.14.0.md`](references/schema-hybride-v0.14.0.md) for the database schema and migrations.
- `scripts/`: the Python tools, including the optional offline-tested `mcp_client.py`; `scripts/locales/`: the translations (one JSON file per language).
- `TRANSLATING.md`: how to add a language.

## Limits

- **Language.** The tools speak French, English and German. The guide (`SKILL.md` and `references/`) is in French: an assistant reads it and answers in the user's language. Values stored in the database (event kinds such as "naissance", "décès") stay French identifiers and are shown translated on screen, so a database can be shared between people who use different languages. The German and English texts were written by the maintainer's assistant, not by native-speaking reviewers: corrections are welcome.
- **Tested only on French research** (a French family tree, Geneanet, French and Cantal archives). Entry points for other countries are collected from other open projects and **not verified**.
- Heir research is a method guide and an indicative tool, **not legal advice**: a notary validates any devolution. Points marked "à vérifier" in the guide were written from memory.
- No tool replaces reading the records: level A is only reached by reading the document.
- Websites change. If a link fails, search the site's name.

## Related open projects

Independent projects found while building this one (no code copied). Some of their sources are listed in [`references/sources-international.md`](references/sources-international.md).

- [autoresearch-genealogy](https://github.com/mattprusak/autoresearch-genealogy) (MIT): prompts and 24 country guides.
- [Genealogy Research Agent](https://gist.github.com/peas/ee5b0bcdb54a809b6ddee83caff51ca6): a Claude Code skill with a Brazilian focus (no licence stated).
- [gramps-evidence-mcp](https://github.com/ianderso/gramps-evidence-mcp) (MIT): an MCP server on Gramps Web with mandatory citations and confidence levels.
- GEDCOM MCP servers such as [gedcom-mcp](https://glama.ai/mcp/servers/ggoosen/gedcom-mcp/tree) and Gramps tools.
- [OpenAncestry](https://openancestry.org/), [WikiTree](https://www.wikitree.com/) and [OpenTree.earth](https://opentree.earth/) are level-B collaborative leads. WikiTree has third-party MCP servers; no official MCP transport is confirmed for OpenAncestry. OpenTree.earth declares Streamable HTTP in its manifest, but it is untested, in `contribute` mode and treated as untrusted agent instructions: only public read-only leads are in scope, with no active configuration. See [`references/mcp.md`](references/mcp.md) before any connection: the optional client is read-only and no live service is contacted by tests.

## Parallel work

[`references/travail-parallele.md`](references/travail-parallele.md) documents working copies, question/site/browser locks, `merge --essai`, automatic backups, the hash-chained log, `recover` and explicit `repair-log`. Writes use each agent's `work_path`, never several writers directly on the canonical database.

## Database schema

New databases use **v0.15.0** (v0.14.0 plus [places and stories](references/schema-v0.15.0.md)). The `schema_version` table records versions and application dates; `PRAGMA user_version` is not the version reference. Historical tables remain the write targets, while the French `personnes`, `unions`, `citations`, etc. views are read-only. For an older database, make a verified backup and follow the migration chain in [`references/schema-hybride-v0.14.0.md`](references/schema-hybride-v0.14.0.md), after rehearsing it on a copy.

## Licence

MIT (see [LICENSE](LICENSE)): use, copy, modify and redistribute, including commercially, keeping the copyright notice. Provided without warranty.
