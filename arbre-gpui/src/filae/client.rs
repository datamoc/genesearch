//! Direct Filae client: sign-in, then one request for each action of the person.
//!
//! It sends a browser User-Agent, as its user chose, and never works around a
//! refusal. A warning, a
//! suspension, a captcha or a blocked page ends the session at once.

use std::{
    fmt,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ureq::{Agent, Body, http::Response};

use crate::connectors::{Site, Vault, WindowsVault};

const CONNECT: &str = "https://connect.filae.com";
const SITE: &str = "https://www.filae.com";
const CLIENT_ID: &str = "filaereact";
const SCOPE: &str = "openid profile email offline_access";
const USER_AGENT: &str = crate::connectors::BROWSER_USER_AGENT;
const PACE: Duration = Duration::from_secs(1);
/// One document (download or upload) every 10 seconds: the pace the user
/// confirmed on 2026-12-31, after Filae blocked the account once for excessive
/// cadence (scripts/filae-api.md §1). Every document transfer must pass
/// through `wait_document`.
pub const DOCUMENT_PACE: Duration = Duration::from_secs(10);
const MAX_REDIRECTS: usize = 8;
const MAX_BODY: u64 = 8 * 1024 * 1024;
/// An act image can be a large scan.
const MAX_IMAGE: u64 = 64 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Filae asks to stop, or wants a human in a browser: nothing more is sent.
    Stopped(String),
    /// Suspension/arrêt demandé par l'utilisateur via l'application ou MCP.
    Control(String),
    /// The session has ended: sign in again.
    SignedOut,
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped(reason) => write!(
                out,
                "{reason} Le connecteur s’est arrêté : ouvrez Filae dans votre navigateur avant de vous reconnecter."
            ),
            Self::Control(message) => out.write_str(message),
            Self::SignedOut => write!(out, "La session Filae est terminée : reconnectez-vous."),
            Self::Other(message) => write!(out, "{message}"),
        }
    }
}

type Outcome<T> = Result<T, Failure>;

/// The refresh token is kept in the connectors' shared vault, under the
/// service and key that name the historical `session-N` parts: sessions
/// stored by the previous client keep working.
const VAULT_KEY: &str = "session";

fn vault_service() -> String {
    Site::Filae.vault_service()
}

struct Access {
    token: String,
    until: Instant,
}

pub struct Client {
    agent: Agent,
    connect: String,
    site: String,
    pace: Duration,
    last: Option<Instant>,
    document_pace: Duration,
    last_document: Option<Instant>,
    access: Option<Access>,
    vault: Box<dyn Vault>,
}

impl Client {
    pub fn new() -> Self {
        Self::with(CONNECT, SITE, PACE, DOCUMENT_PACE, Box::new(WindowsVault))
    }

    pub(crate) fn with(
        connect: &str,
        site: &str,
        pace: Duration,
        document_pace: Duration,
        vault: Box<dyn Vault>,
    ) -> Self {
        Self {
            agent: agent(),
            connect: connect.to_string(),
            site: site.to_string(),
            pace,
            last: None,
            document_pace,
            last_document: None,
            access: None,
            vault,
        }
    }

    pub fn signed_in(&self) -> bool {
        self.access.is_some()
    }

    pub fn sign_out(&mut self) {
        self.access = None;
        self.vault.store(&vault_service(), VAULT_KEY, None);
        // The cookies go with the agent.
        self.agent = agent();
    }

    /// Opens the session kept from the previous launch, if there is one.
    pub fn resume(&mut self) -> Outcome<bool> {
        let Some(token) = self.vault.load(&vault_service(), VAULT_KEY) else {
            return Ok(false);
        };
        match self.exchange(&[
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT_ID),
            ("refresh_token", &token),
        ]) {
            Ok(()) => Ok(true),
            Err(Failure::SignedOut) => {
                self.sign_out();
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    pub fn sign_in(&mut self, email: &str, password: &str) -> Outcome<()> {
        self.sign_out();
        let verifier = random_text()?;
        let state = random_text()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let callback = format!("{SITE}/authentication/callback");
        let authorize = format!(
            "{}/connect/authorize?client_id={CLIENT_ID}&response_type=code&redirect_uri={}&scope={}&state={state}&code_challenge={challenge}&code_challenge_method=S256",
            self.connect,
            encode(&callback),
            encode(SCOPE),
        );
        // Shows the sign-in page, which sets the cookies.
        let first = self.follow(&authorize, &callback)?;
        let code = match first {
            Some(address) => address,
            None => {
                self.wait()?;
                let response = self
                    .agent
                    .post(format!("{}/account/login", self.connect))
                    .header("X-Requested-With", "XMLHttpRequest")
                    .send_form([
                        ("Email", email.trim().to_lowercase().as_str()),
                        ("Password", password),
                        ("RememberLogin", "false"),
                        ("RecaptchaResponseToken", ""),
                    ])
                    .map_err(network)?;
                let answer = self.json(response)?;
                if answer["showCaptcha"] == json!(true) {
                    return Err(self.stop("Filae demande un captcha."));
                }
                if answer["success"] != json!(true) {
                    return Err(Failure::Other(
                        answer["error"]
                            .as_str()
                            .filter(|message| !message.is_empty())
                            .unwrap_or("Filae a refusé la connexion.")
                            .to_string(),
                    ));
                }
                self.follow(&authorize, &callback)?.ok_or_else(|| {
                    Failure::Other(
                        "Filae attend une étape de plus : connectez-vous une fois dans votre navigateur."
                            .to_string(),
                    )
                })?
            }
        };
        if parameter(&code, "state").as_deref() != Some(state.as_str()) {
            return Err(Failure::Other(
                "Réponse de connexion inattendue de Filae.".to_string(),
            ));
        }
        let code = parameter(&code, "code").ok_or_else(|| {
            Failure::Other("Filae n’a pas donné d’autorisation de connexion.".to_string())
        })?;
        self.exchange(&[
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT_ID),
            ("redirect_uri", &callback),
            ("code", &code),
            ("code_verifier", &verifier),
        ])
    }

    /// Follows the redirections of the sign-in until `callback`, which is not
    /// requested: its address holds the authorization. `None`: a page is shown.
    fn follow(&mut self, start: &str, callback: &str) -> Outcome<Option<String>> {
        let mut address = start.to_string();
        for _ in 0..MAX_REDIRECTS {
            // Credentials and cookies stay with the sign-in server.
            if !address.starts_with(&format!("{}/", self.connect)) {
                return Err(Failure::Other(
                    "La connexion renvoie vers un autre site : abandon.".to_string(),
                ));
            }
            self.wait()?;
            let response = self.agent.get(&address).call().map_err(network)?;
            self.check(&response)?;
            if !response.status().is_redirection() {
                return Ok(None);
            }
            let next = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            address = if next.starts_with('/') && !next.starts_with("//") {
                format!("{}{next}", self.connect)
            } else {
                next.to_string()
            };
            if address
                .strip_prefix(callback)
                .is_some_and(|rest| rest.starts_with('?'))
            {
                return Ok(Some(address));
            }
        }
        Err(Failure::Other(
            "Trop de redirections pendant la connexion.".to_string(),
        ))
    }

    fn exchange(&mut self, form: &[(&str, &str)]) -> Outcome<()> {
        self.wait()?;
        let response = self
            .agent
            .post(format!("{}/connect/token", self.connect))
            .send_form(form.iter().copied())
            .map_err(network)?;
        if response.status() == 400 {
            return Err(Failure::SignedOut);
        }
        let answer = self.json(response)?;
        let token = answer["access_token"]
            .as_str()
            .ok_or_else(|| Failure::Other("Filae n’a pas ouvert de session.".to_string()))?;
        let seconds = answer["expires_in"].as_u64().unwrap_or(300);
        self.access = Some(Access {
            token: token.to_string(),
            until: Instant::now() + Duration::from_secs(seconds.saturating_sub(30)),
        });
        if let Some(refresh) = answer["refresh_token"].as_str() {
            self.vault.store(&vault_service(), VAULT_KEY, Some(refresh));
        }
        Ok(())
    }

    fn bearer(&mut self) -> Outcome<String> {
        crate::connectors::checkpoint(Site::Filae)
            .map_err(|error| Failure::Control(error.to_string()))?;
        let expired = match &self.access {
            None => return Err(Failure::SignedOut),
            Some(access) => access.until <= Instant::now(),
        };
        if expired && !self.resume()? {
            return Err(Failure::SignedOut);
        }
        self.access
            .as_ref()
            .map(|access| format!("Bearer {}", access.token))
            .ok_or(Failure::SignedOut)
    }

    /// `path` starts after `/api2/`.
    pub fn get(&mut self, path: &str) -> Outcome<Value> {
        let bearer = self.bearer()?;
        self.wait()?;
        let response = self
            .agent
            .get(format!("{}/api2/{path}", self.site))
            .header("Authorization", bearer)
            .call()
            .map_err(network)?;
        self.json(response)
    }

    pub fn post(&mut self, path: &str, body: &Value) -> Outcome<()> {
        let bearer = self.bearer()?;
        self.wait()?;
        let response = self
            .agent
            .post(format!("{}/api2/{path}", self.site))
            .header("Authorization", bearer)
            .send_json(body)
            .map_err(network)?;
        self.check(&response)
    }

    /// POST qui attend un corps JSON en réponse (`searchResult/ViewerDetails`,
    /// par exemple — un POST en lecture, voir scripts/filae-api.md §3.3).
    pub fn post_json(&mut self, path: &str, body: &Value) -> Outcome<Value> {
        let bearer = self.bearer()?;
        self.wait()?;
        let response = self
            .agent
            .post(format!("{}/api2/{path}", self.site))
            .header("Authorization", bearer)
            .send_json(body)
            .map_err(network)?;
        self.json(response)
    }

    /// Télécharge l'image pleine résolution d'un acte via l'export du serveur
    /// IIP (`/iipsrv?FIF={image}&CVT=jpeg` — scripts/filae-api.md §3.3).
    /// C'est le transfert du document : cadencé par `wait_document`.
    pub fn get_act_image(&mut self, image: &str) -> Outcome<Vec<u8>> {
        self.get_bytes(&format!("{}/iipsrv?FIF={image}&CVT=jpeg", self.site))
    }

    /// Envoie une image de document pour une personne :
    /// POST /api2/tree/media/content (multipart/form-data, champ `files`)
    /// avec les paramètres de requête filaeDocId, linkedEventId et
    /// isProfilePhoto — scripts/filae-api.md §3.4. `linked_event_id` est
    /// l'identifiant NUMÉRIQUE de l'événement (un guid est refusé en 400,
    /// validé en réel le 31/12/2026).
    /// C'est un transfert de document (un envoi) : cadencé par `wait_document`.
    /// Retourne la réponse de Filae (`items[0].inputId` identifie le média).
    pub fn upload_media(
        &mut self,
        person_guid: &str,
        linked_event_id: Option<i64>,
        is_profile_photo: bool,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> Outcome<Value> {
        let bearer = self.bearer()?;
        self.wait_document()?;
        let boundary = format!("----arbregpui{}", random_text()?);
        // Nom de fichier sûr pour l'en-tête Content-Disposition.
        let safe_name: String = filename
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._- ".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let mut body = Vec::with_capacity(bytes.len() + 512);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{safe_name}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut url = format!(
            "{}/api2/tree/media/content?filaeDocId={person_guid}&isProfilePhoto={is_profile_photo}",
            self.site
        );
        if let Some(event) = linked_event_id {
            url.push_str(&format!("&linkedEventId={event}"));
        }
        let response = self
            .agent
            .post(url)
            .header("Authorization", bearer)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .send(&body[..])
            .map_err(network)?;
        self.json(response)
    }

    /// Métadonnées d'un média : POST /tree/media/media?filaeDocId={personne}
    /// (`addMedia` du dialogue « Documents » de la fiche individuelle — corps
    /// relevé dans le bundle ViewIndividualSheet le 31/12/2026,
    /// scripts/filae-api.md §3.4) : mediaId, mediaGuid, title, description,
    /// webAddress, isSource, events:[{eventId}], personGuid, mediaTypeId,
    /// isProfilePhoto. Sert à marquer explicitement un média uploadé comme
    /// source et à lui donner un titre lisible (l'upload seul garde le nom
    /// de fichier comme titre).
    pub fn add_media(&mut self, person_guid: &str, body: &Value) -> Outcome<Value> {
        let bearer = self.bearer()?;
        self.wait()?;
        let response = self
            .agent
            .post(format!(
                "{}/api2/tree/media/media?filaeDocId={person_guid}",
                self.site
            ))
            .header("Authorization", bearer)
            .send_json(body)
            .map_err(network)?;
        self.json(response)
    }

    /// Une page de la liste des personnes de l'arbre :
    /// GET /api2/tree/person/list (scripts/filae-api.md §3.2), avec les
    /// filtres par défaut relevés dans le bundle (Index=AZ, PersonType=All,
    /// SortDirection=ASC, SortBy=LastName) — sans eux la réponse est vide.
    /// `treeGuid` est le paramètre accepté (`gedcomId` est refusé en 400) ;
    /// la taille de page est plafonnée à 200 par le site. Lecture simple :
    /// cadencée par `wait` (une requête par seconde), pas un transfert de
    /// document. Réponse : tableau brut, parsé par `matching`.
    pub fn list_tree_persons(
        &mut self,
        tree_guid: &str,
        page: usize,
        page_size: usize,
    ) -> Outcome<Value> {
        self.get(&format!(
            "tree/person/list?treeGuid={tree_guid}&LastNameOrSosa=&FirstName=&EventTags=&PersonTags=&Index=AZ&PersonType=All&PageSize={page_size}&PageNumber={page}&SortDirection=ASC&SortBy=LastName"
        ))
    }

    /// Downloads a binary document (an act image). The address must stay on
    /// the site — the bearer is never sent to another host — and one document
    /// is transferred every `document_pace`, the pace the user confirmed.
    pub fn get_bytes(&mut self, url: &str) -> Outcome<Vec<u8>> {
        if !url.starts_with(&format!("{}/", self.site)) {
            return Err(Failure::Other(
                "Ce n’est pas l’adresse d’un document de Filae.".to_string(),
            ));
        }
        let bearer = self.bearer()?;
        self.wait_document()?;
        let mut response = self
            .agent
            .get(url)
            .header("Authorization", bearer)
            .call()
            .map_err(network)?;
        self.check(&response)?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_IMAGE)
            .read_to_vec()
            .map_err(network)?;
        // A control page answers 200 with HTML: never save it as an image.
        if bytes.first() == Some(&b'<') {
            return Err(self.stop("Filae a répondu par une page de contrôle."));
        }
        Ok(bytes)
    }

    fn json(&mut self, mut response: Response<Body>) -> Outcome<Value> {
        // Corps lu avant le statut : les erreurs 4xx de Filae expliquent leur
        // refus dans le corps, et ce texte aide au diagnostic.
        let anti_theft = response
            .headers()
            .get("x-anti-theft-level")
            .is_some_and(|level| level != "0");
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map_err(network)?;
        self.check_status(status, anti_theft, &text)?;
        if text.trim_start().starts_with('<') {
            return Err(self.stop("Filae a répondu par une page de contrôle."));
        }
        serde_json::from_str(&text)
            .map_err(|_| Failure::Other("Réponse illisible de Filae.".to_string()))
    }

    fn check(&mut self, response: &Response<Body>) -> Outcome<()> {
        let anti_theft = response
            .headers()
            .get("x-anti-theft-level")
            .is_some_and(|level| level != "0");
        self.check_status(response.status().as_u16(), anti_theft, "")
    }

    fn check_status(&mut self, status: u16, anti_theft: bool, corps: &str) -> Outcome<()> {
        if anti_theft {
            return Err(self.stop("Filae signale une utilisation inhabituelle du compte."));
        }
        match status {
            401 => {
                self.access = None;
                Err(Failure::SignedOut)
            }
            403 | 429 => Err(self.stop("Filae a refusé la demande.")),
            status @ 400.. => {
                let extrait: String = corps.trim().chars().take(300).collect();
                if extrait.is_empty() {
                    Err(Failure::Other(format!("Erreur {status} de Filae.")))
                } else {
                    Err(Failure::Other(format!(
                        "Erreur {status} de Filae : {extrait}"
                    )))
                }
            }
            _ => Ok(()),
        }
    }

    /// Forgets the session, so that only the person can start again.
    fn stop(&mut self, reason: &str) -> Failure {
        self.sign_out();
        Failure::Stopped(reason.to_string())
    }

    fn wait(&mut self) -> Outcome<()> {
        if let Some(last) = self.last {
            std::thread::sleep(self.pace.saturating_sub(last.elapsed()));
        }
        crate::connectors::checkpoint(Site::Filae)
            .map_err(|error| Failure::Control(error.to_string()))?;
        self.last = Some(Instant::now());
        Ok(())
    }

    /// The pace between two document transfers (downloads today, uploads
    /// tomorrow): one document every `document_pace`.
    fn wait_document(&mut self) -> Outcome<()> {
        if let Some(last) = self.last_document {
            std::thread::sleep(self.document_pace.saturating_sub(last.elapsed()));
        }
        crate::connectors::checkpoint(Site::Filae)
            .map_err(|error| Failure::Control(error.to_string()))?;
        self.last_document = Some(Instant::now());
        Ok(())
    }
}

fn agent() -> Agent {
    Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .https_only(!cfg!(test))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .into()
}

/// The error may quote an address, never what was typed.
fn network(error: ureq::Error) -> Failure {
    Failure::Other(format!("Filae est injoignable : {error}"))
}

fn random_text() -> Outcome<String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| Failure::Other("Aucune source de hasard disponible.".to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = (bytes[index] == b'%')
            .then(|| text.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(hex.unwrap_or(bytes[index]));
        index += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parameter(address: &str, name: &str) -> Option<String> {
    address
        .split_once('?')?
        .1
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| decode(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    struct Memory(Arc<Mutex<Option<String>>>);

    impl Vault for Memory {
        fn load(&self, _service: &str, _key: &str) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
        fn store(&self, _service: &str, _key: &str, token: Option<&str>) {
            *self.0.lock().unwrap() = token.map(str::to_string);
        }
    }

    type Seen = Arc<Mutex<Vec<String>>>;

    /// A false Filae: `answer` turns a request into a status, headers and a body.
    fn server(answer: fn(&str, usize) -> (u16, String, String)) -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let seen = Seen::default();
        let kept = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let size = stream.read(&mut buffer).unwrap_or(0);
                    request.extend_from_slice(&buffer[..size]);
                    let text = String::from_utf8_lossy(&request);
                    let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                        let length = head
                            .lines()
                            .filter_map(|line| line.split_once(": "))
                            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .and_then(|(_, value)| value.parse().ok())
                            .unwrap_or(0);
                        body.len() >= length
                    });
                    if complete || size == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                let mut kept = kept.lock().unwrap();
                let (status, headers, body) = answer(&text, kept.len());
                kept.push(text);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (address, seen)
    }

    fn client(address: &str, vault: &Memory) -> Client {
        Client::with(
            address,
            address,
            Duration::ZERO,
            Duration::ZERO,
            Box::new(vault.clone()),
        )
    }

    fn sign_in_server(request: &str, _: usize) -> (u16, String, String) {
        let none = String::new();
        if request.starts_with("GET /connect/authorize") {
            if !request.to_lowercase().contains("cookie: session=") {
                return (302, "location: /account/login?ReturnUrl=x\r\n".into(), none);
            }
            let state = parameter(request.split(' ').nth(1).unwrap(), "state").unwrap();
            return (
                302,
                format!("location: {SITE}/authentication/callback?code=c%2B1&state={state}\r\n"),
                none,
            );
        }
        if request.starts_with("POST /account/login") {
            return if request.contains("Password=bon") {
                (
                    200,
                    "set-cookie: session=1; path=/\r\n".into(),
                    r#"{"success":true}"#.into(),
                )
            } else if request.contains("Password=robot") {
                (200, none, r#"{"success":false,"showCaptcha":true}"#.into())
            } else {
                (
                    200,
                    none,
                    r#"{"success":false,"error":"Mot de passe incorrect"}"#.into(),
                )
            };
        }
        if request.starts_with("POST /connect/token") {
            return (
                200,
                none,
                r#"{"access_token":"jeton","refresh_token":"suite","expires_in":3600}"#.into(),
            );
        }
        if request.starts_with("GET /api2/") {
            return (200, none, r#"{"lu":true}"#.into());
        }
        (200, none, "page".into())
    }

    #[test]
    fn a_sign_in_opens_a_session_and_keeps_no_password() {
        let (address, seen) = server(sign_in_server);
        let vault = Memory::default();
        let mut client = client(&address, &vault);
        client.sign_in(" Nom@Exemple.fr ", "bon").unwrap();
        assert_eq!(
            vault.load("arbre-gpui Filae", "session").as_deref(),
            Some("suite")
        );
        assert_eq!(client.get("tree/person").unwrap(), json!({"lu": true}));
        let seen = seen.lock().unwrap();
        let last = seen.last().unwrap().to_lowercase();
        assert!(last.contains("authorization: bearer jeton"));
        assert!(last.contains("user-agent: mozilla/5.0"));
        let token = seen
            .iter()
            .find(|request| request.starts_with("POST /connect/token"))
            .unwrap();
        assert!(token.contains("code=c%2B1") && token.contains("code_verifier="));
        assert!(
            seen.iter()
                .any(|request| request.contains("Email=nom%40exemple.fr"))
        );
    }

    #[test]
    fn a_wrong_password_is_told_and_a_captcha_stops() {
        let (address, _) = server(sign_in_server);
        let mut client = client(&address, &Memory::default());
        assert_eq!(
            client.sign_in("a@b.fr", "faux"),
            Err(Failure::Other("Mot de passe incorrect".into()))
        );
        assert!(matches!(
            client.sign_in("a@b.fr", "robot"),
            Err(Failure::Stopped(_))
        ));
        assert!(!client.signed_in());
    }

    #[test]
    fn a_warning_ends_the_session_and_nothing_more_is_sent() {
        for answer in [
            (|_: &str, _| {
                (
                    200,
                    "x-anti-theft-level: 1\r\n".to_string(),
                    "{}".to_string(),
                )
            }) as fn(&str, usize) -> (u16, String, String),
            |_, _| (429, String::new(), "{}".to_string()),
            |_, _| (403, String::new(), String::new()),
            |_, _| (200, String::new(), "<html>contrôle</html>".to_string()),
        ] {
            let (address, seen) = server(answer);
            let vault = Memory::default();
            vault.store("arbre-gpui Filae", "session", Some("suite"));
            let mut client = client(&address, &vault);
            client.access = Some(Access {
                token: "jeton".into(),
                until: Instant::now() + Duration::from_secs(60),
            });
            assert!(matches!(client.get("a"), Err(Failure::Stopped(_))));
            assert_eq!(client.get("a"), Err(Failure::SignedOut));
            assert_eq!(client.resume(), Ok(false));
            assert_eq!(seen.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn addresses_are_encoded_and_decoded() {
        assert_eq!(encode("a b/é"), "a%20b%2F%C3%A9");
        assert_eq!(decode("a%20b%2F%C3%A9%"), "a b/é%");
        assert_eq!(parameter("x?a=1&b=2", "b").as_deref(), Some("2"));
    }
}
