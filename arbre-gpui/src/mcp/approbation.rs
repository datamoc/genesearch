//! File d'approbation UI pour les outils MCP d'écriture (phases 2 et 2b).
//!
//! Phase 2b : les agents détenteurs d'un droit permanent (voir `droits.rs`)
//! écrivent sans modale. Un agent inconnu dépose une `Demande` dans la file
//! statique puis attend la décision de l'utilisateur dans l'application
//! (modale « Autoriser l'agent », 180 s max). Sans décision à temps, la
//! demande est refusée. L'UI retire les demandes via `prochaine()` et répond
//! via le canal de la demande.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;

/// Délai maximal d'attente de la décision de l'utilisateur.
pub const DELAI_APPROBATION: Duration = Duration::from_secs(180);

/// Une demande d'autorisation d'agent en attente de décision dans l'UI.
pub struct Demande {
    pub id: u64,
    /// Nom déclaré de l'agent demandeur (clientInfo.name MCP).
    pub agent: String,
    /// Nom de l'outil MCP demandeur.
    pub outil: String,
    /// Résumé lisible de l'opération (paramètres validés), affiché dans la modale.
    pub resume: String,
    /// Canal de réponse : l'UI y envoie `true` (autoriser) ou `false` (refuser).
    pub reponse: tokio::sync::oneshot::Sender<bool>,
}

static FILE: Mutex<VecDeque<Demande>> = Mutex::new(VecDeque::new());
static PROCHAIN_ID: AtomicU64 = AtomicU64::new(1);

/// Dépose une demande et attend la décision (ou le délai maximal).
/// Retourne `true` si l'utilisateur a autorisé l'agent.
pub async fn demander(agent: &str, outil: &str, resume: String) -> Result<bool> {
    demander_avec_delai(agent, outil, resume, DELAI_APPROBATION).await
}

/// Variante à délai paramétrable (tests).
pub async fn demander_avec_delai(
    agent: &str,
    outil: &str,
    resume: String,
    delai: Duration,
) -> Result<bool> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut file = FILE.lock().unwrap_or_else(|e| e.into_inner());
        file.push_back(Demande {
            id: PROCHAIN_ID.fetch_add(1, Ordering::SeqCst),
            agent: agent.to_string(),
            outil: outil.to_string(),
            resume,
            reponse: tx,
        });
    }
    Ok(match tokio::time::timeout(delai, rx).await {
        Ok(Ok(approuve)) => approuve,
        // Canal fermé (UI partie) ou délai dépassé : refus par défaut.
        Ok(Err(_)) | Err(_) => false,
    })
}

/// Retire la prochaine demande en attente (appelé par le poller de l'UI).
pub fn prochaine() -> Option<Demande> {
    FILE.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les deux tests partagent la file statique : ils sont sérialisés pour
    /// ne pas se voler mutuellement leurs demandes.
    static SERIE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Vide la file des demandes résiduelles d'un test précédent.
    fn vider_file() {
        while prochaine().is_some() {}
    }

    #[tokio::test]
    async fn delai_sans_decision_refuse() {
        let _garde = SERIE.lock().await;
        vider_file();
        let approuve = demander_avec_delai(
            "agent-delai",
            "journaliser_recherche",
            "test".into(),
            Duration::from_millis(150),
        )
        .await
        .unwrap();
        assert!(!approuve, "sans décision à temps, la demande est refusée");
        // La demande expirée reste dans la file : l'UI la verra fermée.
        let demande = prochaine().unwrap();
        assert_eq!(demande.agent, "agent-delai");
        assert!(demande.reponse.is_closed());
    }

    #[tokio::test]
    async fn decision_de_lui_transmise() {
        let _garde = SERIE.lock().await;
        vider_file();
        let tache = tokio::spawn(demander_avec_delai(
            "agent-decision",
            "journaliser_recherche",
            "test".into(),
            Duration::from_secs(5),
        ));
        // Laisse le temps à la demande d'arriver dans la file.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let demande = prochaine().unwrap();
        assert_eq!(demande.outil, "journaliser_recherche");
        assert_eq!(demande.agent, "agent-decision");
        demande.reponse.send(true).unwrap();
        let approuve = tache.await.unwrap().unwrap();
        assert!(approuve);
    }
}
