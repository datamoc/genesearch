//! Outils MCP des lieux et des récits (schéma v0.15.0) : une lecture,
//! `get_chronique`, et les écritures, exécutées par `edition::executer` avec
//! les mêmes garde-fous (droit, verrou, sauvegarde, journal, annulation).

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use rmcp::model::{JsonObject, Tool};
use rusqlite::{OptionalExtension, Transaction, params, types::Value as Sql};
use serde_json::{Value, json};

use crate::chronicle::{Chronicle, Subject};
use crate::mcp::ecriture::{LECTEUR_MCP, verifier_existence};
use crate::mcp::preparation::{entier, entier_optionnel, texte, texte_optionnel, tronque};
use crate::mcp::server::schema;
use crate::mcp::tools;
use crate::model::{Evidence, PersonId, Tree};

pub const OUTILS: [&str; 8] = [
    "creer_lieu",
    "modifier_lieu",
    "creer_recit",
    "modifier_recit",
    "relier_chronique",
    "prouver_chronique",
    "illustrer_chronique",
    "supprimer_chronique",
];

const RECIT_MAX: usize = 20_000;

/// Éléments désignés par un nom dans les outils : (nom, table, colonne de preuve).
const ELEMENTS: [(&str, &str, &str); 4] = [
    ("recit", "stories", "story_id"),
    ("participation", "story_people", "story_person_id"),
    ("lieu", "places", "place_id"),
    ("occupation", "person_places", "person_place_id"),
];

#[derive(Clone, Copy)]
struct Element {
    nom: &'static str,
    table: &'static str,
    colonne_preuve: &'static str,
}

#[derive(Default)]
struct ChampsLieu {
    nom: Option<String>,
    genre: Option<String>,
    parent: Option<i64>,
    adresse: Option<String>,
    histoire: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    notes: Option<String>,
}

#[derive(Default)]
struct ChampsRecit {
    titre: Option<String>,
    genre: Option<String>,
    date: Option<String>,
    recit: Option<String>,
    parent: Option<i64>,
    notes: Option<String>,
}

enum Lien {
    RecitPersonne {
        recit: i64,
        personne: i64,
        role: Option<String>,
    },
    RecitLieu {
        recit: i64,
        lieu: i64,
        role: Option<String>,
    },
    RecitEvenement {
        recit: i64,
        evenement: i64,
    },
    LieuPersonne {
        lieu: i64,
        personne: i64,
        role: Option<String>,
        date: Option<String>,
        notes: Option<String>,
    },
    LieuEvenement {
        lieu: i64,
        evenement: i64,
    },
}

enum Action {
    Lieu {
        id: Option<i64>,
        champs: ChampsLieu,
    },
    Recit {
        id: Option<i64>,
        champs: ChampsRecit,
    },
    Relier(Lien),
    Prouver {
        element: Element,
        id: i64,
        affirmation: String,
        certitude: String,
        lecture: Option<i64>,
        source: Option<i64>,
        position: &'static str,
        notes: Option<String>,
    },
    Illustrer {
        element: Element,
        id: i64,
        fichier: String,
        legende: Option<String>,
    },
    Supprimer {
        table: &'static str,
        nom: &'static str,
        id: i64,
        motif: String,
    },
}

pub struct Ecriture {
    outil: &'static str,
    action: Action,
}

/// Éléments effaçables : ceux de `ELEMENTS`, plus les liens et preuves seuls.
fn effacable(nom: &str) -> Result<(&'static str, &'static str)> {
    const AUTRES: [(&str, &str); 2] = [("etape", "story_places"), ("preuve", "chronicle_evidence")];
    ELEMENTS
        .iter()
        .map(|(nom, table, _)| (*nom, *table))
        .chain(AUTRES)
        .find(|(connu, _)| *connu == nom)
        .with_context(|| format!("element inconnu : {nom}"))
}

fn element(args: &Option<JsonObject>) -> Result<Element> {
    let demande = texte(args, "element", 20)?;
    ELEMENTS
        .iter()
        .find(|(nom, _, _)| *nom == demande)
        .map(|&(nom, table, colonne_preuve)| Element {
            nom,
            table,
            colonne_preuve,
        })
        .context("element doit valoir recit, participation, lieu ou occupation")
}

fn coordonnee(args: &Option<JsonObject>, cle: &str, borne: f64) -> Result<Option<f64>> {
    let Some(valeur) = args
        .as_ref()
        .and_then(|a| a.get(cle))
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    let degres = valeur
        .as_f64()
        .with_context(|| format!("paramètre {cle} : nombre requis"))?;
    ensure!(
        degres.abs() <= borne,
        "paramètre {cle} hors limites (±{borne})"
    );
    Ok(Some(degres))
}

fn champs_lieu(args: &Option<JsonObject>) -> Result<ChampsLieu> {
    let champs = ChampsLieu {
        nom: texte_optionnel(args, "nom", 300)?,
        genre: texte_optionnel(args, "type", 40)?,
        parent: entier_optionnel(args, "dans_lieu_id")?,
        adresse: texte_optionnel(args, "adresse", 300)?,
        histoire: texte_optionnel(args, "histoire", RECIT_MAX)?,
        latitude: coordonnee(args, "latitude", 90.)?,
        longitude: coordonnee(args, "longitude", 180.)?,
        notes: texte_optionnel(args, "notes", 2000)?,
    };
    ensure!(
        champs.latitude.is_some() == champs.longitude.is_some(),
        "latitude et longitude vont ensemble"
    );
    Ok(champs)
}

fn champs_recit(args: &Option<JsonObject>) -> Result<ChampsRecit> {
    Ok(ChampsRecit {
        titre: texte_optionnel(args, "titre", 300)?,
        genre: texte_optionnel(args, "type", 40)?,
        date: texte_optionnel(args, "date", 60)?,
        recit: texte_optionnel(args, "recit", RECIT_MAX)?,
        parent: entier_optionnel(args, "dans_recit_id")?,
        notes: texte_optionnel(args, "notes", 2000)?,
    })
}

fn lien(args: &Option<JsonObject>) -> Result<Lien> {
    let id = |cle| entier_optionnel(args, cle);
    let role = texte_optionnel(args, "role", 100)?;
    let (date, notes) = (
        texte_optionnel(args, "date", 60)?,
        texte_optionnel(args, "notes", 2000)?,
    );
    let lien = match (
        id("recit_id")?,
        id("lieu_id")?,
        id("personne_id")?,
        id("evenement_id")?,
    ) {
        (Some(recit), None, Some(personne), None) => Lien::RecitPersonne {
            recit,
            personne,
            role,
        },
        (Some(recit), Some(lieu), None, None) => Lien::RecitLieu { recit, lieu, role },
        (Some(recit), None, None, Some(evenement)) => Lien::RecitEvenement { recit, evenement },
        (None, Some(lieu), Some(personne), None) => {
            return Ok(Lien::LieuPersonne {
                lieu,
                personne,
                role,
                date,
                notes,
            });
        }
        (None, Some(lieu), None, Some(evenement)) => Lien::LieuEvenement { lieu, evenement },
        _ => bail!(
            "donner exactement deux identifiants : recit_id + personne_id, lieu_id ou evenement_id ; \
             ou lieu_id + personne_id ou evenement_id"
        ),
    };
    ensure!(
        date.is_none() && notes.is_none(),
        "date et notes ne servent qu'au lien lieu + personne"
    );
    Ok(lien)
}

/// Valide les paramètres, sans effet de bord.
pub fn preparer(nom: &str, args: &Option<JsonObject>) -> Result<Ecriture> {
    let outil = OUTILS
        .into_iter()
        .find(|outil| *outil == nom)
        .context("outil inconnu")?;
    let action = match outil {
        "creer_lieu" => {
            texte(args, "nom", 300)?;
            Action::Lieu {
                id: None,
                champs: champs_lieu(args)?,
            }
        }
        "modifier_lieu" => Action::Lieu {
            id: Some(entier(args, "id")?),
            champs: champs_lieu(args)?,
        },
        "creer_recit" => {
            texte(args, "titre", 300)?;
            Action::Recit {
                id: None,
                champs: champs_recit(args)?,
            }
        }
        "modifier_recit" => Action::Recit {
            id: Some(entier(args, "id")?),
            champs: champs_recit(args)?,
        },
        "relier_chronique" => Action::Relier(lien(args)?),
        "prouver_chronique" => {
            let certitude = texte(args, "certitude", 1)?;
            let (lecture, source) = (
                entier_optionnel(args, "lecture_id")?,
                entier_optionnel(args, "source_id")?,
            );
            match certitude.as_str() {
                "A" => ensure!(
                    lecture.is_some(),
                    "certitude A : lecture_id obligatoire (acte lu)"
                ),
                "B" => ensure!(
                    lecture.is_some() || source.is_some(),
                    "certitude B : lecture_id ou source_id obligatoire"
                ),
                "C" => {}
                _ => bail!("certitude doit valoir A, B ou C"),
            }
            let position = match texte_optionnel(args, "position", 20)?.as_deref() {
                None | Some("soutient") => "supports",
                Some("contredit") => "contradicts",
                Some("neutre") => "neutral",
                Some(_) => bail!("position doit valoir soutient, contredit ou neutre"),
            };
            Action::Prouver {
                element: element(args)?,
                id: entier(args, "id")?,
                affirmation: texte(args, "affirmation", 1000)?,
                certitude,
                lecture,
                source,
                position,
                notes: texte_optionnel(args, "notes", 2000)?,
            }
        }
        "illustrer_chronique" => {
            let element = element(args)?;
            ensure!(
                matches!(element.nom, "recit" | "lieu"),
                "une image se lie à un recit ou à un lieu"
            );
            Action::Illustrer {
                element,
                id: entier(args, "id")?,
                fichier: texte(args, "fichier", 500)?,
                legende: texte_optionnel(args, "legende", 500)?,
            }
        }
        _ => {
            let (nom, table) = effacable(&texte(args, "element", 20)?)?;
            Action::Supprimer {
                table,
                nom,
                id: entier(args, "id")?,
                motif: texte(args, "motif", 500)?,
            }
        }
    };
    Ok(Ecriture { outil, action })
}

impl Ecriture {
    pub fn outil(&self) -> &'static str {
        self.outil
    }

    /// Résumé lisible de la modale d'approbation.
    pub fn resume(&self) -> String {
        match &self.action {
            Action::Lieu { id: Some(id), .. } => format!("Modifier le lieu #{id}"),
            Action::Lieu { champs, .. } => {
                format!("Créer le lieu « {} »", champs.nom.as_deref().unwrap_or(""))
            }
            Action::Recit { id: Some(id), .. } => format!("Modifier le récit #{id}"),
            Action::Recit { champs, .. } => format!(
                "Créer le récit « {} »",
                champs.titre.as_deref().unwrap_or("")
            ),
            Action::Relier(lien) => match lien {
                Lien::RecitPersonne {
                    recit, personne, ..
                } => format!("Relier la personne #{personne} au récit #{recit}"),
                Lien::RecitLieu { recit, lieu, .. } => {
                    format!("Relier le lieu #{lieu} au récit #{recit}")
                }
                Lien::RecitEvenement { recit, evenement } => {
                    format!("Relier l'événement #{evenement} au récit #{recit}")
                }
                Lien::LieuPersonne { lieu, personne, .. } => {
                    format!("Relier la personne #{personne} au lieu #{lieu}")
                }
                Lien::LieuEvenement { lieu, evenement } => {
                    format!("Situer l'événement #{evenement} au lieu #{lieu}")
                }
            },
            Action::Prouver {
                element,
                id,
                affirmation,
                certitude,
                ..
            } => {
                format!(
                    "Preuve {certitude} sur {} #{id} : {}",
                    element.nom,
                    tronque(affirmation, 200)
                )
            }
            Action::Illustrer {
                element,
                id,
                fichier,
                ..
            } => {
                format!(
                    "Lier l'image {} à {} #{id}",
                    tronque(fichier, 200),
                    element.nom
                )
            }
            Action::Supprimer { nom, id, motif, .. } => {
                format!("SUPPRIMER {nom} #{id} — {}", tronque(motif, 200))
            }
        }
    }

    pub fn appliquer(&self, db: &Path, tx: &Transaction) -> Result<(Value, Option<String>)> {
        ensure!(
            tx.query_row(
                "SELECT 1 FROM sqlite_master WHERE name = 'chronicle_evidence'",
                [],
                |_| Ok(())
            )
            .optional()?
            .is_some(),
            "base sans lieux ni récits : appliquer d'abord migrate_v0140_to_v0150.py"
        );
        let resultat = match &self.action {
            Action::Lieu { id, champs } => ecrire_lieu(tx, *id, champs)?,
            Action::Recit { id, champs } => ecrire_recit(tx, *id, champs)?,
            Action::Relier(lien) => relier(tx, lien)?,
            Action::Prouver {
                element,
                id,
                affirmation,
                certitude,
                lecture,
                source,
                position,
                notes,
            } => {
                verifier_existence(tx, element.table, *id)?;
                if let Some(lecture) = lecture {
                    verifier_existence(tx, "readings", *lecture)?;
                }
                if let Some(source) = source {
                    verifier_existence(tx, "sources", *source)?;
                }
                tx.execute(
                    &format!(
                        "INSERT INTO chronicle_evidence
                            (claim, {}, certainty, reading_id, source_id, stance, notes, created_by)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        element.colonne_preuve
                    ),
                    params![
                        affirmation,
                        id,
                        certitude,
                        lecture,
                        source,
                        position,
                        notes,
                        LECTEUR_MCP
                    ],
                )?;
                json!({ "preuve_id": tx.last_insert_rowid(), "element": element.nom, "id": id })
            }
            Action::Illustrer {
                element,
                id,
                fichier,
                legende,
            } => illustrer(db, tx, element, *id, fichier, legende.as_deref())?,
            Action::Supprimer { table, nom, id, .. } => {
                verifier_existence(tx, table, *id)?;
                supprimer(tx, nom, table, *id)?;
                json!({ "supprime": nom, "id": id })
            }
        };
        Ok((resultat, Some(self.resume())))
    }
}

/// Vérifie un code dans une liste fermée, et rend les codes admis s'il manque.
fn verifier_code(tx: &Transaction, table: &str, code: &str) -> Result<()> {
    let codes: Vec<String> = tx
        .prepare(&format!("SELECT code FROM {table} ORDER BY code"))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ensure!(
        codes.iter().any(|connu| connu == code),
        "« {code} » inconnu ; choix : {}",
        codes.join(", ")
    );
    Ok(())
}

/// Refuse un parent qui est l'élément lui-même ou l'un de ses descendants.
fn verifier_parent(
    tx: &Transaction,
    table: &str,
    colonne: &str,
    id: Option<i64>,
    parent: Option<i64>,
) -> Result<()> {
    let Some(parent) = parent else { return Ok(()) };
    verifier_existence(tx, table, parent)?;
    let Some(id) = id else { return Ok(()) };
    let boucle: bool = tx.query_row(
        &format!(
            "WITH RECURSIVE haut(id) AS (SELECT ?1 UNION SELECT t.{colonne} FROM {table} t JOIN haut ON t.id = haut.id
                WHERE t.{colonne} IS NOT NULL)
             SELECT EXISTS (SELECT 1 FROM haut WHERE id = ?2)"
        ),
        [parent, id],
        |r| r.get(0),
    )?;
    ensure!(
        !boucle,
        "boucle refusée : #{parent} est déjà à l'intérieur de #{id}"
    );
    Ok(())
}

/// Met à jour les seules colonnes fournies ; rend `false` si aucune ne l'est.
fn mettre_a_jour(
    tx: &Transaction,
    table: &str,
    cle: &str,
    id: i64,
    champs: Vec<(&str, Sql)>,
) -> Result<bool> {
    let champs: Vec<_> = champs
        .into_iter()
        .filter(|(_, valeur)| *valeur != Sql::Null)
        .collect();
    for (colonne, valeur) in &champs {
        tx.execute(
            &format!("UPDATE {table} SET {colonne} = ?2 WHERE {cle} = ?1"),
            params![id, valeur],
        )?;
    }
    Ok(!champs.is_empty())
}

fn ecrire_lieu(tx: &Transaction, id: Option<i64>, champs: &ChampsLieu) -> Result<Value> {
    if let Some(genre) = &champs.genre {
        verifier_code(tx, "place_kinds", genre)?;
    }
    verifier_parent(tx, "places", "parent_place_id", id, champs.parent)?;
    let lieu = match id {
        Some(id) => {
            verifier_existence(tx, "places", id)?;
            id
        }
        None => {
            tx.execute("INSERT INTO places (name) VALUES (?1)", [&champs.nom])?;
            tx.last_insert_rowid()
        }
    };
    tx.execute(
        "INSERT OR IGNORE INTO place_details (place_id) VALUES (?1)",
        [lieu],
    )?;
    let communs = mettre_a_jour(
        tx,
        "places",
        "id",
        lieu,
        vec![
            ("name", champs.nom.clone().into()),
            ("parent_place_id", champs.parent.into()),
            ("latitude", champs.latitude.into()),
            ("longitude", champs.longitude.into()),
            ("notes", champs.notes.clone().into()),
        ],
    )?;
    let details = mettre_a_jour(
        tx,
        "place_details",
        "place_id",
        lieu,
        vec![
            ("kind", champs.genre.clone().into()),
            ("address", champs.adresse.clone().into()),
            ("history", champs.histoire.clone().into()),
        ],
    )?;
    ensure!(
        communs || details,
        "modifier_lieu : au moins un champ à changer"
    );
    Ok(json!({ "lieu_id": lieu }))
}

fn ecrire_recit(tx: &Transaction, id: Option<i64>, champs: &ChampsRecit) -> Result<Value> {
    if let Some(genre) = &champs.genre {
        verifier_code(tx, "story_kinds", genre)?;
    }
    verifier_parent(tx, "stories", "parent_story_id", id, champs.parent)?;
    let recit = match id {
        Some(id) => {
            verifier_existence(tx, "stories", id)?;
            id
        }
        None => {
            tx.execute(
                "INSERT INTO stories (title, created_by) VALUES (?1, ?2)",
                params![champs.titre, LECTEUR_MCP],
            )?;
            tx.last_insert_rowid()
        }
    };
    let change = mettre_a_jour(
        tx,
        "stories",
        "id",
        recit,
        vec![
            ("title", champs.titre.clone().into()),
            ("kind", champs.genre.clone().into()),
            ("date", champs.date.clone().into()),
            ("narrative", champs.recit.clone().into()),
            ("parent_story_id", champs.parent.into()),
            ("notes", champs.notes.clone().into()),
        ],
    )?;
    ensure!(change, "modifier_recit : au moins un champ à changer");
    tx.execute(
        "UPDATE stories SET updated_at = datetime('now') WHERE id = ?1",
        [recit],
    )?;
    Ok(json!({ "recit_id": recit }))
}

fn relier(tx: &Transaction, lien: &Lien) -> Result<Value> {
    let existe = |table, id| verifier_existence(tx, table, id);
    match lien {
        Lien::RecitPersonne {
            recit,
            personne,
            role,
        } => {
            existe("stories", *recit)?;
            existe("persons", *personne)?;
            tx.execute(
                "INSERT INTO story_people (story_id, person_id, role) VALUES (?1, ?2, ?3)",
                params![recit, personne, role.as_deref().unwrap_or("participant")],
            )
            .context("cette personne a déjà ce rôle dans le récit")?;
            Ok(json!({ "participation_id": tx.last_insert_rowid() }))
        }
        Lien::RecitLieu { recit, lieu, role } => {
            existe("stories", *recit)?;
            existe("places", *lieu)?;
            tx.execute(
                "INSERT INTO story_places (story_id, place_id, role, position)
                 SELECT ?1, ?2, ?3, COUNT(*) FROM story_places WHERE story_id = ?1",
                params![recit, lieu, role.as_deref().unwrap_or("principal")],
            )
            .context("ce lieu a déjà ce rôle dans le récit")?;
            Ok(json!({ "etape_id": tx.last_insert_rowid() }))
        }
        Lien::RecitEvenement { recit, evenement } => {
            existe("stories", *recit)?;
            existe("events", *evenement)?;
            tx.execute(
                "INSERT INTO story_events (story_id, event_id) VALUES (?1, ?2)",
                [recit, evenement],
            )
            .context("cet événement est déjà dans le récit")?;
            Ok(json!({ "recit_id": recit, "evenement_id": evenement }))
        }
        Lien::LieuPersonne {
            lieu,
            personne,
            role,
            date,
            notes,
        } => {
            existe("places", *lieu)?;
            existe("persons", *personne)?;
            let role = role.as_deref().unwrap_or("habitant");
            verifier_code(tx, "place_roles", role)?;
            tx.execute(
                "INSERT INTO person_places (person_id, place_id, role, date, notes) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![personne, lieu, role, date, notes],
            )?;
            Ok(json!({ "occupation_id": tx.last_insert_rowid() }))
        }
        Lien::LieuEvenement { lieu, evenement } => {
            existe("places", *lieu)?;
            existe("events", *evenement)?;
            tx.execute(
                "UPDATE events SET place_id = ?1 WHERE id = ?2",
                [lieu, evenement],
            )?;
            Ok(json!({ "lieu_id": lieu, "evenement_id": evenement }))
        }
    }
}

fn illustrer(
    db: &Path,
    tx: &Transaction,
    element: &Element,
    id: i64,
    fichier: &str,
    legende: Option<&str>,
) -> Result<Value> {
    verifier_existence(tx, element.table, id)?;
    let relatif = crate::mcp::edition::image_de_la_base(db, fichier)?;
    let connu: Option<i64> = tx
        .query_row(
            "SELECT id FROM media WHERE filename = ?1 ORDER BY id LIMIT 1",
            [&relatif],
            |r| r.get(0),
        )
        .optional()?;
    let media = match connu {
        Some(media) => media,
        None => {
            tx.execute("INSERT INTO media (filename) VALUES (?1)", [&relatif])?;
            tx.last_insert_rowid()
        }
    };
    let (table, colonne) = if element.nom == "lieu" {
        ("media_places", "place_id")
    } else {
        ("media_stories", "story_id")
    };
    tx.execute(
        &format!(
            "INSERT INTO {table} (media_id, {colonne}, caption, position)
             SELECT ?1, ?2, ?3, COUNT(*) FROM {table} WHERE {colonne} = ?2"
        ),
        params![media, id, legende],
    )
    .context("cette image est déjà liée")?;
    Ok(json!({ "media_id": media, "fichier": relatif, "element": element.nom, "id": id }))
}

/// Retire un élément. Un lieu encore cité n'est pas effacé : ses occupants,
/// récits et événements seraient perdus ou déplacés sans que rien ne le dise.
fn supprimer(tx: &Transaction, nom: &str, table: &str, id: i64) -> Result<()> {
    let citations: &[(&str, &str)] = match nom {
        "lieu" => &[
            ("person_places", "place_id"),
            ("story_places", "place_id"),
            ("events", "place_id"),
            ("places", "parent_place_id"),
            ("union_details", "place_id"),
        ],
        "recit" => &[("stories", "parent_story_id")],
        _ => &[],
    };
    for (autre, colonne) in citations {
        let liens: i64 = tx.query_row(
            &format!("SELECT COUNT(*) FROM {autre} WHERE {colonne} = ?1"),
            [id],
            |r| r.get(0),
        )?;
        ensure!(
            liens == 0,
            "{nom} #{id} encore cité ({liens} dans {autre}) : retirer d'abord ces liens"
        );
    }
    if nom == "lieu" {
        tx.execute("DELETE FROM media_places WHERE place_id = ?1", [id])?;
    }
    tx.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Lecture
// ---------------------------------------------------------------------------

fn preuves(liste: &[Evidence]) -> Value {
    liste
        .iter()
        .map(|p| {
            json!({ "affirmation": p.claim, "certitude": p.certainty, "source_id": p.source_id,
                    "source": p.source_label, "reference": p.source_reference, "notes": p.notes })
        })
        .collect()
}

fn evenements(tree: &Tree, liste: &[(PersonId, i64)]) -> Value {
    liste
        .iter()
        .filter_map(|&(personne, id)| {
            let evenement = tree.events(personne).iter().find(|e| e.id == id)?;
            Some(json!({ "evenement_id": id, "personne_id": personne, "personne": tree.person(personne)?.full_name,
                         "type": evenement.kind, "date": evenement.date }))
        })
        .collect()
}

fn images(chronique: &Chronicle, sujet: Subject) -> Value {
    chronique
        .images(sujet)
        .iter()
        .map(|i| json!({ "fichier": i.file, "legende": i.caption }))
        .collect()
}

/// Sommaire sans paramètre ; sinon un lieu, un récit ou la part d'une personne.
pub fn get_chronique(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let tree = Tree::from_connection(&tools::connect(db)?)?;
    let chronique = tree.chronicle();
    ensure!(
        chronique.available,
        "base sans lieux ni récits (schéma antérieur à v0.15.0)"
    );
    let nom = |id: PersonId| tree.person(id).map(|p| p.full_name.clone());
    let demandes = (
        entier_optionnel(args, "lieu_id")?,
        entier_optionnel(args, "recit_id")?,
        entier_optionnel(args, "personne_id")?,
    );
    match demandes {
        (None, None, None) => Ok(json!({
            "lieux": chronique.places().iter()
                .map(|l| json!({ "lieu_id": l.id, "nom": chronique.full_name(l.id), "type": l.kind }))
                .collect::<Value>(),
            "recits": chronique.stories().iter()
                .map(|r| json!({ "recit_id": r.id, "titre": r.title, "type": r.kind, "date": r.date }))
                .collect::<Value>(),
        })),
        (Some(id), None, None) => {
            let lieu = chronique
                .place(id)
                .with_context(|| format!("lieu introuvable : #{id}"))?;
            Ok(json!({
                "lieu_id": id, "nom": chronique.full_name(id), "type": lieu.kind, "adresse": lieu.address,
                "histoire": lieu.history, "notes": lieu.notes, "images": images(chronique, Subject::Place(id)),
                "preuves": preuves(chronique.proofs(Subject::Place(id))),
                "occupants": chronique.stays_at(id).iter().map(|s| json!({
                    "occupation_id": s.id, "personne_id": s.person_id, "personne": nom(s.person_id),
                    "role": s.role, "date": s.date, "notes": s.notes,
                    "preuves": preuves(chronique.proofs(Subject::Stay(s.id))),
                })).collect::<Value>(),
                "recits": chronique.stories_at(id).iter()
                    .map(|r| json!({ "recit_id": r.id, "titre": r.title, "date": r.date })).collect::<Value>(),
                "evenements": evenements(&tree, chronique.events_at(id)),
                "lieux_contenus": chronique.inner_places(id)
                    .map(|l| json!({ "lieu_id": l.id, "nom": l.name })).collect::<Value>(),
            }))
        }
        (None, Some(id), None) => {
            let recit = chronique
                .story(id)
                .with_context(|| format!("récit introuvable : #{id}"))?;
            Ok(json!({
                "recit_id": id, "titre": recit.title, "type": recit.kind, "date": recit.date,
                "recit": recit.narrative, "images": images(chronique, Subject::Story(id)),
                "preuves": preuves(chronique.proofs(Subject::Story(id))),
                "participants": chronique.people_of(id).map(|p| json!({
                    "participation_id": p.id, "personne_id": p.person_id, "personne": nom(p.person_id),
                    "role": p.role, "preuves": preuves(chronique.proofs(Subject::Participation(p.id))),
                })).collect::<Value>(),
                "lieux": chronique.steps_of(id).map(|e| json!({
                    "lieu_id": e.place_id, "nom": chronique.full_name(e.place_id), "role": e.role,
                })).collect::<Value>(),
                "evenements": evenements(&tree, chronique.events_told(id)),
                "chapitres": chronique.chapters(id).iter()
                    .map(|r| json!({ "recit_id": r.id, "titre": r.title })).collect::<Value>(),
            }))
        }
        (None, None, Some(id)) => {
            let personne = nom(id).with_context(|| format!("personne introuvable : #{id}"))?;
            Ok(json!({
                "personne_id": id, "personne": personne,
                "recits": chronique.stories_of(id).map(|(part, r)| json!({
                    "recit_id": r.id, "titre": r.title, "date": r.date, "role": part.role,
                })).collect::<Value>(),
                "lieux": chronique.stays_of(id).map(|(stay, l)| json!({
                    "lieu_id": l.id, "nom": chronique.full_name(l.id), "role": stay.role, "date": stay.date,
                })).collect::<Value>(),
            }))
        }
        _ => bail!("donner un seul de lieu_id, recit_id ou personne_id"),
    }
}

// ---------------------------------------------------------------------------
// Déclarations
// ---------------------------------------------------------------------------

pub fn definitions() -> Vec<Tool> {
    let entier = || json!({ "type": "integer" });
    let texte = |max: usize| json!({ "type": "string", "maxLength": max });
    let element =
        || json!({ "type": "string", "enum": ["recit", "participation", "lieu", "occupation"] });
    let lieu = || {
        json!({
            "nom": texte(300), "type": texte(40), "dans_lieu_id": entier(), "adresse": texte(300),
            "histoire": texte(RECIT_MAX), "latitude": { "type": "number" }, "longitude": { "type": "number" },
            "notes": texte(2000),
        })
    };
    let recit = || {
        json!({
            "titre": texte(300), "type": texte(40), "date": texte(60), "recit": texte(RECIT_MAX),
            "dans_recit_id": entier(), "notes": texte(2000),
        })
    };
    let avec_id = |mut champs: Value| {
        champs["id"] = entier();
        champs
    };
    vec![
        Tool::new(
            "get_chronique",
            "Lieux et récits : sommaire sans paramètre, sinon un lieu (lieu_id), un récit (recit_id) ou la part d'une personne (personne_id), avec occupants, participants, images et preuves. Lecture seule.",
            schema(
                json!({ "lieu_id": entier(), "recit_id": entier(), "personne_id": entier() }),
                &[],
            ),
        ),
        Tool::new(
            "creer_lieu",
            "ÉCRITURE — crée un lieu (maison, chateau, moulin, hameau, commune…), éventuellement dans un autre (dans_lieu_id). Un type inconnu est refusé avec la liste des choix.",
            schema(lieu(), &["nom"]),
        ),
        Tool::new(
            "modifier_lieu",
            "ÉCRITURE — modifie un lieu (champs absents inchangés). Réversible par annuler_ecriture.",
            schema(avec_id(lieu()), &["id"]),
        ),
        Tool::new(
            "creer_recit",
            "ÉCRITURE — crée un récit ou un fait partagé (bataille, pelerinage, construction, tradition…), éventuellement chapitre d'un autre (dans_recit_id). Relier ensuite personnes, lieux et événements par relier_chronique, puis prouver.",
            schema(recit(), &["titre"]),
        ),
        Tool::new(
            "modifier_recit",
            "ÉCRITURE — modifie un récit (champs absents inchangés). Réversible par annuler_ecriture.",
            schema(avec_id(recit()), &["id"]),
        ),
        Tool::new(
            "relier_chronique",
            "ÉCRITURE — relie exactement deux éléments : recit_id + personne_id (role libre), recit_id + lieu_id (principal, départ, étape, arrivée), recit_id + evenement_id, lieu_id + personne_id (role : habitant, proprietaire, seigneur… ; date, notes) ou lieu_id + evenement_id.",
            schema(
                json!({
                    "recit_id": entier(), "lieu_id": entier(), "personne_id": entier(), "evenement_id": entier(),
                    "role": texte(100), "date": texte(60), "notes": texte(2000),
                }),
                &[],
            ),
        ),
        Tool::new(
            "prouver_chronique",
            "ÉCRITURE — ajoute une preuve à un recit, une participation, un lieu ou une occupation. A exige lecture_id (acte lu) ; B, lecture_id ou source_id ; C = déduction ou tradition.",
            schema(
                json!({
                    "element": element(), "id": entier(), "affirmation": texte(1000),
                    "certitude": { "type": "string", "enum": ["A", "B", "C"] },
                    "lecture_id": entier(), "source_id": entier(),
                    "position": { "type": "string", "enum": ["soutient", "contredit", "neutre"] },
                    "notes": texte(2000),
                }),
                &["element", "id", "affirmation", "certitude"],
            ),
        ),
        Tool::new(
            "illustrer_chronique",
            "ÉCRITURE — lie une image du dossier de la base à un lieu ou à un récit, avec une légende.",
            schema(
                json!({
                    "element": { "type": "string", "enum": ["recit", "lieu"] }, "id": entier(),
                    "fichier": texte(500), "legende": texte(500),
                }),
                &["element", "id", "fichier"],
            ),
        ),
        Tool::new(
            "supprimer_chronique",
            "ÉCRITURE DESTRUCTIVE — supprime un recit, une participation, une etape, un lieu, une occupation ou une preuve, avec un motif. Un lieu encore cité est refusé. Réversible par annuler_ecriture.",
            schema(
                json!({
                    "element": { "type": "string", "enum": ["recit", "participation", "etape", "lieu", "occupation", "preuve"] },
                    "id": entier(), "motif": texte(500),
                }),
                &["element", "id", "motif"],
            ),
        ),
    ]
}

#[cfg(test)]
#[path = "chronique_tests.rs"]
mod tests;
