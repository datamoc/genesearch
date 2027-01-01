//! Tests du magasin de droits par agent (phase 2b) — inclus depuis `droits.rs`.

use super::*;

/// Base jetable dans un dossier temporaire unique.
struct BaseJetable {
    dossier: PathBuf,
    base: PathBuf,
}

impl BaseJetable {
    fn nouvelle() -> Self {
        let uniques = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dossier = std::env::temp_dir().join(format!(
            "arbre-droits-test-{}-{uniques}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dossier).unwrap();
        let base = dossier.join("arbre.db");
        std::fs::write(&base, b"base factice").unwrap();
        Self { dossier, base }
    }
}

impl Drop for BaseJetable {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dossier);
    }
}

#[test]
fn accorder_puis_verifier_chaque_portee() {
    let base = BaseJetable::nouvelle();
    assert!(!est_autorise(&base.base, "client-mcp", PORTEE_SCRIPTS));
    accorder(&base.base, "client-mcp", &PORTEES_MCP).unwrap();
    for portee in PORTEES_MCP {
        assert!(
            est_autorise(&base.base, "client-mcp", portee),
            "portée {portee}"
        );
    }
    // La portée scripts n'est pas couverte par une autorisation MCP.
    assert!(!est_autorise(&base.base, "client-mcp", PORTEE_SCRIPTS));
    // Un autre agent n'hérite de rien.
    assert!(!est_autorise(&base.base, "autre-agent", PORTEES_MCP[0]));
}

#[test]
fn accorder_fusionne_les_portees() {
    let base = BaseJetable::nouvelle();
    accorder(&base.base, "agent", &[PORTEE_SCRIPTS]).unwrap();
    accorder(&base.base, "agent", &[PORTEES_MCP[2]]).unwrap();
    assert!(est_autorise(&base.base, "agent", PORTEE_SCRIPTS));
    assert!(est_autorise(&base.base, "agent", PORTEES_MCP[2]));
    assert!(!est_autorise(&base.base, "agent", PORTEES_MCP[0]));
    // Pas de doublon après double accreditation de la même portée.
    accorder(&base.base, "agent", &[PORTEE_SCRIPTS]).unwrap();
    let agents = liste(&base.base);
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].portees.len(), 2);
}

#[test]
fn revoquer_retir_tout_acces() {
    let base = BaseJetable::nouvelle();
    accorder(&base.base, "agent", &[PORTEE_SCRIPTS]).unwrap();
    assert!(revoquer(&base.base, "agent").unwrap());
    assert!(!est_autorise(&base.base, "agent", PORTEE_SCRIPTS));
    // Révoquer un agent inconnu retourne faux et ne crée pas de fichier.
    assert!(!revoquer(&base.base, "inconnu").unwrap());
}

#[test]
fn fichier_absent_ou_corrompu_donne_droits_vides() {
    let base = BaseJetable::nouvelle();
    // Fichier absent.
    assert!(liste(&base.base).is_empty());
    assert!(!est_autorise(&base.base, "agent", PORTEE_SCRIPTS));
    // Fichier corrompu.
    std::fs::write(chemin_fichier(&base.base), b"{ pas du json").unwrap();
    assert!(liste(&base.base).is_empty());
    assert!(!est_autorise(&base.base, "agent", PORTEE_SCRIPTS));
    // Une accreditation après corruption repart d'une base saine.
    accorder(&base.base, "agent", &[PORTEE_SCRIPTS]).unwrap();
    assert!(est_autorise(&base.base, "agent", PORTEE_SCRIPTS));
}

#[test]
fn noms_et_portees_invalides_sont_refuses() {
    let base = BaseJetable::nouvelle();
    assert!(accorder(&base.base, "   ", &[PORTEE_SCRIPTS]).is_err());
    assert!(accorder(&base.base, &"x".repeat(101), &[PORTEE_SCRIPTS]).is_err());
    assert!(accorder(&base.base, "a\nb", &[PORTEE_SCRIPTS]).is_err());
    assert!(accorder(&base.base, "agent", &["mcp:detruire_tout"]).is_err());
    assert!(revoquer(&base.base, "").is_err());
    // Rien n'a été écrit.
    assert!(liste(&base.base).is_empty());
}

#[test]
fn format_fichier_partage_avec_python() {
    let base = BaseJetable::nouvelle();
    accorder(&base.base, "mon-agent", &[PORTEE_SCRIPTS, PORTEES_MCP[1]]).unwrap();
    let contenu = std::fs::read_to_string(chemin_fichier(&base.base)).unwrap();
    let valeur: serde_json::Value = serde_json::from_str(&contenu).unwrap();
    assert_eq!(valeur["version"], 1);
    let entree = &valeur["agents"]["mon-agent"];
    assert!(entree["accorde_le"].as_str().unwrap().ends_with('Z'));
    let portees: Vec<&str> = entree["portees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(portees, vec!["mcp:ajouter_affirmation", "scripts"]);
    // derniere_utilisation absente tant que l'agent n'a pas écrit.
    assert!(entree.get("derniere_utilisation").is_none());
}

#[test]
fn marquer_utilisation_horodate_sans_jamais_echouer() {
    let base = BaseJetable::nouvelle();
    // Agent inconnu : ne fait rien, ne panique pas.
    marquer_utilisation(&base.base, "inconnu");
    accorder(&base.base, "agent", &[PORTEE_SCRIPTS]).unwrap();
    marquer_utilisation(&base.base, "agent");
    let agents = liste(&base.base);
    assert!(agents[0].derniere_utilisation.is_some());
    // Nom invalide : ne panique pas non plus.
    marquer_utilisation(&base.base, "");
}

#[test]
fn chemin_fichier_derive_du_stem_de_la_base() {
    let base = Path::new("C:/donnees/mon_arbre.db");
    assert_eq!(
        chemin_fichier(base),
        PathBuf::from("C:/donnees/mon_arbre.droits-agents.json")
    );
}
