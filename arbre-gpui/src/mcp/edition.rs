//! Outils MCP d'édition du graphe : détacher / rattacher une branche, créer
//! des personnes, des relations et des événements. Mêmes garde-fous que les
//! autres écritures (droit d'agent, verrou, sauvegarde, transaction,
//! `research_log`) via `ecriture::executer_en_transaction`.
//!
//! Détacher une branche = retirer **un lien de filiation** : les personnes
//! restent en base, seule la relation disparaît. Rien n'est perdu : la
//! relation et ce qui en dépend (`archive_relation`) sont archivés dans une
//! affirmation `DÉTACHÉ : …`, et `rattacher_branche` les rétablit.
//!
//! Aucune édition par un agent ne peut lever la protection d'une personne
//! récente ou privée : elle deviendrait envoyable à Filae.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use rmcp::model::JsonObject;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::filae::is_protected;
use crate::mcp::ecriture::{LECTEUR_MCP, executer_en_transaction, verifier_existence};
use crate::mcp::fusion;
use crate::mcp::graphe::Graphe;
use crate::mcp::preparation::{entier, entier_optionnel, texte, texte_optionnel, tronque};
use crate::mcp::{annulation, archive_relation, chronique};
use crate::model::{PersonId, Tree};

pub const OUTILS_EDITION: [&str; 16] = [
    "detacher_branche",
    "rattacher_branche",
    "valider_affirmation",
    "contrer_affirmation",
    "rattacher_image",
    "modifier_source",
    "remplacer_lecture",
    "ajouter_relation",
    "creer_personne",
    "modifier_personne",
    "ajouter_evenement",
    "modifier_evenement",
    "supprimer_evenement",
    "supprimer_personne",
    "fusionner_personnes",
    "annuler_ecriture",
];

const PREFIXE_DETACHE: &str = "DÉTACHÉ :";

pub enum Edition {
    Detacher {
        cible: Cible,
        motif: String,
    },
    Rattacher {
        affirmation_id: i64,
    },
    Valider {
        affirmation_ids: Vec<i64>,
        essai: bool,
    },
    Contrer {
        affirmation_id: i64,
        statut: String,
        motif: String,
        lecture_id: Option<i64>,
    },
    RattacherImage {
        source_id: i64,
        fichier: String,
    },
    ModifierSource {
        id: i64,
        label: Option<String>,
        reference: Option<String>,
        url: Option<String>,
    },
    RemplacerLecture {
        lecture_id: i64,
        remplace_id: i64,
    },
    Relation {
        genre: String,
        a: i64,
        b: i64,
    },
    Personne {
        prenoms: String,
        nom: String,
        sexe: Option<String>,
        notes: Option<String>,
    },
    Modifier {
        id: i64,
        prenoms: Option<String>,
        nom: Option<String>,
        sexe: Option<String>,
        notes: Option<String>,
    },
    Evenement {
        personne_id: i64,
        genre: String,
        date: Option<String>,
        lieu: Option<String>,
        details: Option<String>,
    },
    ModifierEvenement {
        id: i64,
        genre: Option<String>,
        date: Option<String>,
        lieu: Option<String>,
        details: Option<String>,
    },
    SupprimerEvenement {
        id: i64,
        motif: String,
    },
    SupprimerPersonne {
        id: i64,
        motif: String,
    },
    Fusion {
        garde: i64,
        absorbe: i64,
        motif: String,
    },
    Annuler {
        annulation_id: i64,
    },
    Chronique(chronique::Ecriture),
}

pub enum Cible {
    Relation(i64),
    Paire { parent: i64, enfant: i64 },
}

fn sexe(args: &Option<JsonObject>) -> Result<Option<String>> {
    let valeur = texte_optionnel(args, "sexe", 1)?;
    if let Some(s) = &valeur
        && !matches!(s.as_str(), "M" | "F" | "U")
    {
        bail!("sexe doit valoir M, F ou U");
    }
    Ok(valeur)
}

/// Valide les paramètres (aucun effet de bord, avant l'approbation UI).
pub fn preparer(nom: &str, args: &Option<JsonObject>) -> Result<Edition> {
    match nom {
        "detacher_branche" => {
            let cible = match entier_optionnel(args, "relation_id")? {
                Some(id) => Cible::Relation(id),
                None => Cible::Paire {
                    parent: entier(args, "parent_id")?,
                    enfant: entier(args, "enfant_id")?,
                },
            };
            Ok(Edition::Detacher {
                cible,
                motif: texte(args, "motif", 500)?,
            })
        }
        "rattacher_branche" => Ok(Edition::Rattacher {
            affirmation_id: entier(args, "affirmation_id")?,
        }),
        "valider_affirmation" => {
            if args
                .as_ref()
                .and_then(|a| a.get("affirmation_ids"))
                .is_some_and(|v| !v.is_array())
            {
                bail!("valider_affirmation : affirmation_ids doit être un tableau d'entiers");
            }
            let unique = entier_optionnel(args, "affirmation_id")?;
            let multiple = args
                .as_ref()
                .and_then(|a| a.get("affirmation_ids"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|v| v.as_i64().context("affirmation_ids : entiers requis"))
                        .collect::<Result<Vec<i64>>>()
                })
                .transpose()?;
            let ids = match (unique, multiple) {
                (Some(id), None) => vec![id],
                (None, Some(ids)) if !ids.is_empty() && ids.len() <= 100 => ids,
                (None, Some(_)) => {
                    bail!("valider_affirmation : affirmation_ids vide ou plus de 100 ids")
                }
                _ => bail!(
                    "valider_affirmation : exactement un de affirmation_id ou affirmation_ids"
                ),
            };
            let essai = args
                .as_ref()
                .and_then(|a| a.get("essai"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            Ok(Edition::Valider {
                affirmation_ids: ids,
                essai,
            })
        }
        "contrer_affirmation" => {
            let statut = texte(args, "statut", 20)?;
            if !matches!(statut.as_str(), "disputed" | "rejected") {
                bail!("contrer_affirmation : statut doit valoir disputed ou rejected");
            }
            Ok(Edition::Contrer {
                affirmation_id: entier(args, "affirmation_id")?,
                statut,
                motif: texte(args, "motif", 500)?,
                lecture_id: entier_optionnel(args, "lecture_id")?,
            })
        }
        "rattacher_image" => Ok(Edition::RattacherImage {
            source_id: entier(args, "source_id")?,
            fichier: texte(args, "fichier", 500)?,
        }),
        "modifier_source" => {
            let edition = Edition::ModifierSource {
                id: entier(args, "source_id")?,
                label: texte_optionnel(args, "label", 500)?,
                reference: texte_optionnel(args, "reference", 2000)?,
                url: texte_optionnel(args, "url", 500)?,
            };
            if let Edition::ModifierSource {
                label: None,
                reference: None,
                url: None,
                ..
            } = edition
            {
                bail!("modifier_source : au moins un champ à changer (label, reference, url)");
            }
            Ok(edition)
        }
        "remplacer_lecture" => Ok(Edition::RemplacerLecture {
            lecture_id: entier(args, "lecture_id")?,
            remplace_id: entier(args, "remplace_id")?,
        }),
        "ajouter_relation" => {
            let genre = match texte(args, "type", 20)?.as_str() {
                "parent" => "parent",
                "époux" | "epoux" => "époux",
                _ => bail!("type doit valoir parent ou époux"),
            };
            let (a, b) = (entier(args, "personne_a")?, entier(args, "personne_b")?);
            if a == b {
                bail!("une personne ne peut pas être reliée à elle-même");
            }
            Ok(Edition::Relation {
                genre: genre.into(),
                a,
                b,
            })
        }
        "creer_personne" => Ok(Edition::Personne {
            prenoms: texte(args, "prenoms", 200)?,
            nom: texte(args, "nom", 200)?,
            sexe: sexe(args)?,
            notes: texte_optionnel(args, "notes", 2000)?,
        }),
        "modifier_personne" => {
            let edition = Edition::Modifier {
                id: entier(args, "id")?,
                prenoms: texte_optionnel(args, "prenoms", 200)?,
                nom: texte_optionnel(args, "nom", 200)?,
                sexe: sexe(args)?,
                notes: texte_optionnel(args, "notes", 2000)?,
            };
            if let Edition::Modifier {
                prenoms: None,
                nom: None,
                sexe: None,
                notes: None,
                ..
            } = edition
            {
                bail!(
                    "modifier_personne : au moins un champ à changer (prenoms, nom, sexe, notes)"
                );
            }
            Ok(edition)
        }
        "ajouter_evenement" => Ok(Edition::Evenement {
            personne_id: entier(args, "personne_id")?,
            genre: texte(args, "type", 40)?,
            date: texte_optionnel(args, "date", 40)?,
            lieu: texte_optionnel(args, "lieu", 300)?,
            details: texte_optionnel(args, "details", 1000)?,
        }),
        "modifier_evenement" => {
            let edition = Edition::ModifierEvenement {
                id: entier(args, "id")?,
                genre: texte_optionnel(args, "type", 40)?,
                date: texte_optionnel(args, "date", 40)?,
                lieu: texte_optionnel(args, "lieu", 300)?,
                details: texte_optionnel(args, "details", 1000)?,
            };
            if let Edition::ModifierEvenement {
                genre: None,
                date: None,
                lieu: None,
                details: None,
                ..
            } = edition
            {
                bail!(
                    "modifier_evenement : au moins un champ à changer (type, date, lieu, details)"
                );
            }
            Ok(edition)
        }
        "supprimer_evenement" => Ok(Edition::SupprimerEvenement {
            id: entier(args, "id")?,
            motif: texte(args, "motif", 500)?,
        }),
        "supprimer_personne" => Ok(Edition::SupprimerPersonne {
            id: entier(args, "id")?,
            motif: texte(args, "motif", 500)?,
        }),
        "fusionner_personnes" => Ok(Edition::Fusion {
            garde: entier(args, "garde_id")?,
            absorbe: entier(args, "absorbe_id")?,
            motif: texte(args, "motif", 500)?,
        }),
        "annuler_ecriture" => Ok(Edition::Annuler {
            annulation_id: entier(args, "annulation_id")?,
        }),
        outil if chronique::OUTILS.contains(&outil) => {
            Ok(Edition::Chronique(chronique::preparer(outil, args)?))
        }
        autre => bail!("outil d'édition inconnu : {autre}"),
    }
}

impl Edition {
    pub fn outil(&self) -> &'static str {
        match self {
            Edition::Detacher { .. } => "detacher_branche",
            Edition::Rattacher { .. } => "rattacher_branche",
            Edition::Valider { .. } => "valider_affirmation",
            Edition::Contrer { .. } => "contrer_affirmation",
            Edition::RattacherImage { .. } => "rattacher_image",
            Edition::ModifierSource { .. } => "modifier_source",
            Edition::RemplacerLecture { .. } => "remplacer_lecture",
            Edition::Relation { .. } => "ajouter_relation",
            Edition::Personne { .. } => "creer_personne",
            Edition::Modifier { .. } => "modifier_personne",
            Edition::Evenement { .. } => "ajouter_evenement",
            Edition::ModifierEvenement { .. } => "modifier_evenement",
            Edition::SupprimerEvenement { .. } => "supprimer_evenement",
            Edition::SupprimerPersonne { .. } => "supprimer_personne",
            Edition::Fusion { .. } => "fusionner_personnes",
            Edition::Annuler { .. } => "annuler_ecriture",
            Edition::Chronique(ecriture) => ecriture.outil(),
        }
    }

    /// Éditions qui effacent ou remplacent des données ; les autres ajoutent,
    /// ou ont leur propre retour en arrière (`rattacher_branche`).
    fn est_annulable(&self) -> bool {
        matches!(
            self,
            Edition::Modifier { .. }
                | Edition::ModifierEvenement { .. }
                | Edition::SupprimerEvenement { .. }
                | Edition::SupprimerPersonne { .. }
                | Edition::Fusion { .. }
                | Edition::Valider { .. }
                | Edition::Contrer { .. }
                | Edition::RattacherImage { .. }
                | Edition::ModifierSource { .. }
                | Edition::RemplacerLecture { .. }
                | Edition::Chronique(_)
        )
    }

    /// Éditions qui changent les dates ou les notes lues par `is_protected`.
    fn touche_la_vie_privee(&self) -> bool {
        matches!(
            self,
            Edition::Modifier { .. }
                | Edition::Evenement { .. }
                | Edition::ModifierEvenement { .. }
                | Edition::SupprimerEvenement { .. }
                | Edition::Fusion { .. }
                | Edition::Annuler { .. }
        )
    }

    /// Résumé lisible affiché dans la modale d'approbation.
    pub fn resume(&self) -> String {
        match self {
            Edition::Detacher {
                cible: Cible::Relation(id),
                motif,
            } => {
                format!(
                    "Détacher la filiation (relation #{id}) — {}",
                    tronque(motif, 200)
                )
            }
            Edition::Detacher {
                cible: Cible::Paire { parent, enfant },
                motif,
            } => {
                format!(
                    "Détacher la filiation parent #{parent} → enfant #{enfant} — {}",
                    tronque(motif, 200)
                )
            }
            Edition::Rattacher { affirmation_id } => {
                format!("Rattacher la branche archivée (affirmation #{affirmation_id})")
            }
            Edition::Valider {
                affirmation_ids,
                essai,
            } => format!(
                "{}Valider {} affirmation(s) : {} (proposed → supported, certitude inchangée)",
                if *essai { "ESSAI À BLANC — " } else { "" },
                affirmation_ids.len(),
                tronque(
                    &affirmation_ids
                        .iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    200
                )
            ),
            Edition::Contrer {
                affirmation_id,
                statut,
                motif,
                lecture_id,
            } => format!(
                "Contredire l'affirmation #{affirmation_id} (« {statut} »){} — {}",
                lecture_id
                    .map(|l| format!(" avec la lecture #{l}"))
                    .unwrap_or_default(),
                tronque(motif, 200)
            ),
            Edition::RattacherImage { source_id, fichier } => {
                format!(
                    "Lier l'image {} à la source #{source_id}",
                    tronque(fichier, 200)
                )
            }
            Edition::ModifierSource { id, .. } => format!("Modifier la source #{id}"),
            Edition::RemplacerLecture {
                lecture_id,
                remplace_id,
            } => {
                format!("Lecture #{lecture_id} remplace la lecture #{remplace_id}")
            }
            Edition::Relation { genre, a, b } => {
                format!("Ajouter une relation « {genre} » : #{a} → #{b}")
            }
            Edition::Personne { prenoms, nom, .. } => {
                format!("Créer la personne « {prenoms} {nom} »")
            }
            Edition::Modifier { id, .. } => format!("Modifier la personne #{id}"),
            Edition::ModifierEvenement { id, .. } => format!("Modifier l'événement #{id}"),
            Edition::SupprimerEvenement { id, motif } => {
                format!("SUPPRIMER l'événement #{id} — {}", tronque(motif, 200))
            }
            Edition::SupprimerPersonne { id, motif } => {
                format!(
                    "SUPPRIMER la personne #{id} et ses événements — {}",
                    tronque(motif, 200)
                )
            }
            Edition::Fusion {
                garde,
                absorbe,
                motif,
            } => {
                format!(
                    "FUSIONNER #{absorbe} dans #{garde} — {}",
                    tronque(motif, 200)
                )
            }
            Edition::Annuler { annulation_id } => format!("Annuler l'écriture #{annulation_id}"),
            Edition::Chronique(ecriture) => ecriture.resume(),
            Edition::Evenement {
                personne_id,
                genre,
                date,
                ..
            } => {
                format!(
                    "Ajouter l'événement « {genre} » ({}) à la personne #{personne_id}",
                    date.as_deref().unwrap_or("sans date")
                )
            }
        }
    }
}

/// Exécute l'édition approuvée (verrou, sauvegarde, transaction, journal).
/// L'essai à blanc d'une validation par lot sort de ce chemin : lecture seule,
/// aucun verrou, aucune sauvegarde, aucune écriture.
pub fn executer(db: &Path, edition: &Edition) -> Result<Value> {
    if let Edition::Valider {
        affirmation_ids,
        essai: true,
    } = edition
    {
        return executer_essai(db, affirmation_ids);
    }
    executer_en_transaction(db, edition.outil(), |tx| {
        if !edition.est_annulable() {
            return appliquer_en_protegeant(db, tx, edition);
        }
        annulation::suivre(tx)?;
        let (mut resultat, journal) = appliquer_en_protegeant(db, tx, edition)?;
        let id = annulation::enregistrer(tx, edition.outil())?;
        resultat["pour_annuler"] = json!({ "outil": "annuler_ecriture", "annulation_id": id });
        Ok((
            resultat,
            journal.map(|resume| format!("{resume} — annulable (#{id})")),
        ))
    })
}

fn appliquer_en_protegeant(
    db: &Path,
    tx: &Transaction,
    edition: &Edition,
) -> Result<(Value, Option<String>)> {
    if !edition.touche_la_vie_privee() {
        return appliquer(db, tx, edition);
    }
    let avant = protegees(tx)?;
    let resultat = appliquer(db, tx, edition)?;
    verifier_protection(&avant, &protegees(tx)?, edition)?;
    Ok(resultat)
}

fn protegees(tx: &Transaction) -> Result<BTreeSet<PersonId>> {
    let tree = Tree::from_connection(tx).context("contrôle de la vie privée")?;
    Ok(tree
        .people()
        .map(|p| p.id)
        .filter(|&id| is_protected(&tree, id))
        .collect())
}

/// Refuse l'édition (donc annule la transaction) si une personne protégée ne
/// l'est plus. `annuler_ecriture` n'y échappe pas : d'autres éditions ont pu
/// avoir lieu entre-temps. Lors d'une fusion, la protection doit passer à la fiche gardée.
fn verifier_protection(
    avant: &BTreeSet<PersonId>,
    apres: &BTreeSet<PersonId>,
    edition: &Edition,
) -> Result<()> {
    for &personne in avant {
        let porteur = match edition {
            Edition::Fusion { garde, absorbe, .. } if *absorbe == personne => *garde,
            _ => personne,
        };
        if !apres.contains(&porteur) {
            bail!(
                "refusé : la personne #{personne} est protégée (récente ou privée) et ne le serait plus ; \
                 cette modification se fait à la main dans l'application"
            );
        }
    }
    Ok(())
}

fn appliquer(db: &Path, tx: &Transaction, edition: &Edition) -> Result<(Value, Option<String>)> {
    match edition {
        Edition::Detacher { cible, motif } => detacher(tx, cible, motif),
        Edition::Rattacher { affirmation_id } => rattacher(tx, *affirmation_id),
        Edition::Valider {
            affirmation_ids, ..
        } => {
            // Lot atomique : toute affirmation inéligible annule toute la transaction.
            let mut validees = Vec::new();
            for &id in affirmation_ids {
                let (resultat, _) = valider(tx, id)?;
                validees.push(resultat);
            }
            let nombre = validees.len();
            Ok((
                json!({ "validees": validees, "nombre": nombre }),
                Some(format!(
                    "Validation de {nombre} affirmation(s) : proposed → supported"
                )),
            ))
        }
        Edition::Contrer {
            affirmation_id,
            statut,
            motif,
            lecture_id,
        } => contrer(tx, *affirmation_id, statut, motif, *lecture_id),
        Edition::RattacherImage { source_id, fichier } => {
            rattacher_image(db, tx, *source_id, fichier)
        }
        Edition::ModifierSource {
            id,
            label,
            reference,
            url,
        } => modifier_source(tx, *id, label, reference, url),
        Edition::RemplacerLecture {
            lecture_id,
            remplace_id,
        } => remplacer_lecture(tx, *lecture_id, *remplace_id),
        Edition::Relation { genre, a, b } => relier(tx, genre, *a, *b),
        Edition::Personne {
            prenoms,
            nom,
            sexe,
            notes,
        } => creer(tx, prenoms, nom, sexe, notes),
        Edition::Modifier {
            id,
            prenoms,
            nom,
            sexe,
            notes,
        } => modifier(tx, *id, prenoms, nom, sexe, notes),
        Edition::Evenement {
            personne_id,
            genre,
            date,
            lieu,
            details,
        } => evenement(tx, *personne_id, genre, date, lieu, details),
        Edition::ModifierEvenement {
            id,
            genre,
            date,
            lieu,
            details,
        } => modifier_evenement(tx, *id, genre, date, lieu, details),
        Edition::SupprimerEvenement { id, motif } => fusion::supprimer_evenement(tx, *id, motif),
        Edition::SupprimerPersonne { id, motif } => fusion::supprimer_personne(tx, *id, motif),
        Edition::Fusion {
            garde,
            absorbe,
            motif,
        } => fusion::fusionner(tx, *garde, *absorbe, motif),
        Edition::Chronique(ecriture) => ecriture.appliquer(db, tx),
        Edition::Annuler { annulation_id } => {
            let (outil, lignes) = annulation::annuler(tx, *annulation_id)?;
            Ok((
                json!({ "annulation_id": annulation_id, "outil_annule": outil, "lignes_retablies": lignes }),
                Some(format!(
                    "Écriture #{annulation_id} ({outil}) annulée : {lignes} ligne(s) rétablie(s)"
                )),
            ))
        }
    }
}

fn detacher(tx: &Transaction, cible: &Cible, motif: &str) -> Result<(Value, Option<String>)> {
    let ligne = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?));
    let trouvee: Option<(i64, i64, i64, String)> = match cible {
        Cible::Relation(id) => tx
            .query_row(
                "SELECT id, person_a, person_b, kind FROM relations WHERE id = ?1",
                [id],
                ligne,
            )
            .optional()?,
        Cible::Paire { parent, enfant } => tx
            .query_row(
                "SELECT id, person_a, person_b, kind FROM relations
                 WHERE kind = 'parent' AND person_a = ?1 AND person_b = ?2",
                [parent, enfant],
                ligne,
            )
            .optional()?,
    };
    let (relation, a, b, genre) = trouvee.context("relation introuvable (déjà détachée ?)")?;
    let graphe = Graphe::charger(tx)?;
    let avant = graphe.ancetres(&[b], 0, None);
    let apres = graphe.ancetres(&[b], 0, Some(relation));
    let detachees = if genre == "parent" {
        avant.len() - apres.len()
    } else {
        0
    };
    let (nom_a, nom_b): (String, String) = (
        tx.query_row("SELECT full_name FROM persons WHERE id = ?1", [a], |r| {
            r.get(0)
        })?,
        tx.query_row("SELECT full_name FROM persons WHERE id = ?1", [b], |r| {
            r.get(0)
        })?,
    );
    let dependances = archive_relation::archiver(tx, relation)?;
    let archive = json!({ "id": relation, "person_a": a, "person_b": b, "kind": genre, "dependances": dependances });
    let proposition = format!(
        "{PREFIXE_DETACHE} {genre} {nom_a} (#{a}) → {nom_b} (#{b}) retiré de l'arbre (relation #{relation}) — {motif}"
    );
    tx.execute(
        "INSERT INTO claims (subject_type, subject_id, proposition, status, certainty, created_by, notes)
         VALUES ('relation', ?1, ?2, 'proposed', NULL, ?3, ?4)",
        params![relation, proposition, LECTEUR_MCP, archive.to_string()],
    )
    .context("archivage de la relation")?;
    let affirmation = tx.last_insert_rowid();
    tx.execute("DELETE FROM relations WHERE id = ?1", [relation])?;
    Ok((
        json!({
            "relation_id": relation, "type": genre,
            "personne_a": { "id": a, "nom": nom_a }, "personne_b": { "id": b, "nom": nom_b },
            "affirmation_id": affirmation, "personnes_detachees_de_la_lignee": detachees,
            "pour_annuler": { "outil": "rattacher_branche", "affirmation_id": affirmation },
        }),
        Some(format!(
            "{proposition} — affirmation #{affirmation}, {detachees} personne(s) coupée(s) de la lignée"
        )),
    ))
}

fn rattacher(tx: &Transaction, affirmation: i64) -> Result<(Value, Option<String>)> {
    let (proposition, statut, notes): (String, String, Option<String>) = tx
        .query_row(
            "SELECT proposition, status, notes FROM claims WHERE id = ?1",
            [affirmation],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .context("affirmation introuvable")?;
    if !proposition.starts_with(PREFIXE_DETACHE) {
        bail!("l'affirmation #{affirmation} n'archive pas un détachement");
    }
    if statut != "proposed" {
        bail!("détachement #{affirmation} déjà annulé ou écarté (statut {statut})");
    }
    let archive: Value = serde_json::from_str(notes.as_deref().unwrap_or(""))
        .context("archive de la relation illisible")?;
    let champ = |cle: &str| archive[cle].as_i64().context("archive incomplète");
    let (relation, a, b) = (champ("id")?, champ("person_a")?, champ("person_b")?);
    let genre = archive["kind"].as_str().context("archive incomplète")?;
    verifier_existence(tx, "persons", a)?;
    verifier_existence(tx, "persons", b)?;
    if tx.query_row(
        "SELECT COUNT(*) FROM relations WHERE id = ?1",
        [relation],
        |r| r.get::<_, i64>(0),
    )? > 0
    {
        bail!("la relation #{relation} existe déjà : rien à rattacher");
    }
    tx.execute(
        "INSERT INTO relations (id, person_a, person_b, kind) VALUES (?1, ?2, ?3, ?4)",
        params![relation, a, b, genre],
    )?;
    archive_relation::restaurer(tx, &archive["dependances"], relation)?;
    tx.execute(
        "UPDATE claims SET status = 'rejected' WHERE id = ?1",
        [affirmation],
    )?;
    Ok((
        json!({ "relation_id": relation, "type": genre, "personne_a": a, "personne_b": b }),
        Some(format!(
            "Rattachement : relation #{relation} ({genre} #{a} → #{b}) rétablie, affirmation #{affirmation} écartée"
        )),
    ))
}

/// Résultat du contrôle d'éligibilité d'une affirmation à une validation.
struct Eligibilite {
    statut: String,
    certitude: Option<String>,
    lecture: Option<i64>,
    /// Explication du refus, absente si l'affirmation est éligible.
    raison: Option<String>,
}

/// Même règle que `scripts/valider_affirmations.py` (décision du 01/01/2027) :
/// statut « proposed », certitude A ou B, au moins une lecture « supports »
/// avec transcription non vide, et aucune affirmation « disputed »/« rejected »
/// sur le même sujet et la même lecture. Fonctionne en lecture comme en
/// transaction : le dry-run et l'application partagent ce contrôle.
fn eligibilite(conn: &Connection, id: i64) -> Result<Eligibilite> {
    let (statut, certitude, sujet_type, sujet_id): (String, Option<String>, String, i64) = conn
        .query_row(
            "SELECT status, certainty, subject_type, subject_id FROM claims WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .with_context(|| format!("affirmation introuvable : #{id}"))?;
    let mut raison = None;
    if statut != "proposed" {
        raison = Some(format!(
            "statut {statut} — seule une affirmation « proposed » peut être validée"
        ));
    } else if !matches!(certitude.as_deref(), Some("A") | Some("B")) {
        raison = Some(format!(
            "certitude {} — seule A ou B peut être validée",
            certitude.as_deref().unwrap_or("absente")
        ));
    }
    let mut lecture = None;
    if raison.is_none() {
        lecture = conn
            .query_row(
                "SELECT cr.reading_id FROM claim_readings cr
                 JOIN readings r ON r.id = cr.reading_id
                 WHERE cr.claim_id = ?1 AND cr.stance = 'supports'
                   AND trim(coalesce(r.transcription, '')) <> ''
                 ORDER BY cr.reading_id LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if lecture.is_none() {
            raison = Some("aucune lecture « supports » avec transcription à l'appui".to_string());
        }
    }
    if raison.is_none() {
        let conflit: Option<(i64, String)> = conn
            .query_row(
                "SELECT d.id, d.status FROM claims d
                 JOIN claim_readings dr ON dr.claim_id = d.id
                 WHERE d.subject_type = ?2 AND d.subject_id = ?3
                   AND d.status IN ('disputed', 'rejected')
                   AND dr.reading_id IN (
                       SELECT cr.reading_id FROM claim_readings cr
                       JOIN readings r ON r.id = cr.reading_id
                       WHERE cr.claim_id = ?1 AND cr.stance = 'supports'
                         AND trim(coalesce(r.transcription, '')) <> '')
                 LIMIT 1",
                params![id, sujet_type, sujet_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((autre, statut_autre)) = conflit {
            raison = Some(format!(
                "contredite par l'affirmation #{autre} (« {statut_autre} ») sur la même lecture"
            ));
        }
    }
    Ok(Eligibilite {
        statut,
        certitude,
        lecture,
        raison,
    })
}

/// Valide une affirmation éligible : proposed → supported, certitude et
/// proposition inchangées. Toute raison de refus fait échouer l'écriture.
fn valider(tx: &Transaction, id: i64) -> Result<(Value, Option<String>)> {
    let e = eligibilite(tx, id)?;
    if let Some(raison) = e.raison {
        bail!("affirmation #{id} : {raison}");
    }
    tx.execute("UPDATE claims SET status = 'supported' WHERE id = ?1", [id])
        .context("validation de l'affirmation")?;
    Ok((
        json!({ "affirmation_id": id, "ancien_statut": e.statut, "nouveau_statut": "supported",
                "certitude": e.certitude, "lecture_id": e.lecture }),
        Some(format!(
            "Validation de l'affirmation #{id} : proposed → supported (certitude {} inchangée)",
            e.certitude.as_deref().unwrap_or("?")
        )),
    ))
}

/// Essai à blanc d'une validation par lot : lecture seule, aucun verrou,
/// aucune sauvegarde, aucune écriture. Rend l'éligibilité de chaque id,
/// avec la raison du refus le cas échéant.
fn executer_essai(db: &Path, ids: &[i64]) -> Result<Value> {
    let conn = crate::mcp::tools::connect(db)?;
    let mut resultats = Vec::new();
    for &id in ids {
        resultats.push(match eligibilite(&conn, id) {
            Ok(e) => json!({
                "affirmation_id": id, "eligible": e.raison.is_none(),
                "raison": e.raison, "statut": e.statut, "certitude": e.certitude,
            }),
            Err(erreur) => json!({
                "affirmation_id": id, "eligible": false,
                "raison": format!("{erreur:#}"),
            }),
        });
    }
    Ok(json!({ "essai": true, "resultats": resultats }))
}

/// Marque une affirmation « disputed » ou « rejected » avec un motif
/// (contradiction de source ou erreur d'identité). Le motif est ajouté aux
/// notes. `lecture_id` facultatif lie la lecture qui contredit
/// (claim_readings, stance « contradicts »). Les archives de détachement
/// (« DÉTACHÉ : … ») sont protégées : leur sort se règle par rattacher_branche.
fn contrer(
    tx: &Transaction,
    id: i64,
    statut: &str,
    motif: &str,
    lecture_id: Option<i64>,
) -> Result<(Value, Option<String>)> {
    let (proposition, actuel): (String, String) = tx
        .query_row(
            "SELECT proposition, status FROM claims WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .with_context(|| format!("affirmation introuvable : #{id}"))?;
    if proposition.starts_with(PREFIXE_DETACHE) {
        bail!("affirmation #{id} : archive de détachement — utiliser rattacher_branche");
    }
    if actuel == statut {
        bail!("affirmation #{id} : déjà au statut {statut}");
    }
    tx.execute(
        "UPDATE claims SET status = ?2, notes = trim(coalesce(notes, '') || ' | ' || ?3) WHERE id = ?1",
        params![id, statut, motif],
    )?;
    if let Some(lecture) = lecture_id {
        verifier_existence(tx, "readings", lecture)?;
        tx.execute(
            "INSERT INTO claim_readings (claim_id, reading_id, stance, note) VALUES (?1, ?2, 'contradicts', ?3)",
            params![id, lecture, motif],
        )
        .with_context(|| format!("liaison de la lecture {lecture} comme contradiction"))?;
    }
    Ok((
        json!({ "affirmation_id": id, "ancien_statut": actuel, "nouveau_statut": statut, "lecture_id": lecture_id }),
        Some(format!("Affirmation #{id} : {actuel} → {statut} — {motif}")),
    ))
}

/// Chemin d'une image, relatif au dossier de la base. Le fichier doit y exister :
/// rien ne sort de ce dossier (portabilité et vie privée).
pub(super) fn image_de_la_base(db: &Path, fichier: &str) -> Result<String> {
    let dossier = std::fs::canonicalize(crate::database_folder(db))
        .context("dossier de la base introuvable")?;
    // Contrôle du texte d'abord : ouvrir un chemin réseau ferait déjà sortir
    // une connexion du poste.
    let racine = std::path::absolute(crate::database_folder(db))?;
    let demande = Path::new(fichier);
    let interne = demande.strip_prefix(&racine).unwrap_or(demande);
    let absolu = crate::inside_folder(&racine, &interne.to_string_lossy())
        .with_context(|| format!("fichier hors du dossier de la base : {fichier}"))?;
    let image = std::fs::canonicalize(&absolu)
        .with_context(|| format!("fichier image introuvable : {fichier}"))?;
    if !image.starts_with(&dossier) {
        bail!("fichier hors du dossier de la base : {fichier}");
    }
    if !image.is_file() {
        bail!("pas un fichier : {fichier}");
    }
    let extension = image
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !crate::records::IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        bail!(
            "extension « {extension} » non affichée par l'application (jpg, jpeg, png, gif, webp, tif)"
        );
    }
    let relatif = image
        .strip_prefix(&dossier)
        .context("chemin interne incorrect")?
        .to_string_lossy()
        .replace('\\', "/");
    Ok(relatif)
}

/// Lie une image à une source en renseignant `sources.local_file` (chemins
/// relatifs au dossier de la base, séparés par « ; ») : c'est ce que lit le
/// Mur des actes. Le fichier doit être une image existante **dans le dossier
/// de la base** — rien n'en sort (portabilité et vie privée). Idempotent :
/// un fichier déjà lié ne change rien.
fn rattacher_image(
    db: &Path,
    tx: &Transaction,
    source_id: i64,
    fichier: &str,
) -> Result<(Value, Option<String>)> {
    verifier_existence(tx, "sources", source_id)?;
    let relatif = image_de_la_base(db, fichier)?;
    let actuel: Option<String> = tx.query_row(
        "SELECT local_file FROM sources WHERE id = ?1",
        [source_id],
        |r| r.get(0),
    )?;
    if actuel
        .as_deref()
        .unwrap_or("")
        .split(';')
        .any(|p| p.trim() == relatif)
    {
        return Ok((
            json!({ "source_id": source_id, "local_file": actuel, "deja_lie": true }),
            None,
        ));
    }
    let nouveau = match actuel.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(existant) => format!("{existant};{relatif}"),
        None => relatif.clone(),
    };
    tx.execute(
        "UPDATE sources SET local_file = ?2 WHERE id = ?1",
        params![source_id, nouveau],
    )?;
    Ok((
        json!({ "source_id": source_id, "local_file": nouveau, "fichier": relatif }),
        Some(format!("Image {relatif} liée à la source #{source_id}")),
    ))
}

/// Corrige la notice d'une source (libellé, référence, adresse). Les lectures
/// et les preuves qui la citent ne bougent pas ; l'image se lie par
/// `rattacher_image`. Le journal garde l'ancienne valeur de chaque champ changé.
fn modifier_source(
    tx: &Transaction,
    id: i64,
    label: &Option<String>,
    reference: &Option<String>,
    url: &Option<String>,
) -> Result<(Value, Option<String>)> {
    let anciens: [Option<String>; 3] = tx
        .query_row(
            "SELECT label, reference, url FROM sources WHERE id = ?1",
            [id],
            |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
        )
        .optional()?
        .with_context(|| format!("source introuvable : #{id}"))?;
    let mut avant = JsonObject::new();
    let mut journal = Vec::new();
    for ((champ, nouveau), ancien) in [("label", label), ("reference", reference), ("url", url)]
        .into_iter()
        .zip(&anciens)
    {
        if nouveau.is_some() && nouveau != ancien {
            avant.insert(champ.into(), json!(ancien));
            journal.push(format!(
                "{champ} était « {} »",
                ancien.as_deref().unwrap_or("")
            ));
        }
    }
    if avant.is_empty() {
        return Ok((json!({ "source_id": id, "inchangee": true }), None));
    }
    tx.execute(
        "UPDATE sources SET label = COALESCE(?2, label),
             reference = COALESCE(?3, reference), url = COALESCE(?4, url) WHERE id = ?1",
        params![id, label, reference, url],
    )?;
    Ok((
        json!({ "source_id": id, "avant": avant }),
        Some(format!("Source #{id} modifiée : {}", journal.join(" ; "))),
    ))
}

/// Signale qu'une lecture corrige une autre : renseigne `readings.supersedes`,
/// champ que la base connaissait déjà mais que le MCP ne remplissait pas.
/// Refuse l'auto-référence et les cycles de remplacement.
fn remplacer_lecture(
    tx: &Transaction,
    lecture_id: i64,
    remplace_id: i64,
) -> Result<(Value, Option<String>)> {
    verifier_existence(tx, "readings", lecture_id)?;
    verifier_existence(tx, "readings", remplace_id)?;
    if lecture_id == remplace_id {
        bail!("une lecture ne peut pas se remplacer elle-même");
    }
    let mut courant = Some(remplace_id);
    let mut vus = BTreeSet::new();
    while let Some(id) = courant {
        if id == lecture_id {
            bail!(
                "remplacement en cycle : #{remplace_id} est déjà dans la chaîne de #{lecture_id}"
            );
        }
        if !vus.insert(id) {
            bail!("chaîne de remplacement cyclique existante autour de #{id}");
        }
        courant = tx
            .query_row("SELECT supersedes FROM readings WHERE id = ?1", [id], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .optional()?
            .flatten();
    }
    tx.execute(
        "UPDATE readings SET supersedes = ?2 WHERE id = ?1",
        params![lecture_id, remplace_id],
    )?;
    Ok((
        json!({ "lecture_id": lecture_id, "remplace_id": remplace_id, "supersedes": remplace_id }),
        Some(format!(
            "Lecture #{lecture_id} signale qu'elle corrige la lecture #{remplace_id}"
        )),
    ))
}

fn relier(tx: &Transaction, genre: &str, a: i64, b: i64) -> Result<(Value, Option<String>)> {
    verifier_existence(tx, "persons", a)?;
    verifier_existence(tx, "persons", b)?;
    let doublon: i64 = tx.query_row(
        "SELECT COUNT(*) FROM relations WHERE kind = ?1 AND ((person_a = ?2 AND person_b = ?3) OR (?1 = 'époux' AND person_a = ?3 AND person_b = ?2))",
        params![genre, a, b],
        |r| r.get(0),
    )?;
    if doublon > 0 {
        bail!("cette relation existe déjà");
    }
    if genre == "parent" && Graphe::charger(tx)?.ancetres(&[a], 0, None).contains(&b) {
        bail!("cycle refusé : #{b} est déjà un ascendant de #{a}");
    }
    tx.execute(
        "INSERT INTO relations (person_a, person_b, kind) VALUES (?1, ?2, ?3)",
        params![a, b, genre],
    )?;
    let relation = tx.last_insert_rowid();
    Ok((
        json!({ "relation_id": relation, "type": genre, "personne_a": a, "personne_b": b,
                "certitude_lien": null, "note": "lien sans preuve : ajouter une lecture puis une affirmation sur cette relation" }),
        Some(format!("Relation #{relation} : {genre} #{a} → #{b}")),
    ))
}

fn creer(
    tx: &Transaction,
    prenoms: &str,
    nom: &str,
    sexe: &Option<String>,
    notes: &Option<String>,
) -> Result<(Value, Option<String>)> {
    let complet = format!("{prenoms} {}", nom.to_uppercase());
    tx.execute(
        "INSERT INTO persons (full_name, given_names, surname, sex, notes) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![complet, prenoms, nom, sexe, notes],
    )?;
    let id = tx.last_insert_rowid();
    Ok((
        json!({ "personne_id": id, "nom_complet": complet }),
        Some(format!("Personne #{id} créée : {complet}")),
    ))
}

fn modifier(
    tx: &Transaction,
    id: i64,
    prenoms: &Option<String>,
    nom: &Option<String>,
    sexe: &Option<String>,
    notes: &Option<String>,
) -> Result<(Value, Option<String>)> {
    let (ancien, anciens_prenoms, ancien_nom): (String, Option<String>, Option<String>) = tx
        .query_row(
            "SELECT full_name, given_names, surname FROM persons WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .with_context(|| format!("personne introuvable : #{id}"))?;
    let nouveaux_prenoms = prenoms.clone().or(anciens_prenoms);
    let nouveau_nom = nom.clone().or(ancien_nom);
    let complet = if prenoms.is_some() || nom.is_some() {
        format!(
            "{} {}",
            nouveaux_prenoms.as_deref().unwrap_or(""),
            nouveau_nom.as_deref().unwrap_or("").to_uppercase()
        )
        .trim()
        .to_string()
    } else {
        ancien.clone()
    };
    tx.execute(
        "UPDATE persons SET full_name = ?2, given_names = ?3, surname = ?4,
             sex = COALESCE(?5, sex), notes = COALESCE(?6, notes) WHERE id = ?1",
        params![id, complet, nouveaux_prenoms, nouveau_nom, sexe, notes],
    )?;
    Ok((
        json!({ "personne_id": id, "ancien_nom": ancien, "nom_complet": complet }),
        Some(format!(
            "Personne #{id} modifiée : « {ancien} » → « {complet} »"
        )),
    ))
}

fn evenement(
    tx: &Transaction,
    personne: i64,
    genre: &str,
    date: &Option<String>,
    lieu: &Option<String>,
    details: &Option<String>,
) -> Result<(Value, Option<String>)> {
    verifier_existence(tx, "persons", personne)?;
    tx.execute(
        "INSERT INTO events (person_id, kind, date, place, details) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![personne, genre, date, lieu, details],
    )?;
    let id = tx.last_insert_rowid();
    Ok((
        json!({ "evenement_id": id, "personne_id": personne }),
        Some(format!(
            "Événement #{id} « {genre} » ajouté à la personne #{personne}"
        )),
    ))
}

fn modifier_evenement(
    tx: &Transaction,
    id: i64,
    genre: &Option<String>,
    date: &Option<String>,
    lieu: &Option<String>,
    details: &Option<String>,
) -> Result<(Value, Option<String>)> {
    verifier_existence(tx, "events", id)?;
    tx.execute(
        "UPDATE events SET kind = COALESCE(?2, kind), date = COALESCE(?3, date),
             place = COALESCE(?4, place), details = COALESCE(?5, details) WHERE id = ?1",
        params![id, genre, date, lieu, details],
    )?;
    Ok((
        json!({ "evenement_id": id }),
        Some(format!("Événement #{id} modifié")),
    ))
}

#[cfg(test)]
#[path = "edition_tests.rs"]
mod tests;
