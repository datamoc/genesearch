//! Appariement en masse entre la base locale et l'arbre Filae en ligne
//! (scripts/filae-api.md §3.2) : énumération en bloc de la liste des
//! personnes de l'arbre (`tree/person/list`), puis propositions de liens
//! que l'utilisateur valide dans la vue Filae, une à une ou par lot.
//!
//! Vie privée (règle de Michel, mise à jour le 31/12/2026) : l'énumération
//! en bloc est acceptée ; côté distant, les personnes vivantes, privées,
//! nées après 1900 sans décès déclaré, sans nom de famille ou sans aucune
//! année sont écartées dès la réception — jamais stockées, jamais affichées,
//! jamais envoyées. Côté base, la porte `may_be_sent` s'applique (née après
//! 1900 : il faut un décès prouvé de niveau A dans la base).

use std::collections::HashMap;

use serde_json::Value;

use crate::model::{PersonId, Tree, extract_year, normalize, normalize_key};

use super::{Client, Failure, PRIVATE_BIRTH_YEAR, SyncProgress, may_be_sent};

/// Arbre en ligne apparié (GEDCOM_ID de scripts/filae_api.py).
pub const TREE_GUID: &str = "9a951720-6980-4733-bebd-75392cd27ee8";

/// Taille de page demandée à `tree/person/list` ; le site plafonne à 200
/// (constaté le 31/12/2026).
pub const PAGE_SIZE: usize = 200;

/// Écart maximal accepté entre deux années du même événement.
const YEAR_TOLERANCE: i64 = 2;

/// Une personne de la liste de l'arbre en ligne (`tree/person/list`,
/// forme relevée le 31/12/2026 — scripts/filae-api.md §3.2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreePerson {
    pub filae_doc_id: String,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub full_name: String,
    pub birth_year: Option<i64>,
    pub death_year: Option<i64>,
    pub is_alive: bool,
    pub is_private: bool,
    /// Noms des conjoints, montrés comme indice à la validation.
    pub spouses: Vec<String>,
}

/// Une proposition de lien base <-> Filae, à valider par l'utilisateur.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkProposal {
    pub person: PersonId,
    pub local_name: String,
    pub remote_id: String,
    pub remote_name: String,
    /// Années (naissance, décès) de part et d'autre, pour jugement.
    pub local_years: (Option<i32>, Option<i32>),
    pub remote_years: (Option<i64>, Option<i64>),
    /// Vrai quand au moins une année est présente des deux côtés et
    /// compatible : le lien est dit « sûr ».
    pub sure: bool,
    /// Conjoint cité par Filae, affiché comme indice.
    pub spouse_hint: Option<String>,
}

/// Le résultat d'un appariement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchReport {
    pub proposals: Vec<LinkProposal>,
    /// Personnes de la base avec plusieurs candidates distantes.
    pub ambiguous: usize,
    /// Propositions écartées : la même fiche distante réclamée par
    /// plusieurs personnes de la base (doublons locaux).
    pub conflicts: usize,
    /// Personnes de la base écartées par la porte vie privée.
    pub skipped_private: usize,
    /// Personnes de la base déjà reliées.
    pub already_linked: usize,
}

impl MatchReport {
    /// Propositions dites « sûres » (au moins une année des deux côtés).
    pub fn sure(&self) -> usize {
        self.proposals.iter().filter(|p| p.sure).count()
    }
}

/// Parse une entrée de la liste. Les années à 0 ou absentes valent None.
pub fn tree_person_of(value: &Value) -> Option<TreePerson> {
    let year = |key: &str| value[key].as_i64().filter(|year| *year > 0);
    Some(TreePerson {
        filae_doc_id: value["filaeDocId"].as_str()?.to_string(),
        first_name: value["firstName"].as_str().map(str::to_string),
        last_name: value["lastName"].as_str().map(str::to_string),
        full_name: value["fullName"].as_str().unwrap_or_default().to_string(),
        birth_year: year("birthYear"),
        death_year: year("deathYear"),
        is_alive: value["isAlive"].as_bool().unwrap_or(false),
        is_private: value["isPrivate"].as_bool().unwrap_or(false),
        spouses: value["spouses"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|spouse| spouse["fullName"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// Porte vie privée côté distant, alignée sur `may_be_sent` (règle de
/// Michel du 31/12/2026) : vivant ou privé écarté ; né APRÈS 1900 écarté
/// sauf si un décès y est déclaré (la preuve de niveau A est exigée côté
/// base, dans `may_be_sent` — invérifiable depuis la liste) ; sans nom de
/// famille ou sans aucune année : écarté. Le tout dès la réception.
pub fn eligible_remote(person: &TreePerson) -> bool {
    !person.is_alive
        && !person.is_private
        && person
            .last_name
            .as_deref()
            .is_some_and(|name| !name.trim().is_empty())
        && (person.birth_year.is_some() || person.death_year.is_some())
        && person
            .birth_year
            .is_none_or(|year| year <= i64::from(PRIVATE_BIRTH_YEAR) || person.death_year.is_some())
}

/// Jetons normalisés (minuscules, sans accents) d'un nom.
fn tokens(text: &str) -> Vec<String> {
    normalize(text)
        .split(|character: char| !character.is_alphanumeric())
        .filter(|token| token.chars().count() >= 2)
        .map(str::to_string)
        .collect()
}

/// Nom de famille (clé normalisée) et prénoms d'une personne de la base.
fn local_parts(tree: &Tree, person: PersonId) -> Option<(String, Vec<String>)> {
    let local = tree.person(person)?;
    let surname = local.surname.clone().unwrap_or_else(|| {
        local
            .full_name
            .split_whitespace()
            .last()
            .unwrap_or_default()
            .to_string()
    });
    let surname_key = normalize_key(&surname);
    if surname_key.is_empty() {
        return None;
    }
    let given = local
        .given_names
        .clone()
        .unwrap_or_else(|| local.full_name.clone());
    let surname_tokens = tokens(&surname);
    let given_tokens: Vec<String> = tokens(&given)
        .into_iter()
        .filter(|token| !surname_tokens.contains(token))
        .collect();
    if given_tokens.is_empty() {
        return None;
    }
    Some((surname_key, given_tokens))
}

/// Années (naissance, décès) d'une personne de la base.
fn local_years(tree: &Tree, person: PersonId) -> (Option<i32>, Option<i32>) {
    let (birth, death) = tree.life_dates(person);
    (
        birth.as_deref().and_then(extract_year),
        death.as_deref().and_then(extract_year),
    )
}

/// Compatibilité des années : `None` = contradiction (candidat rejeté),
/// `Some(sure)` sinon, `sure` valant vrai quand au moins une année est
/// présente des deux côtés et compatible.
fn years_compatible(
    local: (Option<i32>, Option<i32>),
    remote: (Option<i64>, Option<i64>),
) -> Option<bool> {
    let compatible = |a: Option<i32>, b: Option<i64>| match (a, b) {
        (Some(a), Some(b)) if (i64::from(a) - b).abs() > YEAR_TOLERANCE => None,
        (Some(_), Some(_)) => Some(true),
        _ => Some(false),
    };
    let birth = compatible(local.0, remote.0)?;
    let death = compatible(local.1, remote.1)?;
    Some(birth || death)
}

/// Propose les liens entre les personnes de la base et la liste de
/// l'arbre en ligne. Seuls les appariements uniques sont proposés ;
/// les ambiguïtés et les conflits (même fiche distante réclamée par
/// plusieurs personnes de la base) sont comptés, pas proposés.
pub fn propose(
    tree: &Tree,
    links: &HashMap<PersonId, String>,
    remote: &[TreePerson],
) -> MatchReport {
    let mut report = MatchReport::default();
    // Index distant par nom de famille normalisé (personnes éligibles).
    let mut index: HashMap<String, Vec<&TreePerson>> = HashMap::new();
    for person in remote {
        if !eligible_remote(person) {
            continue;
        }
        let key = normalize_key(person.last_name.as_deref().unwrap_or_default());
        index.entry(key).or_default().push(person);
    }

    for local in tree.people() {
        let person = local.id;
        if links.contains_key(&person) {
            report.already_linked += 1;
            continue;
        }
        if !may_be_sent(tree, person) {
            report.skipped_private += 1;
            continue;
        }
        let Some((surname_key, given_tokens)) = local_parts(tree, person) else {
            continue;
        };
        let years = local_years(tree, person);
        let mut candidates = Vec::new();
        for candidate in index.get(&surname_key).into_iter().flatten() {
            let remote_given = tokens(candidate.first_name.as_deref().unwrap_or_default());
            if remote_given.is_empty()
                || !given_tokens
                    .iter()
                    .any(|token| remote_given.contains(token))
            {
                continue;
            }
            let remote_years = (candidate.birth_year, candidate.death_year);
            let Some(sure) = years_compatible(years, remote_years) else {
                continue;
            };
            candidates.push((candidate, sure, remote_years));
        }
        match candidates.len() {
            0 => {}
            1 => {
                let (candidate, sure, remote_years) = candidates[0];
                report.proposals.push(LinkProposal {
                    person,
                    local_name: local.full_name.clone(),
                    remote_id: candidate.filae_doc_id.clone(),
                    remote_name: candidate.full_name.clone(),
                    local_years: years,
                    remote_years,
                    sure,
                    spouse_hint: candidate.spouses.first().cloned(),
                });
            }
            _ => report.ambiguous += 1,
        }
    }

    // Une fiche distante ne se relie qu'à une personne de la base : les
    // réclamations multiples (doublons locaux) sont écartées.
    let mut claimed: HashMap<String, usize> = HashMap::new();
    for proposal in &report.proposals {
        *claimed.entry(proposal.remote_id.clone()).or_default() += 1;
    }
    let before = report.proposals.len();
    report
        .proposals
        .retain(|proposal| claimed[&proposal.remote_id] == 1);
    report.conflicts = before - report.proposals.len();
    report.proposals.sort_by_key(|proposal| proposal.person);
    report
}

/// Énumère les personnes de l'arbre en ligne, page par page, jusqu'à une
/// page incomplète. `progress` est appelé après chaque page (persons_total
/// vaut 0 : seul le libellé compte). Lecture simple, cadencée par le client
/// (une requête par seconde) — pas un transfert de document.
pub fn enumerate(
    client: &mut Client,
    page_size: usize,
    progress: &mut dyn FnMut(&SyncProgress),
) -> Result<Vec<TreePerson>, Failure> {
    let mut all = Vec::new();
    let mut page = 1;
    loop {
        let value = client.list_tree_persons(TREE_GUID, page, page_size)?;
        let items = value.as_array().ok_or_else(|| {
            Failure::Other("La liste des personnes de l’arbre est inattendue.".to_string())
        })?;
        let raw = items.len();
        all.extend(items.iter().filter_map(tree_person_of));
        progress(&SyncProgress {
            person_index: page,
            persons_total: 0,
            documents_done: 0,
            current: format!("page {page} — {} personnes lues", all.len()),
        });
        if raw < page_size {
            break;
        }
        page += 1;
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        path::PathBuf,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use rusqlite::Connection;

    use crate::connectors::{MemoryVault, Vault};
    use crate::services::create_database;

    const ID: &str = "8e21c948-58e0-4475-82b2-3e1adbb16d8a";
    const OTHER: &str = "d66fdca7-c615-425f-88ab-248fef4c4522";

    fn sample(label: &str) -> (PathBuf, PathBuf) {
        let folder = std::env::temp_dir().join(format!(
            "arbre-gpui-filae-match-{}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let database = folder.join("arbre.db");
        create_database(&database, None).unwrap();
        Connection::open(&database)
            .unwrap()
            .execute_batch(
                "INSERT INTO persons (id, full_name, given_names, surname) VALUES
                   (1, 'Anne EXEMPLE', NULL, NULL),
                   (2, 'Jean EXEMPLE', NULL, NULL),
                   (3, 'Luc RECENT', NULL, NULL),
                   (4, 'Déjà RELIE', NULL, NULL),
                   (5, 'Marie EXEMPLE', NULL, NULL),
                   (6, 'Marie EXEMPLE', 'Marie', 'EXEMPLE'),
                   (7, 'Paul EXEMPLE', NULL, NULL),
                   (8, 'Marc EXEMPLE', NULL, NULL);
                 INSERT INTO events (id, person_id, kind, date, place) VALUES
                   (10, 1, 'naissance', '25 NOV 1731', 'Bourg, France'),
                   (11, 1, 'décès', '15 OCT 1814', 'Bourg, France'),
                   (12, 2, 'naissance', '1700', NULL),
                   (13, 3, 'naissance', '1950', NULL),
                   (14, 5, 'naissance', '1760', NULL),
                   (15, 6, 'naissance', '1760', NULL),
                   (16, 7, 'naissance', '1800', NULL),
                   (17, 8, 'décès', '1830', NULL);",
            )
            .unwrap();
        (folder, database)
    }

    fn remote(
        id: &str,
        first: &str,
        last: &str,
        birth: Option<i64>,
        death: Option<i64>,
    ) -> TreePerson {
        TreePerson {
            filae_doc_id: id.to_string(),
            first_name: Some(first.to_string()),
            last_name: Some(last.to_string()),
            full_name: format!("{first} {last}"),
            birth_year: birth,
            death_year: death,
            is_alive: false,
            is_private: false,
            spouses: Vec::new(),
        }
    }

    #[test]
    fn a_tree_person_is_parsed_as_captured() {
        // Item réel capturé le 31/12/2026 (Simon PERQUIN, sonde de la liste).
        let value = serde_json::json!({
            "id": 2942915394i64,
            "filaeDocId": ID,
            "mediaId": 0,
            "gender": "Male",
            "firstName": "Simon",
            "lastName": "PERQUIN",
            "fullName": "Simon PERQUIN",
            "nickName": "",
            "birthYear": 1834,
            "isPrivate": false,
            "isAlive": false,
            "sosaNumber": 0,
            "generation": 0,
            "personTags": [],
            "eventTags": [],
            "numberOfUnions": 1,
            "hasPicture": false,
            "isModifiedRecently": true,
            "spouses": [{"filaeDocId": OTHER, "firstName": "Suzanne",
                         "lastName": "COURTE", "fullName": "Suzanne COURTE",
                         "gender": "Female", "birthYear": 1839, "deathYear": 1910,
                         "confidentiality": "Display"}]
        });
        let person = tree_person_of(&value).unwrap();
        assert_eq!(person.filae_doc_id, ID);
        assert_eq!(person.first_name.as_deref(), Some("Simon"));
        assert_eq!(person.last_name.as_deref(), Some("PERQUIN"));
        assert_eq!(person.birth_year, Some(1834));
        assert_eq!(person.death_year, None);
        assert!(!person.is_alive && !person.is_private);
        assert_eq!(person.spouses, vec!["Suzanne COURTE".to_string()]);
        // Une année à 0 vaut None (cas relevé dans la liste réelle).
        let zero = serde_json::json!({"filaeDocId": OTHER, "birthYear": 0, "deathYear": 0});
        let person = tree_person_of(&zero).unwrap();
        assert_eq!(person.birth_year, None);
        assert_eq!(person.death_year, None);
    }

    #[test]
    fn the_remote_privacy_gate_keeps_living_and_recent_persons_home() {
        let base = remote(OTHER, "Jean", "EXEMPLE", Some(1800), Some(1850));
        assert!(eligible_remote(&base));
        assert!(!eligible_remote(&TreePerson {
            is_alive: true,
            ..base.clone()
        }));
        assert!(!eligible_remote(&TreePerson {
            is_private: true,
            ..base.clone()
        }));
        // Née après 1900 sans décès déclaré : écartée.
        assert!(!eligible_remote(&remote(
            OTHER,
            "Jean",
            "EXEMPLE",
            Some(1950),
            None
        )));
        // Née après 1900 avec décès déclaré : éligible (la preuve A est
        // exigée côté base, dans may_be_sent).
        assert!(eligible_remote(&remote(
            OTHER,
            "Jean",
            "EXEMPLE",
            Some(1950),
            Some(2010)
        )));
        // Née en 1900 exactement : pas « après 1900 », éligible.
        assert!(eligible_remote(&remote(
            OTHER,
            "Jean",
            "EXEMPLE",
            Some(1900),
            Some(1970)
        )));
        // Sans nom de famille, pas d'appariement possible.
        assert!(!eligible_remote(&TreePerson {
            last_name: None,
            ..base.clone()
        }));
        assert!(!eligible_remote(&TreePerson {
            last_name: Some("  ".to_string()),
            ..base.clone()
        }));
        // Sans aucune année, on ne peut pas vérifier que la personne est décédée.
        assert!(!eligible_remote(&remote(
            OTHER, "Jean", "EXEMPLE", None, None
        )));
        // Né avant 1900, même sans année de décès : éligible.
        assert!(eligible_remote(&remote(
            OTHER,
            "Jean",
            "EXEMPLE",
            Some(1899),
            None
        )));
    }

    #[test]
    fn propose_links_unique_matches_and_reports_the_rest() {
        let (folder, database) = sample("propose");
        let tree = Tree::load(&database).unwrap();
        let links = HashMap::from([(4, OTHER.to_string())]);
        let remote = vec![
            // Anne EXEMPLE : appariement unique, années des deux côtés.
            remote(ID, "Anne", "EXEMPLE", Some(1731), Some(1814)),
            // Jean EXEMPLE : deux candidates -> ambigu.
            remote(OTHER, "Jean", "EXEMPLE", Some(1700), None),
            remote(
                "aaaa0000-0000-0000-0000-000000000001",
                "Jean",
                "EXEMPLE",
                Some(1702),
                None,
            ),
            // Marie EXEMPLE : une fiche distante réclamée par deux personnes
            // de la base (doublon local) -> conflit, aucune proposition.
            remote(
                "bbbb0000-0000-0000-0000-000000000002",
                "Marie",
                "EXEMPLE",
                Some(1760),
                None,
            ),
            // Paul EXEMPLE : années en contradiction (1800 contre 1850).
            remote(
                "cccc0000-0000-0000-0000-000000000003",
                "Paul",
                "EXEMPLE",
                Some(1850),
                None,
            ),
            // Marc EXEMPLE : années disjointes (décès local seul, naissance
            // distante seule) -> proposition non « sûre ».
            remote(
                "dddd0000-0000-0000-0000-000000000004",
                "Marc",
                "EXEMPLE",
                Some(1780),
                None,
            ),
            // Vivant : écarté par la porte, même avec le bon nom.
            TreePerson {
                is_alive: true,
                ..remote(
                    "eeee0000-0000-0000-0000-000000000005",
                    "Luc",
                    "RECENT",
                    Some(1950),
                    None,
                )
            },
        ];

        let report = propose(&tree, &links, &remote);

        assert_eq!(report.already_linked, 1); // n° 4
        assert_eq!(report.skipped_private, 1); // n° 3, né en 1950
        assert_eq!(report.ambiguous, 1); // n° 2
        assert_eq!(report.conflicts, 2); // n° 5 et 6 réclamant la même fiche
        let proposals: Vec<PersonId> = report.proposals.iter().map(|p| p.person).collect();
        assert_eq!(proposals, vec![1, 8]);
        let anne = &report.proposals[0];
        assert_eq!(anne.remote_id, ID);
        assert!(anne.sure); // naissance ET décès des deux côtés
        assert_eq!(anne.local_years, (Some(1731), Some(1814)));
        assert_eq!(anne.remote_years, (Some(1731), Some(1814)));
        let marc = &report.proposals[1];
        assert!(!marc.sure); // années disjointes : aucune des deux côtés
        assert_eq!(marc.local_years, (None, Some(1830)));
        assert_eq!(report.sure(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn propose_tolerates_two_years_of_difference() {
        let (folder, database) = sample("tolerance");
        let tree = Tree::load(&database).unwrap();
        let remote = vec![remote(ID, "Anne", "EXEMPLE", Some(1733), Some(1812))];
        let report = propose(&tree, &HashMap::new(), &remote);
        assert_eq!(report.proposals.len(), 1);
        assert!(report.proposals[0].sure);
        std::fs::remove_dir_all(folder).unwrap();
    }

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

    fn json_body(text: &str) -> (u16, String, Vec<u8>) {
        (
            200,
            "content-type: application/json\r\n".to_string(),
            text.as_bytes().to_vec(),
        )
    }

    #[test]
    fn enumerate_reads_every_page_until_a_short_one() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (_, seen) = serve(listener, move |request| {
            if request.starts_with("POST /connect/token") {
                return json_body(
                    r#"{"access_token":"jeton","refresh_token":"suite","expires_in":3600}"#,
                );
            }
            if request.contains("PageNumber=1") {
                return json_body(&format!(
                    r#"[{{"filaeDocId":"{ID}","firstName":"Simon","lastName":"PERQUIN","fullName":"Simon PERQUIN","birthYear":1834,"isAlive":false,"isPrivate":false,"spouses":[]}},
                       {{"filaeDocId":"{OTHER}","firstName":"Jean","lastName":"EXEMPLE","fullName":"Jean EXEMPLE","birthYear":1800,"deathYear":1850,"isAlive":false,"isPrivate":false,"spouses":[]}}]"#
                ));
            }
            if request.contains("PageNumber=2") {
                return json_body(
                    r#"[{"filaeDocId":"aaaa0000-0000-0000-0000-000000000001","fullName":"","isAlive":false,"isPrivate":false}]"#,
                );
            }
            (404, String::new(), Vec::new())
        });
        let vault = MemoryVault::new();
        vault.store("arbre-gpui Filae", "session", Some("suite"));
        let mut client = Client::with(
            &address,
            &address,
            Duration::ZERO,
            Duration::ZERO,
            Box::new(vault),
        );
        assert_eq!(client.resume(), Ok(true));

        let mut calls = Vec::new();
        let persons = enumerate(&mut client, 2, &mut |progress| {
            calls.push(progress.current.clone());
        })
        .unwrap();

        // Page 1 pleine (2 items), page 2 incomplète (1 item) : arrêt.
        assert_eq!(persons.len(), 3);
        assert_eq!(persons[0].filae_doc_id, ID);
        assert_eq!(calls.len(), 2);
        assert!(calls[0].contains("page 1"));
        assert!(calls[1].contains("3 personnes lues"));
        let seen = seen.lock().unwrap();
        let pages: Vec<&String> = seen
            .iter()
            .filter(|request| request.contains("tree/person/list"))
            .collect();
        assert_eq!(pages.len(), 2);
        assert!(pages[0].contains(&format!("treeGuid={TREE_GUID}")));
        assert!(pages[0].contains("PageSize=2"));
        assert!(pages[0].contains("Index=AZ"));
        assert!(pages[1].contains("PageNumber=2"));
    }
}
