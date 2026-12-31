//! Handler MCP (`ServerHandler` rmcp) : déclare les outils de lecture et
//! d'écriture, et dispatche les appels vers `tools` / `ecriture`. Les outils
//! d'écriture exigent un droit permanent de l'agent (phase 2b, `droits.rs`),
//! accordé une fois dans l'UI puis révocable dans l'onglet « Agents ».

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, IntoContents,
        JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::{MaybeSendFuture, RequestContext},
};
use serde_json::{Map, Value, json};

use crate::mcp::{approbation, droits, ecriture, filae as filae_tools, filae_jobs, tools};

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
        // ---- Connecteur Filae, lecture locale (phase 3a) ----
        Tool::new(
            "filae_sync_state",
            "État de la synchronisation Filae : machine à états, dernier rapport, erreur, progression. Lecture locale (parametres), aucun accès réseau.",
            schema(json!({}), &[]),
        ),
        Tool::new(
            "filae_linked_persons",
            "Personnes liées à Filae (GUID distant) avec leur nom local. Lecture locale (parametres).",
            schema(json!({ "limite": schema_limite() }), &[]),
        ),
        Tool::new(
            "filae_compare_person",
            "Compare une personne liée avec sa fiche Filae distante (réseau, session reprise du coffre Windows). Refuse si une synchronisation tourne dans l'application ou si la session est absente.",
            schema(json!({ "personne_id": { "type": "integer" } }), &["personne_id"]),
        ),
        // ---- Jobs Filae asynchrones (phase 3d) ----
        Tool::new(
            "filae_job_start",
            "ÉCRITURE — enfile un travail Filae asynchrone et rend immédiatement un job_id ; le travail s'exécute en arrière-plan. Opérations : comparer_fiches | telecharger_documents (force optionnel, fenêtre 7 jours) | envoyer_evenement_document (personne_id + evenement_id local + fichier ; porte vie privée et unicité appliquées, tracé research_log) | marquer_source (personne_id + media_guid + titre, evenement_id local optionnel ; marque un média DÉJÀ présent chez Filae comme source inSource, conserve ses liaisons et sa description, porte vie privée, tracé research_log). Suivi par filae_job_status. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "operation": { "type": "string", "enum": ["comparer_fiches", "telecharger_documents", "envoyer_evenement_document", "marquer_source"] },
                    "force": { "type": "boolean" },
                    "personne_id": { "type": "integer" },
                    "evenement_id": { "type": "integer" },
                    "fichier": { "type": "string", "maxLength": 500 },
                    "media_guid": { "type": "string", "maxLength": 100 },
                    "titre": { "type": "string", "maxLength": 200 }
                }),
                &["operation"],
            ),
        ),
        Tool::new(
            "filae_job_status",
            "Statut d'un job Filae (job_id) ou liste des jobs récents : progression et message de résultat. Lecture seule.",
            schema(json!({ "job_id": { "type": "integer" } }), &[]),
        ),
        Tool::new(
            "filae_job_cancel",
            "ÉCRITURE — annule un job Filae encore en file (job_id). Nécessite un droit d'écriture de l'agent.",
            schema(json!({ "job_id": { "type": "integer" } }), &["job_id"]),
        ),
        // ---- Outils d'écriture (phases 2/2b) : droit permanent par agent ----
        Tool::new(
            "enregistrer_lecture",
            "ÉCRITURE — enregistre une lecture d'acte (source, vue, transcription, personnes/événements liés). Exige un droit d'écriture de l'agent (accord unique dans l'application, révocable dans l'onglet Agents).",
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
            "ÉCRITURE — ajoute une affirmation (claim) ; la certitude A exige une lecture liée (lecture_id). Exige un droit d'écriture de l'agent (accord unique, révocable dans l'onglet Agents).",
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
            "ÉCRITURE — ajoute une entrée au journal de recherche (research_log). Exige un droit d'écriture de l'agent (accord unique, révocable dans l'onglet Agents).",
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
        "filae_sync_state" => filae_tools::sync_state(db_path, args),
        "filae_linked_persons" => filae_tools::linked_persons(db_path, args),
        "filae_compare_person" => filae_tools::compare_person(db_path, args),
        "filae_job_status" => filae_jobs::statut(args),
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

/// Vérifie le droit d'écriture de l'agent pour cet outil ; si absent, demande
/// une autorisation unique dans l'UI (modale) et l'enregistre.
/// Retourne Ok(()) si l'action est autorisée, Err(réponse d'erreur) sinon.
async fn droit_action(
    db_path: &Path,
    nom: &str,
    agent: &str,
    resume: String,
) -> Result<(), CallToolResult> {
    if droits::est_autorise(db_path, agent, &droits::portee_mcp(nom)) {
        droits::marquer_utilisation(db_path, agent);
        return Ok(());
    }
    match approbation::demander(agent, nom, resume).await {
        Ok(true) => {
            droits::accorder(db_path, agent, &droits::PORTEES_MCP).map_err(|erreur| {
                CallToolResult::error(
                    format!("droit non enregistrable : {erreur:#}").into_contents(),
                )
            })?;
            Ok(())
        }
        _ => Err(CallToolResult::error(
            String::from(
                "action refusée : l'agent n'a pas été autorisé (décision refusée ou 180 s sans décision dans l'application)",
            )
            .into_contents(),
        )),
    }
}

/// Chemin des outils d'écriture (phases 2 et 2b) : validation des paramètres,
/// droit de l'agent (permanent ou autorisation unique dans l'UI), puis
/// exécution sécurisée (verrou, sauvegarde, transaction, research_log).
async fn reponse_ecriture(
    db_path: &Path,
    nom: &str,
    args: &Option<JsonObject>,
    agent: &str,
) -> CallToolResult {
    let operation = match ecriture::preparer(nom, args) {
        Ok(operation) => operation,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    if let Err(reponse) = droit_action(db_path, nom, agent, operation.resume()).await {
        return reponse;
    }
    match ecriture::executer(db_path, &operation) {
        Ok(valeur) => resultat_succes(&valeur),
        Err(erreur) => {
            CallToolResult::error(format!("écriture échouée : {erreur:#}").into_contents())
        }
    }
}

/// Chemin des outils de jobs Filae asynchrones (phase 3d) : validation,
/// droit de l'agent, puis enfilement sur le tableau partagé — l'appel rend
/// la main immédiatement avec un job_id, le travail continue en arrière-plan.
async fn reponse_job(
    db_path: &Path,
    nom: &str,
    args: &Option<JsonObject>,
    agent: &str,
) -> CallToolResult {
    let demande = match filae_jobs::preparer(nom, args) {
        Ok(demande) => demande,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    if let Err(reponse) = droit_action(db_path, nom, agent, demande.resume().to_string()).await {
        return reponse;
    }
    match filae_jobs::executer(db_path, &demande) {
        Ok(valeur) => resultat_succes(&valeur),
        Err(erreur) => {
            CallToolResult::error(format!("job impossible : {erreur:#}").into_contents())
        }
    }
}

impl ServerHandler for ArbreMcp {
    fn get_info(&self) -> ServerConfig {
        let mut config =
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        config.server_info = Implementation::new("arbre-gpui", env!("CARGO_PKG_VERSION"));
        config.instructions = Some(
            "Outils sur la base généalogique SQLite d'arbre-gpui. \
             Lecture : base ouverte en READ_ONLY à chaque appel. \
             Écriture : exige un droit permanent de l'agent, accordé une fois \
             dans l'application (onglet Agents pour gérer et révoquer) ; \
             chaque écriture reste journalisée (research_log) et sauvegardée."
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
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, McpError>> + MaybeSendFuture + '_ {
        let db_path = self.db_path.clone();
        let nom = request.name.to_string();
        let args = request.arguments.clone();
        // Nom déclaré de l'agent (clientInfo.name du handshake initialize).
        let agent = context
            .peer
            .peer_info()
            .map(|info| info.client_info.name.clone())
            .filter(|nom| !nom.trim().is_empty())
            .unwrap_or_else(|| "client-mcp-sans-nom".to_string());
        async move {
            let reponse = if ecriture::OUTILS_ECRITURE.contains(&nom.as_str()) {
                reponse_ecriture(&db_path, &nom, &args, &agent).await
            } else if filae_jobs::OUTILS_JOBS.contains(&nom.as_str()) {
                reponse_job(&db_path, &nom, &args, &agent).await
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
