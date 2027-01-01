use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};

use super::export::compose_full_name;
use super::parser::*;
use super::texte::*;
use super::{ImportOptions, ImportReport};
use crate::model::PersonId;
use crate::services;

// ---------------------------------------------------------------------------
// Import implementation
// ---------------------------------------------------------------------------

pub fn import_gedcom(
    ged_path: &Path,
    db_path: &Path,
    options: &ImportOptions,
) -> Result<ImportReport> {
    services::validate_database(db_path)?;
    let text = read_gedcom_text(ged_path)?;
    let (records, mut warnings) = parse_records(&text);
    verify_records(&records)?;
    let own_export = is_own_export(&records);
    if options.restore && !own_export {
        bail!(
            "Ce fichier n’est pas un export généré par arbre-gpui / recherche-genealogique : \
             décochez « Restaurer les niveaux »."
        );
    }

    let existing_count: i64 = {
        let ro = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        ro.query_row("SELECT COUNT(*) FROM persons", [], |row| row.get(0))?
    };
    if existing_count > 0 && !options.merge {
        bail!(
            "La base contient déjà {existing_count} personne(s). Activez « Fusionner » ou \
             choisissez une base vide."
        );
    }

    let backup_path = if existing_count > 0 && options.backup_before_write {
        let stamp = services::now_iso().replace([':', '-'], "");
        let stem = db_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("arbre");
        let dest = crate::database_folder(db_path).join(format!("{stem}_avant_import_{stamp}.db"));
        services::backup_database(db_path, &dest)?;
        Some(dest)
    } else {
        None
    };

    let mut conn = Connection::open(db_path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", db_path.display()))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let tx = conn
        .transaction()
        .context("Impossible d’ouvrir la transaction d’import")?;

    let ged_name = ged_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("import.ged");
    let source_defs: HashMap<&str, &GedNode> = records
        .iter()
        .filter(|rec| rec.tag == "SOUR")
        .filter_map(|rec| rec.xref.as_deref().map(|xref| (xref, rec)))
        .collect();
    let mut source_map: HashMap<String, i64> = HashMap::new();
    let mut cited_sources: HashMap<String, i64> = HashMap::new();
    let mut person_ids: HashMap<String, PersonId> = HashMap::new();
    let mut names: HashMap<PersonId, String> = HashMap::new();
    let mut n_events = 0usize;
    let mut n_relations = 0usize;
    let mut n_sources = 0usize;

    let import_source_id = insert_source(
        &tx,
        &format!("{} ({ged_name})", options.label),
        None,
        None,
        Some(&ged_path.display().to_string()),
        Some(&services::today_iso()),
    )?;
    n_sources += 1;

    // Import INDI records
    for rec in records.iter().filter(|r| r.tag == "INDI") {
        let Some(xref) = rec.xref.as_deref() else {
            warnings.push("Enregistrement INDI sans identifiant ignoré".to_string());
            continue;
        };
        let name_node = rec.child("NAME");
        let raw_name = name_node.map(|n| n.value.as_str()).unwrap_or("");
        let (given, surname) = split_gedcom_name(raw_name);
        let composed = compose_full_name(&given, &surname);
        let mut full = if composed.is_empty() {
            "(sans nom)".to_string()
        } else {
            composed
        };
        let mut birth_name = None;
        let mut note_parts: Vec<String> =
            rec.values("NOTE").into_iter().map(str::to_string).collect();
        let other_names: Vec<String> = rec
            .children
            .iter()
            .filter(|c| c.tag == "NAME")
            .skip(1)
            .map(|c| c.value.replace('/', "").trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if options.restore {
            if let Some(nn) = name_node {
                if let Some(orig_full) = nn.first("_FULL") {
                    full = orig_full.to_string();
                }
                if let Some(nick) = nn.first("NICK") {
                    birth_name = Some(nick.to_string());
                }
            }
        } else if !other_names.is_empty() {
            note_parts.push(format!("Autres noms : {}", other_names.join(" ; ")));
        }
        let notes = (!note_parts.is_empty()).then(|| note_parts.join("\n"));
        let sex = rec.first("SEX").map(str::to_string);
        tx.execute(
            "INSERT INTO persons (gedcom_id, full_name, given_names, surname, birth_name, sex, notes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![xref, full, given, surname, birth_name, sex, notes],
        )?;
        let pid = tx.last_insert_rowid();
        person_ids.insert(xref.to_string(), pid);
        names.insert(pid, full.clone());

        if !options.restore {
            insert_third_party_proofs(
                &tx,
                &format!("{full} : fiche"),
                rec,
                None,
                None,
                import_source_id,
                &options.label,
                ged_path,
                &source_defs,
                &mut source_map,
                &mut cited_sources,
                &mut n_sources,
                false,
            )?;
        }

        for ev in &rec.children {
            let kind = if ev.tag == "EVEN" {
                Some(ev.first("TYPE").unwrap_or("événement").to_string())
            } else {
                event_kind_from_tag(&ev.tag).map(str::to_string)
            };
            let Some(kind) = kind else {
                continue;
            };
            let details = event_details(ev);
            let date = ev.first("DATE").map(str::to_string);
            let place = ev.first("PLAC").map(str::to_string);
            tx.execute(
                "INSERT INTO events (person_id, kind, date, place, details)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![pid, kind, date, place, details],
            )?;
            let event_id = tx.last_insert_rowid();
            n_events += 1;

            if options.restore {
                for cit in ev.children.iter().filter(|c| c.tag == "SOUR") {
                    restore_proof(
                        &tx,
                        cit,
                        Some(event_id),
                        None,
                        &source_defs,
                        &mut source_map,
                        &mut n_sources,
                    )?;
                }
            } else {
                let claim = format!(
                    "{full} : {kind} {} {}",
                    date.as_deref().unwrap_or(""),
                    place.as_deref().unwrap_or("")
                );
                insert_third_party_proofs(
                    &tx,
                    &claim,
                    ev,
                    Some(event_id),
                    None,
                    import_source_id,
                    &options.label,
                    ged_path,
                    &source_defs,
                    &mut source_map,
                    &mut cited_sources,
                    &mut n_sources,
                    true,
                )?;
            }
        }
    }

    // Restore _ROOT
    let root_person_id = records
        .iter()
        .find(|r| r.tag == "INDI" && r.child("_ROOT").is_some())
        .and_then(|r| r.xref.as_deref())
        .and_then(|xref| person_ids.get(xref).copied());
    if let Some(root_pid) = root_person_id {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);",
        )?;
        tx.execute(
            "INSERT INTO parametres (cle, valeur) VALUES ('racine_person_id', ?1)
             ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
            params![root_pid.to_string()],
        )?;
    }

    // Import FAM records
    for fam in records.iter().filter(|r| r.tag == "FAM") {
        let parents: Vec<PersonId> = fam
            .children
            .iter()
            .filter(|c| matches!(c.tag.as_str(), "HUSB" | "WIFE"))
            .filter_map(|c| person_ids.get(c.value.trim()).copied())
            .collect();
        let marriages: Vec<&GedNode> = fam.children.iter().filter(|c| c.tag == "MARR").collect();
        if parents.len() == 2 && !(options.restore && fam.child("_COPARENTS").is_some()) {
            let (a, b) = (parents[0], parents[1]);
            tx.execute(
                "INSERT INTO relations (person_a, person_b, kind) VALUES (?1, ?2, 'époux')",
                params![a, b],
            )?;
            let rel_id = tx.last_insert_rowid();
            n_relations += 1;
            if options.restore {
                restore_relation_proofs(
                    &tx,
                    fam,
                    "époux",
                    a,
                    b,
                    rel_id,
                    &person_ids,
                    &source_defs,
                    &mut source_map,
                    &mut n_sources,
                )?;
            } else {
                let claim = format!("{} — {} : époux", names[&a], names[&b]);
                let citation_node = marriages.first().copied().unwrap_or(fam);
                insert_third_party_proofs(
                    &tx,
                    &claim,
                    citation_node,
                    None,
                    Some(rel_id),
                    import_source_id,
                    &options.label,
                    ged_path,
                    &source_defs,
                    &mut source_map,
                    &mut cited_sources,
                    &mut n_sources,
                    true,
                )?;
            }
        }
        for marr in &marriages {
            let date = marr.first("DATE").map(str::to_string);
            let place = marr.first("PLAC").map(str::to_string);
            if options.restore {
                for for_node in marr.children.iter().filter(|c| c.tag == "_FOR") {
                    let target_ref = for_node.value.trim();
                    let Some(&pid) = person_ids.get(target_ref) else {
                        continue;
                    };
                    let details = for_node.first("NOTE").map(str::to_string);
                    tx.execute(
                        "INSERT INTO events (person_id, kind, date, place, details)
                         VALUES (?1, 'mariage', ?2, ?3, ?4)",
                        params![pid, date, place, details],
                    )?;
                    let event_id = tx.last_insert_rowid();
                    n_events += 1;
                    for cit in marr
                        .children
                        .iter()
                        .filter(|c| c.tag == "SOUR" && c.first("_FOR") == Some(target_ref))
                    {
                        restore_proof(
                            &tx,
                            cit,
                            Some(event_id),
                            None,
                            &source_defs,
                            &mut source_map,
                            &mut n_sources,
                        )?;
                    }
                }
            } else {
                let details = event_details(marr);
                for &pid in &parents {
                    tx.execute(
                        "INSERT INTO events (person_id, kind, date, place, details)
                         VALUES (?1, 'mariage', ?2, ?3, ?4)",
                        params![pid, date, place, details],
                    )?;
                    let event_id = tx.last_insert_rowid();
                    n_events += 1;
                    let claim = format!(
                        "{} : mariage {} {}",
                        names[&pid],
                        date.as_deref().unwrap_or(""),
                        place.as_deref().unwrap_or("")
                    );
                    insert_third_party_proofs(
                        &tx,
                        &claim,
                        marr,
                        Some(event_id),
                        None,
                        import_source_id,
                        &options.label,
                        ged_path,
                        &source_defs,
                        &mut source_map,
                        &mut cited_sources,
                        &mut n_sources,
                        true,
                    )?;
                }
            }
        }
        for chil in fam.children.iter().filter(|c| c.tag == "CHIL") {
            let Some(&child_id) = person_ids.get(chil.value.trim()) else {
                continue;
            };
            for &parent_id in &parents {
                tx.execute(
                    "INSERT INTO relations (person_a, person_b, kind) VALUES (?1, ?2, 'parent')",
                    params![parent_id, child_id],
                )?;
                let rel_id = tx.last_insert_rowid();
                n_relations += 1;
                if options.restore {
                    restore_relation_proofs(
                        &tx,
                        fam,
                        "parent",
                        parent_id,
                        child_id,
                        rel_id,
                        &person_ids,
                        &source_defs,
                        &mut source_map,
                        &mut n_sources,
                    )?;
                } else {
                    let claim = format!("{} -> {} : parent", names[&parent_id], names[&child_id]);
                    insert_third_party_proofs(
                        &tx,
                        &claim,
                        fam,
                        None,
                        Some(rel_id),
                        import_source_id,
                        &options.label,
                        ged_path,
                        &source_defs,
                        &mut source_map,
                        &mut cited_sources,
                        &mut n_sources,
                        true,
                    )?;
                }
            }
        }
    }

    // Restore unreferenced sources and free evidences in restore mode
    if options.restore {
        for &xref in source_defs.keys() {
            ensure_declared_source(&tx, xref, &source_defs, &mut source_map, &mut n_sources)?;
        }
        for rec in records.iter().filter(|r| r.tag == "_EVID") {
            for cit in rec.children.iter().filter(|c| c.tag == "SOUR") {
                restore_proof(
                    &tx,
                    cit,
                    None,
                    None,
                    &source_defs,
                    &mut source_map,
                    &mut n_sources,
                )?;
            }
        }
    }

    // Log import summary in research_log
    let date = services::today_iso();
    tx.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
         VALUES (?1, 'arbre-gpui', ?2, '', ?3, '')",
        params![
            date,
            format!("Import GEDCOM {ged_name}"),
            format!(
                "{} personne(s), {n_events} événement(s), {n_relations} relation(s), {n_sources} source(s) (mode {})",
                person_ids.len(),
                if options.restore { "restaurer" } else { "niveau B" }
            ),
        ],
    )?;
    tx.commit()
        .context("Impossible de valider la transaction d’import")?;

    let skipped_tags = collect_skipped_tags(&records, options.restore);
    if own_export && !options.restore {
        warnings.push(
            "Ce fichier est un export maison : activez « Restaurer les niveaux » pour récupérer les niveaux A/B/C d’origine.".to_string(),
        );
    }

    Ok(ImportReport {
        database_path: db_path.to_path_buf(),
        persons: person_ids.len(),
        events: n_events,
        relations: n_relations,
        sources: n_sources,
        restored_levels: options.restore,
        root_person_id,
        backup_path,
        skipped_tags,
        warnings,
        is_own_export: own_export,
    })
}

fn split_gedcom_name(raw: &str) -> (String, String) {
    if let Some(first_slash) = raw.find('/')
        && let Some(rel_end) = raw[first_slash + 1..].find('/')
    {
        let given = raw[..first_slash].trim().to_string();
        let surname = raw[first_slash + 1..first_slash + 1 + rel_end]
            .trim()
            .to_string();
        (given, surname)
    } else {
        (raw.trim().to_string(), String::new())
    }
}

fn event_details(node: &GedNode) -> Option<String> {
    let mut parts = Vec::new();
    let val = node.value.trim();
    if !val.is_empty() && val != "Y" {
        parts.push(val.to_string());
    }
    for note in node.values("NOTE") {
        parts.push(note.to_string());
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn insert_source(
    tx: &Connection,
    label: &str,
    url: Option<&str>,
    reference: Option<&str>,
    local_file: Option<&str>,
    consulted: Option<&str>,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO sources (label, url, reference, local_file, consulted)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![label, url, reference, local_file, consulted],
    )?;
    Ok(tx.last_insert_rowid())
}

fn ensure_declared_source(
    tx: &Connection,
    xref: &str,
    defs: &HashMap<&str, &GedNode>,
    map: &mut HashMap<String, i64>,
    count: &mut usize,
) -> Result<Option<i64>> {
    let Some(def) = defs.get(xref) else {
        return Ok(None);
    };
    if let Some(&id) = map.get(xref) {
        return Ok(Some(id));
    }
    let url = def.first("_URL").map(str::to_string);
    let reference = def.first("ABBR").map(str::to_string);
    let title = def
        .first("TITL")
        .or(reference.as_deref())
        .unwrap_or(xref)
        .to_string();
    let files: Vec<&str> = def
        .children
        .iter()
        .filter(|c| c.tag == "OBJE")
        .flat_map(|o| o.values("FILE"))
        .collect();
    let local_file = (!files.is_empty()).then(|| files.join("; "));
    let consulted = def.first("_CONSULTED").map(str::to_string);
    let id = insert_source(
        tx,
        &title,
        url.as_deref(),
        reference.as_deref(),
        local_file.as_deref(),
        consulted.as_deref(),
    )?;
    *count += 1;
    map.insert(xref.to_string(), id);
    Ok(Some(id))
}

fn restore_proof(
    tx: &Connection,
    cit: &GedNode,
    event_id: Option<i64>,
    relation_id: Option<i64>,
    source_defs: &HashMap<&str, &GedNode>,
    source_map: &mut HashMap<String, i64>,
    n_sources: &mut usize,
) -> Result<()> {
    let level = cit
        .first("_CERT")
        .map(str::to_string)
        .unwrap_or_else(|| certainty_for_quay(cit.first("QUAY").unwrap_or("")).to_string());
    let src_id = ensure_declared_source(tx, cit.value.trim(), source_defs, source_map, n_sources)?;
    let claim = cit
        .first("_CLAIM")
        .or_else(|| cit.first("NOTE"))
        .unwrap_or("")
        .trim();
    let reader = cit.first("_READER");
    let notes = cit.first("_NOTES");
    tx.execute(
        "INSERT INTO evidence (claim, event_id, relation_id, source_id, certainty, reader, notes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![claim, event_id, relation_id, src_id, level, reader, notes],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn restore_relation_proofs(
    tx: &Connection,
    fam: &GedNode,
    kind: &str,
    a: PersonId,
    b: PersonId,
    rel_id: i64,
    person_ids: &HashMap<String, PersonId>,
    source_defs: &HashMap<&str, &GedNode>,
    source_map: &mut HashMap<String, i64>,
    n_sources: &mut usize,
) -> Result<()> {
    for cit in fam.children.iter().filter(|c| c.tag == "SOUR") {
        let Some(rel_tag) = cit.first("_REL") else {
            continue;
        };
        let mut parts = rel_tag.split_whitespace();
        let Some(tag_kind) = parts.next() else {
            continue;
        };
        let (Some(ref_a), Some(ref_b)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (Some(&pid_a), Some(&pid_b)) = (person_ids.get(ref_a), person_ids.get(ref_b)) else {
            continue;
        };
        let is_parent = tag_kind == "parent";
        let matches_kind = is_parent == (kind == "parent");
        let matches_pair =
            (pid_a == a && pid_b == b) || (kind != "parent" && pid_a == b && pid_b == a);
        if matches_kind && matches_pair {
            restore_proof(
                tx,
                cit,
                None,
                Some(rel_id),
                source_defs,
                source_map,
                n_sources,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_third_party_proofs(
    tx: &Connection,
    claim: &str,
    node: &GedNode,
    event_id: Option<i64>,
    relation_id: Option<i64>,
    import_source_id: i64,
    label: &str,
    ged_path: &Path,
    source_defs: &HashMap<&str, &GedNode>,
    source_map: &mut HashMap<String, i64>,
    cited_sources: &mut HashMap<String, i64>,
    n_sources: &mut usize,
    fallback_to_import: bool,
) -> Result<()> {
    let mut found_declared = false;
    let mut text_citations = Vec::new();
    for cit in node.children.iter().filter(|c| c.tag == "SOUR") {
        if is_pointer(&cit.value) {
            if let Some(src_id) =
                ensure_declared_source(tx, cit.value.trim(), source_defs, source_map, n_sources)?
            {
                let mut notes = Vec::new();
                if let Some(page) = cit.first("PAGE") {
                    notes.push(format!("page {page}"));
                }
                if let Some(quay) = cit.first("QUAY") {
                    notes.push(format!("QUAY {quay}"));
                }
                for n in cit.values("NOTE") {
                    notes.push(n.to_string());
                }
                let notes_opt = (!notes.is_empty()).then(|| notes.join("\n"));
                tx.execute(
                    "INSERT INTO evidence (claim, event_id, relation_id, source_id, certainty, reader, notes)
                     VALUES (?1, ?2, ?3, ?4, 'B', 'import', ?5)",
                    params![claim.trim(), event_id, relation_id, src_id, notes_opt],
                )?;
                found_declared = true;
            }
        } else if !cit.value.trim().is_empty() {
            text_citations.push(cit.value.trim().to_string());
        }
    }
    if !text_citations.is_empty() {
        let joined = text_citations.join(" ; ");
        let src_id = if let Some(&id) = cited_sources.get(&joined) {
            id
        } else {
            let id = insert_source(
                tx,
                &joined,
                None,
                Some(&format!("citée par : {label}")),
                Some(&ged_path.display().to_string()),
                None,
            )?;
            *n_sources += 1;
            cited_sources.insert(joined, id);
            id
        };
        tx.execute(
            "INSERT INTO evidence (claim, event_id, relation_id, source_id, certainty, reader, notes)
             VALUES (?1, ?2, ?3, ?4, 'B', 'import', NULL)",
            params![claim.trim(), event_id, relation_id, src_id],
        )?;
    } else if fallback_to_import && !found_declared {
        tx.execute(
            "INSERT INTO evidence (claim, event_id, relation_id, source_id, certainty, reader, notes)
             VALUES (?1, ?2, ?3, ?4, 'B', 'import', NULL)",
            params![claim.trim(), event_id, relation_id, import_source_id],
        )?;
    }
    Ok(())
}

fn collect_skipped_tags(records: &[GedNode], restore: bool) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for rec in records {
        match rec.tag.as_str() {
            "INDI" => {
                for child in &rec.children {
                    if !matches!(
                        child.tag.as_str(),
                        "NAME"
                            | "SEX"
                            | "NOTE"
                            | "SOUR"
                            | "FAMS"
                            | "FAMC"
                            | "_ROOT"
                            | "EVEN"
                            | "BIRT"
                            | "CHR"
                            | "BAPM"
                            | "DEAT"
                            | "BURI"
                            | "MARR"
                            | "DIV"
                            | "OCCU"
                            | "RESI"
                            | "EMIG"
                            | "IMMI"
                            | "CENS"
                    ) {
                        *counts.entry(format!("INDI.{}", child.tag)).or_default() += 1;
                    }
                }
            }
            "FAM" => {
                for child in &rec.children {
                    if !matches!(
                        child.tag.as_str(),
                        "HUSB" | "WIFE" | "CHIL" | "MARR" | "SOUR" | "_COPARENTS"
                    ) {
                        *counts.entry(format!("FAM.{}", child.tag)).or_default() += 1;
                    }
                }
            }
            "SOUR" => {
                for child in &rec.children {
                    if !matches!(
                        child.tag.as_str(),
                        "TITL" | "ABBR" | "NOTE" | "OBJE" | "_URL" | "_CONSULTED"
                    ) {
                        *counts.entry(format!("SOUR.{}", child.tag)).or_default() += 1;
                    }
                }
            }
            "HEAD" | "TRLR" | "SUBM" => {}
            "_EVID" if restore => {}
            other => {
                *counts.entry(other.to_string()).or_default() += 1;
            }
        }
    }
    counts.into_iter().collect()
}


