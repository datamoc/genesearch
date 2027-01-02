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
        JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        Tool,
    },
    service::{MaybeSendFuture, RequestContext},
};
use serde_json::{Map, Value, json};

use crate::mcp::{
    approbation, chronique, documents, droits, ecriture, edition, fiches, filae as filae_tools,
    filae_jobs, graphe, rapports, sync_control, tools,
};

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
pub(crate) fn schema(proprietes: Value, requis: &[&str]) -> Arc<Map<String, Value>> {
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
    let mut outils = vec![
        Tool::new(
            "base_stats",
            "Comptes par table de la base généalogique (personnes, événements, sources…).",
            schema(json!({}), &[]),
        ),
        Tool::new(
            "search_persons",
            "Recherche de personnes par mots du nom (prénoms ou nom de famille), sans tenir compte des accents, des majuscules ni de l'ordre.",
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
            "Recherche plein texte dans l'index FTS5 de la base (personnes, événements, citations), et dans les lieux et récits.",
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
            "Événements survenant dans un lieu (mots du nom, sans accents ni majuscules), avec les personnes, du plus ancien au plus récent.",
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
            "Notice de source enrichie (id ou source_id) : lectures complètes avec personnes liées, affirmations et images/médias.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "source_id": { "type": "integer" }
                }),
                &[],
            ),
        ),
        Tool::new(
            "get_affirmation",
            "Affirmation complète (id ou affirmation_id) : proposition et notes sans troncature, sujet et lectures liées avec stance.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "affirmation_id": { "type": "integer" }
                }),
                &[],
            ),
        ),
        Tool::new(
            "get_lecture",
            "Lecture complète (id ou lecture_id) : transcription, observation, personnes liées, affirmations, lecture remplacée et lectures remplaçantes.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "lecture_id": { "type": "integer" }
                }),
                &[],
            ),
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
        // ---- Parcours du graphe (lecture seule) ----
        Tool::new(
            "get_family",
            "Parents, conjoints, enfants et fratrie d'une personne ; chaque lien porte son niveau de preuve (certitude_lien : A, B, C ou null = aucune preuve) et son relation_id.",
            schema(json!({ "id": { "type": "integer" } }), &["id"]),
        ),
        Tool::new(
            "get_ancestors",
            "Ascendants jusqu'à N générations (défaut 5, max 40). Pour chacun : génération, lien direct et certitude_chaine (maillon le plus faible du meilleur chemin ; chaine_prouvee = tous les liens en A).",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "generations": { "type": "integer", "minimum": 1, "maximum": 40 },
                    "limite": { "type": "integer", "minimum": 1, "maximum": 500 },
                }),
                &["id"],
            ),
        ),
        Tool::new(
            "get_descendants",
            "Descendants jusqu'à N générations (défaut 5, max 40), avec la chaîne de preuve depuis la personne de départ.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "generations": { "type": "integer", "minimum": 1, "maximum": 40 },
                    "limite": { "type": "integer", "minimum": 1, "maximum": 500 },
                }),
                &["id"],
            ),
        ),
        Tool::new(
            "find_relationship_path",
            "Plus court chemin de parenté (parent, enfant, conjoint) entre deux personnes, avec le niveau de preuve de chaque lien et de la chaîne.",
            schema(
                json!({
                    "de": { "type": "integer" },
                    "vers": { "type": "integer" },
                    "profondeur_max": { "type": "integer", "minimum": 1, "maximum": 100 },
                }),
                &["de", "vers"],
            ),
        ),
        Tool::new(
            "audit_lignee",
            "Audit de preuve d'une ascendance : liste les liens de filiation SANS preuve A qui mènent à des personnes dont les notes ou événements contiennent des mots-clés (noblesse par défaut : seigneur, écuyer, baron, chevalier, comte…), avec la taille de la branche. `racines_prouvees` : personnes dont la filiation est admise (ex. parents d'un probant vivant). `tout: true` liste aussi les liens sans correspondance. Sert à décider : prouver par un acte, ou detacher_branche.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "racines_prouvees": { "type": "array", "items": { "type": "integer" }, "maxItems": 20 },
                    "mots_cles": { "type": "array", "items": { "type": "string", "maxLength": 80 }, "maxItems": 20 },
                    "tout": { "type": "boolean" },
                }),
                &["id"],
            ),
        ),
        Tool::new(
            "liens_a_prouver",
            "Filiations de l'ascendance d'une racine (id ou racine_id), classées par nombre d'ancêtres qui en dépendent, avec niveau de preuve et date/lieu de naissance de l'enfant. Par défaut les liens sans preuve A ; `tout: true` les inclut tous ; `limite` borne la liste.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "racine_id": { "type": "integer" },
                    "tout": { "type": "boolean" },
                    "limite": schema_limite()
                }),
                &[],
            ),
        ),
        // ---- Rapports de lecture ----
        Tool::new(
            "list_affirmations",
            "Liste les affirmations avec filtres facultatifs et pagination (page, limite). `texte_complet: true` retourne la proposition et les notes sans troncature ; par défaut la proposition est tronquée à 200 caractères. Rend total, page, pages et les affirmations.",
            schema(
                json!({
                    "statut": { "type": "string", "enum": ["proposed", "supported", "disputed", "rejected"] },
                    "certitude": { "type": "string", "enum": ["A", "B", "C"] },
                    "sujet_type": { "type": "string", "enum": ["person", "event", "relation"] },
                    "sujet_id": { "type": "integer" },
                    "source_id": { "type": "integer" },
                    "agent": { "type": "string", "maxLength": 200 },
                    "limite": schema_limite(),
                    "page": { "type": "integer", "minimum": 1 },
                    "texte_complet": { "type": "boolean" },
                }),
                &[],
            ),
        ),
        Tool::new(
            "bilan_preuves",
            "Tableau de bord de preuve : liens de filiation sans preuve A (niveau combinant la table evidence et les affirmations), compteurs de la table evidence et des affirmations (par statut et par certitude), lectures sans transcription. `limite` borne la liste des liens sans A.",
            schema(json!({ "limite": schema_limite() }), &[]),
        ),
        Tool::new(
            "verifier_identite",
            "Recoupement factuel de deux personnes (personne_a, personne_b) pour écarter les homonymes : dates et lieux de naissance/décès, professions, conjoints, parents. Donne les concordances et les écarts (indices), sans conclure à la place du lecteur.",
            schema(
                json!({ "personne_a": { "type": "integer" }, "personne_b": { "type": "integer" } }),
                &["personne_a", "personne_b"],
            ),
        ),
        Tool::new(
            "controler_coherence",
            "Signaux de cohérence des dates exactes (même moteur que la vue Preuves) : contradictions et points à revoir, avec personnes, relations, dates et lieux. `severite` : toutes (défaut), contradiction ou revue ; `limite` borne la liste. Aucune conclusion automatique.",
            schema(
                json!({
                    "severite": { "type": "string", "enum": ["toutes", "contradiction", "revue"] },
                    "limite": schema_limite()
                }),
                &[],
            ),
        ),
        // ---- Édition du graphe (écriture, droit d'agent requis) ----
        Tool::new(
            "detacher_branche",
            "ÉCRITURE — détache une branche en retirant UN lien de filiation (relation_id, ou parent_id + enfant_id) avec un motif. Les personnes restent en base ; la relation est archivée dans une affirmation « DÉTACHÉ : … » et se rétablit à l'identique par rattacher_branche. Rend le nombre de personnes coupées de la lignée. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "relation_id": { "type": "integer" },
                    "parent_id": { "type": "integer" },
                    "enfant_id": { "type": "integer" },
                    "motif": { "type": "string", "maxLength": 500 },
                }),
                &["motif"],
            ),
        ),
        Tool::new(
            "rattacher_branche",
            "ÉCRITURE — annule un détachement : rétablit la relation archivée par detacher_branche (affirmation_id), avec son identifiant d'origine donc ses preuves. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({ "affirmation_id": { "type": "integer" } }),
                &["affirmation_id"],
            ),
        ),
        Tool::new(
            "valider_affirmation",
            "ÉCRITURE — valide une ou plusieurs affirmations « proposed » en les passant à « supported » (affirmation_id unique ou affirmation_ids, tableau de 1 à 100 ids ; exactement un des deux). Même règle que scripts/valider_affirmations.py : certitude A ou B, au moins une lecture « supports » avec transcription à l'appui, aucune affirmation « disputed »/« rejected » sur le même sujet et la même lecture. Lot atomique : toute affirmation inéligible annule tout. `essai: true` fait un essai à blanc en lecture seule (éligibilité de chaque id avec raison du refus, aucune écriture), sans droit ni approbation. Certitude et proposition inchangées ; la validation réelle est réversible par annuler_ecriture et soumise à un droit d'écriture de l'agent.",
            schema(
                json!({
                    "affirmation_id": { "type": "integer" },
                    "affirmation_ids": { "type": "array", "items": { "type": "integer" }, "maxItems": 100 },
                    "essai": { "type": "boolean" },
                }),
                &[],
            ),
        ),
        Tool::new(
            "contrer_affirmation",
            "ÉCRITURE — marque une affirmation « disputed » ou « rejected » avec un motif (contradiction de source ou erreur d'identité) ; le motif est ajouté aux notes. `lecture_id` facultatif lie la lecture qui contredit (claim_readings, stance « contradicts »). Refuse les archives de détachement. Réversible par annuler_ecriture. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "affirmation_id": { "type": "integer" },
                    "statut": { "type": "string", "enum": ["disputed", "rejected"] },
                    "motif": { "type": "string", "maxLength": 500 },
                    "lecture_id": { "type": "integer" },
                }),
                &["affirmation_id", "statut", "motif"],
            ),
        ),
        Tool::new(
            "rattacher_image",
            "ÉCRITURE — lie une image à une source en renseignant sources.local_file (chemin relatif au dossier de la base) : c'est ce qui fait apparaître l'acte sur le Mur des actes. Le fichier doit être une image (jpg, jpeg, png, gif, webp, tif) existant dans le dossier de la base ; idempotent. Réversible par annuler_ecriture. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "source_id": { "type": "integer" },
                    "fichier": { "type": "string", "maxLength": 500 },
                }),
                &["source_id", "fichier"],
            ),
        ),
        Tool::new(
            "modifier_source",
            "ÉCRITURE — corrige la notice d'une source : libellé, référence (cote, vue, emplacement d'origine) ou url ; champs absents inchangés. Lectures, preuves et image liée ne bougent pas (image : rattacher_image). Chaque champ fourni REMPLACE le texte entier : relire get_source avant. Les anciennes valeurs sont rendues et journalisées. Réversible par annuler_ecriture. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "source_id": { "type": "integer" },
                    "label": { "type": "string", "maxLength": 500 },
                    "reference": { "type": "string", "maxLength": 2000 },
                    "url": { "type": "string", "maxLength": 500 },
                }),
                &["source_id"],
            ),
        ),
        Tool::new(
            "remplacer_lecture",
            "ÉCRITURE — signale qu'une lecture corrige une autre en renseignant readings.supersedes (lecture_id corrige remplace_id). Refuse l'auto-référence et les cycles. Réversible par annuler_ecriture. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "lecture_id": { "type": "integer" },
                    "remplace_id": { "type": "integer" },
                }),
                &["lecture_id", "remplace_id"],
            ),
        ),
        Tool::new(
            "ajouter_relation",
            "ÉCRITURE — ajoute un lien : type « parent » (personne_a est le parent de personne_b) ou « époux ». Refuse doublons, auto-lien et cycles. Le lien créé n'a aucune preuve tant qu'une lecture et une affirmation ne sont pas ajoutées.",
            schema(
                json!({
                    "type": { "type": "string", "enum": ["parent", "époux"] },
                    "personne_a": { "type": "integer" },
                    "personne_b": { "type": "integer" },
                }),
                &["type", "personne_a", "personne_b"],
            ),
        ),
        Tool::new(
            "creer_personne",
            "ÉCRITURE — crée une personne (prénoms, nom ; sexe M/F/U et notes facultatifs). Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "prenoms": { "type": "string", "maxLength": 200 },
                    "nom": { "type": "string", "maxLength": 200 },
                    "sexe": { "type": "string", "enum": ["M", "F", "U"] },
                    "notes": { "type": "string", "maxLength": 2000 },
                }),
                &["prenoms", "nom"],
            ),
        ),
        Tool::new(
            "modifier_personne",
            "ÉCRITURE — modifie prénoms, nom, sexe ou notes d'une personne (champs absents inchangés ; le nom complet est recalculé si prénoms ou nom changent). Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "prenoms": { "type": "string", "maxLength": 200 },
                    "nom": { "type": "string", "maxLength": 200 },
                    "sexe": { "type": "string", "enum": ["M", "F", "U"] },
                    "notes": { "type": "string", "maxLength": 2000 },
                }),
                &["id"],
            ),
        ),
        Tool::new(
            "ajouter_evenement",
            "ÉCRITURE — ajoute un événement à une personne (type : naissance, mariage, décès, profession… ; date, lieu et détails facultatifs, recopiés de la source). Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "personne_id": { "type": "integer" },
                    "type": { "type": "string", "maxLength": 40 },
                    "date": { "type": "string", "maxLength": 40 },
                    "lieu": { "type": "string", "maxLength": 300 },
                    "details": { "type": "string", "maxLength": 1000 },
                }),
                &["personne_id", "type"],
            ),
        ),
        Tool::new(
            "modifier_evenement",
            "ÉCRITURE — modifie type, date, lieu ou détails d'un événement (champs absents inchangés). Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "id": { "type": "integer" },
                    "type": { "type": "string", "maxLength": 40 },
                    "date": { "type": "string", "maxLength": 40 },
                    "lieu": { "type": "string", "maxLength": 300 },
                    "details": { "type": "string", "maxLength": 1000 },
                }),
                &["id"],
            ),
        ),
        Tool::new(
            "supprimer_evenement",
            "ÉCRITURE DESTRUCTIVE — supprime un événement et ses dépendances (preuves, médias liés), avec un motif. Réversible par annuler_ecriture. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({ "id": { "type": "integer" }, "motif": { "type": "string", "maxLength": 500 } }),
                &["id", "motif"],
            ),
        ),
        Tool::new(
            "supprimer_personne",
            "ÉCRITURE DESTRUCTIVE — supprime une personne SANS relation (détacher ses liens d'abord) et ses événements, avec un motif. Réversible par annuler_ecriture. Pour un doublon, préférer fusionner_personnes.",
            schema(
                json!({ "id": { "type": "integer" }, "motif": { "type": "string", "maxLength": 500 } }),
                &["id", "motif"],
            ),
        ),
        Tool::new(
            "fusionner_personnes",
            "ÉCRITURE DESTRUCTIVE — fusionne un doublon (absorbe_id) dans une personne (garde_id) : événements, relations, affirmations, liaisons et médias sont reportés, les relations devenues identiques fusionnées avec leurs preuves, puis absorbe_id disparaît. Refuse deux personnes reliées entre elles ou dont l'une descend de l'autre. Réversible par annuler_ecriture.",
            schema(
                json!({
                    "garde_id": { "type": "integer" },
                    "absorbe_id": { "type": "integer" },
                    "motif": { "type": "string", "maxLength": 500 },
                }),
                &["garde_id", "absorbe_id", "motif"],
            ),
        ),
        Tool::new(
            "annuler_ecriture",
            "ÉCRITURE — annule une suppression, une fusion ou une modification (annulation_id rendu par l'outil, aussi dans le journal) : chaque ligne reprend son état d'avant. Refuse sans rien changer si l'une d'elles a été modifiée depuis. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({ "annulation_id": { "type": "integer" } }),
                &["annulation_id"],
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
            schema(
                json!({ "personne_id": { "type": "integer" } }),
                &["personne_id"],
            ),
        ),
        // ---- Synchronisations des connecteurs ----
        Tool::new(
            "sync_state",
            "État local d'une synchronisation (site filae ou geneanet) : machine à états, contrôle suspendu/arrêt demandé, job MCP en cours et progression. Lecture seule.",
            schema(
                json!({ "site": { "type": "string", "enum": ["filae", "geneanet"] } }),
                &["site"],
            ),
        ),
        Tool::new(
            "sync_control",
            "ÉCRITURE — suspend (suspend), reprend (resume) ou arrête (stop) la synchro d'un site (filae ou geneanet). L'arrêt des workers en cours est coopératif au prochain point de contrôle réseau, sans déconnexion ; les jobs en file sont annulés. Nécessite un droit d'écriture de l'agent.",
            schema(
                json!({
                    "site": { "type": "string", "enum": ["filae", "geneanet"] },
                    "action": { "type": "string", "enum": ["suspend", "resume", "stop"] }
                }),
                &["site", "action"],
            ),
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
            "ÉCRITURE — annule un job Filae en file, ou demande l'arrêt coopératif d'un job en cours (job_id). Nécessite un droit d'écriture de l'agent.",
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
    ];
    outils.extend(chronique::definitions());
    outils.extend(documents::definitions());
    outils
}

/// Dispatche un appel d'outil vers l'implémentation de lecture seule.
fn dispatch(
    db_path: &std::path::Path,
    nom: &str,
    args: &Option<JsonObject>,
) -> Result<Value, String> {
    let resultat = match nom {
        "base_stats" => tools::base_stats(db_path, args),
        "search_persons" => tools::search_persons(db_path, args),
        "get_person" => tools::get_person(db_path, args),
        "search_full_text" => tools::search_full_text(db_path, args),
        "list_events_at_place" => tools::list_events_at_place(db_path, args),
        "get_source" => tools::get_source(db_path, args),
        "get_affirmation" => fiches::get_affirmation(db_path, args),
        "get_lecture" => fiches::get_lecture(db_path, args),
        "controler_coherence" => fiches::coherence::controler_coherence(db_path, args),
        "liens_a_prouver" => graphe::liens_a_prouver(db_path, args),
        "search_research_log" => tools::search_research_log(db_path, args),
        "get_family" => graphe::get_family(db_path, args),
        "get_ancestors" => graphe::get_ancestors(db_path, args),
        "get_descendants" => graphe::get_descendants(db_path, args),
        "find_relationship_path" => graphe::find_relationship_path(db_path, args),
        "audit_lignee" => graphe::audit_lignee(db_path, args),
        "list_affirmations" => rapports::list_affirmations(db_path, args),
        "bilan_preuves" => rapports::bilan_preuves(db_path, args),
        "verifier_identite" => rapports::verifier_identite(db_path, args),
        "filae_sync_state" => filae_tools::sync_state(db_path, args),
        "sync_state" => sync_control::site(args).and_then(|site| sync_control::etat(db_path, site)),
        "filae_linked_persons" => filae_tools::linked_persons(db_path, args),
        "filae_compare_person" => filae_tools::compare_person(db_path, args),
        "filae_job_status" => filae_jobs::statut(args),
        "get_chronique" => chronique::get_chronique(db_path, args),
        "chercher_documents" => documents::chercher_documents(db_path, args),
        "documents_a_lire" => documents::documents_a_lire(db_path, args),
        "documents_etat" => documents::documents_etat(db_path, args),
        "document_details" => documents::document_details(db_path, args),
        "documents_journal" => documents::documents_journal(db_path, args),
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

/// Signale immédiatement à l'agent qu'une autorisation UI est en attente,
/// au lieu de laisser son appel sans aucun message pendant le délai.
async fn notifier_approbation(
    peer: &rmcp::service::Peer<RoleServer>,
    progress_token: Option<rmcp::model::ProgressToken>,
    nom: &str,
    resume: &str,
) {
    let message = format!(
        "Autorisation requise dans arbre-gpui pour {nom} : {resume}. Réponse attendue sous 180 s."
    );
    #[allow(deprecated)]
    let notification = rmcp::model::LoggingMessageNotification::new(
        rmcp::model::LoggingMessageNotificationParam::new(
            rmcp::model::LoggingLevel::Info,
            Value::String(message.clone()),
        ),
    );
    let _ = peer
        .send_notification(rmcp::model::ServerNotification::LoggingMessageNotification(
            notification,
        ))
        .await;
    if let Some(token) = progress_token {
        let params = rmcp::model::ProgressNotificationParam::new(token, 0.0).with_message(message);
        let _ = peer
            .send_notification(rmcp::model::ServerNotification::ProgressNotification(
                rmcp::model::ProgressNotification::new(params),
            ))
            .await;
    }
}

/// Vérifie le droit d'écriture de l'agent pour cet outil ; si absent, demande
/// une autorisation unique dans l'UI (modale) et l'enregistre.
/// Retourne Ok(()) si l'action est autorisée, Err(réponse d'erreur) sinon.
#[allow(clippy::result_large_err)] // The refusal is the answer sent to the agent.
async fn droit_action(
    db_path: &Path,
    nom: &str,
    agent: &str,
    resume: String,
    peer: &rmcp::service::Peer<RoleServer>,
    progress_token: Option<rmcp::model::ProgressToken>,
) -> Result<(), CallToolResult> {
    if droits::est_autorise(db_path, agent, &droits::portee_mcp(nom)) {
        droits::marquer_utilisation(db_path, agent);
        return Ok(());
    }
    notifier_approbation(peer, progress_token, nom, &resume).await;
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
    peer: &rmcp::service::Peer<RoleServer>,
    progress_token: Option<rmcp::model::ProgressToken>,
) -> CallToolResult {
    let operation = match ecriture::preparer(nom, args) {
        Ok(operation) => operation,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    if let Err(reponse) = droit_action(
        db_path,
        nom,
        agent,
        operation.resume(),
        peer,
        progress_token,
    )
    .await
    {
        return reponse;
    }
    match ecriture::executer(db_path, &operation) {
        Ok(valeur) => resultat_succes(&valeur),
        Err(erreur) => {
            CallToolResult::error(format!("écriture échouée : {erreur:#}").into_contents())
        }
    }
}

/// Chemin des outils du catalogue documents.db : le droit est celui de la base
/// principale, tandis que le verrou, la copie et le journal restent dans le
/// catalogue séparé.
async fn reponse_documents(
    db_path: &Path,
    nom: &str,
    args: &Option<JsonObject>,
    agent: &str,
    peer: &rmcp::service::Peer<RoleServer>,
    progress_token: Option<rmcp::model::ProgressToken>,
) -> CallToolResult {
    let operation = match documents::preparer(nom, args) {
        Ok(operation) => operation,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    if let Err(reponse) = droit_action(
        db_path,
        nom,
        agent,
        operation.resume(),
        peer,
        progress_token,
    )
    .await
    {
        return reponse;
    }
    match documents::executer(db_path, agent, &operation) {
        Ok(valeur) => resultat_succes(&valeur),
        Err(erreur) => CallToolResult::error(
            format!("écriture du catalogue échouée : {erreur:#}").into_contents(),
        ),
    }
}

/// Chemin des outils d'édition du graphe : validation, droit de l'agent,
/// puis exécution sécurisée (verrou, sauvegarde, transaction, research_log).
async fn reponse_edition(
    db_path: &Path,
    nom: &str,
    args: &Option<JsonObject>,
    agent: &str,
    peer: &rmcp::service::Peer<RoleServer>,
    progress_token: Option<rmcp::model::ProgressToken>,
) -> CallToolResult {
    let edition = match edition::preparer(nom, args) {
        Ok(edition) => edition,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    let essai_lecture_seule = matches!(&edition, edition::Edition::Valider { essai: true, .. });
    if !essai_lecture_seule
        && let Err(reponse) =
            droit_action(db_path, nom, agent, edition.resume(), peer, progress_token).await
    {
        return reponse;
    }
    match edition::executer(db_path, &edition) {
        Ok(valeur) => resultat_succes(&valeur),
        Err(erreur) => {
            CallToolResult::error(format!("édition échouée : {erreur:#}").into_contents())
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
    peer: &rmcp::service::Peer<RoleServer>,
    progress_token: Option<rmcp::model::ProgressToken>,
) -> CallToolResult {
    let demande = match filae_jobs::preparer(nom, args) {
        Ok(demande) => demande,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    if let Err(reponse) = droit_action(
        db_path,
        nom,
        agent,
        demande.resume().to_string(),
        peer,
        progress_token,
    )
    .await
    {
        return reponse;
    }
    match filae_jobs::executer(db_path, &demande) {
        Ok(valeur) => resultat_succes(&valeur),
        Err(erreur) => {
            CallToolResult::error(format!("job impossible : {erreur:#}").into_contents())
        }
    }
}

/// Chemin des outils de contrôle des synchronisations : validation, droit de
/// l'agent, puis suspension/reprise/arrêt coopératif du site.
async fn reponse_control(
    db_path: &Path,
    args: &Option<JsonObject>,
    agent: &str,
    peer: &rmcp::service::Peer<RoleServer>,
    progress_token: Option<rmcp::model::ProgressToken>,
) -> CallToolResult {
    let demande = match sync_control::preparer(args) {
        Ok(demande) => demande,
        Err(erreur) => {
            return CallToolResult::error(
                format!("paramètres invalides : {erreur:#}").into_contents(),
            );
        }
    };
    if let Err(reponse) = droit_action(
        db_path,
        "sync_control",
        agent,
        demande.resume().to_string(),
        peer,
        progress_token,
    )
    .await
    {
        return reponse;
    }
    match sync_control::executer(db_path, &demande) {
        Ok(valeur) => resultat_succes(&valeur),
        Err(erreur) => {
            CallToolResult::error(format!("contrôle impossible : {erreur:#}").into_contents())
        }
    }
}

impl ServerHandler for ArbreMcp {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        config.server_info = Implementation::new("arbre-gpui", env!("CARGO_PKG_VERSION"));
        config.instructions = Some(
            "Outils sur la base généalogique SQLite d'arbre-gpui. \
             Lecture : base ouverte en READ_ONLY à chaque appel ; parcours du \
             graphe (get_family, get_ancestors, get_descendants, \
             find_relationship_path, audit_lignee) avec niveau de preuve par lien. \
             Écriture : exige un droit permanent de l'agent, accordé une fois \
             dans l'application (onglet Agents pour gérer et révoquer) ; \
             chaque écriture de arbre.db reste journalisée (research_log), au plus une sauvegarde par heure ; \
             le catalogue documents.db se lit par chercher_documents, documents_a_lire, \
             documents_etat, document_details et documents_journal, et s'écrit à \
             l'unité (enregistrer_document) ou par lot atomique (importer_documents) ; \
             il utilise son journal local journal_documents et sa propre copie horaire."
                .into(),
        );
        config
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, McpError>> + MaybeSendFuture + '_ {
        std::future::ready(Ok(ListToolsResult::with_all_items(definitions())))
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
        let peer = context.peer.clone();
        let progress_token = context.meta.get_progress_token();
        async move {
            let reponse = if ecriture::OUTILS_ECRITURE.contains(&nom.as_str()) {
                reponse_ecriture(&db_path, &nom, &args, &agent, &peer, progress_token.clone()).await
            } else if documents::OUTILS_ECRITURE.contains(&nom.as_str()) {
                reponse_documents(&db_path, &nom, &args, &agent, &peer, progress_token.clone())
                    .await
            } else if edition::OUTILS_EDITION.contains(&nom.as_str())
                || chronique::OUTILS.contains(&nom.as_str())
            {
                reponse_edition(&db_path, &nom, &args, &agent, &peer, progress_token.clone()).await
            } else if filae_jobs::OUTILS_JOBS.contains(&nom.as_str()) {
                reponse_job(&db_path, &nom, &args, &agent, &peer, progress_token.clone()).await
            } else if sync_control::OUTILS_CONTROL.contains(&nom.as_str()) {
                reponse_control(&db_path, &args, &agent, &peer, progress_token.clone()).await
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
