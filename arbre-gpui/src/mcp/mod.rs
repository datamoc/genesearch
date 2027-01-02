//! Serveur MCP (phase 1 : outils de lecture seule sur la base).
//!
//! Transport HTTP streamable sur 127.0.0.1 (rmcp + axum + tokio),
//! authentification par jeton Bearer (voir `auth.rs`). Le serveur démarre
//! avec l'application lorsqu'une base est ouverte et reste actif jusqu'à la
//! fin du processus (le handle est conservé dans un statique : la closure de
//! démarrage GPUI n'est appelée qu'une fois puis détruite, il ne faut pas y
//! laisser vivre le handle).

mod annulation;
pub mod approbation;
mod archive_relation;
pub mod auth;
pub mod chronique;
pub mod documents;
pub mod droits;
pub mod ecriture;
pub mod edition;
pub mod fiches;
pub mod fichier_preuve;
pub mod filae;
pub mod filae_jobs;
pub mod filae_operations;
mod fusion;
pub mod graphe;
pub mod http;
mod preparation;
pub mod rapports;
pub mod server;
pub mod sync_control;
pub mod tools;
pub mod verrou;

use std::path::Path;
use std::sync::Mutex;

use anyhow::Result;

pub use http::McpHandle;

/// Port par défaut du serveur MCP (surchargeable par `ARBRE_MCP_PORT`).
pub const PORT_DEFAUT: u16 = 8765;

/// Handle du serveur en cours, conservé jusqu'à la fin du processus.
static HANDLE: Mutex<Option<McpHandle>> = Mutex::new(None);

/// Démarre le serveur MCP pour la base donnée : charge ou crée le jeton,
/// lie le port loopback et conserve le handle dans le statique `HANDLE`.
pub fn start(db_path: &Path) -> Result<()> {
    let port = std::env::var("ARBRE_MCP_PORT")
        .ok()
        .and_then(|valeur| valeur.parse().ok())
        .unwrap_or(PORT_DEFAUT);
    start_sur_port(db_path, port)
}

fn start_sur_port(db_path: &Path, port: u16) -> Result<()> {
    let dossier = crate::database_folder(db_path);
    let jeton = auth::load_or_create(dossier)?;
    let handle = http::start(db_path.to_path_buf(), jeton, port)?;
    *HANDLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    eprintln!(
        "Serveur MCP actif sur http://127.0.0.1:{port}/mcp \
         (jeton : {}/{})",
        dossier.display(),
        auth::TOKEN_FILE
    );
    Ok(())
}

/// Arrête le serveur (utilisé par les tests ; en production le serveur vit
/// jusqu'à la fin du processus).
#[cfg(test)]
pub fn stop_pour_test() {
    if let Some(handle) = HANDLE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        drop(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_serveur_reste_actif_tant_que_le_handle_est_conserve() {
        let chemin =
            std::env::temp_dir().join(format!("arbre-mcp-mod-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&chemin);
        std::fs::File::create(&chemin).unwrap();
        // Plage disjointe de celle du test HTTP de http.rs (20000..30000).
        let port = 30000 + (std::process::id() % 1000) as u16;

        // Premier démarrage : ok.
        start_sur_port(&chemin, port).unwrap();
        // Second démarrage sur le même port : échoue, preuve que le premier
        // serveur est toujours actif (le handle est bien conservé).
        assert!(start_sur_port(&chemin, port).is_err());

        stop_pour_test();
        // Après arrêt, le port est de nouveau libre.
        start_sur_port(&chemin, port).unwrap();
        stop_pour_test();
        let _ = std::fs::remove_file(&chemin);
        let _ = std::fs::remove_file(crate::database_folder(&chemin).join(auth::TOKEN_FILE));
    }
}
