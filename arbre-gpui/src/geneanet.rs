//! Direct Geneanet connector for arbre-gpui.
//!
//! Uses a standard browser User-Agent header (configurable) and respects strict
//! pacing between requests. Passwords are never persisted in plain text; session
//! state is kept in memory or in the Windows Credential Manager via `keyring`.
//! Any captcha, anti-bot challenge, HTTP 429 or blocked page stops the client
//! immediately.
#![allow(dead_code)] // Ready to be wired into a dedicated UI panel like `ui/filae_ui.rs`.

use std::{
    fmt, fs,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

use ureq::{Agent, Body, http::Response};

/// Default browser User-Agent sent to Geneanet.
pub const DEFAULT_BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const SITE: &str = "https://www.geneanet.org";
const GW: &str = "https://gw.geneanet.org";
const DEFAULT_PACE: Duration = Duration::from_secs(2);
/// Recommended pacing between batch file downloads/uploads on Geneanet.
pub const BATCH_MEDIA_PACE: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: u32 = 8;
const MAX_BODY: u64 = 16 * 1024 * 1024;
const VAULT_SERVICE: &str = "arbre-gpui Geneanet";

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Geneanet asks to stop, shows a captcha, or rate-limits (HTTP 429).
    Stopped(String),
    /// The session is not authenticated or has expired.
    SignedOut,
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped(reason) => write!(
                out,
                "{reason} Le connecteur Geneanet s’est arrêté : vérifiez votre compte dans le navigateur."
            ),
            Self::SignedOut => write!(out, "La session Geneanet est terminée : reconnectez-vous."),
            Self::Other(message) => write!(out, "{message}"),
        }
    }
}

pub type Outcome<T> = Result<T, Failure>;

/// Optional storage for the Geneanet account login (never stores the password in plain text).
pub trait Vault: Send {
    fn load(&self, key: &str) -> Option<String>;
    fn store(&self, key: &str, value: Option<&str>);
}

pub struct WindowsVault;

impl WindowsVault {
    fn entry(key: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(VAULT_SERVICE, key).ok()
    }
}

impl Vault for WindowsVault {
    fn load(&self, key: &str) -> Option<String> {
        Self::entry(key)?.get_password().ok()
    }

    fn store(&self, key: &str, value: Option<&str>) {
        let Some(entry) = Self::entry(key) else {
            return;
        };
        match value.filter(|v| !v.is_empty()) {
            Some(val) => {
                let _ = entry.set_password(val);
            }
            None => {
                let _ = entry.delete_credential();
            }
        }
    }
}

pub struct Client {
    agent: Agent,
    user_agent: String,
    site: String,
    gw: String,
    pace: Duration,
    last: Option<Instant>,
    logged_in: bool,
    vault: Box<dyn Vault>,
}

impl Client {
    pub fn new() -> Self {
        Self::with(
            SITE,
            GW,
            DEFAULT_BROWSER_USER_AGENT,
            DEFAULT_PACE,
            Box::new(WindowsVault),
        )
    }

    pub fn with_batch_pace() -> Self {
        Self::with(
            SITE,
            GW,
            DEFAULT_BROWSER_USER_AGENT,
            BATCH_MEDIA_PACE,
            Box::new(WindowsVault),
        )
    }

    pub fn with(
        site: &str,
        gw: &str,
        user_agent: &str,
        pace: Duration,
        vault: Box<dyn Vault>,
    ) -> Self {
        let config = Agent::config_builder()
            .max_redirects(MAX_REDIRECTS)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Self {
            agent: config.into(),
            user_agent: user_agent.to_string(),
            site: site.trim_end_matches('/').to_string(),
            gw: gw.trim_end_matches('/').to_string(),
            pace,
            last: None,
            logged_in: false,
            vault,
        }
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    pub fn is_marked_logged_in(&self) -> bool {
        self.logged_in
    }

    pub fn remember_login(&self, username: Option<&str>) {
        self.vault.store("username", username);
    }

    pub fn remembered_login(&self) -> Option<String> {
        self.vault.load("username")
    }

    fn wait_pace(&mut self) {
        if let Some(last) = self.last {
            let elapsed = last.elapsed();
            if elapsed < self.pace {
                std::thread::sleep(self.pace - elapsed);
            }
        }
        self.last = Some(Instant::now());
    }

    fn get_text(&mut self, url: &str) -> Outcome<(u16, String)> {
        self.wait_pace();
        let response = self
            .agent
            .get(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept-Language", "fr-FR,fr;q=0.9")
            .call()
            .map_err(|err| Failure::Other(format!("Requête Geneanet impossible : {err}")))?;
        read_text_response(response)
    }

    /// Standard login/password sign-in through Geneanet's login form.
    /// The password is only sent over TLS and never saved on disk.
    pub fn login(&mut self, username: &str, password: &str) -> Outcome<()> {
        if username.trim().is_empty() || password.is_empty() {
            return Err(Failure::Other(
                "Identifiant et mot de passe Geneanet requis.".to_string(),
            ));
        }

        let login_url = format!("{}/connexion/", self.site);
        let (status, html) = self.get_text(&login_url)?;
        if let Some(reason) = detect_block(status, &html) {
            return Err(Failure::Stopped(reason));
        }

        let csrf = extract_csrf_token(&html);
        self.wait_pace();
        let mut form: Vec<(&str, &str)> = vec![
            ("_username", username.trim()),
            ("_password", password),
            ("_remember_me", "off"),
        ];
        if let Some(ref token) = csrf {
            form.push(("_csrf_token", token.as_str()));
        }

        let response = self
            .agent
            .post(&format!("{}/connexion/login_check", self.site))
            .header("User-Agent", &self.user_agent)
            .header("Accept-Language", "fr-FR,fr;q=0.9")
            .send_form(form)
            .map_err(|err| Failure::Other(format!("Connexion Geneanet impossible : {err}")))?;
        let (post_status, body) = read_text_response(response)?;
        if let Some(reason) = detect_block(post_status, &body) {
            return Err(Failure::Stopped(reason));
        }

        if looks_signed_out(&body) {
            self.logged_in = false;
            return Err(Failure::SignedOut);
        }
        self.logged_in = true;
        Ok(())
    }

    pub fn fetch_my_tree(&mut self) -> Outcome<String> {
        let (status, body) = self.get_text(&format!("{}/my-tree/", self.gw))?;
        check_auth_and_block(status, &body)?;
        Ok(body)
    }

    pub fn fetch_export_page(&mut self) -> Outcome<String> {
        let (status, body) = self.get_text(&format!("{}/my-tree/operations/export", self.gw))?;
        check_auth_and_block(status, &body)?;
        Ok(body)
    }

    pub fn fetch_indices_page(&mut self) -> Outcome<String> {
        let (status, body) = self.get_text(&format!("{}/compare/indices", self.site))?;
        check_auth_and_block(status, &body)?;
        Ok(body)
    }

    pub fn fetch_media_deposits_page(&mut self) -> Outcome<String> {
        let (status, body) = self.get_text(&format!("{}/media/manager/deposits", self.site))?;
        check_auth_and_block(status, &body)?;
        Ok(body)
    }

    /// Downloads a binary document to `dest`, respecting the configured pacing.
    pub fn download_file(&mut self, url: &str, dest: &Path) -> Outcome<u64> {
        self.wait_pace();
        let response = self
            .agent
            .get(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept-Language", "fr-FR,fr;q=0.9")
            .call()
            .map_err(|err| Failure::Other(format!("Téléchargement impossible : {err}")))?;
        let status = response.status().as_u16();
        if status == 429 {
            return Err(Failure::Stopped(
                "Limite de requêtes atteinte (HTTP 429).".to_string(),
            ));
        }
        if status == 401 || status == 403 {
            return Err(Failure::SignedOut);
        }
        if status >= 400 {
            return Err(Failure::Other(format!("Erreur HTTP {status} pour {url}")));
        }

        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_BODY)
            .read_to_end(&mut bytes)
            .map_err(|err| Failure::Other(format!("Lecture réponse impossible : {err}")))?;

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| Failure::Other(format!("Création dossier impossible : {err}")))?;
        }
        fs::write(dest, &bytes)
            .map_err(|err| Failure::Other(format!("Écriture fichier impossible : {err}")))?;
        Ok(bytes.len() as u64)
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

fn read_text_response(response: Response<Body>) -> Outcome<(u16, String)> {
    let status = response.status().as_u16();
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_BODY)
        .read_to_string(&mut text)
        .map_err(|err| Failure::Other(format!("Lecture HTML impossible : {err}")))?;
    Ok((status, text))
}

fn check_auth_and_block(status: u16, body: &str) -> Outcome<()> {
    if let Some(reason) = detect_block(status, body) {
        return Err(Failure::Stopped(reason));
    }
    if status == 401 || looks_signed_out(body) {
        return Err(Failure::SignedOut);
    }
    if status >= 400 {
        return Err(Failure::Other(format!("Erreur HTTP {status}")));
    }
    Ok(())
}

/// Detects rate limits, captchas or anti-bot gates in an HTTP response.
pub fn detect_block(status: u16, body: &str) -> Option<String> {
    if status == 429 {
        return Some("Limite de requêtes atteinte (HTTP 429).".to_string());
    }
    let lower = body.to_ascii_lowercase();
    if lower.contains("g-recaptcha")
        || lower.contains("hcaptcha")
        || lower.contains("cf-turnstile")
        || lower.contains("anubis")
        || lower.contains("vérifiez que vous êtes humain")
    {
        return Some("Vérification humaine / captcha détecté sur Geneanet.".to_string());
    }
    None
}

fn looks_signed_out(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("name=\"_password\"") && lower.contains("connexion")
}

/// Extracts a Symfony/Geneanet `_csrf_token` hidden input value from HTML.
pub fn extract_csrf_token(html: &str) -> Option<String> {
    let marker = "name=\"_csrf_token\"";
    let start = html.find(marker)?;
    let slice = &html[start..];
    let val_marker = "value=\"";
    let vstart = slice.find(val_marker)? + val_marker.len();
    let rest = &slice[vstart..];
    let vend = rest.find('"')?;
    let token = &rest[..vend];
    (!token.is_empty()).then(|| token.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    struct MemoryVault(Arc<Mutex<HashMap<String, String>>>);

    impl Vault for MemoryVault {
        fn load(&self, key: &str) -> Option<String> {
            self.0.lock().ok()?.get(key).cloned()
        }

        fn store(&self, key: &str, value: Option<&str>) {
            if let Ok(mut map) = self.0.lock() {
                match value {
                    Some(v) => {
                        map.insert(key.to_string(), v.to_string());
                    }
                    None => {
                        map.remove(key);
                    }
                }
            }
        }
    }

    #[test]
    fn default_user_agent_looks_like_desktop_browser() {
        assert!(DEFAULT_BROWSER_USER_AGENT.starts_with("Mozilla/5.0"));
        assert!(DEFAULT_BROWSER_USER_AGENT.contains("Chrome/"));
        assert!(DEFAULT_BROWSER_USER_AGENT.contains("Safari/"));
    }

    #[test]
    fn extracts_csrf_token_from_login_form() {
        let html = r#"<form><input type="hidden" name="_csrf_token" value="abc123-xyz"></form>"#;
        assert_eq!(extract_csrf_token(html).as_deref(), Some("abc123-xyz"));
        assert_eq!(extract_csrf_token("<form></form>"), None);
    }

    #[test]
    fn detects_rate_limit_and_captcha() {
        assert!(detect_block(429, "too many").is_some());
        assert!(detect_block(200, "<div class='g-recaptcha'></div>").is_some());
        assert!(detect_block(200, "<div id='anubis'></div>").is_some());
        assert!(detect_block(200, "<html><body>OK</body></html>").is_none());
    }

    #[test]
    fn vault_remembers_and_clears_username() {
        let store = Arc::new(Mutex::new(HashMap::new()));
        let client = Client::with(
            SITE,
            GW,
            DEFAULT_BROWSER_USER_AGENT,
            Duration::from_millis(0),
            Box::new(MemoryVault(store)),
        );
        assert_eq!(client.remembered_login(), None);
        client.remember_login(Some("annesso"));
        assert_eq!(client.remembered_login().as_deref(), Some("annesso"));
        client.remember_login(None);
        assert_eq!(client.remembered_login(), None);
    }

    #[test]
    fn empty_credentials_rejected_before_network() {
        let store = Arc::new(Mutex::new(HashMap::new()));
        let mut client = Client::with(
            SITE,
            GW,
            DEFAULT_BROWSER_USER_AGENT,
            Duration::from_millis(0),
            Box::new(MemoryVault(store)),
        );
        assert!(matches!(client.login("", "secret"), Err(Failure::Other(_))));
        assert!(matches!(
            client.login("annesso", ""),
            Err(Failure::Other(_))
        ));
    }
}
