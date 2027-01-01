//! Jobs Filae asynchrones pour les outils MCP (phases 3d et 3c, règles de
//! Michel du 31/12/2026) : une action Filae longue (lot de comparaison,
//! téléchargement de documents — 1 image toutes les 10 s — ou envoi d'un
//! événement avec son document) ne doit jamais bloquer un appel MCP.
//! `filae_job_start` enfile le travail sur le tableau de jobs partagé
//! (`connectors::jobs`, un seul worker par site) et rend la main
//! immédiatement avec un `job_id` ; le travail s'exécute sur un thread de
//! fond ; `filae_job_status` interroge l'avancement et le résultat ;
//! `filae_job_cancel` annule un job en file ou demande l'arrêt coopératif d'un
//! job en cours (au prochain point de contrôle réseau, sans déconnexion).
//!
//! Opérations de lot : `comparer_fiches`, `telecharger_documents` (paramètre
//! `force` pour ignorer la fenêtre de 7 jours). Opération d'envoi :
//! `envoyer_evenement_document` (paramètres `personne_id`, `evenement_id`
//! local, `fichier`) — elle réutilise `send_event_and_document`, qui applique
//! déjà la porte vie privée, l'unicité (`filae_has_image`), la cadence 10 s
//! et une ligne `research_log` par envoi (audit choisi par Michel :
//! droit permanent + audit, pas de modale par envoi). Opération de marquage :
//! `marquer_source` (paramètres `personne_id`, `media_guid`, `titre`,
//! `evenement_id` local optionnel) — elle réutilise `sync::marquer_source`,
//! qui marque un média DÉJÀ présent chez Filae comme source (inSource) en
//! conservant ses liaisons et sa description, avec porte vie privée et
//! ligne `research_log`.
//!
//! Garde-fous : un job ne démarre pas si une synchronisation tourne dans
//! l'application (machine à états RUNNING/QUEUED) ni si la session Filae est
//! absente ; la vue Filae refuse de son côté de lancer une synchro pendant
//! qu'un job MCP tourne (voir `ui/filae_ui.rs`). Les outils de jobs sont des
//! outils d'ÉCRITURE : ils passent par les droits d'agent comme les autres.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rmcp::model::JsonObject;
use serde_json::{Value, json};

use crate::connectors::{
    JobId, JobSnapshot, JobStatus, Site, SyncStatus, checkpoint, control_status, jobs, load_path,
    stop_control,
};
use crate::filae::sync;
use crate::filae::{Client, SyncProgress};
use crate::mcp::tools;
use crate::mcp::{fichier_preuve, filae_operations};

/// Outils de jobs exposés — ce sont des outils d'ÉCRITURE (droits d'agent).
pub const OUTILS_JOBS: [&str; 2] = ["filae_job_start", "filae_job_cancel"];

/// Opérations acceptées par `filae_job_start`.
pub const OPERATIONS: [&str; 4] = [
    "comparer_fiches",
    "telecharger_documents",
    "envoyer_evenement_document",
    "marquer_source",
];

/// Paramètres d'un job (le `JobSnapshot` ne porte que le type).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Params {
    Lot {
        operation: String,
        force: bool,
    },
    Envoi {
        personne_id: i64,
        evenement_id: i64,
        fichier: String,
    },
    Marquage {
        personne_id: i64,
        media_guid: String,
        titre: String,
        evenement_id: Option<i64>,
    },
    Annulation {
        job_id: JobId,
    },
}

static PARAMS: Mutex<BTreeMap<JobId, Params>> = Mutex::new(BTreeMap::new());

/// Une demande de job validée, sans effet de bord (peut être montrée dans la
/// modale d'autorisation avant exécution).
pub struct DemandeJob {
    params: Params,
    resume: String,
}

impl DemandeJob {
    pub fn resume(&self) -> &str {
        &self.resume
    }
}

/// Lit le paramètre `fichier`, sans toucher au disque : son existence et son
/// emplacement ne sont vérifiés qu'une fois l'agent autorisé (`executer`).
fn lire_fichier(args: &Option<JsonObject>) -> Result<String> {
    let brut = args
        .as_ref()
        .and_then(|a| a.get("fichier"))
        .and_then(Value::as_str)
        .with_context(|| "paramètre texte requis : fichier")?;
    fichier_preuve::verifier_syntaxe(brut)
}

/// Valide les paramètres d'un outil de job. Aucun effet de bord.
pub fn preparer(nom: &str, args: &Option<JsonObject>) -> Result<DemandeJob> {
    match nom {
        "filae_job_start" => {
            let operation = tools::text_arg(args, "operation")?;
            if !OPERATIONS.contains(&operation.as_str()) {
                bail!(
                    "operation inconnue : {operation} (attendu : {})",
                    OPERATIONS.join(", ")
                );
            }
            if operation == "envoyer_evenement_document" {
                let personne_id = tools::id_arg(args, "personne_id")?;
                let evenement_id = tools::id_arg(args, "evenement_id")?;
                let fichier = lire_fichier(args)?;
                let resume = format!(
                    "Envoi à Filae : événement local #{evenement_id} de la personne #{personne_id} \
                     + document « {fichier} » (porte vie privée et unicité appliquées)"
                );
                return Ok(DemandeJob {
                    params: Params::Envoi {
                        personne_id,
                        evenement_id,
                        fichier,
                    },
                    resume,
                });
            }
            if operation == "marquer_source" {
                let personne_id = tools::id_arg(args, "personne_id")?;
                let media_guid = tools::text_arg(args, "media_guid")?;
                if media_guid.chars().count() > 100 {
                    bail!("paramètre media_guid trop long (max 100 caractères)");
                }
                let titre = tools::text_arg(args, "titre")?;
                if titre.chars().count() > 200 {
                    bail!("paramètre titre trop long (max 200 caractères)");
                }
                let evenement_id = match args.as_ref().and_then(|a| a.get("evenement_id")) {
                    None => None,
                    Some(valeur) => {
                        let id = valeur
                            .as_i64()
                            .with_context(|| "paramètre evenement_id entier requis")?;
                        ensure!(id > 0, "paramètre evenement_id doit être positif");
                        Some(id)
                    }
                };
                let liaison = match evenement_id {
                    Some(id) => format!(", lié à l'événement local #{id}"),
                    None => String::new(),
                };
                let resume = format!(
                    "Marquage inSource chez Filae : média {media_guid} de la personne \
                     #{personne_id}, titre « {titre} »{liaison} (média déjà présent chez Filae, \
                     porte vie privée appliquée, liaisons conservées)"
                );
                return Ok(DemandeJob {
                    params: Params::Marquage {
                        personne_id,
                        media_guid,
                        titre,
                        evenement_id,
                    },
                    resume,
                });
            }
            let force = args
                .as_ref()
                .and_then(|a| a.get("force"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let resume = format!(
                "Lot Filae « {operation} »{}",
                if force {
                    " (forcé, fenêtre 7 jours ignorée)"
                } else {
                    " (fenêtre 7 jours active)"
                }
            );
            Ok(DemandeJob {
                params: Params::Lot { operation, force },
                resume,
            })
        }
        "filae_job_cancel" => {
            let job_id = tools::id_arg(args, "job_id")? as JobId;
            Ok(DemandeJob {
                params: Params::Annulation { job_id },
                resume: format!("Annulation ou arrêt coopératif du job Filae #{job_id}"),
            })
        }
        autre => bail!("outil de job inconnu : {autre}"),
    }
}

/// Exécute une demande AUTORISÉE : enfile le travail et lance le worker
/// (start), ou annule un job en file (cancel). Rend la main immédiatement.
pub fn executer(db_path: &Path, demande: &DemandeJob) -> Result<Value> {
    match &demande.params {
        Params::Annulation { job_id } => annuler(*job_id),
        params => {
            if let Params::Envoi { fichier, .. } = params {
                fichier_preuve::resoudre(db_path, fichier)?;
            }
            let job_id = enfiler(params)?;
            demarrer_worker(db_path.to_path_buf());
            let (operation, force) = match params {
                Params::Lot { operation, force } => (operation.clone(), *force),
                Params::Envoi {
                    personne_id,
                    evenement_id,
                    ..
                } => (
                    format!(
                        "envoyer_evenement_document (personne #{personne_id}, événement #{evenement_id})"
                    ),
                    false,
                ),
                Params::Marquage {
                    personne_id,
                    media_guid,
                    ..
                } => (
                    format!("marquer_source (personne #{personne_id}, média {media_guid})"),
                    false,
                ),
                Params::Annulation { .. } => unreachable!(),
            };
            Ok(json!({
                "job_id": job_id,
                "statut": "QUEUED",
                "operation": operation,
                "force": force,
                "suivi": "interrogez filae_job_status avec ce job_id",
            }))
        }
    }
}

/// Enfile un travail sur le tableau partagé. Sans thread (testable).
fn enfiler(params: &Params) -> Result<JobId> {
    let (kind, stockes) = match params {
        Params::Lot { operation, force } => (
            format!("{}{}", operation, if *force { " (forcé)" } else { "" }),
            params.clone(),
        ),
        Params::Envoi {
            personne_id,
            evenement_id,
            ..
        } => (
            format!(
                "envoyer_evenement_document (personne #{personne_id}, événement #{evenement_id})"
            ),
            params.clone(),
        ),
        Params::Marquage {
            personne_id,
            media_guid,
            ..
        } => (
            format!("marquer_source (personne #{personne_id}, média {media_guid})"),
            params.clone(),
        ),
        Params::Annulation { .. } => bail!("annulation : pas d'enfilement"),
    };
    let job_id = jobs()
        .enqueue(Site::Filae, kind)
        .map_err(|e| anyhow!("{e}"))?;
    PARAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(job_id, stockes);
    Ok(job_id)
}

/// Annule un job en file, ou demande l'arrêt coopératif d'un job en cours.
fn annuler(job_id: JobId) -> Result<Value> {
    let snapshot = jobs()
        .get(job_id)
        .with_context(|| format!("job {job_id} inconnu"))?;
    match snapshot.status {
        JobStatus::Queued => {
            jobs().cancel(job_id).map_err(|e| anyhow!("{e}"))?;
            PARAMS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&job_id);
            let snapshot = jobs()
                .get(job_id)
                .context("job introuvable après annulation")?;
            Ok(snapshot_json(&snapshot))
        }
        JobStatus::Running => {
            let controle = stop_control(Site::Filae);
            let mut valeur = snapshot_json(&snapshot);
            valeur["controle"] = json!(controle.as_str());
            valeur["message"] = json!(
                "Arrêt demandé : le worker Filae s'arrêtera au prochain point de contrôle, sans déconnexion."
            );
            Ok(valeur)
        }
        autre => bail!("job {job_id} au statut {autre} : annulation impossible"),
    }
}

/// Lance le thread worker. Le worker boucle sur la file : plusieurs threads
/// peuvent coexister, le tableau (un seul worker par site) sérialise.
fn demarrer_worker(db_path: PathBuf) {
    std::thread::spawn(move || worker(db_path));
}

fn worker(db_path: PathBuf) {
    let board = jobs();
    loop {
        if checkpoint(Site::Filae).is_err() {
            break; // arrêt demandé entre deux jobs
        }
        match board.start_next(Site::Filae) {
            Ok(Some(job)) => executer_job(&db_path, &job),
            Ok(None) => break, // file vide : le thread s'arrête
            Err(_) => {
                // Un autre worker exécute un job : on attend son tour.
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
    }
}

/// Exécute un job démarré : garde-fous (synchro UI, session), puis le
/// travail, avec progression rapportée au tableau. Termine toujours par
/// `finish`.
fn executer_job(db_path: &Path, job: &JobSnapshot) {
    let board = jobs();
    if let Err(erreur) = checkpoint(Site::Filae) {
        let _ = board.finish(job.id, Err(erreur.to_string()));
        PARAMS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&job.id);
        return;
    }
    let params = PARAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&job.id)
        .cloned();
    let Some(params) = params else {
        let _ = board.finish(job.id, Err("paramètres du job introuvables".to_string()));
        return;
    };
    let terme = |board: &crate::connectors::JobBoard, message: String| {
        let _ = board.finish(job.id, Err(message));
        PARAMS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&job.id);
    };
    // Garde-fou : une synchronisation tourne dans l'application → pas de
    // chevauchement réseau (règle validée avec Michel).
    match load_path(db_path, Site::Filae) {
        Ok(etat) if matches!(etat.status, SyncStatus::Running | SyncStatus::Queued) => {
            return terme(
                board,
                format!(
                    "synchronisation en cours dans l'application (statut {}) — job non démarré",
                    etat.status.as_str()
                ),
            );
        }
        Err(erreur) => return terme(board, format!("{erreur:#}")),
        _ => {}
    }
    // Session Filae : reprise du coffre ; sans jeton, aucun réseau.
    let mut client = Client::new();
    match client.resume() {
        Ok(true) => {}
        Ok(false) => {
            return terme(
                board,
                "session Filae absente ou expirée : reconnectez-vous dans l'onglet Filae de l'application".to_string(),
            );
        }
        Err(erreur) => return terme(board, format!("reprise de session impossible : {erreur}")),
    }
    // Le travail lui-même.
    let resultat: Result<String> = match &params {
        Params::Lot { operation, force } => {
            let job_id = job.id;
            let mut progression = |p: &SyncProgress| {
                let _ = board.progress(job_id, p.person_index, p.persons_total);
                let _ = sync::save_progress(db_path, &p.display());
            };
            match operation.as_str() {
                "comparer_fiches" => sync::sync_tree(&mut client, db_path, &mut progression, *force).map(|r| {
                    format!(
                        "{} fiches lues, {} en échec, {} différentes, {} écartées (vie privée), {} récentes ignorées (7 jours)",
                        r.read(),
                        r.failed(),
                        r.differing(),
                        r.skipped,
                        r.recents
                    )
                }),
                "telecharger_documents" => {
                    let dossier = sync::documents_folder(db_path);
                    sync::sync_documents(&mut client, db_path, &dossier, &mut progression, *force).map(|r| {
                        format!(
                            "{} téléchargés, {} déjà en base, {} sans image, {} écartées (vie privée), {} récentes ignorées (7 jours), {} échecs",
                            r.downloaded,
                            r.already,
                            r.sans_image,
                            r.skipped,
                            r.recents,
                            r.failed
                        )
                    })
                }
                autre => Err(anyhow!("operation inconnue : {autre}")),
            }
        }
        Params::Envoi {
            personne_id,
            evenement_id,
            fichier,
        } => filae_operations::envoyer_evenement_document(
            db_path,
            &mut client,
            *personne_id,
            *evenement_id,
            fichier,
        ),
        Params::Marquage {
            personne_id,
            media_guid,
            titre,
            evenement_id,
        } => filae_operations::marquer_source(
            db_path,
            &mut client,
            *personne_id,
            media_guid,
            titre,
            *evenement_id,
        ),
        Params::Annulation { .. } => Err(anyhow!("job d'annulation inattendu")),
    };
    let _ = board.finish(job.id, resultat.map_err(|e| format!("{e:#}")));
    PARAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&job.id);
}

/// Statut d'un job (avec `job_id`) ou liste des jobs Filae récents (sans).
/// Outil de LECTURE : aucun droit requis.
pub fn statut(args: &Option<JsonObject>) -> Result<Value> {
    let board = jobs();
    let job_id = args
        .as_ref()
        .and_then(|a| a.get("job_id"))
        .and_then(Value::as_i64);
    match job_id {
        Some(id) if id > 0 => {
            let snapshot = board
                .get(id as JobId)
                .with_context(|| format!("job {id} inconnu"))?;
            Ok(snapshot_json(&snapshot))
        }
        _ => {
            let liste: Vec<Value> = board
                .snapshots(Site::Filae)
                .iter()
                .take(20)
                .map(snapshot_json)
                .collect();
            Ok(json!({ "jobs": liste }))
        }
    }
}

fn snapshot_json(job: &JobSnapshot) -> Value {
    json!({
        "job_id": job.id,
        "site": job.site.label(),
        "type": job.kind,
        "statut": job.status.as_str(),
        "controle": control_status(job.site).as_str(),
        "progression": job.progress.map(|(fait, total)| json!({ "fait": fait, "total": total })),
        "message": job.message,
    })
}

#[cfg(test)]
#[path = "filae_jobs_tests.rs"]
mod tests;
