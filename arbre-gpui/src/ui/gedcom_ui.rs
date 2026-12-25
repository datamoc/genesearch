//! Import (S3) and export (S4) GEDCOM modals and actions.

use std::path::{Path, PathBuf};

use gpui::{Context, Div, PathPromptOptions, Window, div, prelude::*, px, rgb};

use super::{GenealogyApp, theme};
use crate::{
    gedcom::{self, ExportOptions, ExportReport, ImportOptions, ImportReport},
    services,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportDestination {
    CurrentDatabase,
    NewDatabase,
}

#[derive(Clone, Debug)]
pub(super) struct GedcomUiState {
    pub export_open: bool,
    pub export_complete: bool,
    pub export_include_living: bool,
    pub export_include_journal: bool,
    pub export_include_documents: bool,
    pub export_report: Option<ExportReport>,
    pub export_error: Option<String>,
    pub import_open: bool,
    pub import_file: Option<PathBuf>,
    pub import_restore: bool,
    pub import_merge: bool,
    pub import_destination: ImportDestination,
    pub import_report: Option<ImportReport>,
    pub import_error: Option<String>,
}

impl Default for GedcomUiState {
    fn default() -> Self {
        Self {
            export_open: false,
            export_complete: true,
            export_include_living: false,
            export_include_journal: false,
            export_include_documents: true,
            export_report: None,
            export_error: None,
            import_open: false,
            import_file: None,
            import_restore: false,
            import_merge: false,
            import_destination: ImportDestination::CurrentDatabase,
            import_report: None,
            import_error: None,
        }
    }
}

impl GenealogyApp {
    pub(super) fn open_export_gedcom(&mut self, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        self.gedcom_state.import_open = false;
        self.gedcom_state.export_open = true;
        self.gedcom_state.export_report = None;
        self.gedcom_state.export_error = None;
        cx.notify();
    }

    pub(super) fn close_export_gedcom(&mut self, cx: &mut Context<Self>) {
        self.gedcom_state.export_open = false;
        cx.notify();
    }

    pub(super) fn open_import_gedcom(&mut self, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        self.gedcom_state.export_open = false;
        self.gedcom_state.import_open = true;
        self.gedcom_state.import_report = None;
        self.gedcom_state.import_error = None;
        self.gedcom_state.import_destination = if self.database_path.is_some() {
            ImportDestination::CurrentDatabase
        } else {
            ImportDestination::NewDatabase
        };
        cx.notify();
    }

    pub(super) fn close_import_gedcom(&mut self, cx: &mut Context<Self>) {
        self.gedcom_state.import_open = false;
        cx.notify();
    }

    fn prompt_export_gedcom_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(db_path) = self.database_path.clone() else {
            self.gedcom_state.export_error = Some("Aucune base ouverte.".to_string());
            cx.notify();
            return;
        };
        let directory = db_path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let default_name = if self.gedcom_state.export_include_living {
            "arbre_prive.ged"
        } else {
            "arbre_masque.ged"
        };
        let options = ExportOptions {
            complete: self.gedcom_state.export_complete,
            include_living: self.gedcom_state.export_include_living,
            include_journal: self.gedcom_state.export_include_journal,
            include_documents: self.gedcom_state.export_include_documents,
        };
        let receiver = cx.prompt_for_new_path(&directory, Some(default_name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(raw_path))) = receiver.await else {
                return;
            };
            let out_path = ensure_ged_extension(&raw_path);
            let result = gedcom::export_gedcom(&db_path, &out_path, &options);
            let _ = this.update_in(cx, |app, _, cx| {
                match result {
                    Ok(report) => {
                        app.gedcom_state.export_error = None;
                        app.gedcom_state.export_report = Some(report.clone());
                        app.set_status_info(format!(
                            "Export GEDCOM terminé : {} ({} personnes, {} masquées).",
                            report.output_path.display(),
                            report.persons,
                            report.masked
                        ));
                    }
                    Err(error) => {
                        app.gedcom_state.export_report = None;
                        app.gedcom_state.export_error = Some(format!("{error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prompt_pick_gedcom_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choisir un fichier GEDCOM (*.ged)".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, _, cx| {
                app.gedcom_state.import_file = Some(path);
                app.gedcom_state.import_error = None;
                app.gedcom_state.import_report = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn run_import_gedcom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ged_path) = self.gedcom_state.import_file.clone() else {
            self.gedcom_state.import_error =
                Some("Choisissez d’abord un fichier .ged.".to_string());
            cx.notify();
            return;
        };
        let options = ImportOptions {
            label: "Import GEDCOM".to_string(),
            restore: self.gedcom_state.import_restore,
            merge: self.gedcom_state.import_merge,
            backup_before_write: true,
        };
        match self.gedcom_state.import_destination {
            ImportDestination::CurrentDatabase => {
                let Some(db_path) = self.database_path.clone() else {
                    self.gedcom_state.import_error = Some(
                        "Aucune base ouverte. Choisissez « Créer une nouvelle base ».".to_string(),
                    );
                    cx.notify();
                    return;
                };
                match gedcom::import_gedcom(&ged_path, &db_path, &options) {
                    Ok(report) => {
                        self.open_database_path(db_path, window, cx);
                        self.gedcom_state.import_open = true;
                        self.gedcom_state.import_error = None;
                        self.gedcom_state.import_report = Some(report);
                        cx.notify();
                    }
                    Err(error) => {
                        self.gedcom_state.import_report = None;
                        self.gedcom_state.import_error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
            }
            ImportDestination::NewDatabase => {
                let directory = ged_path
                    .parent()
                    .filter(|dir| !dir.as_os_str().is_empty())
                    .map(Path::to_path_buf)
                    .or_else(|| std::env::current_dir().ok())
                    .unwrap_or_else(|| PathBuf::from("."));
                let stem = ged_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("nouvel_arbre");
                let suggested = format!("{stem}.db");
                let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(raw_path))) = receiver.await else {
                        return;
                    };
                    let db_path = services::ensure_db_extension(&raw_path);
                    let result = services::create_database(&db_path, None).and_then(|_| {
                        gedcom::import_gedcom(
                            &ged_path,
                            &db_path,
                            &ImportOptions {
                                merge: false,
                                backup_before_write: false,
                                ..options
                            },
                        )
                    });
                    let _ = this.update_in(cx, |app, window, cx| {
                        match result {
                            Ok(report) => {
                                app.open_database_path(db_path, window, cx);
                                app.gedcom_state.import_open = true;
                                app.gedcom_state.import_error = None;
                                app.gedcom_state.import_report = Some(report);
                            }
                            Err(error) => {
                                app.gedcom_state.import_report = None;
                                app.gedcom_state.import_error = Some(format!("{error:#}"));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    pub(super) fn export_gedcom_overlay(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.gedcom_state;
        let mut body = theme::card()
            .w(px(560.))
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(theme::section_title("Exporter un GEDCOM"))
                    .child(
                        theme::button("close-export-gedcom", "Fermer", false)
                            .on_click(cx.listener(|this, _, _, cx| this.close_export_gedcom(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        theme::button(
                            "exp-complete",
                            if state.export_complete {
                                "✓ Export complet (sources & QUAY)"
                            } else {
                                "Export complet (sources & QUAY)"
                            },
                            state.export_complete,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.gedcom_state.export_complete = !this.gedcom_state.export_complete;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::button(
                            "exp-living",
                            if state.export_include_living {
                                "✓ Inclure les vivants (privé)"
                            } else {
                                "Masquer les vivants (partage)"
                            },
                            state.export_include_living,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.gedcom_state.export_include_living =
                                !this.gedcom_state.export_include_living;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::button(
                            "exp-journal",
                            if state.export_include_journal {
                                "✓ Avec journal"
                            } else {
                                "Avec journal"
                            },
                            state.export_include_journal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.gedcom_state.export_include_journal =
                                !this.gedcom_state.export_include_journal;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::button(
                            "exp-docs",
                            if state.export_include_documents {
                                "✓ Inclure les documents"
                            } else {
                                "Inclure les documents"
                            },
                            state.export_include_documents,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.gedcom_state.export_include_documents =
                                !this.gedcom_state.export_include_documents;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div().text_xs().text_color(rgb(theme::MUTED)).child(
                    if state.export_include_living {
                        "Mode privé : toutes les personnes vivantes seront incluses. Ne pas partager ce fichier."
                    } else {
                        "Mode partage : les personnes probablement vivantes sont anonymisées et contrôlées par une seconde passe anti-fuite."
                    },
                ),
            )
            .child(
                div().flex().gap_2().child(
                    theme::button("run-export-gedcom", "Choisir le fichier et exporter…", true)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.prompt_export_gedcom_file(window, cx);
                        })),
                ),
            );

        if let Some(error) = &state.export_error {
            body = body.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(theme::DANGER_SOFT))
                    .border_1()
                    .border_color(rgb(theme::DANGER))
                    .text_xs()
                    .child(error.clone()),
            );
        }
        if let Some(report) = &state.export_report {
            body = body.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(theme::ACCENT_SOFT))
                    .border_1()
                    .border_color(rgb(theme::ACCENT))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .child(format!("Fichier écrit : {}", report.output_path.display()))
                    .child(format!(
                        "{} personnes ({} masquées) · {} familles · {} sources · {} preuves · {} entrées de journal",
                        report.persons,
                        report.masked,
                        report.families,
                        report.sources,
                        report.citations,
                        report.journal
                    ))
                    .when(!report.missing_documents.is_empty(), |el| {
                        el.child(format!(
                            "Documents absents localement : {} ({})",
                            report.missing_documents.len(),
                            report
                                .missing_documents
                                .iter()
                                .take(3)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        ))
                    }),
            );
        }

        overlay_backdrop(body)
    }

    pub(super) fn import_gedcom_overlay(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.gedcom_state;
        let has_db = self.database_path.is_some();
        let db_non_empty = !self.tree.is_empty();
        let file_label = state
            .import_file
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Aucun fichier .ged sélectionné".to_string());

        let mut body = theme::card()
            .w(px(600.))
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(theme::section_title("Importer un GEDCOM"))
                    .child(
                        theme::button("close-import-gedcom", "Fermer", false)
                            .on_click(cx.listener(|this, _, _, cx| this.close_import_gedcom(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        theme::button("pick-import-ged", "Choisir un .ged…", false).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.prompt_pick_gedcom_file(window, cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(file_label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(has_db, |row| {
                        row.child(
                            theme::button(
                                "imp-dest-current",
                                "Base courante",
                                state.import_destination == ImportDestination::CurrentDatabase,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.gedcom_state.import_destination =
                                    ImportDestination::CurrentDatabase;
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        theme::button(
                            "imp-dest-new",
                            "Nouvelle base .db",
                            state.import_destination == ImportDestination::NewDatabase,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.gedcom_state.import_destination = ImportDestination::NewDatabase;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::button(
                            "imp-restore",
                            if state.import_restore {
                                "✓ Restaurer niveaux (export maison)"
                            } else {
                                "Restaurer niveaux (export maison)"
                            },
                            state.import_restore,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.gedcom_state.import_restore = !this.gedcom_state.import_restore;
                            cx.notify();
                        })),
                    )
                    .when(
                        db_non_empty
                            && state.import_destination == ImportDestination::CurrentDatabase,
                        |row| {
                            row.child(
                                theme::button(
                                    "imp-merge",
                                    if state.import_merge {
                                        "✓ Fusionner (sauvegarde auto)"
                                    } else {
                                        "Fusionner dans la base non vide"
                                    },
                                    state.import_merge,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.gedcom_state.import_merge =
                                            !this.gedcom_state.import_merge;
                                        cx.notify();
                                    },
                                )),
                            )
                        },
                    ),
            )
            .child(div().flex().gap_2().child(
                theme::button("run-import-gedcom", "Lancer l’import", true).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.run_import_gedcom(window, cx);
                    },
                )),
            ));

        if let Some(error) = &state.import_error {
            body = body.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(theme::DANGER_SOFT))
                    .border_1()
                    .border_color(rgb(theme::DANGER))
                    .text_xs()
                    .child(error.clone()),
            );
        }
        if let Some(report) = &state.import_report {
            body = body.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(theme::ACCENT_SOFT))
                    .border_1()
                    .border_color(rgb(theme::ACCENT))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .child(format!(
                        "Import réussi : {} personnes · {} événements · {} relations · {} sources",
                        report.persons, report.events, report.relations, report.sources
                    ))
                    .when_some(report.root_person_id, |el, root_id| {
                        el.child(format!("Personne racine (_ROOT) restaurée : n° {root_id}"))
                    })
                    .when_some(report.backup_path.as_ref(), |el, path| {
                        el.child(format!("Sauvegarde préalable : {}", path.display()))
                    })
                    .when(!report.skipped_tags.is_empty(), |el| {
                        let summary = report
                            .skipped_tags
                            .iter()
                            .take(6)
                            .map(|(tag, count)| format!("{tag} ({count})"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        el.child(format!("Tags non repris : {summary}"))
                    })
                    .children(report.warnings.iter().take(4).cloned()),
            );
        }

        overlay_backdrop(body)
    }
}

fn overlay_backdrop(card: Div) -> Div {
    div()
        .size_full()
        .absolute()
        .top_0()
        .left_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(theme::BAR).opacity(0.75))
        .occlude()
        .child(card)
}

fn ensure_ged_extension(path: &Path) -> PathBuf {
    if path.extension().is_none() {
        path.with_extension("ged")
    } else {
        path.to_path_buf()
    }
}
