//! Droits d'écriture permanents par agent (phase 2b).
//!
//! Chaque agent (client MCP par son `clientInfo.name`, script Python par son
//! nom) peut recevoir une fois un droit d'écriture, révocable à tout moment
//! depuis l'onglet « Agents » de l'application. Les droits sont stockés dans
//! un fichier JSON à côté de la base (`<stem>.droits-agents.json`), dans un
//! format partagé avec les scripts Python (`scripts/droits_agents.py`) :
//!
//! ```json
//! { "version": 1, "agents": { "<nom>": { "portees": ["scripts"],
//!   "accorde_le": "2026-12-31T18:00:00Z", "derniere_utilisation": null } } }
//! ```
//!
//! Les portées connues sont `scripts` (scripts Python writers) et
//! `mcp:<outil>` pour chaque outil MCP d'écriture. Toute écriture reste
//! soumise au verrou un-seul-writer, à la sauvegarde horodatée et à
//! l'entrée `research_log` (voir `ecriture.rs`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::services;

/// Portée couvrant les scripts Python writers.
pub const PORTEE_SCRIPTS: &str = "scripts";

/// Portees MCP : une par outil d'écriture exposé par le serveur (les outils
/// d'écriture de la base, ceux du catalogue documents.db, les outils de
/// jobs/contrôle des connecteurs, ceux de l'édition du graphe et ceux des
/// lieux et récits). Une autorisation unique dans l'UI couvre toutes ces portées.
pub const PORTEES_MCP: [&str; 32] = [
    "mcp:enregistrer_lecture",
    "mcp:ajouter_affirmation",
    "mcp:journaliser_recherche",
    "mcp:enregistrer_document",
    "mcp:importer_documents",
    "mcp:filae_job_start",
    "mcp:filae_job_cancel",
    "mcp:sync_control",
    "mcp:detacher_branche",
    "mcp:rattacher_branche",
    "mcp:valider_affirmation",
    "mcp:contrer_affirmation",
    "mcp:rattacher_image",
    "mcp:modifier_source",
    "mcp:remplacer_lecture",
    "mcp:ajouter_relation",
    "mcp:creer_personne",
    "mcp:modifier_personne",
    "mcp:ajouter_evenement",
    "mcp:modifier_evenement",
    "mcp:supprimer_evenement",
    "mcp:supprimer_personne",
    "mcp:fusionner_personnes",
    "mcp:annuler_ecriture",
    "mcp:creer_lieu",
    "mcp:modifier_lieu",
    "mcp:creer_recit",
    "mcp:modifier_recit",
    "mcp:relier_chronique",
    "mcp:prouver_chronique",
    "mcp:illustrer_chronique",
    "mcp:supprimer_chronique",
];

/// Portee MCP correspondant à un outil d'écriture.
pub fn portee_mcp(outil: &str) -> String {
    format!("mcp:{outil}")
}

fn portee_connue(portee: &str) -> bool {
    portee == PORTEE_SCRIPTS || PORTEES_MCP.contains(&portee)
}

/// Droit accordé à un agent (entrée du fichier JSON).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DroitAgent {
    pub portees: Vec<String>,
    pub accorde_le: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derniere_utilisation: Option<String>,
}

/// Ligne affichée dans l'onglet « Agents ».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInfo {
    pub nom: String,
    pub portees: Vec<String>,
    pub accorde_le: String,
    pub derniere_utilisation: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct FichierDroits {
    #[serde(default = "version_courante")]
    version: u32,
    #[serde(default)]
    agents: BTreeMap<String, DroitAgent>,
}

fn version_courante() -> u32 {
    1
}

/// Sérialise les accès au fichier dans le processus (fils MCP + UI).
static VERROU_FICHIER: Mutex<()> = Mutex::new(());

/// Chemin du fichier de droits d'une base : `<stem>.droits-agents.json`
/// dans le dossier de la base.
pub fn chemin_fichier(base: &Path) -> PathBuf {
    let stem = base.file_stem().and_then(|s| s.to_str()).unwrap_or("arbre");
    base.with_file_name(format!("{stem}.droits-agents.json"))
}

/// Horodatage UTC `AAAA-MM-JJTHH:MM:SSZ` (format partagé avec Python).
fn horodatage_iso() -> String {
    let t = services::SimpleDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// Valide un nom d'agent : nettoyé, 1 à 100 caractères, sans contrôle.
fn valider_agent(agent: &str) -> Result<String> {
    let nom = agent.trim();
    if nom.is_empty() {
        bail!("nom d'agent vide");
    }
    if nom.chars().count() > 100 {
        bail!("nom d'agent trop long (max 100 caractères)");
    }
    if nom.chars().any(char::is_control) {
        bail!("nom d'agent invalide (caractères de contrôle)");
    }
    Ok(nom.to_string())
}

/// Charge le fichier de droits ; fichier absent ou illisible → droits vides.
fn charger(base: &Path) -> FichierDroits {
    let chemin = chemin_fichier(base);
    let Ok(contenu) = std::fs::read_to_string(&chemin) else {
        return FichierDroits {
            version: version_courante(),
            agents: BTreeMap::new(),
        };
    };
    serde_json::from_str(&contenu).unwrap_or(FichierDroits {
        version: version_courante(),
        agents: BTreeMap::new(),
    })
}

fn enregistrer(base: &Path, droits: &FichierDroits) -> Result<()> {
    let chemin = chemin_fichier(base);
    let contenu = serde_json::to_string_pretty(droits).context("sérialisation des droits")?;
    services::write_atomically(&chemin, &contenu)
        .with_context(|| format!("écriture de {}", chemin.display()))
}

/// Vrai si l'agent détient la portée demandée sur cette base.
pub fn est_autorise(base: &Path, agent: &str, portee: &str) -> bool {
    let _garde = VERROU_FICHIER.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(nom) = valider_agent(agent) else {
        return false;
    };
    charger(base)
        .agents
        .get(&nom)
        .map(|droit| droit.portees.iter().any(|p| p == portee))
        .unwrap_or(false)
}

/// Accorde des portées à un agent (union avec l'existant) et timestamp.
pub fn accorder(base: &Path, agent: &str, portees: &[&str]) -> Result<()> {
    let nom = valider_agent(agent)?;
    for portee in portees {
        if !portee_connue(portee) {
            bail!("portée inconnue : {portee}");
        }
    }
    let _garde = VERROU_FICHIER.lock().unwrap_or_else(|e| e.into_inner());
    let mut droits = charger(base);
    let entree = droits.agents.entry(nom).or_insert(DroitAgent {
        portees: Vec::new(),
        accorde_le: horodatage_iso(),
        derniere_utilisation: None,
    });
    for portee in portees {
        if !entree.portees.iter().any(|p| p == portee) {
            entree.portees.push((*portee).to_string());
        }
    }
    entree.portees.sort();
    enregistrer(base, &droits)
}

/// Révoque tout droit d'un agent. Retourne vrai si une entrée existait.
pub fn revoquer(base: &Path, agent: &str) -> Result<bool> {
    let nom = valider_agent(agent)?;
    let _garde = VERROU_FICHIER.lock().unwrap_or_else(|e| e.into_inner());
    let mut droits = charger(base);
    let existait = droits.agents.remove(&nom).is_some();
    if existait {
        enregistrer(base, &droits)?;
    }
    Ok(existait)
}

/// Liste des agents triés par nom (onglet « Agents »).
pub fn liste(base: &Path) -> Vec<AgentInfo> {
    let _garde = VERROU_FICHIER.lock().unwrap_or_else(|e| e.into_inner());
    charger(base)
        .agents
        .into_iter()
        .map(|(nom, droit)| AgentInfo {
            nom,
            portees: droit.portees,
            accorde_le: droit.accorde_le,
            derniere_utilisation: droit.derniere_utilisation,
        })
        .collect()
}

/// Met à jour `derniere_utilisation` ; meilleur effort, n'échoue jamais.
pub fn marquer_utilisation(base: &Path, agent: &str) {
    let resultat: Result<()> = (|| {
        let nom = valider_agent(agent)?;
        let _garde = VERROU_FICHIER.lock().unwrap_or_else(|e| e.into_inner());
        let mut droits = charger(base);
        if let Some(entree) = droits.agents.get_mut(&nom) {
            entree.derniere_utilisation = Some(horodatage_iso());
            enregistrer(base, &droits)?;
        }
        Ok(())
    })();
    let _ = resultat;
}

#[cfg(test)]
#[path = "droits_tests.rs"]
mod tests;
