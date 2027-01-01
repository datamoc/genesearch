use gpui::Context;

use super::filae_documents_folder;
use crate::{
    connectors::{Site, jobs},
    filae::{self, BatchReport, Failure},
    ui::GenealogyApp,
};

impl GenealogyApp {
    pub(super) fn filae_sync_tree(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        // Garde-fou anti-chevauchement : un job Filae lancé par MCP tourne
        // déjà (un seul worker par site, règle validée avec Michel).
        if jobs().running(Site::Filae).is_some() {
            self.filae_tell(
                "Un job Filae lancé par MCP est en cours : attendez sa fin (filae_job_status) avant de synchroniser ici.",
                true,
            );
            cx.notify();
            return;
        }
        let forcer = self.filae.forcer;
        self.filae_run_tracked(
            "sync",
            "Comparaison des fiches reliées…",
            cx,
            move |client, progress| {
                let mut persist = |p: &filae::SyncProgress| {
                    // Best effort : une écriture de progression ne doit jamais
                    // interrompre un long lot.
                    let _ = filae::sync::save_progress(&database, &p.display());
                    progress(p);
                };
                filae::sync::sync_tree(client, &database, &mut persist, forcer)
                    .map_err(|error| Failure::Other(format!("{error:#}")))
            },
            move |app, report: BatchReport, _| {
                let summary = format!(
                    "{} fiches lues, {} en échec, {} différentes, {} écartées (vie privée), {} récentes ignorées (7 jours).",
                    report.read(),
                    report.failed(),
                    report.differing(),
                    report.skipped,
                    report.recents
                );
                app.filae.last_sync = Some(summary.clone());
                app.filae.progress = None;
                app.filae.progress_owner = None;
                if let Some(database) = &app.database_path {
                    let _ = filae::sync::clear_progress(database);
                    app.disk_state = crate::services::disk_state(database);
                }
                app.filae_tell(summary, false);
            },
        );
    }

    /// Télécharge les documents des fiches reliées, un toutes les 10 secondes.
    pub(super) fn filae_sync_documents(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        // Garde-fou anti-chevauchement (voir filae_sync_tree).
        if jobs().running(Site::Filae).is_some() {
            self.filae_tell(
                "Un job Filae lancé par MCP est en cours : attendez sa fin (filae_job_status) avant de synchroniser ici.",
                true,
            );
            cx.notify();
            return;
        }
        let folder = filae_documents_folder(&database);
        let forcer = self.filae.forcer;
        self.filae_run_tracked(
            "sync",
            "Téléchargement des documents (1 toutes les 10 s)…",
            cx,
            move |client, progress| {
                let mut persist = |p: &filae::SyncProgress| {
                    // Best effort : une écriture de progression ne doit jamais
                    // interrompre un long lot.
                    let _ = filae::sync::save_progress(&database, &p.display());
                    progress(p);
                };
                filae::sync::sync_documents(client, &database, &folder, &mut persist, forcer)
                    .map_err(|error| Failure::Other(format!("{error:#}")))
            },
            move |app, report: filae::sync::SyncReport, _| {
                let summary = format!(
                    "{} téléchargés, {} déjà en base, {} sans image, {} personnes écartées, {} récentes ignorées (7 jours), {} échecs.",
                    report.downloaded,
                    report.already,
                    report.sans_image,
                    report.skipped,
                    report.recents,
                    report.failed
                );
                app.filae.last_sync = Some(summary.clone());
                app.filae.progress = None;
                app.filae.progress_owner = None;
                if let Some(database) = &app.database_path {
                    let _ = filae::sync::clear_progress(database);
                    app.disk_state = crate::services::disk_state(database);
                }
                app.filae_tell(summary, report.failed > 0);
            },
        );
    }
}
