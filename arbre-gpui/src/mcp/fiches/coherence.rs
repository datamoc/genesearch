//! Contrôle de cohérence des dates, à partir du même moteur que la vue Preuves.

use std::path::Path;

use anyhow::{Result, bail};
use rmcp::model::JsonObject;
use serde_json::{Value, json};

use crate::mcp::tools;
use crate::model::Tree;
use crate::view_model::{AlertKind, AlertSeverity, CoherenceAlert, coherence_alerts};

fn kind_key(kind: AlertKind) -> &'static str {
    match kind {
        AlertKind::BirthAfterDeath => "naissance_apres_deces",
        AlertKind::ParentBornAfterChild => "parent_ne_apres_enfant",
        AlertKind::ParentAge => "ecart_age_parent_enfant",
    }
}

fn event_place(tree: &Tree, person: i64, event: i64) -> Option<String> {
    tree.events(person)
        .iter()
        .find(|candidate| candidate.id == event)
        .and_then(|candidate| candidate.place.clone())
}

fn alerte_json(tree: &Tree, alerte: &CoherenceAlert) -> Value {
    json!({
        "type": kind_key(alerte.kind),
        "libelle": alerte.kind.label(),
        "severite": alerte.severity.label(),
        "contradiction": alerte.severity == AlertSeverity::Contradiction,
        "certitude": alerte.certainty,
        "enfant": {
            "id": alerte.child_id,
            "nom": tree.person(alerte.child_id).map(|p| p.full_name.clone()),
            "evenement_id": alerte.child_event_id,
            "date": alerte.child_date,
            "lieu": event_place(tree, alerte.child_id, alerte.child_event_id),
        },
        "parent": {
            "id": alerte.parent_id,
            "nom": tree.person(alerte.parent_id).map(|p| p.full_name.clone()),
            "evenement_id": alerte.parent_event_id,
            "date": alerte.parent_date,
            "lieu": event_place(tree, alerte.parent_id, alerte.parent_event_id),
        },
        "relation_id": alerte.relation_id,
        "message": alerte.message,
    })
}

/// Signaux de cohérence des dates exactes. `severite` accepte `toutes`
/// (défaut), `contradiction` ou `revue`; les compteurs restent globaux.
pub fn controler_coherence(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let severite = match args
        .as_ref()
        .and_then(|a| a.get("severite"))
        .and_then(Value::as_str)
    {
        None => "toutes",
        Some("toutes") => "toutes",
        Some("contradiction") => "contradiction",
        Some("revue") => "revue",
        Some(autre) => {
            bail!("severite inconnue : {autre} (attendu : toutes, contradiction, revue)")
        }
    };
    let limite = tools::limit_arg(args, "limite", 100)?;
    let tree = Tree::load(db)?;
    let toutes = coherence_alerts(&tree);
    let contradictions = toutes
        .iter()
        .filter(|alerte| alerte.severity == AlertSeverity::Contradiction)
        .count();
    let a_revoir = toutes.len() - contradictions;
    let selection: Vec<&CoherenceAlert> = toutes
        .iter()
        .filter(|alerte| {
            severite == "toutes"
                || (severite == "contradiction" && alerte.severity == AlertSeverity::Contradiction)
                || (severite == "revue" && alerte.severity == AlertSeverity::Review)
        })
        .collect();
    let alertes: Vec<Value> = selection
        .iter()
        .take(limite as usize)
        .map(|alerte| alerte_json(&tree, alerte))
        .collect();
    // Tree::load ouvre déjà la base en lecture seule.
    Ok(json!({
        "total": toutes.len(),
        "contradictions": contradictions,
        "a_revoir": a_revoir,
        "severite": severite,
        "limite": limite,
        "alertes": alertes,
        "a_conclure": false,
        "note": "Signaux de niveau C fondés sur des dates exactes ; ce ne sont pas des corrections automatiques.",
    }))
}
