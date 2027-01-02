//! Database selection (S1), creation (S2), welcome screen, empty database
//! state, recent databases (MRU) and root person selection.

use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use gpui::{
    Context, Div, ExternalPaths, Focusable, PathPromptOptions, PromptLevel, SharedString, Stateful,
    Window, div, prelude::*, px, rgb,
};
use gpui_component::input::Input;

use super::{GenealogyApp, SEARCH_LIMIT, theme, views::ViewMode};
use crate::{
    model::{PersonId, Tree},
    services,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StatusMessage {
    pub is_error: bool,
}

impl GenealogyApp {
    pub fn set_status_error(&mut self, message: impl Into<SharedString>) {
        self.status_message = Some((message.into(), StatusMessage { is_error: true }));
    }

    pub fn set_status_info(&mut self, message: impl Into<SharedString>) {
        self.status_message = Some((message.into(), StatusMessage { is_error: false }));
    }

    pub(super) fn dismiss_status(&mut self, cx: &mut Context<Self>) {
        self.status_message = None;
        cx.notify();
    }

    pub(super) fn toggle_file_menu(&mut self, cx: &mut Context<Self>) {
        self.file_menu_open = !self.file_menu_open;
        self.search_visible = false;
        cx.notify();
    }

    pub(super) fn open_root_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        if self.tree.is_empty() {
            self.set_status_info(
                "La base est vide : importez d’abord des personnes avant de définir la personne racine.",
            );
            cx.notify();
            return;
        }
        self.root_picker_open = true;
        self.root_picker_query.clear();
        self.root_search
            .update(cx, |input, cx| input.set_value("", window, cx));
        let handle = self.root_search.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    pub(super) fn close_root_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.root_picker_open = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn prompt_open_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        cx.notify();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Ouvrir une base SQLite".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| {
                app.open_database_path(path, window, cx);
            });
        })
        .detach();
    }

    pub(super) fn prompt_new_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        cx.notify();
        let directory = crate::save_folder(self.database_path.as_deref());
        let receiver = cx.prompt_for_new_path(&directory, Some("nouvel_arbre.db"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(raw_path))) = receiver.await else {
                return;
            };
            let path = services::ensure_extension(&raw_path, "db");
            let exists = path.exists();
            let confirmed = if exists {
                let name = path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or("ce fichier");
                let answer = cx.update(|window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        "Le fichier existe déjà",
                        Some(&format!(
                            "Remplacer « {name} » par une base vide ? L’ancien fichier \
                             sera gardé à côté, sous un autre nom."
                        )),
                        &["Remplacer", "Annuler"],
                        cx,
                    )
                });
                match answer {
                    Ok(rx) => matches!(rx.await, Ok(0)),
                    Err(_) => false,
                }
            } else {
                true
            };
            if !confirmed {
                return;
            }
            let _ = this.update_in(cx, |app, window, cx| {
                match services::create_database(&path, app.database_path.as_deref()) {
                    Ok(kept) => {
                        app.open_database_path(path, window, cx);
                        app.set_status_info(format!(
                            "Nouvelle base créée et ouverte.{}",
                            kept_note(kept.as_deref())
                        ));
                        cx.notify();
                    }
                    Err(error) => {
                        app.set_status_error(format!("{error:#}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn prompt_export_atlas_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        let tree = Arc::clone(&self.tree);
        let root_id = (self.current_id != 0).then_some(self.current_id);
        let title = self
            .database_path
            .as_deref()
            .and_then(Path::file_stem)
            .and_then(|s| s.to_str())
            .map(|stem| format!("Atlas généalogique — {stem}"))
            .unwrap_or_else(|| "Atlas généalogique".to_string());
        self.prompt_export("atlas_familial.html", window, cx, move |path| {
            let report = crate::atlas::export_static_atlas_html(&tree, root_id, &title, path)?;
            Ok(format!(
                "Atlas HTML exporté : {} ({} publiée(s), {} masquée(s), {} lieu(x)).",
                path.display(),
                report.persons_published,
                report.persons_masked,
                report.places_count
            ))
        });
    }

    /// Ask where to save, then write the file in the background. `job` returns
    /// the message to show.
    pub(super) fn prompt_export(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        job: impl FnOnce(&Path) -> Result<String> + Send + 'static,
    ) {
        let extension = Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        let folder = crate::save_folder(self.database_path.as_deref());
        let receiver = cx.prompt_for_new_path(&folder, Some(name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let path = services::ensure_extension(&path, extension);
            let result = cx
                .background_executor()
                .spawn(async move { job(&path) })
                .await;
            let _ = this.update_in(cx, |app, _, cx| {
                match result {
                    Ok(message) => app.set_status_info(message),
                    Err(error) => app.set_status_error(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn prompt_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        cx.notify();
        let Some(source) = self.database_path.clone() else {
            return;
        };
        let stem = source
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("arbre");
        let suggestion = format!("{stem}_{}.db", services::today_iso());
        let folder = crate::database_folder(&source).to_path_buf();
        let receiver = cx.prompt_for_new_path(&folder, Some(&suggestion));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let destination = services::ensure_extension(&path, "db");
            let target = destination.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let kept = services::backup_database(&source, &target)?;
                    let rotation = target.parent().and_then(|folder| {
                        let now = services::SimpleDateTime::now_utc();
                        services::analyze_backup_rotation(folder, now).ok()
                    });
                    anyhow::Ok((kept, rotation))
                })
                .await;
            let _ = this.update_in(cx, |app, _, cx| {
                match result {
                    Ok((kept, rotation)) => {
                        let rotation_note = rotation
                            .filter(|r| !r.to_delete.is_empty())
                            .map(|r| {
                                format!(
                                    " · rotation GFS : {} conservée(s), {} ancienne(s) détectée(s)",
                                    r.kept.len(),
                                    r.to_delete.len()
                                )
                            })
                            .unwrap_or_default();
                        app.set_status_info(format!(
                            "Copie enregistrée et vérifiée : {}{}{}",
                            destination.display(),
                            kept_note(kept.as_deref()),
                            rotation_note
                        ));
                    }
                    Err(error) => app.set_status_error(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Read the same database again, keeping the person, the view and the zoom.
    pub(super) fn reload_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        let Some(path) = self.database_path.clone() else {
            return;
        };
        let disk = services::disk_state(&path);
        let tree = match services::validate_database(&path).and_then(|()| Tree::load(&path)) {
            Ok(tree) => tree,
            Err(error) => {
                self.set_status_error(format!("Rechargement impossible : {error:#}"));
                cx.notify();
                return;
            }
        };
        self.install_tree(tree, &path, disk, cx);
        let (history, index) = surviving_history(&self.history, self.history_index, |id| {
            self.tree.person(id).is_some()
        });
        let current = history
            .get(index)
            .copied()
            .or_else(|| self.tree.default_racine())
            .or_else(|| self.tree.first_person_id());
        self.history = if history.is_empty() {
            current.into_iter().collect()
        } else {
            history
        };
        self.history_index = index;
        let lost = current != Some(self.current_id);
        self.current_id = current.unwrap_or(0);
        self.kinship_target = self
            .kinship_target
            .filter(|id| self.tree.person(*id).is_some())
            .or(current);
        self.close_record(cx);
        self.root_picker_open = false;
        self.set_status_info(if lost && current.is_some() {
            "Base rechargée. La personne affichée n’existe plus : en voici une autre."
        } else {
            "Base rechargée."
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Everything computed from the tree. The view state is left to the caller.
    fn install_tree(
        &mut self,
        tree: Tree,
        path: &Path,
        disk: services::DiskState,
        cx: &mut Context<Self>,
    ) {
        self.records = crate::records::Records::build(&tree, crate::database_folder(path));
        self.filae.database_loaded(path);
        self.proof_index = crate::view_model::ProofIndex::build(&tree);
        self.coherence_alerts = crate::view_model::coherence_alerts(&tree);
        self.statistics = OnceCell::new();
        self.map_data = OnceCell::new();
        self.fan = RefCell::default();
        self.tree_roots = HashMap::new();
        self.tree_scroll_request = None;
        self.pan = None;
        self.tree = Arc::new(tree);
        self.disk_state = disk;
        self.database_changed = false;
        // Pays GeoNames manquants pour les lieux de la nouvelle base.
        self.geo_scan_countries(cx);
    }

    /// Called when the window comes back to the front.
    pub(super) fn check_database_on_disk(&mut self, cx: &mut Context<Self>) {
        let changed = self
            .database_path
            .as_deref()
            .is_some_and(|path| services::disk_state(path) != self.disk_state);
        if changed != self.database_changed {
            self.database_changed = changed;
            cx.notify();
        }
    }

    pub(super) fn handle_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let candidate = paths
            .paths()
            .iter()
            .find(|path| is_database_extension(path));
        let Some(path) = candidate.cloned() else {
            self.set_status_error(
                "Déposez un fichier de base SQLite (*.db, *.sqlite ou *.sqlite3).",
            );
            cx.notify();
            return;
        };
        self.open_database_path(path, window, cx);
    }

    pub(super) fn open_database_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let disk = services::disk_state(&path);
        let tree = match services::validate_database(&path).and_then(|()| Tree::load(&path)) {
            Ok(tree) => tree,
            Err(error) => {
                // Keep the currently loaded database untouched on error.
                self.set_status_error(format!("{error:#}"));
                cx.notify();
                return;
            }
        };
        let root = tree.default_racine().or_else(|| tree.first_person_id());
        self.install_tree(tree, &path, disk, cx);
        self.open_notes = HashSet::new();
        self.selected_place = None;
        self.map_period = None;
        self.map_shows_all = false;
        self.records_state = Default::default();
        self.chronicle_open = None;
        self.file_menu_open = false;
        self.root_picker_open = false;
        self.search_visible = false;
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));

        self.database_label = path.display().to_string().into();
        self.database_path = Some(path.clone());
        if let Some(root_id) = root {
            self.current_id = root_id;
            self.history = vec![root_id];
            self.history_index = 0;
            self.kinship_target = Some(root_id);
        } else {
            self.current_id = 0;
            self.history = Vec::new();
            self.history_index = 0;
            self.kinship_target = None;
        }
        self.kinship_target_pinned = false;
        self.view = ViewMode::Family;
        self.status_message = None;

        self.app_config.record_opened(&path);
        let _ = self.app_config.save();
        self.update_window_title(window);
        cx.notify();
    }

    pub(super) fn choose_root_person(
        &mut self,
        person_id: PersonId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(db_path) = self.database_path.clone() else {
            return;
        };
        if let Err(error) = services::set_root_person_id(&db_path, person_id) {
            self.set_status_error(format!("{error:#}"));
            cx.notify();
            return;
        }
        // Our own change: no need to offer a reload.
        self.disk_state = services::disk_state(&db_path);
        self.root_picker_open = false;
        let name = self
            .tree
            .person(person_id)
            .map(|p| p.full_name.clone())
            .unwrap_or_else(|| format!("n° {person_id}"));
        self.select_person(person_id, window, cx);
        self.set_status_info(format!(
            "Personne racine enregistrée : {name} (n° {person_id})."
        ));
        cx.notify();
    }

    pub(super) fn toggle_pin_recent(&mut self, path: String, cx: &mut Context<Self>) {
        self.app_config.toggle_pin(&path);
        let _ = self.app_config.save();
        cx.notify();
    }

    pub(super) fn update_window_title(&self, window: &mut Window) {
        let title = match self.database_path.as_deref() {
            Some(path) => format!("Arbre généalogique — {}", path.display()),
            None => "Arbre généalogique".to_string(),
        };
        window.set_window_title(&title);
    }

    pub(super) fn status_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (message, kind) = self.status_message.as_ref()?;
        let (bg, border, text_color) = if kind.is_error {
            (theme::DANGER_SOFT, theme::DANGER, theme::TEXT)
        } else {
            (theme::ACCENT_SOFT, theme::ACCENT, theme::TEXT)
        };
        Some(
            div()
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_4()
                .py_2()
                .bg(rgb(bg))
                .border_b_1()
                .border_color(rgb(border))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(rgb(text_color))
                        .child(theme::text(message.clone())),
                )
                .child(
                    theme::button("dismiss-status", "Fermer", false)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_status(cx))),
                ),
        )
    }

    pub(super) fn database_changed_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.database_changed.then(|| {
            div()
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_4()
                .py_2()
                .bg(rgb(theme::HIGHLIGHT_SOFT))
                .border_b_1()
                .border_color(rgb(theme::HIGHLIGHT))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(rgb(theme::TEXT))
                        .child("La base a changé depuis son ouverture."),
                )
                .child(
                    theme::button("reload-database", "Recharger (F5)", true).on_click(
                        cx.listener(|this, _, window, cx| this.reload_database(window, cx)),
                    ),
                )
        })
    }

    pub(super) fn file_menu_popover(&self, cx: &mut Context<Self>) -> Div {
        let has_people = !self.tree.is_empty();
        let recents = self.app_config.recent_databases.clone();
        let mut menu = theme::card()
            .absolute()
            .top(px(36.))
            .left_0()
            .w(px(380.))
            .p_2()
            .shadow_lg()
            .occlude()
            .flex()
            .flex_col()
            .gap_1()
            .child(self.menu_item(
                "menu-open-db",
                "Ouvrir une base…",
                "Ctrl+O",
                true,
                cx.listener(|this, _, window, cx| this.prompt_open_database(window, cx)),
            ))
            .child(self.menu_item(
                "menu-new-db",
                "Nouvelle base…",
                "Ctrl+N",
                true,
                cx.listener(|this, _, window, cx| this.prompt_new_database(window, cx)),
            ))
            .child(self.menu_item(
                "menu-set-root",
                "Définir la personne racine…",
                "",
                has_people,
                cx.listener(move |this, _, window, cx| {
                    if has_people {
                        this.open_root_picker(window, cx);
                    }
                }),
            ))
            .child(self.menu_item(
                "menu-reload",
                "Recharger la base",
                "F5",
                true,
                cx.listener(|this, _, window, cx| this.reload_database(window, cx)),
            ))
            .child(self.menu_item(
                "menu-backup",
                "Sauvegarder une copie…",
                "",
                true,
                cx.listener(|this, _, window, cx| this.prompt_backup(window, cx)),
            ))
            .child(self.menu_item(
                "menu-import-gedcom",
                "Importer un GEDCOM…",
                "",
                true,
                cx.listener(|this, _, _, cx| this.open_import_gedcom(cx)),
            ))
            .child(self.menu_item(
                "menu-export-gedcom",
                "Exporter un GEDCOM…",
                "",
                self.database_path.is_some(),
                cx.listener(|this, _, _, cx| {
                    if this.database_path.is_some() {
                        this.open_export_gedcom(cx);
                    }
                }),
            ))
            .child(self.menu_item(
                "menu-export-atlas",
                "Exporter un Atlas HTML…",
                "",
                !self.tree.is_empty(),
                cx.listener(|this, _, window, cx| {
                    if !this.tree.is_empty() {
                        this.prompt_export_atlas_html(window, cx);
                    }
                }),
            ))
            .child(div().h(px(1.)).my_1().bg(rgb(theme::BORDER)))
            .child(div().px_2().child(theme::overline("BASES RÉCENTES")));

        if recents.is_empty() {
            menu = menu.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("Aucune base récente."),
            );
        } else {
            for (index, entry) in recents.iter().enumerate() {
                let open_path = PathBuf::from(&entry.path);
                let pin_path = entry.path.clone();
                let pinned = entry.pinned;
                let date_label = short_date(&entry.last_opened);
                menu = menu.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded_md()
                        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                        .child(
                            div()
                                .id(theme::element_id(format!("recent-menu-{index}")))
                                .flex_1()
                                .min_w_0()
                                .px_2()
                                .py_1()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_database_path(open_path.clone(), window, cx);
                                }))
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(theme::TEXT))
                                        .child(entry.file_name()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(theme::MUTED))
                                        .child(format!("{} · {}", entry.folder(), date_label)),
                                ),
                        )
                        .child(
                            theme::button(
                                format!("pin-menu-{index}"),
                                if pinned { "Épinglée" } else { "Épingler" },
                                pinned,
                            )
                            .text_xs()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.toggle_pin_recent(pin_path.clone(), cx);
                                },
                            )),
                        ),
                );
            }
        }
        menu
    }

    fn menu_item(
        &self,
        id: &'static str,
        label: &'static str,
        shortcut: &'static str,
        enabled: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(theme::element_id(id))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_2()
            .py_1()
            .rounded_md()
            .text_sm()
            .text_color(rgb(if enabled { theme::TEXT } else { theme::FAINT }))
            .when(enabled, |item| {
                item.cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                    .on_click(on_click)
            })
            .child(label)
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(shortcut),
            )
    }

    pub(super) fn root_picker_overlay(&self, cx: &mut Context<Self>) -> Div {
        let query = self.root_picker_query.trim();
        let people: Vec<_> = if query.is_empty() {
            self.tree.people().take(SEARCH_LIMIT).cloned().collect()
        } else {
            self.tree
                .search(query, SEARCH_LIMIT)
                .into_iter()
                .cloned()
                .collect()
        };
        let rows = people.into_iter().map(|person| {
            let id = person.id;
            let life = self.life_line(id);
            div()
                .id(theme::element_id(format!("root-pick-{id}")))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_root_person(id, window, cx);
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(theme::TEXT))
                        .child(person.full_name),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(format!("{life} · n° {id}")),
                )
        });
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
            .child(
                theme::card()
                    .w(px(520.))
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
                            .child(theme::section_title("Définir la personne racine"))
                            .child(
                                theme::button("close-root-picker", "Fermer", false).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_root_picker(window, cx);
                                    }),
                                ),
                            ),
                    )
                    .child(div().text_xs().text_color(rgb(theme::MUTED)).child(
                        "Cette personne s’affiche à l’ouverture. Le choix est enregistré dans la base.",
                    ))
                    .child(
                        Input::new(&self.root_search)
                            .w_full()
                            .cleanable(true)
                            .aria_label("Rechercher la personne racine"),
                    )
                    .child(div().flex().flex_col().gap_1().children(rows)),
            )
    }

    pub(super) fn welcome_screen(&self, cx: &mut Context<Self>) -> Div {
        let recents = self.app_config.recent_databases.clone();
        let mut recent_list = div().flex().flex_col().gap_2();
        if recents.is_empty() {
            recent_list =
                recent_list.child(div().text_sm().text_color(rgb(theme::MUTED)).child(
                    "Aucune base ouverte récemment. Glissez un fichier .db ici pour l’ouvrir.",
                ));
        } else {
            for (index, entry) in recents.iter().enumerate() {
                let open_path = PathBuf::from(&entry.path);
                let pin_path = entry.path.clone();
                let pinned = entry.pinned;
                let date_label = short_date(&entry.last_opened);
                recent_list = recent_list.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .bg(rgb(theme::SURFACE))
                        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                        .child(
                            div()
                                .id(theme::element_id(format!("welcome-recent-{index}")))
                                .flex_1()
                                .min_w_0()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_database_path(open_path.clone(), window, cx);
                                }))
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(theme::TEXT))
                                        .child(entry.file_name()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(theme::MUTED))
                                        .child(format!("{} · {}", entry.folder(), date_label)),
                                ),
                        )
                        .child(
                            theme::button(
                                format!("welcome-pin-{index}"),
                                if pinned { "Épinglée" } else { "Épingler" },
                                pinned,
                            )
                            .text_xs()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.toggle_pin_recent(pin_path.clone(), cx);
                                },
                            )),
                        ),
                );
            }
        }

        div()
            .flex_1()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_8()
            .child(
                div()
                    .w(px(680.))
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(theme::title("Arbre généalogique"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT_SOFT))
                                    .child(
                                        "Ouvrez une base SQLite existante, créez-en une nouvelle \
                                         ou glissez simplement un fichier .db sur cette fenêtre.",
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .child(
                                theme::button("welcome-open", "Ouvrir une base…", true)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.prompt_open_database(window, cx);
                                    })),
                            )
                            .child(
                                theme::button("welcome-new", "Nouvelle base…", false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.prompt_new_database(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(theme::overline("BASES RÉCENTES"))
                            .child(recent_list),
                    )
                    .child(
                        div()
                            .pt_3()
                            .border_t_1()
                            .border_color(rgb(theme::BORDER))
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(
                                "CLI : arbre-gpui [CHEMIN_DB] [--racine ID] [--vue NOM] [--check] · \
                                 Python : python recherche-genealogique/scripts/genealogie.py init arbre.db",
                            ),
                    ),
            )
    }

    pub(super) fn empty_database_screen(&self, cx: &mut Context<Self>) -> Div {
        let path_label = self.database_label.clone();
        div()
            .flex_1()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_8()
            .child(
                theme::card()
                    .w(px(620.))
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(theme::title("Base vide — 0 personne"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(format!("Base ouverte : {path_label}")),
                    )
                    .child(div().text_xs().text_color(rgb(theme::MUTED)).child(
                        "Pour y charger un arbre GEDCOM, lancez cette commande, puis appuyez sur F5 : \
                         python recherche-genealogique/scripts/genealogie.py importer mon_arbre.ged arbre.db",
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .child(theme::button("empty-reload", "Recharger", true).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.reload_database(window, cx);
                                }),
                            ))
                            .child(
                                theme::button("empty-open", "Ouvrir une autre base…", false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.prompt_open_database(window, cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn kept_note(kept: Option<&Path>) -> String {
    kept.map(|path| format!(" L’ancien fichier est gardé : {}", path.display()))
        .unwrap_or_default()
}

/// History without the people who left the database, and the index of the
/// current person, or of the closest earlier one.
fn surviving_history(
    history: &[PersonId],
    index: usize,
    exists: impl Fn(PersonId) -> bool,
) -> (Vec<PersonId>, usize) {
    let kept_until_index = history
        .iter()
        .take(index + 1)
        .filter(|id| exists(**id))
        .count();
    let kept = history.iter().copied().filter(|id| exists(*id)).collect();
    (kept, kept_until_index.saturating_sub(1))
}

fn is_database_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "db" | "sqlite" | "sqlite3"
            )
        })
}

fn short_date(timestamp: &str) -> &str {
    timestamp.split('T').next().unwrap_or(timestamp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_survives_a_reload() {
        assert_eq!(
            surviving_history(&[1, 2, 3], 1, |_| true),
            (vec![1, 2, 3], 1)
        );
        assert_eq!(
            surviving_history(&[1, 2, 3], 1, |id| id != 2),
            (vec![1, 3], 0)
        );
        assert_eq!(
            surviving_history(&[1, 2, 3], 2, |id| id != 1),
            (vec![2, 3], 1)
        );
        assert_eq!(surviving_history(&[1, 2], 0, |id| id != 1), (vec![2], 0));
        assert_eq!(surviving_history(&[1], 0, |_| false), (vec![], 0));
    }
}
