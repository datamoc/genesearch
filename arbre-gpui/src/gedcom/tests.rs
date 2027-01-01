//! Tests de gedcom, extraits du module inline.
use std::fs;
use std::path::Path;

use rusqlite::Connection;

use super::*;
use crate::model::Tree;
use crate::services;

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

#[test]
fn a_crafted_file_neither_panics_nor_exhausts_the_stack() {
    // A no-break space takes two bytes: it must not be cut in the middle.
    let (records, _) = parse_records("0 @I1@ INDI\n1 NAME\u{a0}Paul /EXEMPLE/\n");
    assert_eq!(records[0].children[0].value, "Paul /EXEMPLE/");

    let deep = (0..50_000)
        .map(|level| format!("{level} NOTE x\n"))
        .collect::<String>();
    let (records, warnings) = parse_records(&deep);
    assert_eq!(records.len(), 1);
    assert_eq!(warnings.len(), 50_000 - 100);
}
