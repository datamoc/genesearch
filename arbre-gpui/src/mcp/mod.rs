//! Serveur MCP (phase 1 : outils de lecture seule sur la base).
//!
//! Transport HTTP streamable sur 127.0.0.1 (rmcp + axum + tokio),
//! authentification par jeton Bearer (voir `auth.rs`). Le serveur démarre
//! avec l'application lorsqu'une base est ouverte et s'arrête à sa fermeture.

pub mod auth;
pub mod http;
pub mod server;
pub mod tools;

use std::path::Path;

use anyhow::Result;

pub use http::McpHandle;

/// Port par défaut du serveur MCP (surchargeable par `ARBRE_MCP_PORT`).
pub const PORT_DEFAUT: u16 = 8765;

/// Démarre le serveur MCP pour la base donnée : charge ou crée le jeton,
/// lie le port loopback et lance le thread de service.
pub fn start(db_path: &Path) -> Result<McpHandle> {
    let port = std::env::var("ARBRE_MCP_PORT")
        .ok()
        .and_then(|valeur| valeur.parse().ok())
        .unwrap_or(PORT_DEFAUT);
    let dossier = crate::database_folder(db_path);
    let jeton = auth::load_or_create(dossier)?;
    let handle = http::start(db_path.to_path_buf(), jeton, port)?;
    eprintln!(
        "Serveur MCP actif sur http://127.0.0.1:{port}/mcp \
         (jeton : {}/{})",
        dossier.display(),
        auth::TOKEN_FILE
    );
    Ok(handle)
}
