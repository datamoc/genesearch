//! Filae view: sign-in, one sheet beside the local person, copies on demand.
//!
//! Ancien `ui/filae_ui.rs` monolithique (1 298 lignes), découpé par domaine :
//! session, envois, synchronisations, appariements, vue.

mod matching;
mod send;
mod session;
mod sync;
mod view;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use gpui::{Context, Entity, Window, prelude::*};
use gpui_component::input::InputState;

use super::GenealogyApp;
use crate::{
    filae::{self, Change, Client, Line, Sheet},
    model::PersonId,
};

pub(super) const GENEANET: &str = "https://www.geneanet.org/";

pub(in crate::ui) struct Pending {
    pub(super) line: Line,
    pub(super) change: Change,
}

/// Ce que vise un envoi de document : le changement en attente (la valeur de
/// l’événement puis le document lié) ou une ligne dont l’événement existe déjà
/// sur Filae (le document seul, lié à cet événement).
#[derive(Clone)]
pub(in crate::ui) enum SendTarget {
    Pending,
    Line(Box<Line>),
}

pub(super) struct FilaeUi {
    pub(super) client: Arc<Mutex<Client>>,
    pub(super) email: Entity<InputState>,
    pub(super) password: Entity<InputState>,
    pub(super) signed_in: bool,
    /// The kept session is tried once, when the view is first used.
    pub(super) resumed: bool,
    pub(super) busy: Option<&'static str>,
    /// Option « forcer » : ignorer la fenêtre de fraîcheur de 7 jours
    /// (règle de Michel du 31/12/2026) pour les deux synchronisations.
    pub(super) forcer: bool,
    pub(super) links: HashMap<PersonId, String>,
    pub(super) sheet: Option<(PersonId, Sheet)>,
    /// Dernier résumé de synchronisation affiché sous les boutons.
    pub(super) last_sync: Option<String>,
    /// Progression du lot en cours, ou dernière progression persistée d'un lot
    /// interrompu (rechargée depuis la base à l'ouverture).
    pub(super) progress: Option<String>,
    /// À quelle carte appartient la progression (« sync » ou « match »).
    pub(super) progress_owner: Option<&'static str>,
    /// Proposition d'appariements en masse, en attente de validation.
    pub(super) match_report: Option<filae::matching::MatchReport>,
    pub(super) pending: Option<Pending>,
    pub(super) message: Option<(String, bool)>,
}

impl FilaeUi {
    pub fn new(
        database: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<GenealogyApp>,
    ) -> Self {
        let progress = database.and_then(filae::sync::load_progress);
        Self {
            client: Arc::new(Mutex::new(Client::new())),
            email: cx.new(|cx| InputState::new(window, cx).placeholder("Adresse e-mail Filae")),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Mot de passe Filae")
                    .masked(true)
            }),
            signed_in: false,
            resumed: false,
            busy: None,
            forcer: false,
            links: database.map(links).unwrap_or_default(),
            sheet: None,
            last_sync: None,
            progress_owner: progress.is_some().then_some("sync"),
            progress,
            match_report: None,
            pending: None,
            message: None,
        }
    }

    /// Another database, or the same one read again.
    pub fn database_loaded(&mut self, database: &Path) {
        self.links = links(database);
        self.pending = None;
        self.match_report = None;
        self.progress = filae::sync::load_progress(database);
        self.progress_owner = self.progress.is_some().then_some("sync");
    }
}

pub(super) fn links(database: &Path) -> HashMap<PersonId, String> {
    filae::load_links(database).unwrap_or_default()
}

/// Dossier d'arrivée des documents téléchargés : `travail/sources/filae`
/// à côté de la base, comme les autres sources locales.
pub(super) fn filae_documents_folder(database: &Path) -> PathBuf {
    filae::sync::documents_folder(database)
}

/// « 1834–1905 », « 1834–? » : les années d'une proposition, pour l'aperçu.
pub(super) fn years_text(birth: Option<i64>, death: Option<i64>) -> String {
    format!(
        "{}–{}",
        birth.map_or("?".to_string(), |year| year.to_string()),
        death.map_or("?".to_string(), |year| year.to_string())
    )
}
