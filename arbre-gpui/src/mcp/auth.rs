//! Jeton d'authentification du serveur MCP : génération aléatoire, stockage
//! (coffre Windows via `connectors::vault`, fichier à côté de la base),
//! vérification à temps constant et extraction de l'en-tête Bearer.

use std::path::Path;

use anyhow::{Context, Result};
use axum::http::HeaderMap;
use constant_time_eq::constant_time_eq;

use crate::connectors::{Vault, WindowsVault};

/// Service du coffre Windows pour le jeton MCP.
pub const SERVICE: &str = "arbre-gpui";
/// Clé du jeton dans le coffre.
pub const KEY: &str = "mcp-token";
/// Fichier du jeton, à côté de la base (non commité, voir .gitignore).
pub const TOKEN_FILE: &str = "arbre-gpui.mcp-token";

/// Génère un jeton de 32 octets aléatoires, encodé en hexadécimal (64 caractères).
pub fn generate_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).context("génération aléatoire du jeton MCP")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Charge le jeton (coffre Windows, puis fichier à côté de la base) ou en crée
/// un nouveau, stocké aux deux endroits.
pub fn load_or_create(db_folder: &Path) -> Result<String> {
    let vault = WindowsVault;
    if let Some(token) = vault.load(SERVICE, KEY) {
        return Ok(token);
    }
    let file = db_folder.join(TOKEN_FILE);
    if let Ok(raw) = std::fs::read_to_string(&file) {
        let token = raw.trim().to_string();
        if !token.is_empty() {
            vault.store(SERVICE, KEY, Some(&token));
            return Ok(token);
        }
    }
    let token = generate_token()?;
    vault.store(SERVICE, KEY, Some(&token));
    std::fs::write(&file, &token)
        .with_context(|| format!("écriture du jeton dans {}", file.display()))?;
    Ok(token)
}

/// Comparaison à temps constant du jeton fourni avec le jeton attendu.
pub fn verify(expected: &str, provided: &str) -> bool {
    constant_time_eq(expected.as_bytes(), provided.as_bytes())
}

/// Extrait le jeton de l'en-tête `Authorization: Bearer …`.
pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    value
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jeton_genere_est_hex_64_caracteres() {
        let token = generate_token().unwrap();
        assert_eq!(token.len(), 64);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn deux_jetons_successifs_different() {
        assert_ne!(generate_token().unwrap(), generate_token().unwrap());
    }

    #[test]
    fn verification_accepte_le_bon_jeton_et_refuse_les_autres() {
        let token = generate_token().unwrap();
        assert!(verify(&token, &token));
        assert!(!verify(&token, &generate_token().unwrap()));
        assert!(!verify(&token, ""));
        assert!(!verify(&token, &token.to_uppercase()));
    }

    #[test]
    fn extraction_du_jeton_bearer() {
        let mut headers = HeaderMap::new();
        assert_eq!(bearer_token(&headers), None);
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer abc123".parse().unwrap(),
        );
        assert_eq!(bearer_token(&headers), Some("abc123"));
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Basic abc123".parse().unwrap(),
        );
        assert_eq!(bearer_token(&headers), None);
    }
}
