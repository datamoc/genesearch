use super::WRAP_WIDTH;

// ---------------------------------------------------------------------------
// Text / wrapping / mapping helpers
// ---------------------------------------------------------------------------

pub(crate) fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn wrap_chunks(text: &str) -> Vec<&str> {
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

pub(crate) fn note_lines(level: i32, tag: &str, text: &str) -> Vec<String> {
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

pub(crate) fn event_tag(kind: &str) -> Option<&'static str> {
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

pub(crate) fn event_kind_from_tag(tag: &str) -> Option<&'static str> {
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

pub(crate) fn quay_for_certainty(certainty: &str) -> Option<&'static str> {
    match certainty.trim().to_ascii_uppercase().as_str() {
        "A" => Some("3"),
        "B" => Some("2"),
        "C" => Some("1"),
        _ => None,
    }
}

pub(crate) fn certainty_for_quay(quay: &str) -> &'static str {
    match quay.trim() {
        "3" => "A",
        "2" => "B",
        "1" => "C",
        _ => "B",
    }
}

pub(crate) fn is_union_kind(kind: &str) -> bool {
    matches!(kind, "époux" | "union")
}


