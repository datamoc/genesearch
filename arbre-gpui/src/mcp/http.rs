//! Serveur HTTP du MCP : listener loopback, runtime tokio dédié, routeur axum
//! avec middleware d'authentification par jeton, service streamable rmcp,
//! arrêt propre. Le thread est détaché de l'UI GPUI.

use std::{net::SocketAddr, path::PathBuf, sync::Arc, thread::JoinHandle};

use anyhow::{Context, Result};
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{Request, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};

use crate::mcp::{auth, server::ArbreMcp};

/// Handle du serveur MCP : l'arrêt se fait par `stop()` ou à la chute (Drop).
pub struct McpHandle {
    arrêt: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl McpHandle {
    fn arrêter(&mut self) {
        if let Some(arrêt) = self.arrêt.take() {
            let _ = arrêt.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for McpHandle {
    fn drop(&mut self) {
        self.arrêter();
    }
}

/// Middleware d'authentification : exige `Authorization: Bearer <jeton>`,
/// comparé à temps constant. Répond 401 sinon.
async fn authentifier(
    State(jeton): State<Arc<String>>,
    requête: Request<Body>,
    suivant: Next,
) -> Response {
    let valide = auth::bearer_token(requête.headers())
        .map(|fourni| auth::verify(&jeton, fourni))
        .unwrap_or(false);
    if valide {
        suivant.run(requête).await
    } else {
        (StatusCode::UNAUTHORIZED, "jeton MCP absent ou invalide\n").into_response()
    }
}

/// Démarre le serveur MCP sur `127.0.0.1:<port>` dans un thread dédié.
///
/// Le listener est lié de façon synchrone : une erreur de port est remontée
/// à l'appelant. Le runtime tokio et la boucle de service tournent dans le
/// thread spawned ; `McpHandle::stop()` (ou le Drop) arrête proprement.
pub fn start(db_path: PathBuf, jeton: String, port: u16) -> Result<McpHandle> {
    let adresse = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = std::net::TcpListener::bind(adresse)
        .with_context(|| format!("liaison de {adresse} (port déjà utilisé ?)"))?;
    listener
        .set_nonblocking(true)
        .context("passage du listener en non bloquant")?;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let thread = std::thread::spawn(move || {
        if let Err(erreur) = servir(listener, db_path, jeton, rx) {
            eprintln!("Serveur MCP arrêté sur erreur : {erreur:#}");
        }
    });
    Ok(McpHandle {
        arrêt: Some(tx),
        thread: Some(thread),
    })
}

fn servir(
    listener: std::net::TcpListener,
    db_path: PathBuf,
    jeton: String,
    arrêt: tokio::sync::oneshot::Receiver<()>,
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("création du runtime tokio du serveur MCP")?;
    runtime.block_on(async move {
        let listener =
            tokio::net::TcpListener::from_std(listener).context("listener tokio du serveur MCP")?;
        let mut config = StreamableHttpServerConfig::default();
        config.json_response = true;
        let service = StreamableHttpService::new(
            move || Ok(ArbreMcp::new(db_path.clone())),
            Arc::new(LocalSessionManager::default()),
            config,
        );
        let app =
            Router::new()
                .fallback_service(service)
                .layer(axum::middleware::from_fn_with_state(
                    Arc::new(jeton),
                    authentifier,
                ));
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = arrêt.await;
            })
            .await
            .context("service HTTP du serveur MCP")?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::time::Duration;

    /// POST JSON-RPC brut sur le serveur de test ; retourne (statut, réponse brute).
    fn post(port: u16, jeton: Option<&str>, session: Option<&str>, corps: &str) -> (u16, String) {
        let mut flux = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        flux.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut requete = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2025-06-18\r\n\
             Content-Length: {}\r\nConnection: close\r\n",
            corps.len()
        );
        if let Some(jeton) = jeton {
            requete.push_str(&format!("Authorization: Bearer {jeton}\r\n"));
        }
        if let Some(session) = session {
            requete.push_str(&format!("Mcp-Session-Id: {session}\r\n"));
        }
        requete.push_str("\r\n");
        requete.push_str(corps);
        flux.write_all(requete.as_bytes()).unwrap();
        let mut brut = Vec::new();
        flux.read_to_end(&mut brut).unwrap();
        let brut = String::from_utf8_lossy(&brut).to_string();
        let statut = brut
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        (statut, brut)
    }

    fn entete_session(brut: &str) -> Option<String> {
        brut.lines().find_map(|ligne| {
            let (nom, valeur) = ligne.split_once(':')?;
            nom.trim()
                .eq_ignore_ascii_case("mcp-session-id")
                .then(|| valeur.trim().to_string())
        })
    }

    #[test]
    fn serveur_complet_initialize_puis_outils_puis_appel() {
        // Base jetable minimale.
        let chemin =
            std::env::temp_dir().join(format!("arbre-mcp-http-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&chemin);
        {
            let conn = rusqlite::Connection::open(&chemin).unwrap();
            conn.execute_batch(
                "CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT NOT NULL);
                 INSERT INTO persons (id, full_name) VALUES (1, 'Jean NOIRJEAN');",
            )
            .unwrap();
        }
        let port = 20000 + (std::process::id() % 10000) as u16;
        let jeton = auth::generate_token().unwrap();
        let handle = start(chemin.clone(), jeton.clone(), port).unwrap();

        // Sans jeton : 401.
        let (statut, _) = post(port, None, None, "{}");
        assert_eq!(statut, 401, "sans jeton le serveur doit répondre 401");

        // Initialize avec jeton.
        let (statut, brut) = post(
            port,
            Some(&jeton),
            None,
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"test\",\"version\":\"0.1\"}}}",
        );
        assert_eq!(statut, 200, "initialize doit réussir : {brut}");
        assert!(brut.contains("arbre-gpui"), "serverInfo attendu : {brut}");
        let session = entete_session(&brut);

        // Notification initialized puis tools/list.
        let _ = post(
            port,
            Some(&jeton),
            session.as_deref(),
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}",
        );
        let (statut, brut) = post(
            port,
            Some(&jeton),
            session.as_deref(),
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}",
        );
        assert_eq!(statut, 200, "tools/list doit réussir : {brut}");
        assert!(
            brut.contains("base_stats"),
            "outil base_stats attendu : {brut}"
        );
        assert!(
            brut.contains("search_persons"),
            "outil search_persons attendu : {brut}"
        );
        for outil in [
            "get_family",
            "get_ancestors",
            "get_descendants",
            "find_relationship_path",
            "audit_lignee",
            "detacher_branche",
            "rattacher_branche",
            "ajouter_relation",
            "creer_personne",
            "modifier_personne",
            "ajouter_evenement",
            "modifier_evenement",
            "modifier_source",
            "supprimer_evenement",
            "supprimer_personne",
            "fusionner_personnes",
            "annuler_ecriture",
            "chercher_documents",
            "documents_a_lire",
            "documents_etat",
            "document_details",
            "documents_journal",
            "enregistrer_document",
            "importer_documents",
        ] {
            assert!(brut.contains(outil), "outil {outil} attendu : {brut}");
        }
        assert!(
            brut.contains("sur tout disque"),
            "aide des chemins locaux attendue : {brut}"
        );

        // Appel d'outil : base_stats doit compter la personne de la base jetable.
        let (statut, brut) = post(
            port,
            Some(&jeton),
            session.as_deref(),
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"base_stats\",\"arguments\":{}}}",
        );
        assert_eq!(statut, 200, "tools/call doit réussir : {brut}");
        assert!(
            brut.contains("personnes"),
            "statistiques attendues : {brut}"
        );

        // L'essai à blanc ne demande aucun droit : il répond sans approbation UI.
        let debut = std::time::Instant::now();
        let (statut, brut) = post(
            port,
            Some(&jeton),
            session.as_deref(),
            "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"valider_affirmation\",\"arguments\":{\"affirmation_ids\":[1],\"essai\":true}}}",
        );
        assert_eq!(statut, 200, "essai à blanc HTTP : {brut}");
        assert!(
            brut.contains("essai") && brut.contains("resultats"),
            "éligibilité attendue sans droit d'agent : {brut}"
        );
        assert!(
            debut.elapsed() < std::time::Duration::from_secs(5),
            "l'essai à blanc ne doit pas attendre une approbation"
        );

        // Parcours du graphe de bout en bout : la base jetable n'a pas de table relations, l'appel doit être refusé proprement.
        let (statut, brut) = post(
            port,
            Some(&jeton),
            session.as_deref(),
            "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"get_family\",\"arguments\":{\"id\":99}}}",
        );
        assert_eq!(statut, 200, "tools/call get_family : {brut}");
        assert!(
            brut.contains("\"isError\":true"),
            "appel refusé attendu : {brut}"
        );

        // Mauvais jeton sur un appel d'outil : 401.
        let (statut, _) = post(
            port,
            Some("0000"),
            session.as_deref(),
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\",\"params\":{}}",
        );
        assert_eq!(statut, 401, "mauvais jeton : 401 attendu");

        drop(handle);
        let _ = std::fs::remove_file(&chemin);
    }
}
