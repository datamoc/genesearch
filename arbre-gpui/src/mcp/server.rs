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

use crate::mcp::{approbation, ecriture, tools};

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
        // ---- Outils d'écriture (phase 2) : approbation UI requise ----
        Tool::new(
            "enregistrer_lecture",
            "ÉCRITURE — enregistre une lecture d'acte (source, vue, transcription, personnes/événements liés). Requiert une approbation dans l'application.",
            schema(
                json!({
                    "source_id": { "type": "integer" },
                    "nouvelle_source": {
                        "type": "object",
                        "properties": {
                            "label": { "type": "string", "maxLength": 500 },
                            "reference": { "type": "string", "maxLength": 500 },
                            "url": { "type": "string", "maxLength": 500 }
                        },
                        "required": ["label"],
                        "additionalProperties": false
                    },
                    "vue": { "type": "string", "maxLength": 100 },
                    "transcription": { "type": "string", "maxLength": 4000 },
                    "observation": { "type": "string", "maxLength": 4000 },
                    "personnes": { "type": "array", "items": { "type": "integer" }, "maxItems": 50 },
                    "evenements": { "type": "array", "items": { "type": "integer" }, "maxItems": 50 }
                }),
                &["vue"],
            ),
        ),
        Tool::new(
            "ajouter_affirmation",
            "ÉCRITURE — ajoute une affirmation (claim) ; la certitude A exige une lecture liée (lecture_id). Approbation UI requise.",
            schema(
                json!({
                    "sujet_type": { "type": "string", "enum": ["person", "event", "relation"] },
                    "sujet_id": { "type": "integer" },
                    "proposition": { "type": "string", "maxLength": 1000 },
                    "certitude": { "type": "string", "enum": ["A", "B", "C"] },
                    "notes": { "type": "string", "maxLength": 2000 },
                    "lecture_id": { "type": "integer" }
                }),
                &["sujet_type", "sujet_id", "proposition", "certitude"],
            ),
        ),
        Tool::new(
            "journaliser_recherche",
            "ÉCRITURE — ajoute une entrée au journal de recherche (research_log). Approbation UI requise.",
            schema(
                json!({
                    "requete": { "type": "string", "maxLength": 500 },
                    "resultat": { "type": "string", "maxLength": 2000 },
                    "prochaine_etape": { "type": "string", "maxLength": 500 }
                }),
                &["requete", "resultat"],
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

/// Réponse successful d'un outil : JSON pretty en contenu texte.
fn resultat_succes(valeur: &Value) -> CallToolResult {
    let texte = serde_json::to_string_pretty(valeur)
        .unwrap_or_else(|_| "{\"erreur\": \"sérialisation\"}".into());
    CallToolResult::success(texte.into_contents())
}

/// Chemin des outils d'écriture (phase 2) : validation des paramètres,
/// approbation explicite dans l'UI de l'application, puis exécution
/// sécurisée (verrou, sauvegarde, transaction, research_log).
async fn reponse_ecriture(
    db_path: &std::path::Path,
    nom: &str,
    args: &Option<JsonObject>,
) -> CallToolResult {
    let operation = match ecriture::preparer(nom, args) {
        Ok(operation) => operation,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    match approbation::demander(nom, operation.resume()).await {
        Ok(true) => match ecriture::executer(db_path, &operation) {
            Ok(valeur) => resultat_succes(&valeur),
            Err(erreur) => {
                CallToolResult::error(format!("écriture échouée : {erreur:#}").into_contents())
            }
        },
        _ => CallToolResult::error(
            String::from(
                "écriture refusée ou approbation expirée (180 s sans décision dans l'application)",
            )
            .into_contents(),
        ),
    }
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
            let reponse = if ecriture::OUTILS_ECRITURE.contains(&nom.as_str()) {
                reponse_ecriture(&db_path, &nom, &args).await
            } else {
                match dispatch(&db_path, &nom, &args) {
                    Ok(valeur) => resultat_succes(&valeur),
                    Err(message) => CallToolResult::error(message.into_contents()),
                }
            };
            Ok(CallToolResponse::from(reponse))
        }
    }
}
