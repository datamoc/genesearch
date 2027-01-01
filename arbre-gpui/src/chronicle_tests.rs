//! Tests of the chronicle — included from `chronicle.rs`.

use rusqlite::Connection;

use super::*;

#[test]
fn dates_sort_by_day_whatever_their_format() {
    assert_eq!(date_key(Some("16 AUG 1579")), (1579, 8, 16));
    assert_eq!(date_key(Some("1579-08-16")), (1579, 8, 16));
    assert_eq!(date_key(Some("NOV 1664")), (1664, 11, 0));
    assert_eq!(date_key(Some("3 février 1702")), (1702, 2, 3));
    assert_eq!(date_key(Some("12 JUL 1702")), (1702, 7, 12));
    assert_eq!(date_key(Some("12 JUN 1702")), (1702, 6, 12));
    assert_eq!(date_key(Some("vers 1620")), (1620, 0, 0));
    assert_eq!(date_key(Some("BET 1579 AND 1621")), (1579, 0, 0));
    assert!(date_key(Some("1900")) < date_key(Some("après")));
    assert_eq!(date_key(None), date_key(Some("")));
}

fn database() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    crate::services::apply_schema(&connection).unwrap();
    connection
        .execute_batch(
            "INSERT INTO persons (id, full_name) VALUES (1,'Raymond'),(2,'Marguerite');
             INSERT INTO places (id, name, parent_place_id) VALUES (1,'Raulhac',NULL),(2,'Messilhac',1);
             INSERT INTO place_details (place_id, kind) VALUES (2,'chateau');
             INSERT INTO events (id, person_id, kind, date, place_id) VALUES (1,1,'mariage','16 AUG 1579',2);
             INSERT INTO stories (id, title, kind, date) VALUES
                (1,'Sans date','autre',NULL),(2,'Héritage','vente','1579'),(3,'Siège','bataille','1562');
             INSERT INTO story_people (id, story_id, person_id, role) VALUES (1,2,2,'dame du lieu');
             INSERT INTO story_places (story_id, place_id) VALUES (2,2),(3,2);
             INSERT INTO story_events (story_id, event_id) VALUES (2,1);
             INSERT INTO person_places (id, person_id, place_id, role) VALUES (1,2,2,'seigneur');
             INSERT INTO sources (id, label) VALUES (1,'Bouillet');
             INSERT INTO readings (id, source_id, locator_value) VALUES (1,1,'p. 232');
             INSERT INTO chronicle_evidence (claim, person_place_id, reading_id, certainty, stance)
                VALUES ('dame de Messilhac',1,1,'B','supports'),('autre dame',1,1,'B','contradicts');",
        )
        .unwrap();
    connection
}

#[test]
fn a_place_gathers_its_stories_people_events_and_proofs() {
    let chronicle = Chronicle::load(&database()).unwrap();
    assert!(chronicle.available);
    assert_eq!(chronicle.full_name(2), "Messilhac, Raulhac");
    assert_eq!(chronicle.place(2).unwrap().kind, "Château");
    let titles: Vec<&str> = chronicle
        .stories_at(2)
        .iter()
        .map(|s| s.title.as_str())
        .collect();
    assert_eq!(titles, ["Siège", "Héritage"]);
    assert_eq!(chronicle.stories().last().unwrap().title, "Sans date");
    assert_eq!(chronicle.events_at(2), [(1, 1)]);
    assert_eq!(chronicle.events_told(2), [(1, 1)]);
    assert_eq!(chronicle.stays_at(2)[0].role, "Seigneur");
    assert_eq!(chronicle.stories_of(2).count(), 1);
    assert_eq!(chronicle.stays_of(1).count(), 0);
    let proofs = chronicle.proofs(Subject::Stay(1));
    assert_eq!(proofs[0].source_id, Some(1));
    assert_eq!(proofs[0].source_reference.as_deref(), Some("p. 232"));
    assert_eq!(proofs[1].claim, "Contredit : autre dame");
}

#[test]
fn a_loop_of_places_does_not_hang() {
    let connection = database();
    connection
        .execute("UPDATE places SET parent_place_id = 2 WHERE id = 1", [])
        .unwrap();
    assert!(
        Chronicle::load(&connection)
            .unwrap()
            .full_name(2)
            .starts_with("Messilhac, Raulhac")
    );
}

#[test]
fn an_older_database_has_an_empty_chronicle() {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(crate::services::SCHEMA_SQL)
        .unwrap();
    let chronicle = Chronicle::load(&connection).unwrap();
    assert!(!chronicle.available);
    assert!(chronicle.places().is_empty());
}
