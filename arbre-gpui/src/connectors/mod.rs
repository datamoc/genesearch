//! The connectors' shared infrastructure: each online site (Filae, Geneanet)
//! plugs into the session vault, the sync state machine, the job board and the
//! seams defined here, on the model of picsou-finance's bank connectors — kept
//! pure Rust, with no browser automation.
//!
//! Wired into the site modules in phases 2–3 and into the views in phase 4.
#![allow(dead_code, unused_imports)]

mod control;
mod jobs;
mod seams;
mod session;
mod vault;

pub use control::{
    ControlError, ControlStatus, checkpoint, reset as reset_control, resume as resume_control,
    status as control_status, stop as stop_control, suspend as suspend_control,
};
pub use jobs::{JobBoard, JobError, JobId, JobSnapshot, JobStatus};
pub use seams::{
    DefaultPrivacyGate, DefaultProofSink, Direction, Exchange, PrivacyGate, ProofSink, Seams,
};
pub use session::{
    SiteSession, SyncStatus, load_path, recover_all, recover_interrupted, save_path,
};
pub use vault::{
    MemoryVault, VAULT_PART, VAULT_PARTS, Vault, WindowsVault, part_name, split_parts,
};

/// Le tableau de jobs partagé de l'application (UI et outils MCP) : une file
/// bornée et un seul worker par site, pour que deux synchros d'un même site
/// ne se chevauchent jamais.
pub fn jobs() -> &'static JobBoard {
    static JOBS: std::sync::OnceLock<JobBoard> = std::sync::OnceLock::new();
    JOBS.get_or_init(JobBoard::new)
}

use std::fmt;

/// The browser identity the connectors present to the sites: a current
/// Firefox on Windows, the user's browser. One constant for every site, so
/// the sites see the same client everywhere.
pub const BROWSER_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:162.0) Gecko/20100101 Firefox/162.0";

/// The online sites the application exchanges with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Site {
    Filae,
    Geneanet,
}

impl Site {
    pub const ALL: [Site; 2] = [Site::Filae, Site::Geneanet];

    /// Key used in the `parametres` table (`connecteur.<key>.<field>`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Filae => "filae",
            Self::Geneanet => "geneanet",
        }
    }

    /// Human label, also the `base` column of `research_log`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Filae => "Filae",
            Self::Geneanet => "Geneanet",
        }
    }

    /// Windows Credential Manager service name, as the historical clients used.
    pub fn vault_service(self) -> String {
        format!("arbre-gpui {}", self.label())
    }
}

impl fmt::Display for Site {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_keys_and_labels_are_stable() {
        // These strings live in the database and the Credential Manager:
        // changing them would orphan existing sessions and links.
        assert_eq!(Site::Filae.key(), "filae");
        assert_eq!(Site::Geneanet.key(), "geneanet");
        assert_eq!(Site::Filae.vault_service(), "arbre-gpui Filae");
        assert_eq!(Site::Geneanet.vault_service(), "arbre-gpui Geneanet");
        assert_eq!(Site::ALL.len(), 2);
    }

    #[test]
    fn the_browser_identity_is_a_current_firefox() {
        assert!(BROWSER_USER_AGENT.starts_with("Mozilla/5.0 (Windows NT 10.0; Win64; x64"));
        assert!(BROWSER_USER_AGENT.contains("Gecko/20100101"));
        assert!(BROWSER_USER_AGENT.contains("Firefox/"));
        // No Chrome/Safari token: the sites must not mistake the client.
        assert!(!BROWSER_USER_AGENT.contains("Chrome/"));
        assert!(!BROWSER_USER_AGENT.contains("Safari/"));
    }
}
