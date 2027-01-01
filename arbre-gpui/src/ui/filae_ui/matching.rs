use gpui::Context;

use crate::{
    filae::{self, Failure},
    model::{PersonId, Tree},
    ui::GenealogyApp,
};

impl GenealogyApp {
    /// Énumère les personnes de l'arbre en ligne et propose des liens avec
    /// la base (appariement en masse, scripts/filae-api.md §3.2). Rien
    /// n'est écrit : les propositions attendent la validation de l'utilisateur.
    pub(super) fn filae_match(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        self.filae_run_tracked(
            "match",
            "Recherche de liens possibles…",
            cx,
            move |client, progress| {
                let remote =
                    filae::matching::enumerate(client, filae::matching::PAGE_SIZE, progress)?;
                let tree = Tree::load(&database)
                    .map_err(|error| Failure::Other(format!("{error:#}")))?;
                let links = filae::load_links(&database)
                    .map_err(|error| Failure::Other(format!("{error:#}")))?;
                Ok(filae::matching::propose(&tree, &links, &remote))
            },
            move |app, report: filae::matching::MatchReport, _| {
                let summary = format!(
                    "{} propositions (dont {} sûres), {} ambiguës, {} conflits, {} écartées (vie privée), {} déjà reliées.",
                    report.proposals.len(),
                    report.sure(),
                    report.ambiguous,
                    report.conflicts,
                    report.skipped_private,
                    report.already_linked
                );
                app.filae.match_report = Some(report);
                app.filae.progress = None;
                app.filae.progress_owner = None;
                app.filae_tell(summary, false);
            },
        );
    }

    /// Écrit les propositions validées (toutes, ou seulement les « sûres ») :
    /// sauvegarde horodatée de la base d'abord, puis un seul lot transactionnel.
    /// Le clic est l'accord explicite de l'utilisateur pour cette écriture.
    pub(super) fn filae_link_proposals(&mut self, sure_only: bool, cx: &mut Context<Self>) {
        if self.filae.busy.is_some() {
            return;
        }
        let Some(database) = self.database_path.clone() else {
            return;
        };
        let Some(report) = self.filae.match_report.clone() else {
            return;
        };
        let selected: Vec<(PersonId, String)> = report
            .proposals
            .iter()
            .filter(|proposal| !sure_only || proposal.sure)
            .map(|proposal| (proposal.person, proposal.remote_id.clone()))
            .collect();
        if selected.is_empty() {
            return;
        }
        let stamp = crate::services::now_iso().replace([':', '-'], "");
        let stem = database
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("arbre");
        let destination =
            crate::database_folder(&database).join(format!("{stem}_avant_appariement_{stamp}.db"));
        if let Err(error) = crate::services::backup_database(&database, &destination) {
            self.filae_tell(
                format!("Sauvegarde impossible, rien n’a été écrit : {error:#}"),
                true,
            );
            return;
        }
        match filae::save_links(&database, &selected) {
            Ok(written) => {
                let skipped = selected.len() - written;
                let done: std::collections::HashSet<PersonId> =
                    selected.iter().map(|(person, _)| *person).collect();
                if let Some(report) = &mut self.filae.match_report {
                    report
                        .proposals
                        .retain(|proposal| !done.contains(&proposal.person));
                }
                self.filae.links = filae::load_links(&database).unwrap_or_default();
                self.disk_state = crate::services::disk_state(&database);
                self.filae_tell(
                    format!("{written} fiches reliées, {skipped} ignorées (déjà en place ou fiche distante déjà prise)."),
                    skipped > 0,
                );
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }
}
