//! Vues « outils » du graphe généalogique : preuves, chronologie,
//! statistiques, parenté et carte.
//!
//! Ancien `views/tools.rs` monolithique (1 461 lignes), découpé par domaine.

mod kinship;
mod map;
mod proofs;
mod statistics;
mod timeline;

pub(in crate::ui) use map::MapData;

/// First letter of each hyphenated part in capitals.
fn capitalized(text: &str) -> String {
    text.split('-')
        .map(|part| {
            let mut letters = part.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
pub(crate) use map::{MapProjection, crosses_antimeridian, normalize_longitude, route_segments};

#[cfg(test)]
#[path = "../tools_tests.rs"]
mod tests;
