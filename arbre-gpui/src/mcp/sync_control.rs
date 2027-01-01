//! État et contrôle des synchronisations des connecteurs (Filae, Geneanet).
//!
//! `sync_state` est en lecture seule. `sync_control` est une ÉCRITURE : il
//! suspend (`suspend`), reprend (`resume`) ou arrête (`stop`) la synchro d'un
//! site. L'arrêt d'un worker en cours est coopératif : il prend effet au
//! prochain point de contrôle réseau, sans déconnexion du site.

use std::path::Path;

use anyhow::{Result, bail, ensure};
use rmcp::model::JsonObject;
use serde_json::{Value, json};

use crate::connectors::{
    JobStatus, Site, control_status, jobs, load_path, reset_control, resume_control, stop_control,
    suspend_control,
};
use crate::mcp::tools;

pub const OUTILS_CONTROL: [&str; 1] = ["sync_control"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Suspend,
    Resume,
    Stop,
}

pub struct DemandeControl {
    site: Site,
    action: Action,
    resume: String,
}

impl DemandeControl {
    pub fn resume(&self) -> &str {
        &self.resume
    }
}

/// Lit et valide `site` (`filae` ou `geneanet`).
pub fn site(args: &Option<JsonObject>) -> Result<Site> {
    let texte = tools::text_arg(args, "site")?;
    match texte.as_str() {
        "filae" => Ok(Site::Filae),
        "geneanet" => Ok(Site::Geneanet),
        autre => bail!("site inconnu : {autre} (attendu : filae, geneanet)"),
    }
}

/// Validation pure des paramètres, avant la modale d'autorisation.
pub fn preparer(args: &Option<JsonObject>) -> Result<DemandeControl> {
    let site = site(args)?;
    let action = tools::text_arg(args, "action")?;
    let (action, verbe) = match action.as_str() {
        "suspend" => (Action::Suspend, "suspendre"),
        "resume" => (Action::Resume, "reprendre"),
        "stop" => (Action::Stop, "arrêter"),
        autre => bail!("action inconnue : {autre} (attendu : suspend, resume, stop)"),
    };
    Ok(DemandeControl {
        site,
        action,
        resume: format!("{} la synchro {} par MCP", verbe, site.label()),
    })
}

fn job_actif(site: Site) -> bool {
    jobs()
        .snapshots(site)
        .iter()
        .any(|job| matches!(job.status, JobStatus::Queued | JobStatus::Running))
}

fn synchro_active(db_path: &Path, site: Site) -> Result<bool> {
    if job_actif(site) {
        return Ok(true);
    }
    let session = load_path(db_path, site)?;
    Ok(matches!(
        session.status,
        crate::connectors::SyncStatus::Queued | crate::connectors::SyncStatus::Running
    ))
}

fn job_json(job: &crate::connectors::JobSnapshot) -> Value {
    json!({
        "job_id": job.id,
        "type": job.kind,
        "statut": job.status.as_str(),
        "progression": job.progress.map(|(fait, total)| json!({ "fait": fait, "total": total })),
        "message": job.message,
    })
}

/// État local d'un site, avec le contrôle coopératif et le job MCP en cours.
pub fn etat(db_path: &Path, site: Site) -> Result<Value> {
    let session = load_path(db_path, site)?;
    let progression = if site == Site::Filae {
        crate::filae::sync::load_progress(db_path)
    } else {
        None
    };
    Ok(json!({
        "site": site.label(),
        "statut": session.status.as_str(),
        "controle": control_status(site).as_str(),
        "job_en_cours": jobs().running(site).as_ref().map(job_json),
        "dernier_debut": session.last_started,
        "derniere_fin": session.last_completed,
        "derniere_erreur": session.last_error,
        "dernier_rapport": session.last_report,
        "progression": progression,
    }))
}

/// Exécute une demande AUTORISÉE de suspension, reprise ou arrêt.
pub fn executer(db_path: &Path, demande: &DemandeControl) -> Result<Value> {
    let site = demande.site;
    match demande.action {
        Action::Resume => {
            let controle = resume_control(site);
            Ok(json!({
                "site": site.label(),
                "action": "resume",
                "controle": controle.as_str(),
                "message": "Synchronisation reprise ; toute demande d'arrêt orpheline est effacée.",
            }))
        }
        Action::Suspend => {
            ensure!(
                synchro_active(db_path, site)?,
                "aucune synchronisation {} active à suspendre",
                site.label()
            );
            let controle = suspend_control(site);
            Ok(json!({
                "site": site.label(),
                "action": "suspend",
                "controle": controle.as_str(),
                "message": "Suspension demandée : le worker s'arrêtera au prochain point de contrôle.",
            }))
        }
        Action::Stop => {
            if !synchro_active(db_path, site)? {
                // Idempotent : efface aussi une demande d'arrêt restée orpheline.
                reset_control(site);
                return Ok(json!({
                    "site": site.label(),
                    "action": "stop",
                    "controle": control_status(site).as_str(),
                    "jobs_annules": 0,
                    "message": "Aucune synchronisation active ; contrôle réinitialisé.",
                }));
            }
            let controle = stop_control(site);
            let jobs_annules = jobs().cancel_queued(site);
            Ok(json!({
                "site": site.label(),
                "action": "stop",
                "controle": controle.as_str(),
                "jobs_annules": jobs_annules,
                "message": "Arrêt demandé : les jobs en file sont annulés ; le worker en cours s'arrêtera au prochain point de contrôle, sans déconnexion.",
            }))
        }
    }
}

#[cfg(test)]
#[path = "sync_control_tests.rs"]
mod tests;
