//! Handler MCP (`ServerHandler` rmcp) : déclare les outils de lecture seule
//! et dispatche les appels vers `tools`. Aucun outil n'écrit dans la base.

use std::{future::Future, path::PathBuf, sync::Arc};

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, IntoContents,
        JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::{MaybeSendFuture, RequestContext},
};
use serde_json::{Map, Value, json};

use crate::mcp::tools;

/// Serveur MCP adossé à un chemin de base SQLite (ouvert en lecture seule
/// à chaque appel d'outil).
pub struct ArbreMcp {
    db_path: PathBuf,
}

impl ArbreMcp {
    pub fn new(db_path: PathBuf) -> Self {
        Self { db_path }
    }
}

/// Schéma JSON d'entrée d'un outil : objet avec propriétés et requis.
fn schema(proprietes: Value, requis: &[&str]) -> Arc<Map<String, Value>> {
    let objet = json!({
        "type": "object",
        "properties": proprietes,
        "required": requis,
        "additionalProperties": false,
    });
    Arc::new(objet.as_object().cloned().unwrap_or_default())
}

fn schema_limite() -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": tools::MAX_LIMIT })
}

/// Définitions des outils exposés (lecture seule).
fn definitions() -> Vec<Tool> {
    vec![
        Tool::new(
            "base_stats",
            "Comptes par table de la base généalogique (personnes, événements, sources…).",
            schema(json!({}), &[]),
        ),
        Tool::new(
            "search_persons",
            "Recherche de personnes par fragment de nom (prénoms ou nom de famille).",
            schema(
                json!({
                    "nom": { "type": "string", "maxLength": tools::MAX_TEXT },
                    "limite": schema_limite(),
                }),
                &["nom"],
            ),
        ),
        Tool::new(
            "get_person",
            "Fiche complète d'une personne : identité, événements et relations.",
            schema(json!({ "id": { "type": "integer" } }), &["id"]),
        ),
        Tool::new(
            "search_full_text",
            "Recherche plein texte dans l'index FTS5 de la base (personnes, événements, citations).",
            schema(
                json!({
                    "requete": { "type": "string", "maxLength": tools::MAX_TEXT },
                    "limite": schema_limite(),
                }),
                &["requete"],
            ),
        ),
        Tool::new(
            "list_events_at_place",
            "Événements survenant dans un lieu (fragment de nom de lieu), avec les personnes.",
            schema(
                json!({
                    "lieu": { "type": "string", "maxLength": tools::MAX_TEXT },
                    "limite": schema_limite(),
                }),
                &["lieu"],
            ),
        ),
        Tool::new(
            "get_source",
            "Notice d'une source par identifiant (label, référence, fichier local…).",
            schema(json!({ "id": { "type": "integer" } }), &["id"]),
        ),
        Tool::new(
            "search_research_log",
            "Recherche dans le journal de recherche (requêtes et résultats).",
            schema(
                json!({
                    "texte": { "type": "string", "maxLength": tools::MAX_TEXT },
                    "limite": schema_limite(),
                }),
                &["texte"],
            ),
        ),
    ]
}

/// Dispatche un appel d'outil vers l'implémentation de lecture seule.
fn dispatch(db_path: &std::path::Path, nom: &str, args: &Option<JsonObject>) -> Result<Value, String> {
    let resultat = match nom {
        "base_stats" => tools::base_stats(db_path, args),
        "search_persons" => tools::search_persons(db_path, args),
        "get_person" => tools::get_person(db_path, args),
        "search_full_text" => tools::search_full_text(db_path, args),
        "list_events_at_place" => tools::list_events_at_place(db_path, args),
        "get_source" => tools::get_source(db_path, args),
        "search_research_log" => tools::search_research_log(db_path, args),
        autre => return Err(format!("outil inconnu : {autre}")),
    };
    resultat.map_err(|erreur| format!("{erreur:#}"))
}

impl ServerHandler for ArbreMcp {
    fn get_info(&self) -> ServerConfig {
        let mut config =
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        config.server_info = Implementation::new("arbre-gpui", env!("CARGO_PKG_VERSION"));
        config.instructions = Some(
            "Outils de lecture seule sur la base généalogique SQLite d'arbre-gpui. \
             La base est ouverte en READ_ONLY à chaque appel."
                .into(),
        );
        config
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, McpError>> + MaybeSendFuture + '_ {
        let mut resultat = ListToolsResult::default();
        resultat.tools = definitions();
        std::future::ready(Ok(resultat))
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, McpError>> + MaybeSendFuture + '_ {
        let db_path = self.db_path.clone();
        let nom = request.name.to_string();
        let args = request.arguments.clone();
        async move {
            let reponse = match dispatch(&db_path, &nom, &args) {
                Ok(valeur) => {
                    let texte = serde_json::to_string_pretty(&valeur)
                        .unwrap_or_else(|_| "{\"erreur\": \"sérialisation\"}".into());
                    CallToolResult::success(texte.into_contents())
                }
                Err(message) => CallToolResult::error(message.into_contents()),
            };
            Ok(CallToolResponse::from(reponse))
        }
    }
}
