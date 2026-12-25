//! GEDCOM 5.5.1 (UTF-8) import and export matching the Python reference
//! (`recherche-genealogique/scripts/gedcom_export.py`, `gedcom_import.py`,
//! `gedcom_masque.py`, `gedcom_texte.py`).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::{model::PersonId, services};

const WRAP_WIDTH: usize = 200;
const LIVING_WINDOW_YEARS: i32 = 111;
const MASKED_PERSON_LABEL: &str = "Vivant /Masqué/";
const MASKED_NOTE_LABEL: &str = "[Texte masqué : mentionne une personne probablement vivante]";
const NO_SOURCE_LABEL: &str = "Sans source enregistrée";

const HEADER: [&str; 6] = [
    "0 HEAD",
    "1 SOUR recherche-genealogique",
    "1 GEDC",
    "2 VERS 5.5.1",
    "2 FORM LINEAGE-LINKED",
    "1 CHAR UTF-8",
];

// ---------------------------------------------------------------------------
// Public options and reports
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub complete: bool,
    pub include_living: bool,
    pub include_journal: bool,
    pub include_documents: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            complete: true,
            include_living: false,
            include_journal: false,
            include_documents: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportReport {
    pub output_path: PathBuf,
    pub persons: usize,
    pub masked: usize,
    pub families: usize,
    pub sources: usize,
    pub citations: usize,
    pub journal: usize,
    pub free_evidences: usize,
    pub missing_documents: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ImportOptions {
    pub label: String,
    pub restore: bool,
    pub merge: bool,
    pub backup_before_write: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            label: "Import GEDCOM".to_string(),
            restore: false,
            merge: false,
            backup_before_write: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub database_path: PathBuf,
    pub persons: usize,
    pub events: usize,
    pub relations: usize,
    pub sources: usize,
    pub restored_levels: bool,
    pub root_person_id: Option<PersonId>,
    pub backup_path: Option<PathBuf>,
    pub skipped_tags: Vec<(String, usize)>,
    pub warnings: Vec<String>,
    pub is_own_export: bool,
}

// ---------------------------------------------------------------------------
// GEDCOM node tree & parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct GedNode {
    pub level: i32,
    pub xref: Option<String>,
    pub tag: String,
    pub value: String,
    pub children: Vec<GedNode>,
}

impl GedNode {
    fn child(&self, tag: &str) -> Option<&GedNode> {
        self.children.iter().find(|node| node.tag == tag)
    }

    fn values(&self, tag: &str) -> Vec<&str> {
        self.children
            .iter()
            .filter(|node| node.tag == tag && !node.value.is_empty())
            .map(|node| node.value.as_str())
            .collect()
    }

    fn first(&self, tag: &str) -> Option<&str> {
        self.values(tag).into_iter().next()
    }
}

/// Read a GEDCOM file handling UTF-16 BOM, UTF-8 BOM, UTF-8 and Latin-1 fallback.
pub fn read_gedcom_text(path: &Path) -> Result<String> {
    let raw = fs::read(path)
        .with_context(|| format!("Impossible de lire le fichier GEDCOM {}", path.display()))?;
    if raw.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = raw[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        return Ok(String::from_utf16_lossy(&units));
    }
    if raw.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = raw[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect();
        return Ok(String::from_utf16_lossy(&units));
    }
    let slice = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
    match std::str::from_utf8(slice) {
        Ok(text) => Ok(text.to_string()),
        Err(_) => Ok(slice.iter().map(|&byte| byte as char).collect()),
    }
}

/// Parse GEDCOM text into level-0 records, folding `CONC` and `CONT` into their parent.
pub fn parse_records(text: &str) -> (Vec<GedNode>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut stack: Vec<GedNode> = vec![GedNode {
        level: -1,
        tag: "ROOT".to_string(),
        ..Default::default()
    }];

    for (line_idx, raw_line) in split_gedcom_lines(text).enumerate() {
        let trimmed = raw_line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let Some((level, xref, tag, value)) = parse_line(trimmed) else {
            warnings.push(format!("Ligne {} ignorée (syntaxe invalide)", line_idx + 1));
            continue;
        };
        if (tag == "CONC" || tag == "CONT")
            && let Some(top) = stack.last_mut()
            && top.level < level
        {
            if tag == "CONT" {
                top.value.push('\n');
            }
            top.value.push_str(value);
            continue;
        }
        while stack.last().is_some_and(|node| node.level >= level) {
            let finished = stack.pop().expect("non-empty stack");
            if let Some(parent) = stack.last_mut() {
                parent.children.push(finished);
            }
        }
        stack.push(GedNode {
            level,
            xref,
            tag: tag.to_string(),
            value: value.to_string(),
            children: Vec::new(),
        });
    }

    while stack.len() > 1 {
        let finished = stack.pop().expect("non-empty stack");
        if let Some(parent) = stack.last_mut() {
            parent.children.push(finished);
        }
    }
    (
        stack.pop().map(|root| root.children).unwrap_or_default(),
        warnings,
    )
}

fn split_gedcom_lines(text: &str) -> impl Iterator<Item = &str> {
    GedLineIter { rest: text }
}

struct GedLineIter<'a> {
    rest: &'a str,
}

impl<'a> Iterator for GedLineIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let bytes = self.rest.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() && bytes[idx] != b'\n' && bytes[idx] != b'\r' {
            idx += 1;
        }
        let line = &self.rest[..idx];
        if idx < bytes.len() {
            if bytes[idx] == b'\r' && bytes.get(idx + 1) == Some(&b'\n') {
                self.rest = &self.rest[idx + 2..];
            } else {
                self.rest = &self.rest[idx + 1..];
            }
        } else {
            self.rest = "";
        }
        Some(line)
    }
}

fn parse_line(line: &str) -> Option<(i32, Option<String>, &str, &str)> {
    let mut parts = line.splitn(2, char::is_whitespace);
    let level_str = parts.next()?;
    if level_str.is_empty() || !level_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let level: i32 = level_str.parse().ok()?;
    let mut rest = parts.next()?.trim_start();
    if rest.is_empty() {
        return None;
    }
    let xref = if rest.starts_with('@') {
        let end = rest[1..].find('@')? + 2;
        let token = &rest[..end];
        rest = rest[end..].trim_start();
        Some(token.to_string())
    } else {
        None
    };
    let tag_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let tag = &rest[..tag_end];
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let value = if tag_end < rest.len() {
        rest[tag_end + 1..].trim_end()
    } else {
        ""
    };
    Some((level, xref, tag, value))
}

fn is_pointer(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.len() >= 3
        && trimmed.starts_with('@')
        && trimmed.ends_with('@')
        && !trimmed[1..trimmed.len() - 1].contains(char::is_whitespace)
        && !trimmed[1..trimmed.len() - 1].contains('@')
}

fn is_own_export(records: &[GedNode]) -> bool {
    records
        .iter()
        .find(|rec| rec.tag == "HEAD")
        .and_then(|head| head.first("SOUR"))
        == Some("recherche-genealogique")
}

fn verify_records(records: &[GedNode]) -> Result<()> {
    if !records.iter().any(|rec| rec.tag == "INDI") {
        bail!("Le fichier GEDCOM ne contient aucune personne (INDI).");
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for rec in records {
        if let Some(xref) = rec.xref.as_deref() {
            *counts.entry(xref).or_default() += 1;
        }
    }
    let duplicates: Vec<&str> = counts
        .into_iter()
        .filter_map(|(xref, count)| (count > 1).then_some(xref))
        .collect();
    if !duplicates.is_empty() {
        let preview = duplicates
            .iter()
            .take(5)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        bail!(
            "Identifiants GEDCOM en double ({}) : {preview}",
            duplicates.len()
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Text / wrapping / mapping helpers
// ---------------------------------------------------------------------------

fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn wrap_chunks(text: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut remaining = text;
    while remaining.chars().count() > WRAP_WIDTH {
        let mut char_indices: Vec<(usize, char)> = remaining.char_indices().collect();
        char_indices.push((remaining.len(), ' '));
        let mut end_char = WRAP_WIDTH;
        while end_char > 1
            && (char_indices[end_char - 1].1.is_whitespace()
                || char_indices[end_char].1.is_whitespace())
        {
            end_char -= 1;
        }
        if end_char == 1 {
            end_char = WRAP_WIDTH;
        }
        let byte_end = char_indices[end_char].0;
        chunks.push(&remaining[..byte_end]);
        remaining = &remaining[byte_end..];
    }
    chunks.push(remaining);
    chunks
}

fn note_lines(level: i32, tag: &str, text: &str) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n").replace(
        ['\u{000b}', '\u{000c}', '\u{0085}', '\u{2028}', '\u{2029}'],
        "\n",
    );
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (i, paragraph) in trimmed.split('\n').enumerate() {
        for (j, chunk) in wrap_chunks(paragraph).into_iter().enumerate() {
            if i == 0 && j == 0 {
                out.push(format!("{level} {tag} {chunk}"));
            } else {
                let cont = if j > 0 { "CONC" } else { "CONT" };
                out.push(format!("{} {cont} {chunk}", level + 1));
            }
        }
    }
    out
}

fn event_tag(kind: &str) -> Option<&'static str> {
    match kind {
        "naissance" => Some("BIRT"),
        "baptême" => Some("CHR"),
        "décès" => Some("DEAT"),
        "inhumation" => Some("BURI"),
        "profession" => Some("OCCU"),
        "résidence" => Some("RESI"),
        "émigration" => Some("EMIG"),
        "immigration" => Some("IMMI"),
        "recensement" => Some("CENS"),
        _ => None,
    }
}

fn event_kind_from_tag(tag: &str) -> Option<&'static str> {
    match tag {
        "BIRT" => Some("naissance"),
        "CHR" | "BAPM" => Some("baptême"),
        "DEAT" => Some("décès"),
        "BURI" => Some("inhumation"),
        "MARR" => Some("mariage"),
        "DIV" => Some("divorce"),
        "OCCU" => Some("profession"),
        "RESI" => Some("résidence"),
        "EMIG" => Some("émigration"),
        "IMMI" => Some("immigration"),
        "CENS" => Some("recensement"),
        _ => None,
    }
}

fn quay_for_certainty(certainty: &str) -> Option<&'static str> {
    match certainty.trim().to_ascii_uppercase().as_str() {
        "A" => Some("3"),
        "B" => Some("2"),
        "C" => Some("1"),
        _ => None,
    }
}

fn certainty_for_quay(quay: &str) -> &'static str {
    match quay.trim() {
        "3" => "A",
        "2" => "B",
        "1" => "C",
        _ => "B",
    }
}

fn is_union_kind(kind: &str) -> bool {
    matches!(kind, "époux" | "union")
}

fn fold_text(text: &str) -> String {
    text.nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(char::to_lowercase)
        .collect()
}

fn flatten_for_mask(text: &str) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for ch in fold_text(text).chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim_end().to_string()
}

fn extract_year(date: &str) -> Option<i32> {
    let bytes = date.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i..i + 4].iter().all(|b| b.is_ascii_digit()) {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
            let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_digit();
            if before_ok && after_ok {
                let slice = &date[i..i + 4];
                if let Ok(year) = slice.parse::<i32>()
                    && (1000..=2100).contains(&year)
                {
                    return Some(year);
                }
            }
        }
        i += 1;
    }
    None
}

fn current_year() -> i32 {
    services::today_iso()
        .split('-')
        .next()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(2026)
}

// ---------------------------------------------------------------------------
// Database row structs for export
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct DbPerson {
    id: PersonId,
    gedcom_id: Option<String>,
    full_name: String,
    given_names: Option<String>,
    surname: Option<String>,
    birth_name: Option<String>,
    sex: Option<String>,
    notes: Option<String>,
}

#[derive(Clone, Debug)]
struct DbEvent {
    id: i64,
    person_id: PersonId,
    kind: String,
    date: Option<String>,
    place: Option<String>,
    details: Option<String>,
}

#[derive(Clone, Debug)]
struct DbRelation {
    id: i64,
    person_a: PersonId,
    person_b: PersonId,
    kind: String,
}

#[derive(Clone, Debug)]
struct DbEvidence {
    id: i64,
    claim: String,
    event_id: Option<i64>,
    relation_id: Option<i64>,
    source_id: Option<i64>,
    certainty: String,
    reader: Option<String>,
    notes: Option<String>,
}

#[derive(Clone, Debug)]
struct DbSource {
    id: i64,
    label: String,
    url: Option<String>,
    reference: Option<String>,
    local_file: Option<String>,
    consulted: Option<String>,
}

// ---------------------------------------------------------------------------
// Living-person mask & independent second-pass leak checker
// ---------------------------------------------------------------------------

struct Mask {
    living: HashSet<PersonId>,
    phrases: Vec<String>,
}

impl Mask {
    fn new(
        persons: &BTreeMap<PersonId, DbPerson>,
        events_by_person: &HashMap<PersonId, Vec<DbEvent>>,
        active: bool,
        year_now: i32,
    ) -> Self {
        if !active {
            return Self {
                living: HashSet::new(),
                phrases: Vec::new(),
            };
        }
        let cutoff = year_now - LIVING_WINDOW_YEARS;
        let mut living = HashSet::new();
        for (pid, person) in persons {
            let events = events_by_person.get(pid).map(Vec::as_slice).unwrap_or(&[]);
            let has_death = events.iter().any(|ev| {
                matches!(
                    ev.kind.as_str(),
                    "décès" | "inhumation" | "succession" | "death" | "burial"
                )
            });
            if has_death {
                continue;
            }
            let marked_private = person.notes.as_deref().is_some_and(|notes| {
                let folded = fold_text(notes);
                folded.contains("[prive") || folded.contains("#apriv")
            });
            if marked_private {
                living.insert(*pid);
                continue;
            }
            let birth_year = events
                .iter()
                .filter(|ev| matches!(ev.kind.as_str(), "naissance" | "baptême" | "birth"))
                .filter_map(|ev| ev.date.as_deref().and_then(extract_year))
                .min();
            match birth_year {
                Some(year) if year < cutoff => {}
                _ => {
                    living.insert(*pid);
                }
            }
        }
        let mut phrase_set = BTreeSet::new();
        for pid in &living {
            let person = &persons[pid];
            let full = flatten_for_mask(&person.full_name);
            if full.contains(' ') {
                phrase_set.insert(full);
            }
            let given = flatten_for_mask(person.given_names.as_deref().unwrap_or(""));
            let surname = flatten_for_mask(person.surname.as_deref().unwrap_or(""));
            if !given.is_empty() && !surname.is_empty() {
                let first_given = given.split_whitespace().next().unwrap_or("");
                for g in [given.as_str(), first_given] {
                    if !g.is_empty() {
                        phrase_set.insert(format!("{g} {surname}"));
                        phrase_set.insert(format!("{surname} {g}"));
                    }
                }
            }
        }
        let mut phrases: Vec<String> = phrase_set.into_iter().collect();
        phrases.sort_by_key(|item| std::cmp::Reverse(item.len()));
        Self { living, phrases }
    }

    fn mentions_living(&self, text: &str) -> bool {
        if self.phrases.is_empty() || text.is_empty() {
            return false;
        }
        let padded = format!(" {} ", flatten_for_mask(text));
        self.phrases
            .iter()
            .any(|phrase| padded.contains(&format!(" {phrase} ")))
    }

    fn sanitize(&self, text: &str) -> String {
        if text.is_empty() {
            String::new()
        } else if self.mentions_living(text) {
            MASKED_NOTE_LABEL.to_string()
        } else {
            text.to_string()
        }
    }

    fn check_leaks(&self, path: &Path) -> Result<()> {
        if self.phrases.is_empty() {
            return Ok(());
        }
        let text = read_gedcom_text(path)?;
        let (records, _) = parse_records(&text);
        let mut leaks = BTreeSet::new();

        fn visit(
            mask: &Mask,
            node: &GedNode,
            trail: &mut Vec<String>,
            leaks: &mut BTreeSet<String>,
        ) {
            trail.push(node.tag.clone());
            let is_indi_name = trail.len() == 2 && trail[0] == "INDI" && trail[1] == "NAME";
            if !is_indi_name && mask.mentions_living(&node.value) {
                leaks.insert(trail.join("/"));
            }
            for child in &node.children {
                visit(mask, child, trail, leaks);
            }
            trail.pop();
        }

        let mut trail = Vec::new();
        for record in &records {
            visit(self, record, &mut trail, &mut leaks);
        }
        if !leaks.is_empty() {
            let where_list = leaks.into_iter().collect::<Vec<_>>().join(", ");
            bail!(
                "Export annulé : nom d’une personne probablement vivante détecté dans {where_list}"
            );
        }
        Ok(())
    }
}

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

    let mask = Mask::new(
        &persons,
        &events_by_person,
        !options.include_living,
        current_year(),
    );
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

    // Safe atomic write + independent leak verification
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
    }
    let temp_name = format!(
        "{}.provisoire",
        out_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("export.ged")
    );
    let temp_path = out_path.with_file_name(temp_name);
    let content = format!("{}\n", lines.join("\n"));
    let write_res = fs::write(&temp_path, content)
        .with_context(|| format!("Impossible d’écrire {}", temp_path.display()))
        .and_then(|()| mask.check_leaks(&temp_path))
        .and_then(|()| {
            #[cfg(windows)]
            if out_path.exists() {
                let _ = fs::remove_file(out_path);
            }
            fs::rename(&temp_path, out_path)
                .with_context(|| format!("Impossible de remplacer {}", out_path.display()))
        });
    if write_res.is_err() {
        let _ = fs::remove_file(&temp_path);
        write_res?;
    }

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

fn compose_full_name(given: &str, surname: &str) -> String {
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
        let folded = fold_text(notes.trim_start());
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tree;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arbre-gpui-gedcom-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn seed_sample_db(path: &Path) {
        services::create_database(path, None).expect("create db");
        let conn = Connection::open(path).expect("open db");
        conn.execute_batch(
            "INSERT INTO persons (id, gedcom_id, full_name, given_names, surname, sex, notes) VALUES
                (1, '@I1@', 'Jean MARTIN', 'Jean', 'MARTIN', 'M', 'Père né au village'),
                (2, '@I2@', 'Marie DURAND', 'Marie', 'DURAND', 'F', 'Grand-mère de Léa Martin'),
                (3, '@I3@', 'Léa MARTIN', 'Léa', 'MARTIN', 'F', NULL);
             INSERT INTO sources (id, label, reference) VALUES
                (1, 'AD69, BMS 1840', 'vue 12');
             INSERT INTO events (id, person_id, kind, date, place, details) VALUES
                (1, 1, 'naissance', '1840-05-12', 'Lyon, Rhône', NULL),
                (2, 1, 'décès', '1910-03-04', 'Lyon, Rhône', NULL),
                (3, 2, 'naissance', '1842-07-01', 'Villeurbanne', NULL),
                (4, 2, 'décès', '1908-11-22', 'Lyon, Rhône', NULL),
                (5, 3, 'naissance', '2005-09-15', 'Paris', NULL);
             INSERT INTO relations (id, person_a, person_b, kind) VALUES
                (1, 1, 2, 'époux'),
                (2, 1, 3, 'parent');
             INSERT INTO evidence (id, claim, event_id, relation_id, source_id, certainty, reader, notes) VALUES
                (1, 'Naissance Jean', 1, NULL, 1, 'A', 'Michel', 'Acte lu'),
                (2, 'Lien père-fille', NULL, 2, 1, 'B', 'Michel', NULL);
             INSERT INTO parametres (cle, valeur) VALUES ('racine_person_id', '1');",
        )
        .expect("seed db");
    }

    #[test]
    fn conc_cont_wrapping_and_parsing_round_trip() {
        let long = format!(
            "Ligne une {}\nDeuxième ligne avec accents éèà",
            "mot ".repeat(65).trim_end()
        );
        let lines = note_lines(1, "NOTE", &long);
        assert!(lines.len() >= 3);
        let ged = format!("0 HEAD\n0 @I1@ INDI\n{}\n0 TRLR\n", lines.join("\n"));
        let (records, warnings) = parse_records(&ged);
        assert!(warnings.is_empty());
        assert_eq!(records[1].child("NOTE").expect("NOTE child").value, long);
    }

    #[test]
    fn export_complete_private_round_trips_into_fresh_db() {
        let dir = temp_dir("roundtrip");
        let src_db = dir.join("source.db");
        let ged_path = dir.join("export.ged");
        let dst_db = dir.join("restored.db");
        seed_sample_db(&src_db);

        let report = export_gedcom(
            &src_db,
            &ged_path,
            &ExportOptions {
                complete: true,
                include_living: true,
                include_journal: true,
                include_documents: true,
            },
        )
        .expect("export gedcom");
        assert_eq!(report.persons, 3);
        assert_eq!(report.masked, 0);
        assert_eq!(report.sources, 1);
        assert_eq!(report.citations, 2);

        let ged_text = read_gedcom_text(&ged_path).expect("read ged");
        assert!(ged_text.contains("1 _ROOT Y"));
        assert!(ged_text.contains("3 QUAY 3"));

        services::create_database(&dst_db, None).expect("create dst db");
        let imp = import_gedcom(
            &ged_path,
            &dst_db,
            &ImportOptions {
                restore: true,
                ..Default::default()
            },
        )
        .expect("import gedcom");
        assert!(imp.is_own_export);
        assert_eq!(imp.persons, 3);
        assert!(imp.root_person_id.is_some());

        let tree = Tree::load(&dst_db).expect("load restored tree");
        assert_eq!(tree.len(), 3);
        assert_eq!(tree.default_racine(), imp.root_person_id);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_masked_hides_living_people_and_notes_naming_them() {
        let dir = temp_dir("masked");
        let src_db = dir.join("source.db");
        let ged_path = dir.join("masked.ged");
        seed_sample_db(&src_db);

        let report = export_gedcom(
            &src_db,
            &ged_path,
            &ExportOptions {
                complete: true,
                include_living: false,
                include_journal: false,
                include_documents: false,
            },
        )
        .expect("export masked");
        assert_eq!(report.masked, 1);

        let text = read_gedcom_text(&ged_path).expect("read masked ged");
        assert!(text.contains(MASKED_PERSON_LABEL));
        assert!(text.contains(MASKED_NOTE_LABEL));
        assert!(!text.contains("Léa Martin"));
        assert!(!text.contains("2005-09-15"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_refuses_duplicate_xrefs_without_writing() {
        let dir = temp_dir("dup");
        let db = dir.join("empty.db");
        let ged = dir.join("dup.ged");
        services::create_database(&db, None).expect("create db");
        fs::write(
            &ged,
            "0 HEAD\n1 CHAR UTF-8\n0 @I1@ INDI\n1 NAME A /B/\n0 @I1@ INDI\n1 NAME C /D/\n0 TRLR\n",
        )
        .expect("write bad ged");
        assert!(import_gedcom(&ged, &db, &ImportOptions::default()).is_err());
        let tree = Tree::load(&db).expect("load db");
        assert!(tree.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_merge_creates_backup_before_writing() {
        let dir = temp_dir("merge");
        let db = dir.join("base.db");
        let ged = dir.join("extra.ged");
        seed_sample_db(&db);
        fs::write(
            &ged,
            "0 HEAD\n1 CHAR UTF-8\n0 @I99@ INDI\n1 NAME Paul /LEROY/\n1 SEX M\n0 TRLR\n",
        )
        .expect("write extra ged");

        let report = import_gedcom(
            &ged,
            &db,
            &ImportOptions {
                merge: true,
                backup_before_write: true,
                ..Default::default()
            },
        )
        .expect("merge import");
        assert!(report.backup_path.as_ref().is_some_and(|p| p.is_file()));
        assert_eq!(Tree::load(&db).expect("reload").len(), 4);

        let _ = fs::remove_dir_all(&dir);
    }
}
