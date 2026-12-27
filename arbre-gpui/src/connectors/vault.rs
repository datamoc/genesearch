//! A per-site secret vault: session cookies and tokens kept in the Windows
//! Credential Manager, cut into numbered parts because one entry holds at most
//! 2,560 bytes. Loading falls back to a single plain entry so the historical
//! layouts keep working (Filae `session-N` parts, Geneanet `username`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

/// Bytes kept in one Credential Manager entry.
pub const VAULT_PART: usize = 1000;
/// Parts per secret: 12 000 bytes covers a session cookie jar.
pub const VAULT_PARTS: usize = 12;

/// Numbered entry name of one part of a secret.
pub fn part_name(key: &str, part: usize) -> String {
    format!("{key}-{part}")
}

/// Splits a secret into the parts an entry can hold. Returns `None` when the
/// secret cannot be kept: empty, non-ASCII, or longer than all the parts.
pub fn split_parts(value: &str) -> Option<Vec<String>> {
    if value.is_empty() || !value.is_ascii() || value.len() > VAULT_PART * VAULT_PARTS {
        return None;
    }
    Some(
        (0..value.len())
            .step_by(VAULT_PART)
            .map(|start| value[start..(start + VAULT_PART).min(value.len())].to_string())
            .collect(),
    )
}

/// Optional storage for a site's secrets (session cookies, tokens). The
/// password itself is never kept, only what the site handed back.
pub trait Vault: Send {
    fn load(&self, service: &str, key: &str) -> Option<String>;
    fn store(&self, service: &str, key: &str, value: Option<&str>);
}

/// Windows Credential Manager.
pub struct WindowsVault;

impl WindowsVault {
    fn entry(service: &str, name: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(service, name).ok()
    }
}

impl Vault for WindowsVault {
    fn load(&self, service: &str, key: &str) -> Option<String> {
        let parts: String = (0..VAULT_PARTS)
            .map_while(|part| {
                Self::entry(service, &part_name(key, part))?
                    .get_password()
                    .ok()
            })
            .collect();
        if !parts.is_empty() {
            return Some(parts);
        }
        // Historical single-entry layout (Geneanet "username").
        Self::entry(service, key)?.get_password().ok()
    }

    fn store(&self, service: &str, key: &str, value: Option<&str>) {
        for part in 0..VAULT_PARTS {
            if let Some(entry) = Self::entry(service, &part_name(key, part)) {
                let _ = entry.delete_credential();
            }
        }
        if let Some(entry) = Self::entry(service, key) {
            let _ = entry.delete_credential();
        }
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return;
        };
        let Some(parts) = split_parts(value) else {
            return;
        };
        for (part, chunk) in parts.iter().enumerate() {
            if let Some(entry) = Self::entry(service, &part_name(key, part)) {
                let _ = entry.set_password(chunk);
            }
        }
    }
}

/// In-memory vault, for tests.
#[derive(Clone, Default)]
pub struct MemoryVault {
    entries: Arc<Mutex<HashMap<(String, String), String>>>,
}

impl MemoryVault {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Vault for MemoryVault {
    fn load(&self, service: &str, key: &str) -> Option<String> {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(service.to_string(), key.to_string()))
            .cloned()
    }

    fn store(&self, service: &str, key: &str, value: Option<&str>) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let name = (service.to_string(), key.to_string());
        match value.filter(|value| !value.is_empty()) {
            Some(value) => {
                entries.insert(name, value.to_string());
            }
            None => {
                entries.remove(&name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_numbered_after_the_key() {
        // The Filae client historically stored its token as `session-0..11`:
        // the generalized scheme must land on the same names.
        assert_eq!(part_name("session", 0), "session-0");
        assert_eq!(part_name("session", 11), "session-11");
    }

    #[test]
    fn split_respects_entry_limits() {
        assert_eq!(split_parts(""), None);
        assert_eq!(split_parts("é"), None);
        assert_eq!(split_parts(&"x".repeat(VAULT_PART * VAULT_PARTS + 1)), None);
        assert_eq!(split_parts("abc").unwrap(), vec!["abc".to_string()]);
        let exact = "x".repeat(VAULT_PART);
        assert_eq!(split_parts(&exact).unwrap(), vec![exact.clone()]);
        let long = "x".repeat(VAULT_PART + 1);
        let parts = split_parts(&long).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].len(), VAULT_PART);
        assert_eq!(parts[1].len(), 1);
        assert_eq!(parts.concat(), long);
        let full = "x".repeat(VAULT_PART * VAULT_PARTS);
        assert_eq!(split_parts(&full).unwrap().len(), VAULT_PARTS);
    }

    #[test]
    fn memory_vault_round_trips_and_isolates() {
        let vault = MemoryVault::new();
        assert_eq!(vault.load("arbre-gpui Filae", "session"), None);
        vault.store("arbre-gpui Filae", "session", Some("token"));
        vault.store("arbre-gpui Geneanet", "session", Some("other"));
        assert_eq!(
            vault.load("arbre-gpui Filae", "session").as_deref(),
            Some("token")
        );
        assert_eq!(
            vault.load("arbre-gpui Geneanet", "session").as_deref(),
            Some("other")
        );
        // A service and a key are one secret: no cross-talk.
        assert_eq!(vault.load("arbre-gpui Filae", "cookies"), None);
        vault.store("arbre-gpui Filae", "session", Some("new"));
        assert_eq!(
            vault.load("arbre-gpui Filae", "session").as_deref(),
            Some("new")
        );
        vault.store("arbre-gpui Filae", "session", None);
        assert_eq!(vault.load("arbre-gpui Filae", "session"), None);
        vault.store("arbre-gpui Filae", "session", Some(""));
        assert_eq!(vault.load("arbre-gpui Filae", "session"), None);
    }
}
