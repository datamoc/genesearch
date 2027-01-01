use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};

use super::modele::*;
use super::texte::*;
use super::{
    ExportOptions, ExportReport, HEADER, MASKED_NOTE_LABEL, MASKED_PERSON_LABEL, NO_SOURCE_LABEL,
};
use crate::model::PersonId;
use crate::privacy::fold;
use crate::services;

// ---------------------------------------------------------------------------
// Export implementation
// ---------------------------------------------------------------------------

pub fn export_gedcom(
    db_path: &Path,
    out_path: &Path,
    options: &ExportOptions,
) -> Result<ExportReport> {
    services::validate_database(db_path)?;
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Impossible d’ouvrir {}", db_path.display()))?;

    let persons = load_db_persons(&conn)?;
    let events = load_db_events(&conn)?;
    let relations = load_db_relations(&conn)?;
    let sources = load_db_sources(&conn)?;
    let evidences = load_db_evidence(&conn)?;
    let root_id = read_root_id(&conn);

    let mut events_by_person: HashMap<PersonId, Vec<DbEvent>> = HashMap::new();
    for ev in &events {
        events_by_person
            .entry(ev.person_id)
            .or_default()
            .push(ev.clone());
    }

    let mask = Mask::new(&persons, &events_by_person, !options.include_living);
    let families = build_families(&relations);
    let (marriages_by_fam, leftover_marriages) = marriages_by_family(&families, &events_by_person);

    let mut valid_fams: BTreeMap<usize, (Vec<PersonId>, Vec<PersonId>)> = BTreeMap::new();
    let mut fams_of: HashMap<PersonId, Vec<usize>> = HashMap::new();
    let mut famc_of: HashMap<PersonId, Vec<usize>> = HashMap::new();
    for (idx, (members, children)) in families.iter().enumerate() {
        let fam_num = idx + 1;
        let kept_members: Vec<PersonId> = members
            .iter()
            .copied()
            .filter(|id| !mask.living.contains(id))
            .collect();
        let kept_children: Vec<PersonId> = children
            .iter()
            .copied()
            .filter(|id| !mask.living.contains(id))
            .collect();
        if kept_members.is_empty() && kept_children.is_empty() {
            continue;
        }
        for &m in &kept_members {
            fams_of.entry(m).or_default().push(fam_num);
        }
        for &c in &kept_children {
            famc_of.entry(c).or_default().push(fam_num);
        }
        valid_fams.insert(fam_num, (kept_members, kept_children));
    }

    let refs = assign_gedcom_refs(&persons, options.complete);
    let role_of = |pid: PersonId| -> &'static str {
        if persons.get(&pid).and_then(|p| p.sex.as_deref()) == Some("F") {
            "WIFE"
        } else {
            "HUSB"
        }
    };

    let mut lines: Vec<String> = HEADER.iter().map(|s| s.to_string()).collect();
    let mut citations = 0usize;
    let mut free_evidences = 0usize;
    let mut journal_count = 0usize;
    let mut missing_documents = Vec::new();

    let mut ev_by_event: HashMap<i64, Vec<&DbEvidence>> = HashMap::new();
    let mut ev_by_rel: HashMap<i64, Vec<&DbEvidence>> = HashMap::new();
    let mut free_ev: Vec<&DbEvidence> = Vec::new();
    for ev in &evidences {
        if let Some(eid) = ev.event_id {
            ev_by_event.entry(eid).or_default().push(ev);
        } else if let Some(rid) = ev.relation_id {
            ev_by_rel.entry(rid).or_default().push(ev);
        } else {
            free_ev.push(ev);
        }
    }

    // INDI records
    for (&pid, p) in &persons {
        lines.push(format!("0 {} INDI", refs[&pid]));
        if options.complete && root_id == Some(pid) {
            lines.push("1 _ROOT Y".to_string());
        }
        if mask.living.contains(&pid) {
            lines.push(format!("1 NAME {MASKED_PERSON_LABEL}"));
            continue;
        }
        lines.extend(name_lines(p));
        if options.complete {
            if let Some(birth_name) = p.birth_name.as_deref()
                && !clean(birth_name).is_empty()
                && clean(birth_name) != clean(&p.full_name)
            {
                lines.extend(note_lines(2, "NICK", &mask.sanitize(birth_name)));
            }
            let composed = compose_full_name(
                p.given_names.as_deref().unwrap_or(""),
                p.surname.as_deref().unwrap_or(""),
            );
            if p.full_name != composed {
                lines.extend(note_lines(2, "_FULL", &mask.sanitize(&p.full_name)));
            }
        }
        if let Some(sex) = p.sex.as_deref()
            && !sex.trim().is_empty()
        {
            lines.push(format!("1 SEX {}", sex.trim()));
        }
        if let Some(person_events) = events_by_person.get(&pid) {
            for ev in person_events {
                if ev.kind == "mariage" && !leftover_marriages.contains(&ev.id) {
                    continue;
                }
                if options.complete {
                    let tag = event_tag(&ev.kind);
                    let details = ev
                        .details
                        .as_deref()
                        .map(|d| mask.sanitize(d))
                        .unwrap_or_default();
                    if tag == Some("OCCU") && !details.is_empty() {
                        lines.extend(note_lines(1, "OCCU", &details));
                    } else if let Some(t) = tag {
                        lines.push(format!("1 {t}"));
                    } else {
                        lines.push("1 EVEN".to_string());
                        lines.extend(note_lines(2, "TYPE", &mask.sanitize(&ev.kind)));
                    }
                    lines.extend(date_place_lines(ev, &mask));
                    if tag != Some("OCCU") && !details.is_empty() {
                        lines.extend(note_lines(2, "NOTE", &details));
                    }
                    if let Some(proofs) = ev_by_event.get(&ev.id) {
                        for proof in proofs {
                            citations += 1;
                            lines.extend(citation_lines(proof, 2, &sources, &mask, &[]));
                        }
                    }
                } else if leftover_marriages.contains(&ev.id) {
                    lines.push("1 EVEN".to_string());
                    lines.push(format!("2 TYPE {}", ev.kind));
                    lines.extend(date_place_lines(ev, &mask));
                } else if let Some(t) = event_tag(&ev.kind) {
                    let details = ev
                        .details
                        .as_deref()
                        .map(|d| mask.sanitize(d))
                        .unwrap_or_default();
                    if t == "OCCU" && !details.is_empty() {
                        lines.extend(note_lines(1, "OCCU", &details));
                    } else {
                        lines.push(format!("1 {t}"));
                    }
                    lines.extend(date_place_lines(ev, &mask));
                }
            }
        }
        if let Some(list) = fams_of.get(&pid) {
            for fam_num in list {
                lines.push(format!("1 FAMS @F{fam_num}@"));
            }
        }
        if let Some(list) = famc_of.get(&pid) {
            for fam_num in list {
                lines.push(format!("1 FAMC @F{fam_num}@"));
            }
        }
        if let Some(notes) = p.notes.as_deref() {
            lines.extend(note_lines(1, "NOTE", &mask.sanitize(notes)));
        }
    }

    // Relations attached to families (complete mode)
    let mut pair_to_fam: HashMap<(PersonId, PersonId), usize> = HashMap::new();
    let mut filiation_to_fam: HashMap<(PersonId, PersonId), usize> = HashMap::new();
    let mut united_fams: HashSet<usize> = HashSet::new();
    for (idx, (members, children)) in families.iter().enumerate() {
        let fam_num = idx + 1;
        if members.len() == 2 {
            pair_to_fam.insert(ordered_pair(members[0], members[1]), fam_num);
        }
        for &c in children {
            for &m in members {
                filiation_to_fam.insert((m, c), fam_num);
            }
        }
    }
    let mut fam_relations: HashMap<usize, Vec<&DbRelation>> = HashMap::new();
    if options.complete {
        for rel in &relations {
            if mask.living.contains(&rel.person_a) || mask.living.contains(&rel.person_b) {
                continue;
            }
            let fam_num = if is_union_kind(&rel.kind) {
                let id = pair_to_fam
                    .get(&ordered_pair(rel.person_a, rel.person_b))
                    .copied();
                if let Some(num) = id {
                    united_fams.insert(num);
                }
                id
            } else {
                filiation_to_fam.get(&(rel.person_a, rel.person_b)).copied()
            };
            if let Some(num) = fam_num {
                fam_relations.entry(num).or_default().push(rel);
            }
        }
    }

    // FAM records
    for (&fam_num, (members, children)) in &valid_fams {
        lines.push(format!("0 @F{fam_num}@ FAM"));
        for &m in members {
            lines.push(format!("1 {} {}", role_of(m), refs[&m]));
        }
        for &c in children {
            lines.push(format!("1 CHIL {}", refs[&c]));
        }
        if members.len() == 2 {
            if options.complete && !united_fams.contains(&fam_num) {
                lines.push("1 _COPARENTS Y".to_string());
            }
            if let Some(groups) = marriages_by_fam.get(&fam_num) {
                for group in groups {
                    lines.push("1 MARR".to_string());
                    lines.extend(date_place_lines(&group[0], &mask));
                    if options.complete {
                        for ev in group {
                            let person_ref = &refs[&ev.person_id];
                            lines.push(format!("2 _FOR {person_ref}"));
                            if let Some(details) = ev.details.as_deref() {
                                lines.extend(note_lines(3, "NOTE", &mask.sanitize(details)));
                            }
                            if let Some(proofs) = ev_by_event.get(&ev.id) {
                                let extra = [format!("_FOR {person_ref}")];
                                for proof in proofs {
                                    citations += 1;
                                    lines.extend(citation_lines(proof, 2, &sources, &mask, &extra));
                                }
                            }
                        }
                        let mut seen_notes = HashSet::new();
                        for ev in group {
                            if let Some(details) = ev.details.as_deref()
                                && !details.is_empty()
                            {
                                let sanitized = mask.sanitize(details);
                                if seen_notes.insert(sanitized.clone()) {
                                    lines.extend(note_lines(2, "NOTE", &sanitized));
                                }
                            }
                        }
                    }
                }
            }
        }
        if options.complete
            && let Some(rels) = fam_relations.get(&fam_num)
        {
            for rel in rels {
                let extra = [format!(
                    "_REL {} {} {}",
                    rel.kind, refs[&rel.person_a], refs[&rel.person_b]
                )];
                if let Some(proofs) = ev_by_rel.get(&rel.id) {
                    for proof in proofs {
                        citations += 1;
                        lines.extend(citation_lines(proof, 1, &sources, &mask, &extra));
                    }
                }
            }
        }
    }

    // Free evidences (private complete export only)
    if options.complete {
        if options.include_living {
            for proof in &free_ev {
                citations += 1;
                lines.push(format!("0 @E{}@ _EVID", proof.id));
                lines.extend(citation_lines(proof, 1, &sources, &mask, &[]));
            }
        } else {
            free_evidences = free_ev.len();
        }
    }

    // SOUR records (complete mode)
    let db_folder = crate::database_folder(db_path);
    if options.complete {
        for src in sources.values() {
            lines.push(format!("0 @S{}@ SOUR", src.id));
            let mentions_living = [
                src.label.as_str(),
                src.reference.as_deref().unwrap_or(""),
                src.url.as_deref().unwrap_or(""),
                src.local_file.as_deref().unwrap_or(""),
            ]
            .iter()
            .any(|text| mask.mentions_living(text));
            if mentions_living {
                lines.push(format!("1 TITL {MASKED_NOTE_LABEL}"));
                continue;
            }
            let title = if !src.label.is_empty() {
                src.label.clone()
            } else if let Some(r) = src.reference.as_deref()
                && !r.is_empty()
            {
                r.to_string()
            } else {
                format!("Source {}", src.id)
            };
            lines.extend(note_lines(1, "TITL", &title));
            if let Some(r) = src.reference.as_deref() {
                lines.extend(note_lines(1, "ABBR", r));
            }
            if let Some(url) = src.url.as_deref() {
                lines.extend(note_lines(1, "NOTE", url));
                lines.extend(note_lines(1, "_URL", url));
            }
            if let Some(consulted) = src.consulted.as_deref() {
                lines.extend(note_lines(1, "_CONSULTED", consulted));
            }
            if options.include_documents
                && let Some(local_files) = src.local_file.as_deref()
            {
                for file in local_files
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    lines.push("1 OBJE".to_string());
                    lines.extend(note_lines(2, "FILE", file));
                    let candidate = Path::new(file);
                    let exists = if candidate.is_absolute() {
                        candidate.exists()
                    } else {
                        db_folder.join(candidate).exists()
                    };
                    if !exists {
                        missing_documents.push(file.to_string());
                    }
                }
            }
        }
    }

    // Optional journal (_LOG and _HELP)
    if options.include_journal {
        let log_lines = export_journal(&conn, &mask)?;
        journal_count = log_lines
            .iter()
            .filter(|line| line.starts_with("0 "))
            .count();
        lines.extend(log_lines);
    }

    lines.push("0 TRLR".to_string());

    // Independent leak verification before the file is put in place.
    let content = format!("{}\n", lines.join("\n"));
    services::write_checked(out_path, &content, |draft| mask.check_leaks(draft))?;

    Ok(ExportReport {
        output_path: out_path.to_path_buf(),
        persons: persons.len(),
        masked: mask.living.len(),
        families: valid_fams.len(),
        sources: if options.complete { sources.len() } else { 0 },
        citations,
        journal: journal_count,
        free_evidences,
        missing_documents,
    })
}

fn assign_gedcom_refs(
    persons: &BTreeMap<PersonId, DbPerson>,
    preserve_original: bool,
) -> HashMap<PersonId, String> {
    let mut refs = HashMap::new();
    let mut taken = HashSet::new();
    if preserve_original {
        for (&pid, person) in persons {
            let origin = person
                .gedcom_id
                .as_deref()
                .unwrap_or("")
                .trim()
                .trim_matches('@');
            if !origin.is_empty() && !taken.contains(origin) && !is_reserved_ref(origin) {
                taken.insert(origin.to_string());
                refs.insert(pid, format!("@{origin}@"));
            }
        }
        for &pid in persons.keys() {
            if refs.contains_key(&pid) {
                continue;
            }
            let mut candidate = format!("I{pid}");
            let mut suffix = 1usize;
            while taken.contains(&candidate) {
                suffix += 1;
                candidate = format!("I{pid}X{suffix}");
            }
            taken.insert(candidate.clone());
            refs.insert(pid, format!("@{candidate}@"));
        }
    } else {
        for &pid in persons.keys() {
            refs.insert(pid, format!("@I{pid}@"));
        }
    }
    refs
}

fn is_reserved_ref(token: &str) -> bool {
    let Some(first) = token.as_bytes().first() else {
        return false;
    };
    matches!(first, b'F' | b'S' | b'L' | b'H' | b'E')
        && token.len() > 1
        && token[1..].bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn compose_full_name(given: &str, surname: &str) -> String {
    let g = clean(given);
    let s = clean(surname).to_uppercase();
    [g, s]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('/', "-")
}

fn name_lines(person: &DbPerson) -> Vec<String> {
    let mut given = clean(person.given_names.as_deref().unwrap_or("")).replace('/', "-");
    let surname = clean(person.surname.as_deref().unwrap_or("")).replace('/', "-");
    if given.is_empty() && surname.is_empty() {
        given = clean(&person.full_name).replace('/', "-");
    }
    note_lines(1, "NAME", &format!("{given} /{surname}/"))
}

fn date_place_lines(ev: &DbEvent, mask: &Mask) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(date) = ev.date.as_deref() {
        out.extend(note_lines(2, "DATE", &mask.sanitize(&clean(date))));
    }
    if let Some(place) = ev.place.as_deref() {
        out.extend(note_lines(2, "PLAC", &mask.sanitize(&clean(place))));
    }
    out
}

fn citation_lines(
    proof: &DbEvidence,
    level: i32,
    sources: &BTreeMap<i64, DbSource>,
    mask: &Mask,
    extra: &[String],
) -> Vec<String> {
    let next = level + 1;
    let cert = proof.certainty.trim().to_ascii_uppercase();
    let notes = proof.notes.as_deref().unwrap_or("");
    let refuted = {
        let folded = fold(notes.trim_start());
        folded.starts_with("[refute")
    };
    let mut parts = Vec::new();
    if !proof.claim.is_empty() {
        parts.push(proof.claim.clone());
    }
    if let Some(reader) = proof.reader.as_deref()
        && !reader.is_empty()
    {
        parts.push(format!("({reader})"));
    }
    if !notes.is_empty() {
        parts.push(notes.to_string());
    }
    let mut body = parts.join(" ");

    let mut out = Vec::new();
    if let Some(sid) = proof.source_id
        && let Some(src) = sources.get(&sid)
    {
        out.push(format!("{level} SOUR @S{}@", src.id));
        if let Some(reference) = src.reference.as_deref() {
            out.extend(note_lines(next, "PAGE", &mask.sanitize(&clean(reference))));
        }
        if let Some(quay) = quay_for_certainty(&cert) {
            out.push(format!("{next} QUAY {}", if refuted { "0" } else { quay }));
        }
    } else {
        out.push(format!("{level} SOUR {NO_SOURCE_LABEL}"));
        if !cert.is_empty() {
            body = format!("Certitude {cert} — {body}");
        }
    }
    out.extend(note_lines(next, "NOTE", &mask.sanitize(&body)));
    if !cert.is_empty() {
        out.push(format!("{next} _CERT {cert}"));
    }
    if !proof.claim.is_empty() {
        out.extend(note_lines(next, "_CLAIM", &mask.sanitize(&proof.claim)));
    }
    if let Some(reader) = proof.reader.as_deref()
        && !reader.is_empty()
    {
        out.extend(note_lines(next, "_READER", &mask.sanitize(reader)));
    }
    if !notes.is_empty() {
        out.extend(note_lines(next, "_NOTES", &mask.sanitize(notes)));
    }
    for line in extra {
        out.push(format!("{next} {line}"));
    }
    out
}

fn ordered_pair(a: PersonId, b: PersonId) -> (PersonId, PersonId) {
    if a <= b { (a, b) } else { (b, a) }
}

fn build_families(relations: &[DbRelation]) -> Vec<(Vec<PersonId>, Vec<PersonId>)> {
    let mut parents_of: BTreeMap<PersonId, BTreeSet<PersonId>> = BTreeMap::new();
    for rel in relations {
        if rel.kind == "parent" {
            parents_of
                .entry(rel.person_b)
                .or_default()
                .insert(rel.person_a);
        }
    }
    let mut families = Vec::new();
    let mut used_children = HashSet::new();
    let mut seen_pairs = HashSet::new();
    for rel in relations {
        if !is_union_kind(&rel.kind) {
            continue;
        }
        let pair = ordered_pair(rel.person_a, rel.person_b);
        if !seen_pairs.insert(pair) {
            continue;
        }
        let children: Vec<PersonId> = parents_of
            .iter()
            .filter(|(_, parents)| parents.contains(&pair.0) && parents.contains(&pair.1))
            .map(|(&child, _)| child)
            .collect();
        for &child in &children {
            used_children.insert(child);
        }
        families.push((vec![pair.0, pair.1], children));
    }
    let mut singles: BTreeMap<Vec<PersonId>, Vec<PersonId>> = BTreeMap::new();
    for (&child, parents) in &parents_of {
        if !used_children.contains(&child) {
            let key: Vec<PersonId> = parents.iter().copied().collect();
            singles.entry(key).or_default().push(child);
        }
    }
    for (parents, children) in singles {
        families.push((parents, children));
    }
    families
}

fn marriages_by_family(
    families: &[(Vec<PersonId>, Vec<PersonId>)],
    events_by_person: &HashMap<PersonId, Vec<DbEvent>>,
) -> (HashMap<usize, Vec<Vec<DbEvent>>>, HashSet<i64>) {
    let mut spouse_count: HashMap<PersonId, usize> = HashMap::new();
    for (members, _) in families {
        if members.len() == 2 {
            for &m in members {
                *spouse_count.entry(m).or_default() += 1;
            }
        }
    }
    let event_key = |ev: &DbEvent| {
        (
            clean(ev.date.as_deref().unwrap_or("")),
            clean(ev.place.as_deref().unwrap_or("")),
        )
    };
    let marriages_of = |pid: PersonId| -> Vec<&DbEvent> {
        events_by_person
            .get(&pid)
            .map(|list| list.iter().filter(|e| e.kind == "mariage").collect())
            .unwrap_or_default()
    };

    let mut by_family: HashMap<usize, Vec<Vec<DbEvent>>> = HashMap::new();
    let mut placed: HashSet<i64> = HashSet::new();

    for (idx, (members, _)) in families.iter().enumerate() {
        if members.len() != 2 {
            continue;
        }
        let fam_num = idx + 1;
        let (a, b) = (members[0], members[1]);
        let keys_a: HashSet<(String, String)> =
            marriages_of(a).into_iter().map(event_key).collect();
        let keys_b: HashSet<(String, String)> =
            marriages_of(b).into_iter().map(event_key).collect();
        let common: HashSet<(String, String)> = keys_a
            .intersection(&keys_b)
            .filter(|(d, p)| !(d.is_empty() && p.is_empty()))
            .cloned()
            .collect();

        let mut groups: BTreeMap<((String, String), usize), Vec<DbEvent>> = BTreeMap::new();
        for m in [a, b] {
            for ev in marriages_of(m) {
                let k = event_key(ev);
                if !placed.contains(&ev.id)
                    && (common.contains(&k) || spouse_count.get(&m).copied().unwrap_or(0) == 1)
                {
                    let rank = groups
                        .iter()
                        .filter(|((gk, _), _)| gk == &k)
                        .flat_map(|(_, list)| list.iter())
                        .filter(|other| other.person_id == m)
                        .count();
                    groups.entry((k, rank)).or_default().push(ev.clone());
                    placed.insert(ev.id);
                }
            }
        }
        if !groups.is_empty() {
            by_family.insert(fam_num, groups.into_values().collect());
        }
    }

    let mut leftovers = HashSet::new();
    for list in events_by_person.values() {
        for ev in list {
            if ev.kind == "mariage" && !placed.contains(&ev.id) {
                leftovers.insert(ev.id);
            }
        }
    }
    (by_family, leftovers)
}

fn export_journal(conn: &Connection, mask: &Mask) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT id, searched_on, base, query, period, result, next_step
         FROM research_log ORDER BY id",
    )?;
    let log_rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
        ))
    })?;
    for row in log_rows {
        let (id, date, base, query, period, result, next_step) = row?;
        lines.push(format!("0 @L{id}@ _LOG"));
        if let Some(d) = date.as_deref() {
            lines.extend(note_lines(1, "DATE", &clean(d)));
        }
        let body = [
            Some(base),
            Some(query),
            period.filter(|s| !s.is_empty()),
            Some(result),
            next_step.filter(|s| !s.is_empty()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" | ");
        lines.extend(note_lines(1, "NOTE", &mask.sanitize(&body)));
    }
    let mut stmt = conn.prepare(
        "SELECT id, asked_on, request, answer, status
         FROM help_requests ORDER BY id",
    )?;
    let help_rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;
    for row in help_rows {
        let (id, date, request, answer, status) = row?;
        lines.push(format!("0 @H{id}@ _HELP"));
        if let Some(d) = date.as_deref() {
            lines.extend(note_lines(1, "DATE", &clean(d)));
        }
        let body = [
            Some(request),
            answer.filter(|s| !s.is_empty()),
            status.filter(|s| !s.is_empty()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" | ");
        lines.extend(note_lines(1, "NOTE", &mask.sanitize(&body)));
    }
    Ok(lines)
}

fn load_db_persons(conn: &Connection) -> Result<BTreeMap<PersonId, DbPerson>> {
    let mut stmt = conn.prepare(
        "SELECT id, gedcom_id, full_name, given_names, surname, birth_name, sex, notes
         FROM persons ORDER BY id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(DbPerson {
            id: row.get(0)?,
            gedcom_id: row.get(1)?,
            full_name: row.get(2)?,
            given_names: row.get(3)?,
            surname: row.get(4)?,
            birth_name: row.get(5)?,
            sex: row.get(6)?,
            notes: row.get(7)?,
        })
    })?;
    let mut map = BTreeMap::new();
    for row in rows {
        let p = row?;
        map.insert(p.id, p);
    }
    Ok(map)
}

fn load_db_events(conn: &Connection) -> Result<Vec<DbEvent>> {
    let mut stmt =
        conn.prepare("SELECT id, person_id, kind, date, place, details FROM events ORDER BY id")?;
    let rows = stmt.query_map([], |row| {
        Ok(DbEvent {
            id: row.get(0)?,
            person_id: row.get(1)?,
            kind: row.get(2)?,
            date: row.get(3)?,
            place: row.get(4)?,
            details: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn load_db_relations(conn: &Connection) -> Result<Vec<DbRelation>> {
    let mut stmt =
        conn.prepare("SELECT id, person_a, person_b, kind FROM relations ORDER BY id")?;
    let rows = stmt.query_map([], |row| {
        Ok(DbRelation {
            id: row.get(0)?,
            person_a: row.get(1)?,
            person_b: row.get(2)?,
            kind: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn load_db_sources(conn: &Connection) -> Result<BTreeMap<i64, DbSource>> {
    let mut stmt = conn.prepare(
        "SELECT id, label, url, reference, local_file, consulted FROM sources ORDER BY id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(DbSource {
            id: row.get(0)?,
            label: row.get(1)?,
            url: row.get(2)?,
            reference: row.get(3)?,
            local_file: row.get(4)?,
            consulted: row.get(5)?,
        })
    })?;
    let mut map = BTreeMap::new();
    for row in rows {
        let s = row?;
        map.insert(s.id, s);
    }
    Ok(map)
}

fn load_db_evidence(conn: &Connection) -> Result<Vec<DbEvidence>> {
    let mut stmt = conn.prepare(
        "SELECT id, claim, event_id, relation_id, source_id, certainty, reader, notes
         FROM evidence ORDER BY id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(DbEvidence {
            id: row.get(0)?,
            claim: row.get(1)?,
            event_id: row.get(2)?,
            relation_id: row.get(3)?,
            source_id: row.get(4)?,
            certainty: row.get(5)?,
            reader: row.get(6)?,
            notes: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn read_root_id(conn: &Connection) -> Option<PersonId> {
    let raw: String = conn
        .query_row(
            "SELECT valeur FROM parametres WHERE cle = 'racine_person_id'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    raw.trim().parse::<PersonId>().ok()
}
