//! Tests de view_model, extraits du module inline.
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use rusqlite::Connection;

use std::collections::{BTreeMap, HashSet};

use crate::model::{PersonId, Tree, exact_year};

use super::*;

struct Fixture {
    tree: Tree,
    path: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn fixture() -> Fixture {
    fixture_with_extra_sql("")
}

fn fixture_with_extra_sql(extra_sql: &str) -> Fixture {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "arbre-gpui-view-model-{}-{unique}.db",
        std::process::id()
    ));
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "
            CREATE TABLE persons (
                id INTEGER PRIMARY KEY,
                gedcom_id TEXT,
                full_name TEXT NOT NULL,
                given_names TEXT,
                surname TEXT,
                sex TEXT,
                notes TEXT
            );
            CREATE TABLE events (
                id INTEGER PRIMARY KEY,
                person_id INTEGER NOT NULL,
                kind TEXT NOT NULL,
                date TEXT,
                place TEXT,
                details TEXT
            );
            CREATE TABLE relations (
                id INTEGER PRIMARY KEY,
                person_a INTEGER NOT NULL,
                person_b INTEGER NOT NULL,
                kind TEXT NOT NULL
            );
            CREATE TABLE sources (
                id INTEGER PRIMARY KEY,
                label TEXT NOT NULL,
                reference TEXT,
                url TEXT,
                local_file TEXT
            );
            CREATE TABLE evidence (
                id INTEGER PRIMARY KEY,
                claim TEXT NOT NULL,
                event_id INTEGER,
                relation_id INTEGER,
                source_id INTEGER,
                certainty TEXT NOT NULL,
                notes TEXT
            );
            INSERT INTO persons (id, gedcom_id, full_name, given_names, surname) VALUES
                (1, '@I1@', 'Élise Durand', 'Élise', 'Durand'),
                (2, '@I2@', 'Jean Durand', 'Jean', 'Durand'),
                (3, '@I3@', 'Anne Martin', 'Anne', 'Martin'),
                (4, '@I4@', 'Marc Durand', 'Marc', 'Durand'),
                (5, '@I5@', 'Louis Durand', 'Louis', 'Durand'),
                (6, '@I6@', 'Anna Autre', 'Anna', NULL),
                (7, '@I7@', 'Paul Durand', 'Paul', 'Durand'),
                (8, '@I8@', 'Chloé Durand', 'Chloé', 'Durand'),
                (9, '@I9@', 'Nora Durand', 'Nora', 'Durand'),
                (10, '@I10@', 'Jules Durand', 'Jules', 'Durand'),
                (11, '@I11@', 'Henry Durand', 'Henry', 'Durand');
            INSERT INTO events VALUES
                (10, 1, 'naissance', '1900-05-06', 'Lyon', NULL),
                (11, 1, 'décès', 'vers 1980', 'Paris', NULL),
                (12, 1, 'profession', NULL, 'Lyon ', 'Boulanger'),
                (13, 2, 'naissance', '1875', 'lyon', NULL),
                (14, 2, 'profession', '1900', NULL, 'boulanger'),
                (15, 3, 'Naissance', NULL, 'Lyon', NULL),
                (16, 5, 'baptême', '1901', 'Lyon', NULL),
                (17, 9, 'naissance', '1930', 'Paris', NULL),
                (18, 6, 'naissance', '1950', 'Lyon', NULL),
                (19, 7, 'naissance', '1898', 'Lyon', NULL),
                (20, 8, 'naissance', '1899', 'lyon', NULL),
                (21, 4, 'profession', NULL, NULL, NULL),
                (22, 11, 'naissance', '1850', 'Lyon', NULL);
            INSERT INTO relations VALUES
                (20, 2, 1, 'parent'),
                (21, 3, 1, 'parent'),
                (22, 1, 4, 'époux'),
                (23, 1, 5, 'parent'),
                (24, 2, 7, 'parent'),
                (25, 3, 7, 'parent'),
                (26, 2, 8, 'parent'),
                (27, 7, 9, 'parent'),
                (28, 9, 10, 'parent'),
                (29, 11, 2, 'parent'),
                (90, 1, 6, 'frere');
            ",
        )
        .unwrap();
    connection.execute_batch(extra_sql).unwrap();
    drop(connection);
    let tree = Tree::load(&path).unwrap();
    Fixture { tree, path }
}

fn layout_node(
    route: &[usize],
    parent_route: Option<&[usize]>,
    generation: usize,
) -> BranchNode {
    BranchNode {
        person_id: 1,
        generation,
        route: route.to_vec(),
        parent_route: parent_route.map(|route| route.to_vec()),
        link: None,
    }
}

#[test]
fn branch_is_breadth_first_with_stable_routes_and_limits() {
    let fixture = fixture();
    let nodes = branch(&fixture.tree, 1, BranchDirection::Ancestors, 3, 4);
    assert_eq!(
        nodes.iter().map(|node| node.person_id).collect::<Vec<_>>(),
        vec![1, 3, 2, 11]
    );
    assert_eq!(
        nodes.iter().map(|node| node.generation).collect::<Vec<_>>(),
        vec![0, 1, 1, 2]
    );
    assert_eq!(nodes[0].route, Vec::<usize>::new());
    assert_eq!(nodes[0].parent_route, None);
    assert_eq!(nodes[1].route, vec![0]);
    assert_eq!(nodes[1].parent_route, Some(vec![]));
    assert_eq!(nodes[3].route, vec![1, 0]);
    assert_eq!(nodes[3].parent_route, Some(vec![1]));
    assert_eq!(nodes[0].link, None);
    assert_eq!(
        nodes[1].link,
        Some(BranchLink {
            relation_id: 21,
            parent_id: 3,
            child_id: 1,
        })
    );

    assert_eq!(
        branch(&fixture.tree, 1, BranchDirection::Ancestors, 0, 10).len(),
        1
    );
    assert!(branch(&fixture.tree, 1, BranchDirection::Ancestors, 3, 0).is_empty());
    assert!(branch(&fixture.tree, 999, BranchDirection::Ancestors, 3, 10).is_empty());
    let descendants = branch(&fixture.tree, 2, BranchDirection::Descendants, 1, 3);
    assert_eq!(
        descendants
            .iter()
            .map(|node| node.person_id)
            .collect::<Vec<_>>(),
        vec![2, 8, 1]
    );
    assert_eq!(
        descendants[1].link,
        Some(BranchLink {
            relation_id: 26,
            parent_id: 2,
            child_id: 8,
        })
    );
}

#[test]
fn ancestor_coverage_counts_read_links_among_all() {
    let fixture = fixture_with_extra_sql(
        "INSERT INTO evidence (claim, relation_id, certainty, notes) VALUES
            ('lu', 29, 'A', NULL),
            ('refute', 20, 'A', '[RÉFUTÉ] essai');",
    );
    let proofs = ProofIndex::build(&fixture.tree);
    // Person 2 (born 1875) has one parent, person 11: that link was read.
    assert_eq!(
        ancestor_coverage(&fixture.tree, &proofs, 2),
        AncestorCoverage { read: 1, public: 1 }
    );
    // Person 1 (born 1900) has two parents plus one grand-parent: three
    // links, one read (relation 29); the refuted proof of relation 20
    // does not count as read.
    assert_eq!(
        ancestor_coverage(&fixture.tree, &proofs, 1),
        AncestorCoverage { read: 1, public: 3 }
    );
}

#[test]
fn grandparent_branches_follow_the_first_two_steps() {
    assert_eq!(grandparent_branch(&[]), None);
    assert_eq!(grandparent_branch(&[0]), Some(0));
    assert_eq!(grandparent_branch(&[1]), Some(2));
    assert_eq!(grandparent_branch(&[0, 1, 0]), Some(1));
    assert_eq!(grandparent_branch(&[1, 1]), Some(3));
}

#[test]
fn ancestor_fan_keeps_sides_gaps_and_repeated_ancestors() {
    // 1: father Jean (2), mother Anne (3). Henry (11) is the father of both.
    let fixture = fixture_with_extra_sql(
        "UPDATE persons SET sex = 'M' WHERE id IN (2, 11);
         UPDATE persons SET sex = 'F' WHERE id = 3;
         INSERT INTO relations VALUES (98, 11, 3, 'parent');",
    );
    let fan = ancestor_fan(&fixture.tree, 1, 2, 100);
    let at = |route: &[usize]| {
        fan.nodes
            .iter()
            .find(|node| node.route == route)
            .map(|node| node.person_id)
    };
    assert_eq!((at(&[0]), at(&[1])), (Some(2), Some(3)));
    assert_eq!((at(&[0, 0]), at(&[1, 0])), (Some(11), Some(11)));
    assert_eq!(fan.repeated, HashSet::from([vec![1, 0]]));
    assert_eq!(fan.missing, vec![vec![0, 1], vec![1, 1]]);
    assert_eq!(fixture.tree.parents(1)[0].person_id, 2);
}

#[test]
fn ancestor_fan_puts_a_lone_mother_on_her_side_and_stops_loops() {
    let fixture = fixture_with_extra_sql(
        "UPDATE persons SET sex = 'F' WHERE id = 11;
         INSERT INTO relations VALUES (99, 1, 11, 'parent');",
    );
    let fan = ancestor_fan(&fixture.tree, 2, 20, 500);
    assert_eq!(fan.nodes[1].person_id, 11);
    assert_eq!(fan.nodes[1].route, vec![1]);
    assert!(fan.missing.contains(&vec![0]));
    // 2 <- 11 <- 1 <- (2, 3): 2 is not drawn again above themself.
    assert_eq!(
        fan.nodes.iter().filter(|node| node.person_id == 2).count(),
        1
    );
    assert!(ancestor_fan(&fixture.tree, 999, 3, 10).nodes.is_empty());
    assert_eq!(ancestor_fan(&fixture.tree, 1, 9, 2).nodes.len(), 2);
}

#[test]
fn branch_prevents_cycles() {
    let fixture = fixture_with_extra_sql("INSERT INTO relations VALUES (99, 1, 11, 'parent');");
    let nodes = branch(&fixture.tree, 1, BranchDirection::Ancestors, 20, 50);
    let ids: Vec<PersonId> = nodes.iter().map(|node| node.person_id).collect();
    assert_eq!(ids, vec![1, 3, 2, 11]);
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
}

#[test]
fn subtree_layout_centers_parents_and_reserves_sibling_subtrees() {
    let nodes = vec![
        layout_node(&[], None, 0),
        layout_node(&[0], Some(&[]), 1),
        layout_node(&[1], Some(&[]), 1),
        layout_node(&[0, 0], Some(&[0]), 2),
        layout_node(&[0, 1], Some(&[0]), 2),
        layout_node(&[1, 0], Some(&[1]), 2),
    ];
    let positions = subtree_layout(&nodes, 100., 20.);

    let at = |route: &[usize]| positions.get(route).copied();
    assert_eq!(at(&[0, 0]), Some(50.));
    assert_eq!(at(&[0, 1]), Some(170.));
    assert_eq!(at(&[0]), Some(110.));
    assert_eq!(at(&[1, 0]), Some(290.));
    assert_eq!(at(&[1]), Some(290.));
    assert_eq!(at(&[]), Some(200.));
    assert_eq!(positions.len(), nodes.len());
}

#[test]
fn subtree_layout_handles_empty_and_single_chain_branches() {
    assert!(subtree_layout(&[], 100., 20.).is_empty());
    let nodes = vec![
        layout_node(&[], None, 0),
        layout_node(&[0], Some(&[]), 1),
        layout_node(&[0, 0], Some(&[0]), 2),
    ];
    let positions = subtree_layout(&nodes, 100., 20.);
    let at = |route: &[usize]| positions.get(route).copied();
    assert_eq!(at(&[]), Some(50.));
    assert_eq!(at(&[0]), Some(50.));
    assert_eq!(at(&[0, 0]), Some(50.));
}

#[test]
fn proof_index_separates_own_events_relations_and_refuted_proofs() {
    let fixture = fixture_with_extra_sql(
        "
        UPDATE events SET date = '1890-05-06' WHERE id = 10;
        UPDATE events SET date = '1890' WHERE id IN (17, 18);
        INSERT INTO sources (id, label, reference) VALUES
            (1, 'Acte de naissance', 'cote 1'),
            (2, 'Arbre en ligne', 'référence 2');
        INSERT INTO evidence (id, claim, event_id, relation_id, source_id, certainty, notes) VALUES
            (1, 'naissance lue', 10, NULL, 1, 'A', NULL),
            (2, 'parent confirmé', NULL, 20, 2, 'B', NULL),
            (3, 'parent déduit', NULL, 23, 2, 'C', NULL),
            (4, 'niveau inconnu', 11, NULL, 1, 'X', NULL),
            (5, 'parent réfuté', NULL, 21, 2, 'A', '  [RÉFUTÉ PAR A n°99]'),
            (6, 'écart conservé', NULL, 20, 2, 'C', '[ECART] à examiner'),
            (7, 'naissance réfutée', 13, NULL, 1, 'A', '[refute]');
        ",
    );
    let index = ProofIndex::build(&fixture.tree);

    assert_eq!(index.relation_level(20), ProofLevel::B);
    assert_eq!(index.relation_level(21), ProofLevel::None);
    assert_eq!(index.relation_level(23), ProofLevel::C);
    assert_eq!(index.relation_level(999), ProofLevel::None);
    assert_eq!(
        best_proof_level(fixture.tree.event_evidence(13)),
        ProofLevel::None
    );
    assert_eq!(ProofLevel::from_certainty(" a "), ProofLevel::A);
    assert_eq!(ProofLevel::from_certainty("b"), ProofLevel::B);
    assert_eq!(ProofLevel::from_certainty(" X "), ProofLevel::Unrecognized);

    assert_eq!(index.people.total, 11);
    assert_eq!(index.people.a, 1);
    assert_eq!(index.people.b, 0);
    assert_eq!(index.people.c, 0);
    assert_eq!(index.people.unlinked, 10);

    assert_eq!(index.events.total, 13);
    assert_eq!(index.events.a, 1);
    assert_eq!(index.events.unrecognized, 1);
    assert_eq!(index.events.unlinked, 11);

    assert_eq!(index.relations.total, 10);
    assert_eq!(index.relations.b, 1);
    assert_eq!(index.relations.c, 1);
    assert_eq!(index.relations.unlinked, 8);
    for counts in [index.people, index.events, index.relations] {
        assert_eq!(
            counts.a + counts.b + counts.c + counts.unrecognized + counts.unlinked,
            counts.total
        );
    }
}

#[test]
fn proof_index_counts_recent_persons_like_the_others() {
    let fixture = fixture();
    let index = ProofIndex::build(&fixture.tree);
    // No evidence in the fixture: every person, event and relation is
    // counted at level None, including the recently born ones (1, 6, 9).
    assert_eq!(index.people.total, 11);
    assert_eq!(index.people.unlinked, 11);
    assert_eq!(index.events.total, 13);
    assert_eq!(index.events.unlinked, 13);
    assert_eq!(index.relations.total, 10);
    assert_eq!(index.relations.unlinked, 10);
    for counts in [index.people, index.events, index.relations] {
        assert_eq!(
            counts.a + counts.b + counts.c + counts.unrecognized + counts.unlinked,
            counts.total
        );
    }
}

#[test]
fn coherence_alerts_are_conservative_and_keep_source_ids() {
    let fixture = fixture_with_extra_sql(
        "
        INSERT INTO persons (id, gedcom_id, full_name, given_names, surname, sex) VALUES
            (12, '@I12@', 'Enfant Docteur', 'Enfant', 'Docteur', NULL),
            (13, '@I13@', 'Parent Docteur', 'Parent', 'Docteur', 'F'),
            (14, '@I14@', 'Enfant Jeune', 'Enfant', 'Jeune', NULL),
            (15, '@I15@', 'Parent Jeune', 'Parent', 'Jeune', NULL),
            (16, '@I16@', 'Enfant Age', 'Enfant', 'Age', NULL),
            (17, '@I17@', 'Parent Age', 'Parent', 'Age', NULL),
            (18, '@I18@', 'Enfant Approximatif', 'Enfant', 'Approximatif', NULL),
            (19, '@I19@', 'Parent Approximatif', 'Parent', 'Approximatif', NULL);
        INSERT INTO events VALUES
            (30, 12, 'naissance', '1800-01-01', NULL, NULL),
            (31, 13, 'naissance', '1780', NULL, NULL),
            (32, 13, 'décès', '1799-12-31', NULL, NULL),
            (33, 14, 'naissance', '1805', NULL, NULL),
            (34, 15, 'naissance', '1790', NULL, NULL),
            (35, 16, 'naissance', '1895-01-01', NULL, NULL),
            (36, 17, 'naissance', '1830', NULL, NULL),
            (37, 18, 'naissance', '1800', NULL, NULL),
            (38, 19, 'décès', 'vers 1790', NULL, NULL);
        INSERT INTO relations VALUES
            (30, 13, 12, 'parent'),
            (31, 15, 14, 'parent'),
            (32, 17, 16, 'parent'),
            (33, 19, 18, 'parent');
        ",
    );
    let alerts = coherence_alerts(&fixture.tree);

    assert_eq!(alerts.len(), 3);
    assert_eq!(alerts[0].severity, AlertSeverity::Contradiction);
    assert_eq!(alerts[0].kind, AlertKind::BirthAfterDeath);
    assert_eq!(alerts[0].certainty, 'C');
    assert_eq!(alerts[0].child_id, 12);
    assert_eq!(alerts[0].parent_id, 13);
    assert_eq!(alerts[0].child_event_id, 30);
    assert_eq!(alerts[0].parent_event_id, 32);
    assert_eq!(alerts[0].relation_id, 30);
    assert_eq!(alerts[0].child_date, "1800-01-01");
    assert_eq!(alerts[0].parent_date, "1799-12-31");

    assert_eq!(alerts[1].child_id, 14);
    assert_eq!(alerts[1].severity, AlertSeverity::Review);
    assert!(alerts[1].message.contains("15 ans"));
    assert_eq!(alerts[2].child_id, 16);
    assert!(alerts[2].message.contains("65 ans"));
    assert!(alerts.iter().all(|alert| alert.child_id != 18));

    assert_eq!(alert_year("1900"), Some(1900));
    assert_eq!(alert_year("01 APR 1680"), Some(1680));
    assert_eq!(alert_year("1900-05-06"), Some(1900));
    assert_eq!(alert_year("2000-02-29"), Some(2000));
    assert_eq!(alert_year("29 FEB 2000"), Some(2000));
    assert_eq!(alert_year("1900-05"), None);
    assert_eq!(alert_year("1900-5-6"), None);
    assert_eq!(alert_year("1900-02-31"), None);
    assert_eq!(alert_year("1900-02-29"), None);
    assert_eq!(alert_year("31 FEB 1900"), None);
    assert_eq!(alert_year("vers 1980"), None);
    assert_eq!(alert_year("ABT 1900"), None);
    assert_eq!(alert_year("1900-1901"), None);
    assert_eq!(alert_year("22 jier 1889"), None);
    assert_eq!(alert_year("1900-13-01"), None);
    assert_eq!(alert_year("0000"), None);
}

#[test]
fn coherence_alerts_keep_distinct_event_pairs() {
    let fixture = fixture_with_extra_sql(
        "
        INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
            (12, '@I12@', 'Enfant Doublon', NULL),
            (13, '@I13@', 'Parent Doublon', 'F');
        INSERT INTO events VALUES
            (30, 12, 'naissance', '1800-01-01', NULL, NULL),
            (31, 13, 'décès', '1799-12-31', NULL, NULL),
            (32, 13, 'décès', '1798-01-01', NULL, NULL);
        INSERT INTO relations VALUES (30, 13, 12, 'parent');
        ",
    );
    let alerts = coherence_alerts(&fixture.tree);
    assert_eq!(alerts.len(), 2);
    assert!(
        alerts
            .iter()
            .all(|alert| alert.severity == AlertSeverity::Contradiction)
    );
    assert_eq!(
        alerts
            .iter()
            .map(|alert| alert.parent_event_id)
            .collect::<Vec<_>>(),
        vec![31, 32]
    );
}

#[test]
fn coherence_alerts_recognize_english_and_gedcom_event_kinds() {
    let fixture = fixture_with_extra_sql(
        "
        INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
            (12, '@I12@', 'Enfant Alias', NULL),
            (13, '@I13@', 'Parent Alias', 'F');
        INSERT INTO events VALUES
            (30, 12, 'BIRT', '1800-01-01', NULL, NULL),
            (31, 13, 'DEAT', '1799-12-31', NULL, NULL),
            (32, 13, 'birth', '1780', NULL, NULL);
        INSERT INTO relations VALUES (30, 13, 12, 'parent');
        ",
    );
    let alerts = coherence_alerts(&fixture.tree);
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].kind, AlertKind::BirthAfterDeath);
    assert_eq!(alerts[0].child_event_id, 30);
    assert_eq!(alerts[0].parent_event_id, 31);
}

#[test]
fn coherence_alerts_include_recent_children_and_parents() {
    let fixture = fixture_with_extra_sql(
        "
        INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
            (20, '@I20@', 'Enfant récent', NULL),
            (21, '@I21@', 'Parent public', 'F'),
            (22, '@I22@', 'Enfant public', NULL),
            (23, '@I23@', 'Parent récent', NULL);
        INSERT INTO events VALUES
            (40, 20, 'naissance', '1900', NULL, NULL),
            (41, 21, 'décès', '1899', NULL, NULL),
            (42, 22, 'naissance', '1800', NULL, NULL),
            (43, 23, 'décès', '1799', NULL, NULL),
            (44, 23, 'naissance', '1900', NULL, NULL);
        INSERT INTO relations VALUES
            (40, 21, 20, 'parent'),
            (41, 23, 22, 'parent');
        ",
    );
    let alerts = coherence_alerts(&fixture.tree);
    // The pairs involving recently born persons are analyzed like the others.
    assert!(alerts.iter().any(|alert| alert.child_id == 20));
    assert!(alerts.iter().any(|alert| alert.child_id == 22));
}

#[test]
fn coherence_alerts_applique_la_regle_mere_pere() {
    // Règle biologique (Michel, 31/12/2026) : naissance possible le jour
    // du décès de la mère, jusqu'à ~9 mois après celui du père.
    let fixture = fixture_with_extra_sql(
        "
        INSERT INTO persons (id, gedcom_id, full_name, sex) VALUES
            (30, '@I30@', 'Enfant Posthume', NULL),
            (31, '@I31@', 'Père Posthume', 'M'),
            (32, '@I32@', 'Enfant Trop Tard', NULL),
            (33, '@I33@', 'Père Trop Tard', 'M'),
            (34, '@I34@', 'Enfant Mere Meme Annee', NULL),
            (35, '@I35@', 'Mère Même Année', 'F'),
            (36, '@I36@', 'Enfant Mere Annee Suivante', NULL),
            (37, '@I37@', 'Mère Année Suivante', 'F'),
            (38, '@I38@', 'Enfant Sexe Inconnu', NULL),
            (39, '@I39@', 'Parent Sexe Inconnu', NULL);
        INSERT INTO events VALUES
            (50, 30, 'naissance', '1701', NULL, NULL),
            (51, 31, 'décès', '1700', NULL, NULL),
            (52, 32, 'naissance', '1702', NULL, NULL),
            (53, 33, 'décès', '1700', NULL, NULL),
            (54, 34, 'naissance', '1700', NULL, NULL),
            (55, 35, 'décès', '1700', NULL, NULL),
            (56, 36, 'naissance', '1701', NULL, NULL),
            (57, 37, 'décès', '1700', NULL, NULL),
            (58, 38, 'naissance', '1701', NULL, NULL),
            (59, 39, 'décès', '1700', NULL, NULL);
        INSERT INTO relations VALUES
            (50, 31, 30, 'parent'),
            (51, 33, 32, 'parent'),
            (52, 35, 34, 'parent'),
            (53, 37, 36, 'parent'),
            (54, 39, 38, 'parent');
        ",
    );
    let alerts = coherence_alerts(&fixture.tree);
    let naissances_apres_deces: Vec<_> = alerts
        .iter()
        .filter(|alert| alert.kind == AlertKind::BirthAfterDeath)
        .collect();

    // Père décédé en 1700, enfant né en 1701 : possible (fenêtre
    // posthume ~9 mois) → pas d'alerte.
    assert!(!alerts.iter().any(|alert| alert.child_id == 30));
    // Père décédé en 1700, enfant né en 1702 : au-delà → alerte.
    assert!(
        alerts
            .iter()
            .any(|alert| alert.child_id == 32 && alert.kind == AlertKind::BirthAfterDeath)
    );
    // Mère décédée en 1700, enfant né la même année : possible (jour du
    // décès) → pas d'alerte.
    assert!(!alerts.iter().any(|alert| alert.child_id == 34));
    // Mère décédée en 1700, enfant né en 1701 : impossible → alerte.
    assert!(
        alerts
            .iter()
            .any(|alert| alert.child_id == 36 && alert.kind == AlertKind::BirthAfterDeath)
    );
    // Sexe inconnu : règle du père (fenêtre d'un an) → 1701 sans alerte.
    assert!(!alerts.iter().any(|alert| alert.child_id == 38));
    assert_eq!(naissances_apres_deces.len(), 2);
    // Le message nomme la mère ou le père.
    assert!(
        naissances_apres_deces
            .iter()
            .any(|alert| alert.message.contains("sa mère"))
    );
    assert!(
        naissances_apres_deces
            .iter()
            .any(|alert| alert.message.contains("son père"))
    );
}

#[test]
fn siblings_are_inferred_from_full_and_half_shared_parents() {
    let fixture = fixture();
    assert_eq!(siblings(&fixture.tree, 1), vec![8, 7]);
    assert_eq!(siblings(&fixture.tree, 7), vec![8, 1]);
    assert!(siblings(&fixture.tree, 6).is_empty());
    assert!(siblings(&fixture.tree, 999).is_empty());
}

#[test]
fn timeline_keeps_raw_dates_and_sorts_only_by_extracted_years() {
    let fixture = fixture_with_extra_sql(
        "UPDATE events SET date = '1890-05-06' WHERE id = 10;
         UPDATE events SET date = '1890' WHERE id IN (17, 18);",
    );
    let entries = timeline(&fixture.tree, 1);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.sort_year)
            .collect::<Vec<_>>(),
        vec![
            Some(1875),
            Some(1890),
            Some(1898),
            Some(1899),
            Some(1900),
            Some(1901),
            Some(1980),
            None,
            None,
            None,
        ]
    );
    let death = entries.iter().find(|entry| entry.event_id == 11).unwrap();
    assert_eq!(death.date.as_deref(), Some("vers 1980"));
    assert_eq!(death.sort_year, Some(1980));
    assert!(
        entries
            .iter()
            .all(|entry| !matches!(entry.person_id, 6 | 9 | 10 | 11))
    );
    assert!(timeline(&fixture.tree, 999).is_empty());
}

#[test]
fn timeline_includes_recent_persons_and_their_relatives_events() {
    let fixture = fixture();
    let entries = timeline(&fixture.tree, 2);
    // Family of person 2: persons 1, 2, 7, 8, 11 and their 8 events.
    assert_eq!(entries.len(), 8);
    // Person 1 (born 1900) is a child of person 2: their events are listed.
    assert!(entries.iter().any(|entry| entry.person_id == 1));
    // Person 6 (born 1950) has one event, listed like any other.
    assert_eq!(timeline(&fixture.tree, 6).len(), 1);
    assert!(timeline(&fixture.tree, 999).is_empty());
}

#[test]
fn statistics_group_normalized_values_but_raw_places_do_not() {
    let fixture = fixture();
    let statistics = statistics(&fixture.tree);
    assert_eq!(statistics.names.get("durand"), Some(&9));
    assert_eq!(statistics.names.get("martin"), Some(&1));
    assert_eq!(statistics.names.get("anna autre"), Some(&1));
    assert_eq!(statistics.places.get("lyon"), Some(&9));
    assert_eq!(statistics.places.get("paris"), Some(&2));
    assert_eq!(statistics.professions.get("boulanger"), Some(&2));
    assert_eq!(statistics.event_types.get("naissance"), Some(&8));
    assert_eq!(statistics.event_types.get("profession"), Some(&3));

    let raw = raw_place_counts(&fixture.tree);
    assert_eq!(raw.get("Lyon"), Some(&6));
    assert_eq!(raw.get("Lyon "), Some(&1));
    assert_eq!(raw.get("lyon"), Some(&2));
    assert_eq!(raw.get("Paris"), Some(&2));
    assert_eq!(raw.values().sum::<usize>(), 11);
}

#[test]
fn shortest_path_is_minimal_directed_and_keeps_relation_ids() {
    let fixture = fixture();
    let path = shortest_path(&fixture.tree, 5, 9).unwrap();
    assert_eq!(path.len(), 4);
    assert_eq!(
        path.iter().map(|step| step.direction).collect::<Vec<_>>(),
        vec![
            PathDirection::Parent,
            PathDirection::Parent,
            PathDirection::Child,
            PathDirection::Child,
        ]
    );
    assert_eq!(
        path.iter().map(|step| step.relation_id).collect::<Vec<_>>(),
        vec![23, 21, 25, 27]
    );
    assert_eq!((path[0].from, path[0].to), (5, 1));
    assert_eq!((path[3].from, path[3].to), (7, 9));

    let spouse = shortest_path(&fixture.tree, 1, 4).unwrap();
    assert_eq!(spouse.len(), 1);
    assert_eq!(spouse[0].direction, PathDirection::Spouse);
    assert_eq!(spouse[0].relation_id, 22);
    assert_eq!(shortest_path(&fixture.tree, 1, 1), Some(vec![]));
    assert_eq!(shortest_path(&fixture.tree, 1, 6), None);
    assert_eq!(shortest_path(&fixture.tree, 1, 999), None);
}

#[test]
fn kinship_uses_common_ancestor_distances_and_always_level_c() {
    let fixture = fixture();
    let cases = [
        ((1, 2), "Parent"),
        ((2, 1), "Enfant"),
        ((1, 11), "Grand-parent"),
        ((11, 1), "Petit-enfant"),
        ((1, 7), "Frère/sœur"),
        ((1, 9), "Neveu/nièce"),
        ((9, 1), "Oncle/tante"),
        ((5, 9), "Cousinage au 1er degré"),
        ((5, 10), "Cousinage au 1er degré, éloignement 1"),
    ];
    for ((person, other), expected) in cases {
        let result = kinship(&fixture.tree, person, other);
        assert_eq!(result.label, expected, "{person} -> {other}");
        assert_eq!(result.kind, KinshipKind::Blood);
        assert_eq!(result.level, KinshipLevel::C);
    }
    assert_eq!(kinship(&fixture.tree, 1, 1).label, "Même personne");
}

#[test]
fn kinship_falls_back_to_alliance_or_indirect() {
    let fixture = fixture();
    let alliance = kinship(&fixture.tree, 1, 4);
    assert_eq!(alliance.kind, KinshipKind::Alliance);
    assert_eq!(alliance.label, "Parenté par alliance");
    assert_eq!(alliance.level, KinshipLevel::C);

    let indirect = kinship(&fixture.tree, 1, 6);
    assert_eq!(indirect.kind, KinshipKind::Indirect);
    assert_eq!(indirect.label, "Parenté indirecte ou inconnue");
    assert_eq!(indirect.level, KinshipLevel::C);
    assert_eq!(kinship(&fixture.tree, 1, 999).kind, KinshipKind::Indirect);
}

#[test]
fn exact_year_rejects_approximate_dates() {
    assert_eq!(exact_year("1840-05-12"), Some(1840));
    assert_eq!(exact_year("1840"), Some(1840));
    assert_eq!(exact_year("ABT 1840"), None);
    assert_eq!(exact_year("vers 1840"), None);
    assert_eq!(exact_year("BEF 1840"), None);
    assert_eq!(exact_year("BET 1840 AND 1845"), None);
}

#[test]
fn trade_families_group_known_occupations() {
    let mut raw = BTreeMap::new();
    raw.insert("laboureur".to_string(), 4);
    raw.insert("menuisier".to_string(), 2);
    raw.insert("boulanger".to_string(), 1);
    raw.insert("inconnu total".to_string(), 1);
    let grouped = trade_families(&raw);
    assert!(grouped.contains(&("Agriculture", 4)));
    assert!(grouped.contains(&("Artisanat", 3)));
    assert!(grouped.contains(&("Autre", 1)));
}

#[test]
fn summary_stats_masks_under_five_and_computes_mean_and_median() {
    let small = SummaryStats::from_values(vec![20, 30, 40, 50]);
    assert_eq!(small.count, 4);
    assert_eq!(small.mean_tenths, None);
    assert_eq!(small.median, None);
    assert_eq!((small.min, small.max), (20, 50));

    let big = SummaryStats::from_values(vec![70, 20, 50, 60, 40]);
    assert_eq!(big.count, 5);
    assert_eq!(big.mean_tenths, Some(480)); // 48.0
    assert_eq!(big.median, Some(50));
    assert_eq!((big.min, big.max), (20, 70));
}

#[test]
fn exact_month_parses_iso_and_gedcom_and_rejects_approx() {
    assert_eq!(exact_month("1840-05-12"), Some(5));
    assert_eq!(exact_month("1840-12"), Some(12));
    assert_eq!(exact_month("15 JUL 1792"), Some(7));
    assert_eq!(exact_month("FEB 1800"), Some(2));
    assert_eq!(exact_month("1840"), None);
    assert_eq!(exact_month("ABT 15 JUL 1792"), None);
    assert_eq!(exact_month("BET JAN 1790 AND DEC 1792"), None);
}

#[test]
fn primary_first_name_extracts_normalized_first_given_name() {
    let p = crate::model::Person {
        id: 1,
        gedcom_id: None,
        full_name: "Jean-Pierre Marie DUPONT".to_string(),
        given_names: Some("Jean-Pierre Marie".to_string()),
        surname: Some("DUPONT".to_string()),
        sex: Some("M".to_string()),
        notes: None,
    };
    assert_eq!(primary_first_name(&p).as_deref(), Some("jean-pierre"));
}

#[test]
fn any_year_extracts_historical_years() {
    assert_eq!(any_year("ABT 1150"), Some(1150));
    assert_eq!(any_year("1792-07-15"), Some(1792));
    assert_eq!(any_year("15 JUL 1792"), Some(1792));
    assert_eq!(any_year("vers 1480"), Some(1480));
    assert_eq!(any_year("sans date"), None);
}
