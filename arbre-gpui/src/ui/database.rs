//! Database selection (S1), creation (S2), welcome screen, empty database
//! state, recent databases (MRU) and root person selection.

use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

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
        let directory = self
            .database_path
            .as_deref()
            .and_then(Path::parent)
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&directory, Some("nouvel_arbre.db"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(raw_path))) = receiver.await else {
                return;
            };
            let path = services::ensure_db_extension(&raw_path);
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
                            "Voulez-vous vraiment écraser « {name} » ? \
                             Choisissez Annuler pour sélectionner un autre nom."
                        )),
                        &["Écraser", "Annuler"],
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
                match services::create_database(&path, exists) {
                    Ok(()) => {
                        app.open_database_path(path, window, cx);
                        app.set_status_info("Nouvelle base créée et ouverte.");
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

    pub(super) fn show_import_gedcom_note(&mut self, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        self.set_status_info(
            "L’import GEDCOM intégré arrive en P1 (jalon M3). En attendant : \
             python recherche-genealogique/scripts/genealogie.py importer mon_arbre.ged arbre.db",
        );
        cx.notify();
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
        let result = services::validate_database(&path).and_then(|()| Tree::load(&path));
        let tree = match result {
            Ok(tree) => Arc::new(tree),
            Err(error) => {
                // Keep the currently loaded database untouched on error.
                self.set_status_error(format!("{error:#}"));
                cx.notify();
                return;
            }
        };
        let root = self
            .app_config
            .root_person_id(&path)
            .filter(|id| tree.person(*id).is_some())
            .or_else(|| tree.default_racine())
            .or_else(|| tree.first_person_id());

        let folder = crate::database_folder(&path);
        self.records = crate::records::Records::build(&tree, folder);
        self.proof_index = crate::view_model::ProofIndex::build(&tree);
        self.coherence_alerts = crate::view_model::coherence_alerts(&tree);
        self.statistics = OnceCell::new();
        self.map_data = OnceCell::new();
        self.open_notes = HashSet::new();
        self.selected_place = None;
        self.map_period = None;
        self.records_state = Default::default();
        self.tree_roots = HashMap::new();
        self.tree_scroll_request = None;
        self.pan = None;
        self.file_menu_open = false;
        self.root_picker_open = false;
        self.search_visible = false;
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));

        self.tree = tree;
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
        self.app_config.set_root_person_id(&db_path, person_id);
        let _ = self.app_config.save();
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
                        .child(message.clone()),
                )
                .child(
                    theme::button("dismiss-status", "Fermer", false)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_status(cx))),
                ),
        )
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
                "",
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
                "menu-import-gedcom",
                "Importer un GEDCOM…",
                "P1",
                true,
                cx.listener(|this, _, _, cx| this.show_import_gedcom_note(cx)),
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
                        "Écrit parametres.racine_person_id dans la base (transaction + journal).",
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
                            )
                            .child(
                                theme::button("welcome-import", "Importer un GEDCOM…", false)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_import_gedcom_note(cx);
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
                        "Les 8 tables du schéma sont prêtes. Importez un fichier GEDCOM \
                                 ou ouvrez une autre base existante.",
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .child(
                                theme::button("empty-import", "Importer un GEDCOM…", true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_import_gedcom_note(cx);
                                    })),
                            )
                            .child(
                                theme::button("empty-root", "Définir la personne racine…", false)
                                    .opacity(0.6)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_root_picker(window, cx);
                                    })),
                            )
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
