use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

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
    pub(crate) fn child(&self, tag: &str) -> Option<&GedNode> {
        self.children.iter().find(|node| node.tag == tag)
    }

    pub(crate) fn values(&self, tag: &str) -> Vec<&str> {
        self.children
            .iter()
            .filter(|node| node.tag == tag && !node.value.is_empty())
            .map(|node| node.value.as_str())
            .collect()
    }

    pub(crate) fn first(&self, tag: &str) -> Option<&str> {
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

/// Deepest level of the GEDCOM standard. Records are read recursively: without
/// a limit, a crafted file would exhaust the stack.
const MAX_LEVEL: i32 = 99;

fn parse_line(line: &str) -> Option<(i32, Option<String>, &str, &str)> {
    let mut parts = line.splitn(2, char::is_whitespace);
    let level_str = parts.next()?;
    if level_str.is_empty() || !level_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let level: i32 = level_str.parse().ok()?;
    if level > MAX_LEVEL {
        return None;
    }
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
    // The separator can take several bytes, such as a no-break space.
    let (tag, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    Some((level, xref, tag, value.trim_end()))
}

pub(crate) fn is_pointer(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.len() >= 3
        && trimmed.starts_with('@')
        && trimmed.ends_with('@')
        && !trimmed[1..trimmed.len() - 1].contains(char::is_whitespace)
        && !trimmed[1..trimmed.len() - 1].contains('@')
}

pub(crate) fn is_own_export(records: &[GedNode]) -> bool {
    records
        .iter()
        .find(|rec| rec.tag == "HEAD")
        .and_then(|head| head.first("SOUR"))
        == Some("recherche-genealogique")
}

pub(crate) fn verify_records(records: &[GedNode]) -> Result<()> {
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
