//! Tests de filae::sync, extraits du module inline.
use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::connectors::{MemoryVault, Vault};
use crate::filae::{LocalEvent, save_link};
use crate::services::create_database;

const ID: &str = "7e0e582f-38cc-4c15-a1c1-31e671ca5d90";
const OTHER: &str = "d66fdca7-c615-425f-88ab-248fef4c4522";
const DOC_A: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
const DOC_B: &str = "22223333-4444-5555-6666-777788889999";
const DOC_C: &str = "ccccdddd-eeee-ffff-0000-111122223333";

/// A false Filae: `answer` turns a request into a status, headers and a body.
fn serve(
    listener: TcpListener,
    answer: impl Fn(&str) -> (u16, String, Vec<u8>) + Send + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let size = stream.read(&mut buffer).unwrap_or(0);
                request.extend_from_slice(&buffer[..size]);
                let text = String::from_utf8_lossy(&request);
                let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    let length = head
                        .lines()
                        .filter_map(|line| line.split_once(": "))
                        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, value)| value.parse().ok())
                        .unwrap_or(0);
                    body.len() >= length
                });
                if complete || size == 0 {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&request).into_owned();
            let (status, headers, body) = answer(&text);
            kept.lock().unwrap().push(text);
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 {status} X\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                )
                .as_bytes(),
            );
            let _ = stream.write_all(&body);
        }
    });
    (address, seen)
}

fn bind() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    (listener, address)
}

fn json_body(text: &str) -> (u16, String, Vec<u8>) {
    (
        200,
        "content-type: application/json\r\n".to_string(),
        text.as_bytes().to_vec(),
    )
}

fn token_server(request: &str) -> (u16, String, Vec<u8>) {
    if request.starts_with("POST /connect/token") {
        return json_body(r#"{"access_token":"jeton","refresh_token":"suite","expires_in":3600}"#);
    }
    (200, String::new(), b"page".to_vec())
}

fn signed_in_client(address: &str, document_pace: Duration) -> Client {
    let vault = MemoryVault::new();
    vault.store("arbre-gpui Filae", "session", Some("suite"));
    let mut client = Client::with(
        address,
        address,
        Duration::ZERO,
        document_pace,
        Box::new(vault),
    );
    // The false Filae answers the refresh-token exchange.
    assert_eq!(client.resume(), Ok(true));
    client
}

fn sample(label: &str) -> (PathBuf, PathBuf) {
    let folder = std::env::temp_dir().join(format!(
        "arbre-gpui-filae-sync-{}-{label}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let database = folder.join("arbre.db");
    create_database(&database, None).unwrap();
    Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO persons (id, full_name) VALUES
               (1, 'Anne ANCIENNE'), (2, 'Luc RECENT'), (3, 'Sam SANS LIEN');
             INSERT INTO events (id, person_id, kind, date, place) VALUES
               (10, 1, 'naissance', '25 NOV 1731', 'Bourg, France'),
               (11, 1, 'décès', '15 OCT 1814', 'Bourg, France'),
               (12, 2, 'naissance', '1950', NULL);",
        )
        .unwrap();
    (folder, database)
}

#[test]
fn a_media_item_is_parsed_as_captured() {
    // The real first item of tmp/media_ambroise.json (Ambroise SCHNEIDER,
    // captured on 2026-12-31): an « Archive » with its vignette.
    let item = serde_json::json!({
        "mediaId": 1271595622,
        "mediaGuid": "aa35a9a7-cdb9-4572-ba8d-890799f99288",
        "personGuid": "3adbec98-4434-4582-80ac-3e31a0a1beff",
        "linkedPersonGuid": "e8197ad6-7f34-48a3-9716-8be741ec1d43",
        "mediaType": "Archive",
        "description": "Etat civil - Archives de la Moselle",
        "title": "Décès",
        "fileName": "/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg",
        "mediaUrl": "https://www.filae.com/geneadoc/th/90x90/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg",
        "acteId": "81fb47e9-d5ab-4e89-8a3b-8589816b0209",
        "baseTypeId": 4,
        "thumbnail": "/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg"
    });
    let document = document_of(&item).unwrap();
    assert_eq!(document.remote_id, "aa35a9a7-cdb9-4572-ba8d-890799f99288");
    assert_eq!(document.title, "Décès");
    assert_eq!(
        document.image_url.as_deref(),
        Some(
            "https://www.filae.com/geneadoc/th/90x90/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg"
        )
    );
    assert_eq!(
        document.path.as_deref(),
        Some(
            "/013e9151-af7e-4614-89bc-9ad5d41db721/81/5d/815de047-a505-4361-b59a-88e23630f577.jpg"
        )
    );
    assert_eq!(
        document.linked_person_guid.as_deref(),
        Some("e8197ad6-7f34-48a3-9716-8be741ec1d43")
    );
    assert_eq!(
        document.act_id.as_deref(),
        Some("81fb47e9-d5ab-4e89-8a3b-8589816b0209")
    );
    assert_eq!(document.base_type_id, Some(4));
    // The real second item: a « Releve » index record. It carries the act
    // parameters but no image (no fileName, no mediaUrl) : the viewer
    // chain answers hasImage = false.
    let releve = serde_json::json!({
        "mediaId": 1271595647,
        "mediaGuid": "988341c5-ff1b-4464-b95b-77a183483a7d",
        "linkedPersonGuid": "194ff240-73ac-4340-81ab-e07ce5ce13ae",
        "mediaType": "Releve",
        "description": "Etat-civil - Relevés associatifs",
        "title": "Mariage",
        "acteId": "df9918f6-a0ae-42ec-80fa-63629d55cb70",
        "baseTypeId": 2
    });
    let document = document_of(&releve).unwrap();
    assert_eq!(document.remote_id, "988341c5-ff1b-4464-b95b-77a183483a7d");
    assert_eq!(document.title, "Mariage");
    assert_eq!(document.image_url, None);
    assert_eq!(document.path, None);
    assert_eq!(
        document.act_id.as_deref(),
        Some("df9918f6-a0ae-42ec-80fa-63629d55cb70")
    );
    assert_eq!(
        document.linked_person_guid.as_deref(),
        Some("194ff240-73ac-4340-81ab-e07ce5ce13ae")
    );
    assert_eq!(document.base_type_id, Some(2));
    // Defensive fallbacks: a relative address is made absolute, a bare
    // file name is not a URL, and an item without identifier is refused.
    let relative = serde_json::json!({"guid": DOC_B, "url": "/geneadoc/x.jpg"});
    assert_eq!(
        document_of(&relative).unwrap().image_url.as_deref(),
        Some("https://www.filae.com/geneadoc/x.jpg")
    );
    let bare = serde_json::json!({"guid": DOC_B, "thumbnailFileName": "x.jpg"});
    assert_eq!(document_of(&bare).unwrap().image_url, None);
    assert_eq!(document_of(&serde_json::json!({"title": "sans id"})), None);
}

#[test]
fn file_names_are_stable_and_unique() {
    let document = Document {
        remote_id: DOC_A.to_string(),
        title: "Décès TRIN Gabrielle, p.3/137".to_string(),
        image_url: Some("https://www.filae.com/geneadoc/x/page.jpeg".to_string()),
        path: Some("/x/page.jpeg".to_string()),
        linked_person_guid: None,
        act_id: None,
        base_type_id: None,
    };
    assert_eq!(
        file_name(&document),
        "aaaabbbb_Décès_TRIN_Gabrielle_p_3_137.jpeg"
    );
    let untitled = Document {
        remote_id: DOC_B.to_string(),
        title: "…".to_string(),
        image_url: None,
        path: None,
        linked_person_guid: None,
        act_id: None,
        base_type_id: None,
    };
    assert_eq!(file_name(&untitled), "22223333_document.jpg");
}

#[test]
fn documents_are_downloaded_deduped_and_journaled() {
    let (listener, address) = bind();
    let image = b"\xff\xd8\xffimage".to_vec();
    let base = address.clone();
    let served_image = image.clone();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/by-person") {
            return json_body(&format!(
                r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg",
                     "linkedPersonGuid":"LP-1","acteId":"ACT-1","baseTypeId":4}},
                   {{"mediaGuid":"{DOC_B}","title":"Acte B","mediaUrl":"{base}/geneadoc/b.jpg"}},
                   {{"mediaGuid":"{DOC_C}","mediaType":"Releve","title":"Relevé","description":"Etat-civil - Relevés associatifs"}}]"#
            ));
        }
        // La chaîne pleine résolution (scripts/filae-api.md §3.3).
        if request.starts_with("POST /api2/searchResult/ViewerDetails") {
            return json_body(r#"{"act":{"pageId":"PAGE-1","hasImage":true},"document":{}}"#);
        }
        if request.starts_with("GET /api2/searchResult/documentPageDetails") {
            return json_body(
                r#"{"details":{"image":"R/u/v/acte.jp2","currentPage":23,"nbPages":144}}"#,
            );
        }
        if request.starts_with("GET /iipsrv?FIF=R/u/v/acte.jp2&CVT=jpeg") {
            return (
                200,
                "content-type: image/jpeg\r\n".to_string(),
                served_image.clone(),
            );
        }
        (404, String::new(), Vec::new())
    });
    let (folder, database) = sample("documents");
    save_link(&database, 1, ID).unwrap();
    save_link(&database, 2, OTHER).unwrap();
    // Document B was synced by a previous run.
    Connection::open(&database)
        .unwrap()
        .execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
             INSERT INTO parametres (cle, valeur) VALUES ('filae.media.{DOC_B}', '99');"
        ))
        .unwrap();
    let documents = folder.join("documents");
    let mut client = signed_in_client(&address, Duration::ZERO);

    let report = sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
    assert_eq!(
        report,
        SyncReport {
            recents: 0,
            persons: 1,
            skipped: 1, // Luc RÉCENT, né en 1950 : la porte vie privée le garde
            downloaded: 1,
            already: 1,
            sans_image: 1, // le « Releve » n'a pas d'image
            failed: 0
        }
    );
    let files: Vec<_> = std::fs::read_dir(&documents)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, vec![format!("{}_Acte_A.jpg", &DOC_A[..8])]);
    let connection = Connection::open(&database).unwrap();
    let (sha, mime): (String, String) = connection
        .query_row("SELECT sha256, mime_type FROM media", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(sha, hex(&Sha256::digest(&image)));
    assert_eq!(mime, "image/jpeg");
    let linked: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM media_people WHERE person_id = 1 AND role = 'document'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(linked, 1);
    let logged: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM research_log WHERE base = 'Filae' AND query LIKE '%document%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(logged, 1);

    // A second run downloads nothing: both images are known, the « Releve »
    // still has no image. Force=true : ce test vérifie l'idempotence par
    // marqueurs media, pas la fenêtre de fraîcheur (test dédié plus bas).
    let again = sync_documents(&mut client, &database, &documents, &mut |_| {}, true).unwrap();
    assert_eq!(again.downloaded, 0);
    assert_eq!(again.already, 2);
    assert_eq!(again.sans_image, 1);
    // Troisième lot SANS force (règle de Michel du 31/12/2026) : la
    // personne 1 a été horodatée au premier passage → écartée par la
    // fenêtre de 7 jours, sans aucune nouvelle requête réseau. La
    // personne privée, jamais horodatée, est réévaluée (porte vie privée).
    let requetes_avant = seen.lock().unwrap().len();
    let troisieme = sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
    assert_eq!(troisieme.recents, 1);
    assert_eq!(troisieme.persons, 0);
    assert_eq!(troisieme.downloaded, 0);
    assert_eq!(troisieme.skipped, 1);
    assert_eq!(seen.lock().unwrap().len(), requetes_avant);
    // The private person was never asked for, and the full-resolution
    // chain was followed for the act.
    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|request| request.contains(ID)));
    assert!(!seen.iter().any(|request| request.contains(OTHER)));
    assert!(seen.iter().any(|request| {
        request.starts_with("POST /api2/searchResult/ViewerDetails")
            && request.contains("ACT-1")
            && request.contains("LP-1")
            && request.contains("BaseType")
    }));
    assert!(seen.iter().any(|request| {
        request.starts_with("GET /api2/searchResult/documentPageDetails")
            && request.contains("pageId=PAGE-1")
            && request.contains("goTo=-1")
    }));
    assert!(
        seen.iter()
            .any(|request| request.starts_with("GET /iipsrv?FIF=R/u/v/acte.jp2&CVT=jpeg"))
    );
    drop(seen);
    drop(connection);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn documents_report_progress_as_they_are_processed() {
    let (listener, address) = bind();
    let base = address.clone();
    let (_, _seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/by-person") {
            return json_body(&format!(
                r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg"}},
                   {{"mediaGuid":"{DOC_B}","title":"Acte B","mediaUrl":"{base}/geneadoc/b.jpg"}}]"#
            ));
        }
        // Two different images, or the content-unicity layer would dedupe.
        if request.starts_with("GET /geneadoc/a.jpg") {
            return (
                200,
                "content-type: image/jpeg\r\n".to_string(),
                b"\xff\xd8\xffimage-A".to_vec(),
            );
        }
        if request.starts_with("GET /geneadoc/b.jpg") {
            return (
                200,
                "content-type: image/jpeg\r\n".to_string(),
                b"\xff\xd8\xffimage-B".to_vec(),
            );
        }
        (404, String::new(), Vec::new())
    });
    let (folder, database) = sample("progress");
    save_link(&database, 1, ID).unwrap();
    save_link(&database, 2, OTHER).unwrap();
    let documents = folder.join("documents");
    let mut client = signed_in_client(&address, Duration::ZERO);

    let mut calls: Vec<SyncProgress> = Vec::new();
    let report = sync_documents(
        &mut client,
        &database,
        &documents,
        &mut |p| {
            calls.push(p.clone());
        },
        false,
    )
    .unwrap();
    assert_eq!(report.downloaded, 2);
    assert_eq!(report.skipped, 1); // Luc RECENT, né en 1950 : vie privée

    // Person 1 start, one call per document, then person 2 start (skipped
    // by the privacy gate, so no document call for her).
    assert_eq!(
        calls,
        vec![
            SyncProgress {
                person_index: 1,
                persons_total: 2,
                documents_done: 0,
                current: "Anne ANCIENNE".to_string(),
            },
            SyncProgress {
                person_index: 1,
                persons_total: 2,
                documents_done: 1,
                current: "Acte A".to_string(),
            },
            SyncProgress {
                person_index: 1,
                persons_total: 2,
                documents_done: 2,
                current: "Acte B".to_string(),
            },
            SyncProgress {
                person_index: 2,
                persons_total: 2,
                documents_done: 2,
                current: "Luc RECENT".to_string(),
            },
        ]
    );
    assert_eq!(calls[0].display(), "Anne ANCIENNE · personne 1/2");
    assert_eq!(calls[1].display(), "Acte A · 1 document(s) · personne 1/2");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_known_page_identity_is_never_downloaded() {
    // Couche 2 : `filae.page.<pageId>` existe déjà → la résolution a lieu
    // (métadonnées) mais AUCUN transfert d'image.
    let (listener, address) = bind();
    let base = address.clone();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/by-person") {
            return json_body(&format!(
                r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg",
                     "linkedPersonGuid":"LP-1","acteId":"ACT-1","baseTypeId":4}}]"#
            ));
        }
        if request.starts_with("POST /api2/searchResult/ViewerDetails") {
            return json_body(r#"{"act":{"pageId":"PAGE-1","hasImage":true},"document":{}}"#);
        }
        if request.starts_with("GET /api2/searchResult/documentPageDetails") {
            return json_body(r#"{"details":{"image":"R/u/v/acte.jp2"}}"#);
        }
        (404, String::new(), Vec::new())
    });
    let (folder, database) = sample("identity");
    save_link(&database, 1, ID).unwrap();
    Connection::open(&database)
        .unwrap()
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
             INSERT INTO parametres (cle, valeur) VALUES ('filae.page.PAGE-1', '5');",
        )
        .unwrap();
    let documents = folder.join("documents");
    let mut client = signed_in_client(&address, Duration::ZERO);

    let report = sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
    assert_eq!(report.downloaded, 0);
    assert_eq!(report.already, 1);
    let seen = seen.lock().unwrap();
    // La résolution (métadonnées) a bien eu lieu…
    assert!(
        seen.iter()
            .any(|r| r.starts_with("POST /api2/searchResult/ViewerDetails"))
    );
    // … mais aucun transfert d'image.
    assert!(!seen.iter().any(|r| r.starts_with("GET /iipsrv")));
    assert!(!seen.iter().any(|r| r.starts_with("GET /geneadoc")));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn an_already_known_content_is_not_stored_twice() {
    // Couche 3 : le sha256 du contenu existe déjà dans `media` → le
    // transfert a lieu mais rien n'est écrit ni stocké en double.
    let (listener, address) = bind();
    let image = b"\xff\xd8\xffimage".to_vec();
    let base = address.clone();
    let served = image.clone();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/by-person") {
            return json_body(&format!(
                r#"[{{"mediaGuid":"{DOC_A}","title":"Acte A","mediaUrl":"{base}/geneadoc/a.jpg"}}]"#
            ));
        }
        if request.starts_with("GET /geneadoc/a.jpg") {
            return (
                200,
                "content-type: image/jpeg\r\n".to_string(),
                served.clone(),
            );
        }
        (404, String::new(), Vec::new())
    });
    let (folder, database) = sample("content");
    save_link(&database, 1, ID).unwrap();
    let sha256 = hex(&Sha256::digest(&image));
    Connection::open(&database)
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO media (filename, sha256) VALUES ('existant.jpg', '{sha256}');"
        ))
        .unwrap();
    let documents = folder.join("documents");
    let mut client = signed_in_client(&address, Duration::ZERO);

    let report = sync_documents(&mut client, &database, &documents, &mut |_| {}, false).unwrap();
    assert_eq!(report.downloaded, 0);
    assert_eq!(report.already, 1);
    // Rien n'a été écrit ni stocké en double.
    assert_eq!(
        std::fs::read_dir(&documents).unwrap().count(),
        0,
        "aucun fichier ne doit être écrit"
    );
    let count: i64 = Connection::open(&database)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM media", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1, "toujours une seule ligne media");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|r| r.starts_with("GET /geneadoc/a.jpg"))
    );
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn filae_has_image_detects_the_same_act_or_page() {
    // Règle côté envoi : Filae a déjà l'image → ne pas la lui envoyer.
    let (listener, address) = bind();
    let (_, _) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/by-person") {
            return json_body(&format!(
                r#"[{{"mediaGuid":"{DOC_A}","title":"Acte","acteId":"ACT-1",
                     "fileName":"/doc/81/5d/PAGE-1.jpg"}}]"#
            ));
        }
        (404, String::new(), Vec::new())
    });
    let mut client = signed_in_client(&address, Duration::ZERO);
    assert!(
        filae_has_image(&mut client, ID, Some("ACT-1"), None, None).unwrap(),
        "même acteId"
    );
    assert!(
        filae_has_image(&mut client, ID, None, Some("PAGE-1"), None).unwrap(),
        "même page (fileName)"
    );
    assert!(
        !filae_has_image(&mut client, ID, Some("ACT-X"), Some("PAGE-X"), None).unwrap(),
        "image inconnue de Filae"
    );
}

#[test]
fn upload_media_sends_multipart_with_params() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("POST /api2/tree/media/content") {
            return json_body(r#"{"items":[{"inputId":"INPUT-1"}]}"#);
        }
        (404, String::new(), Vec::new())
    });
    let mut client = signed_in_client(&address, Duration::ZERO);
    let answer = client
        .upload_media(
            ID,
            Some(101),
            false,
            "acte de décès.jpg",
            "image/jpeg",
            b"JPEGDATA-123",
        )
        .unwrap();
    assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
    let seen = seen.lock().unwrap();
    let upload = seen
        .iter()
        .find(|r| r.starts_with("POST /api2/tree/media/content"))
        .expect("requête d'upload");
    assert!(upload.contains(&format!("filaeDocId={ID}")));
    assert!(upload.contains("isProfilePhoto=false"));
    assert!(upload.contains("linkedEventId=101"));
    assert!(upload.contains("multipart/form-data; boundary="));
    assert!(upload.contains("name=\"files\"; filename=\"acte de d_c_s.jpg\""));
    assert!(upload.contains("Content-Type: image/jpeg"));
    assert!(upload.contains("JPEGDATA-123"));
}

#[test]
fn mark_media_source_posts_metadata() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("POST /api2/tree/media/media") {
            return json_body(r#"{"ok":true}"#);
        }
        (404, String::new(), Vec::new())
    });
    let mut client = signed_in_client(&address, Duration::ZERO);
    let media = MediaFilae {
        media_id: 42,
        media_guid: "MED-1".to_string(),
        person_guid: ID.to_string(),
        linked_person_guid: None,
        title: "Décès".to_string(),
        description: "Etat civil".to_string(),
        web_address: String::new(),
        media_type_id: 1,
        is_source: false,
        event_ids: vec![101],
    };
    let answer = mark_media_source(&mut client, &media, "Acte de naissance - X", &[101]).unwrap();
    assert_eq!(answer["ok"], true);
    let seen = seen.lock().unwrap();
    let call = seen
        .iter()
        .find(|r| r.starts_with("POST /api2/tree/media/media"))
        .expect("appel addMedia");
    assert!(call.contains(&format!("filaeDocId={ID}")));
    // send_json pretty-imprime : espace après les deux-points.
    assert!(call.contains("\"isSource\": true"));
    assert!(call.contains("\"mediaGuid\": \"MED-1\""));
    assert!(call.contains("\"eventId\": 101"));
    assert!(call.contains("\"title\": \"Acte de naissance - X\""));
    // Les champs existants sont reconservés, pas effacés.
    assert!(call.contains("\"description\": \"Etat civil\""));
    assert!(call.contains("\"mediaTypeId\": 1"));
}

#[test]
fn lire_media_parse_la_forme_capturee() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1") {
            // Forme capturée en réel le 31/12/2026 (tmp/sonde_media_filae.json).
            return json_body(&format!(
                r#"{{"mediaId": 1271595622, "mediaGuid": "MED-1", "personGuid": "{ID}",
                     "linkedPersonGuid": "e8197ad6-7f34-48a3-9716-8be741ec1d43",
                     "mediaTypeId": 6, "mediaType": "Archive", "isSource": false,
                     "description": "Etat civil - Archives de la Moselle", "title": "Décès",
                     "events": [{{"eventId": 101}}],
                     "acteId": "81fb47e9-d5ab-4e89-8a3b-8589816b0209"}}"#
            ));
        }
        (404, String::new(), Vec::new())
    });
    let mut client = signed_in_client(&address, Duration::ZERO);
    let media = lire_media(&mut client, "MED-1").unwrap();
    assert_eq!(media.media_id, 1271595622);
    assert_eq!(media.media_guid, "MED-1");
    assert_eq!(media.person_guid, ID);
    assert_eq!(
        media.linked_person_guid.as_deref(),
        Some("e8197ad6-7f34-48a3-9716-8be741ec1d43")
    );
    assert_eq!(media.media_type_id, 6);
    assert_eq!(media.title, "Décès");
    assert_eq!(media.description, "Etat civil - Archives de la Moselle");
    assert!(!media.is_source);
    assert_eq!(media.event_ids, vec![101]);
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter()
            .any(|r| r.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1"))
    );
}

#[test]
fn marquer_source_conserve_les_liaisons_et_trace() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1") {
            return json_body(&format!(
                r#"{{"mediaId": 42, "mediaGuid": "MED-1", "personGuid": "{ID}",
                     "mediaTypeId": 6, "isSource": false, "description": "Etat civil",
                     "title": "Décès", "events": [{{"eventId": 101}}]}}"#
            ));
        }
        if request.starts_with("POST /api2/tree/media/media") {
            return json_body(r#"{"ok":true}"#);
        }
        (404, String::new(), Vec::new())
    });
    let (_folder, database) = sample("marquer");
    let tree = Tree::load(&database).unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);
    let message = marquer_source(
        &mut client,
        &database,
        &tree,
        1,
        ID,
        "MED-1",
        "Acte de décès d'Anne",
        None,
    )
    .unwrap();
    assert!(message.contains("marqué comme source"));
    assert!(message.contains("1 événement(s)"));
    let seen = seen.lock().unwrap();
    let call = seen
        .iter()
        .find(|r| r.starts_with("POST /api2/tree/media/media"))
        .expect("appel addMedia");
    assert!(call.contains("\"isSource\": true"));
    assert!(
        call.contains("\"eventId\": 101"),
        "liaison existante conservée"
    );
    assert!(
        call.contains("\"description\": \"Etat civil\""),
        "description conservée"
    );
    assert!(call.contains("\"title\": \"Acte de décès d'Anne\""));
    // Audit : une ligne research_log a été écrite.
    let connection = Connection::open(&database).unwrap();
    let trace: String = connection
        .query_row(
            "SELECT result FROM research_log ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(trace.contains("MED-1") && trace.contains("marqué source"));
}

#[test]
fn marquer_source_refuse_un_media_d_une_autre_personne() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/media?mediaGuid=MED-1") {
            return json_body(
                r#"{"mediaId": 42, "mediaGuid": "MED-1", "personGuid": "AUTRE-GUID",
                     "mediaTypeId": 6, "isSource": false, "events": []}"#,
            );
        }
        (404, String::new(), Vec::new())
    });
    let (_folder, database) = sample("marquer-autre");
    let tree = Tree::load(&database).unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);
    let erreur =
        marquer_source(&mut client, &database, &tree, 1, ID, "MED-1", "Titre", None).unwrap_err();
    assert!(erreur.to_string().contains("n'appartient pas"));
    let seen = seen.lock().unwrap();
    assert!(
        !seen
            .iter()
            .any(|r| r.starts_with("POST /api2/tree/media/media")),
        "aucun addMedia ne doit partir"
    );
}

#[test]
fn marquer_source_applique_la_porte_vie_privee() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        (404, String::new(), Vec::new())
    });
    let (_folder, database) = sample("marquer-privee");
    let tree = Tree::load(&database).unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);
    // Personne 2 « Luc RECENT », né en 1950 : potentiellement vivant.
    let erreur =
        marquer_source(&mut client, &database, &tree, 2, ID, "MED-1", "Titre", None).unwrap_err();
    assert!(erreur.to_string().contains("porte vie privée"));
    let seen = seen.lock().unwrap();
    assert!(
        !seen
            .iter()
            .any(|r| r.starts_with("GET /api2/tree/media/media")),
        "aucune lecture réseau avant le refus"
    );
}

#[test]
fn send_document_checks_privacy_unicity_then_uploads() {
    let (listener, address) = bind();
    let media_json = std::sync::Arc::new(std::sync::Mutex::new(String::from("[]")));
    let media = std::sync::Arc::clone(&media_json);
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/media/by-person") {
            return json_body(&media.lock().unwrap());
        }
        if request.starts_with("POST /api2/tree/media/content") {
            return json_body(r#"{"items":[{"inputId":"INPUT-1"}]}"#);
        }
        (404, String::new(), Vec::new())
    });
    let (folder, database) = sample("send");
    let tree = Tree::load(&database).unwrap();
    let file = folder.join("acte.jpg");
    std::fs::write(&file, b"\xff\xd8image").unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);

    // Porte vie privée : Luc RÉCENT (né 1950) ne part jamais.
    assert!(send_document(&mut client, &database, &tree, 2, OTHER, &file, None, false).is_err());
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.contains("media/content"))
    );

    // Unicité : Filae a déjà une image liée à l'événement 101 → rien n'est envoyé.
    *media_json.lock().unwrap() =
        r#"[{"mediaGuid":"M-1","title":"Acte","events":[{"eventId":101}]}]"#.to_string();
    let error = send_document(
        &mut client,
        &database,
        &tree,
        1,
        ID,
        &file,
        Some(101),
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("déjà une image"));
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.contains("media/content"))
    );

    // Chemin nominal : aucune image chez Filae → upload lié à l'événement 102.
    *media_json.lock().unwrap() = "[]".to_string();
    let answer = send_document(
        &mut client,
        &database,
        &tree,
        1,
        ID,
        &file,
        Some(102),
        false,
    )
    .unwrap();
    assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
    let requests = seen.lock().unwrap();
    let upload = requests
        .iter()
        .find(|r| r.starts_with("POST /api2/tree/media/content"))
        .expect("upload");
    assert!(upload.contains("linkedEventId=102"));
    assert!(upload.contains("filename=\"acte.jpg\""));
    drop(requests);
    let logged: i64 = Connection::open(&database)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM research_log WHERE base = 'Filae' AND result LIKE 'base → Filae%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(logged, 1);

    // Page supplémentaire d'un même acte (décision de Michel du 31/12/2026) :
    // l'événement a déjà un média lié, mais additional_page l'autorise.
    *media_json.lock().unwrap() =
        r#"[{"mediaGuid":"M-1","title":"Acte p.1","events":[{"eventId":101}]}]"#.to_string();
    let answer =
        send_document(&mut client, &database, &tree, 1, ID, &file, Some(101), true).unwrap();
    assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST /api2/tree/media/content"))
            .count()
            >= 2
    );
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn send_event_and_document_refuses_a_private_person_before_any_request() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        json_body("[]")
    });
    let (folder, database) = sample("sendprivate");
    let tree = Tree::load(&database).unwrap();
    let file = folder.join("acte.jpg");
    std::fs::write(&file, b"\xff\xd8image").unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);
    let line = Line {
        kind: "naissance",
        local: Some(LocalEvent {
            id: 12,
            date: "1950".to_string(),
            place: "Bourg, France".to_string(),
        }),
        remote: None,
    };
    // Personne 2 « Luc RECENT », né en 1950 : potentiellement vivant.
    let erreur =
        send_event_and_document(&mut client, &database, &tree, 2, ID, &line, &file).unwrap_err();
    assert!(erreur.to_string().contains("porte vie privée"));
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|request| request.contains("/api2/"))
    );
}

#[test]
fn send_event_and_document_sends_value_then_document() {
    let (listener, address) = bind();
    let event_calls = std::sync::Arc::new(std::sync::Mutex::new(0usize));
    let calls = std::sync::Arc::clone(&event_calls);
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/person?") {
            return json_body(r#"{"firstname":"Anne","lastname":"ANCIENNE"}"#);
        }
        if request.starts_with("GET /api2/tree/event/by-person?") {
            let mut n = calls.lock().unwrap();
            *n += 1;
            // Avant l'envoi : aucun événement. Après : l'événement créé.
            return if *n == 1 {
                json_body("[]")
            } else {
                json_body(
                    r#"[{"type":"DEAT","dateText":"15 OCT 1814","relation":"Sujet",
                         "id":101,"eventGuid":"EVT-1","place":{"FullName":"Bourg, France"}}]"#,
                )
            };
        }
        if request.starts_with("GET /api2/tree/relationship/by-person?") {
            return json_body("[]");
        }
        if request.starts_with("POST /api2/tree/event/event") {
            return json_body("{}");
        }
        if request.starts_with("GET /api2/tree/media/by-person") {
            return json_body("[]");
        }
        if request.starts_with("POST /api2/tree/media/content") {
            return json_body(r#"{"items":[{"inputId":"INPUT-1"}]}"#);
        }
        (404, String::new(), Vec::new())
    });
    let (folder, database) = sample("sendflow");
    let tree = Tree::load(&database).unwrap();
    let file = folder.join("acte.jpg");
    std::fs::write(&file, b"\xff\xd8image").unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);
    // Filae n'a pas le décès : la ligne n'a pas de côté distant.
    let line = Line {
        kind: "décès",
        local: Some(LocalEvent {
            id: 11,
            date: "15 OCT 1814".to_string(),
            place: "Bourg, France".to_string(),
        }),
        remote: None,
    };

    let answer =
        send_event_and_document(&mut client, &database, &tree, 1, ID, &line, &file).unwrap();
    assert_eq!(answer["items"][0]["inputId"], "INPUT-1");
    let seen = seen.lock().unwrap();
    let event_pos = seen
        .iter()
        .position(|r| r.starts_with("POST /api2/tree/event/event"))
        .expect("envoi de l'événement");
    let upload_pos = seen
        .iter()
        .position(|r| r.starts_with("POST /api2/tree/media/content"))
        .expect("envoi du document");
    assert!(event_pos < upload_pos, "l'événement part avant le document");
    let upload = &seen[upload_pos];
    assert!(upload.contains("linkedEventId=101"));
    // Le corps de l'événement créé porte la date et le lieu locaux.
    let event = &seen[event_pos];
    assert!(event.contains("15 OCT 1814") && event.contains("Bourg, France"));
    drop(seen);
    let logged: i64 = Connection::open(&database)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM research_log WHERE base = 'Filae'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        logged, 2,
        "une ligne pour l'événement, une pour le document"
    );
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn no_act_parameters_means_no_viewer_chain() {
    // A « Releve » or a plain photo: the chain does not apply and no
    // request is made.
    let (listener, address) = bind();
    let (_, seen) = serve(listener, token_server);
    let mut client = signed_in_client(&address, Duration::ZERO);
    let document = Document {
        remote_id: DOC_A.to_string(),
        title: "Relevé".to_string(),
        image_url: None,
        path: None,
        linked_person_guid: None,
        act_id: None,
        base_type_id: None,
    };
    assert_eq!(resolve_iip_image(&mut client, &document).unwrap(), None);
    assert_eq!(seen.lock().unwrap().len(), 1); // seulement l'échange du jeton
}

#[test]
fn one_document_every_document_pace() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        (
            200,
            "content-type: image/jpeg\r\n".to_string(),
            b"\xff\xd8image".to_vec(),
        )
    });
    let mut client = signed_in_client(&address, Duration::from_millis(100));
    let url = format!("{address}/geneadoc/a.jpg");
    let start = Instant::now();
    client.get_bytes(&url).unwrap();
    let first = start.elapsed();
    let second_start = Instant::now();
    client.get_bytes(&url).unwrap();
    let second = second_start.elapsed();
    // The first download is immediate, the second waits the pace (less the
    // time the first request took).
    assert!(first < Duration::from_millis(100));
    assert!(second >= Duration::from_millis(90));
    assert_eq!(seen.lock().unwrap().len(), 3); // token + 2 images
}

#[test]
fn the_bearer_never_leaves_the_site() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, token_server);
    let mut client = signed_in_client(&address, Duration::ZERO);
    assert!(client.get_bytes("https://exemple.org/x.jpg").is_err());
    // Only the token exchange was seen: nothing was sent to the other host.
    assert_eq!(seen.lock().unwrap().len(), 1);

    // A control page is never saved as an image.
    let (listener, address) = bind();
    let (_, _) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        (
            200,
            "content-type: text/html\r\n".to_string(),
            b"<html>controle</html>".to_vec(),
        )
    });
    let mut client = signed_in_client(&address, Duration::ZERO);
    assert!(matches!(
        client.get_bytes(&format!("{address}/geneadoc/a.jpg")),
        Err(Failure::Stopped(_))
    ));
}

#[test]
fn a_tree_sync_reads_the_linked_sheets_and_records_the_run() {
    let (listener, address) = bind();
    let (_, seen) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        if request.starts_with("GET /api2/tree/person?") {
            return json_body(r#"{"firstname":"Anne","lastname":"ANCIENNE"}"#);
        }
        if request.starts_with("GET /api2/tree/event/by-person?") {
            return json_body(
                r#"[{"type":"BIRT","dateText":"25 NOV 1731","relation":"Sujet",
                     "place":{"FullName":"Bourg, France"}},
                    {"type":"DEAT","dateText":"15 OCT 1814","relation":"Sujet",
                     "place":{"FullName":"Bourg, France"}}]"#,
            );
        }
        if request.starts_with("GET /api2/tree/relationship/by-person?") {
            return json_body(&format!(
                r#"[{{"personguid":"{ID}","firstname":"Anne","lastname":"ANCIENNE"}}]"#
            ));
        }
        (404, String::new(), Vec::new())
    });
    let (folder, database) = sample("tree");
    save_link(&database, 1, ID).unwrap();
    save_link(&database, 2, OTHER).unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);

    let report = sync_tree(&mut client, &database, &mut |_| {}, false).unwrap();
    assert_eq!(report.read(), 1);
    assert_eq!(report.skipped, 1); // Luc RÉCENT, né en 1950
    assert_eq!(report.differing(), 0); // naissance et décès concordent

    let session = load_path(&database, Site::Filae).unwrap();
    assert_eq!(session.status, SyncStatus::Success);
    assert!(session.last_started.is_some());
    assert!(session.last_completed.is_some());
    assert_eq!(
        session.last_report.as_deref(),
        Some(
            "1 fiches lues, 0 en échec, 0 différentes, 1 écartées (vie privée), 0 récentes ignorées (7 jours)"
        )
    );
    // The private person was never asked for.
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|request| request.contains(OTHER))
    );
    // Second lot SANS force (règle de Michel du 31/12/2026) : la fiche lue
    // est fraîche (< 7 jours) → écartée par la fenêtre, sans nouvelle
    // requête réseau ; la personne privée est réévaluée (porte vie privée).
    let requetes_avant = seen.lock().unwrap().len();
    let second = sync_tree(&mut client, &database, &mut |_| {}, false).unwrap();
    assert_eq!(second.recents, 1);
    assert_eq!(second.read(), 0);
    assert_eq!(second.skipped, 1);
    assert_eq!(seen.lock().unwrap().len(), requetes_avant);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_stopped_session_fails_the_tree_sync() {
    let (listener, address) = bind();
    let (_, _) = serve(listener, move |request| {
        if request.starts_with("POST /connect/token") {
            return token_server(request);
        }
        (429, String::new(), Vec::new())
    });
    let (folder, database) = sample("stopped");
    save_link(&database, 1, ID).unwrap();
    let mut client = signed_in_client(&address, Duration::ZERO);

    assert!(sync_tree(&mut client, &database, &mut |_| {}, false).is_err());
    let session = load_path(&database, Site::Filae).unwrap();
    assert_eq!(session.status, SyncStatus::Failed);
    assert!(session.last_error.is_some());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn fraicheur_filtre_les_recents_sauf_force() {
    let (folder, database) = sample("fraicheur");
    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch(&format!(
            "INSERT INTO parametres (cle, valeur) VALUES
               ('filae.docs.1', '{}'),
               ('filae.docs.2', '2020-01-01T00:00:00Z'),
               ('filae.docs.3', 'pas une date'),
               ('filae.docs.4', '2999-01-01T00:00:00Z');",
            now_iso()
        ))
        .unwrap();
    drop(connection);
    let liens: std::collections::HashMap<PersonId, String> = [
        (1, "g1".to_string()),
        (2, "g2".to_string()),
        (3, "g3".to_string()),
        (4, "g4".to_string()),
    ]
    .into_iter()
    .collect();

    let maintenant = crate::services::now_epoch();
    // Récente (< 7 jours) : fraîche. Ancienne (2020) : pas fraîche.
    assert!(est_frais(&database, DOCS_PREFIX, 1, maintenant));
    assert!(!est_frais(&database, DOCS_PREFIX, 2, maintenant));
    // Illisible, inconnu ou futur (changement d'horloge) : on resynchronise.
    assert!(!est_frais(&database, DOCS_PREFIX, 3, maintenant));
    assert!(!est_frais(&database, DOCS_PREFIX, 4, maintenant));
    assert!(!est_frais(&database, DOCS_PREFIX, 99, maintenant));

    let (gardes, ecartes) = filtrer_recents(&database, &liens, DOCS_PREFIX, false);
    assert_eq!(ecartes, 1);
    assert_eq!(gardes.len(), 3);
    assert!(!gardes.contains_key(&1));

    let (tous, ecartes_force) = filtrer_recents(&database, &liens, DOCS_PREFIX, true);
    assert_eq!(ecartes_force, 0);
    assert_eq!(tous.len(), 4);

    // marquer_fait horodate : la personne devient fraîche.
    marquer_fait(&database, DOCS_PREFIX, 2);
    assert!(est_frais(
        &database,
        DOCS_PREFIX,
        2,
        crate::services::now_epoch()
    ));

    std::fs::remove_dir_all(folder).unwrap();
}
