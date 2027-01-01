//! Tests des fiches MCP et du contrôle de cohérence.

use super::*;
use crate::mcp::graphe::tests::{BaseGraphe, args};
use crate::mcp::rapports::list_affirmations;
use rusqlite::Connection;
use serde_json::json;

fn base_avec_lectures() -> BaseGraphe {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO sources (id, label, url, reference, local_file, consulted, published)
             VALUES (1, 'Acte test', 'https://example.test/acte', 'cote-1', 'images/a.jpg;images/b.jpg', '2026-01-01', 1);
             INSERT INTO readings (id, source_id, locator_type, locator_value, transcription, observation, reader, supersedes)
             VALUES (1, 1, 'page', 'p. 1', 'Texte ancien', 'Observation ancienne', 'Lecteur 1', NULL),
                    (2, 1, 'page', 'p. 2', 'Texte complet de la lecture', 'Observation complète', 'Lecteur 2', 1);
             INSERT INTO claims (id, subject_type, subject_id, proposition, status, certainty, created_by, notes, supersedes)
             VALUES (1, 'person', 1, 'Proposition complète', 'supported', 'A', 'agent-test', 'Notes complètes', NULL),
                    (2, 'person', 1, 'Proposition remplacée', 'proposed', 'B', 'agent-test', NULL, 1);
             INSERT INTO claim_readings (claim_id, reading_id, stance, note)
             VALUES (1, 2, 'supports', 'appui'), (1, 1, 'contradicts', 'ancienne lecture');
             INSERT INTO reading_targets (reading_id, target_key, person_id, field_name)
             VALUES (2, 'person:1', 1, 'naissance');
             INSERT INTO media (id, source_id, filename, original_filename, media_type, mime_type)
             VALUES (1, 1, 'images/a.jpg', 'a.jpg', 'original', 'image/jpeg');",
        )
        .unwrap();
    base
}

#[test]
fn affirmation_complete_avec_notes_et_lectures() {
    let base = base_avec_lectures();
    let valeur = get_affirmation(&base.0, &args(json!({"affirmation_id": 1}))).unwrap();
    assert_eq!(valeur["proposition"], "Proposition complète");
    assert_eq!(valeur["notes"], "Notes complètes");
    assert_eq!(valeur["nb_lectures"], 2);
    let lectures = valeur["lectures"].as_array().unwrap();
    assert!(lectures.iter().any(|l| l["stance"] == "supports"));
    assert!(lectures.iter().any(|l| l["stance"] == "contradicts"));
}

#[test]
fn lecture_complete_avec_personnes_et_remplacements() {
    let base = base_avec_lectures();
    let valeur = get_lecture(&base.0, &args(json!({"lecture_id": 2}))).unwrap();
    assert_eq!(valeur["transcription"], "Texte complet de la lecture");
    assert_eq!(valeur["observation"], "Observation complète");
    assert_eq!(valeur["personnes_liees"].as_array().unwrap().len(), 1);
    assert_eq!(valeur["lecture_remplacee"]["id"], 1);

    let ancienne = get_lecture(&base.0, &args(json!({"id": 1}))).unwrap();
    assert_eq!(ancienne["lectures_remplaçantes"][0]["id"], 2);
}

#[test]
fn source_enrichie_avec_lectures_affirmations_et_images() {
    let base = base_avec_lectures();
    let valeur = sources::get_source(&base.0, &args(json!({"source_id": 1}))).unwrap();
    assert_eq!(valeur["nb_lectures"], 2);
    assert_eq!(valeur["nb_affirmations"], 1);
    assert_eq!(valeur["nb_images"], 1);
    assert_eq!(valeur["nb_fichiers_locaux"], 2);
    assert_eq!(
        valeur["lectures"][1]["personnes_liees"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn liste_affirmations_pagine_et_texte_complet() {
    let base = base_avec_lectures();
    let premiere = list_affirmations(&base.0, &args(json!({"page": 1, "limite": 1}))).unwrap();
    assert_eq!(premiere["total"], 2);
    assert_eq!(premiere["pages"], 2);
    assert_eq!(premiere["affirmations"].as_array().unwrap().len(), 1);
    let seconde = list_affirmations(
        &base.0,
        &args(json!({"page": 2, "limite": 1, "texte_complet": true})),
    )
    .unwrap();
    assert_eq!(seconde["page"], 2);
    assert!(seconde["affirmations"][0].get("notes").is_some());
}

#[test]
fn coherence_returns_contradictions_with_dates() {
    let base = BaseGraphe::nouvelle();
    Connection::open(&base.0)
        .unwrap()
        .execute_batch(
            "INSERT INTO events (id, person_id, kind, date, place) VALUES
                (100, 1, 'naissance', '1800', 'Metz'),
                (101, 2, 'deces', '1790', 'Metz'),
                (102, 2, 'naissance', '1805', 'Metz');",
        )
        .unwrap();
    let valeur =
        coherence::controler_coherence(&base.0, &args(json!({"severite": "contradiction"})))
            .unwrap();
    assert!(valeur["contradictions"].as_u64().unwrap() >= 1);
    let alertes = valeur["alertes"].as_array().unwrap();
    assert!(!alertes.is_empty());
    assert_eq!(valeur["a_conclure"], false);
    assert!(alertes[0]["enfant"]["date"].is_string() || alertes[0]["parent"]["date"].is_string());
}
