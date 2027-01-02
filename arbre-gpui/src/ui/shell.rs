//! Window layout: navigation, top bar, search overlay and keyboard shortcuts.

use std::path::Path;

use gpui::{
    App, Context, Div, ExternalPaths, Focusable, KeyBinding, Stateful, Window, actions, deferred,
    div, prelude::*, px, rgb,
};
use gpui_component::input::Input;

use super::{GRAPH_ZOOM_STEP, GenealogyApp, SEARCH_LIMIT, theme, views::ViewMode};
use crate::model::{PersonId, search_full_text};

actions!(
    arbre,
    [
        Back,
        Forward,
        FocusSearch,
        Dismiss,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleDetails,
        OpenDatabase,
        NewDatabase,
        ReloadDatabase
    ]
);

const CONTEXT: &str = "Arbre";
const SIDEBAR_WIDTH: f32 = 196.;
const DETAILS_WIDTH: f32 = 312.;

pub fn init(cx: &mut App) {
    theme::init(cx);
    cx.bind_keys([
        KeyBinding::new("alt-left", Back, Some(CONTEXT)),
        KeyBinding::new("alt-right", Forward, Some(CONTEXT)),
        KeyBinding::new("ctrl-f", FocusSearch, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("ctrl-=", ZoomIn, Some(CONTEXT)),
        KeyBinding::new("ctrl-+", ZoomIn, Some(CONTEXT)),
        KeyBinding::new("ctrl--", ZoomOut, Some(CONTEXT)),
        KeyBinding::new("ctrl-0", ZoomReset, Some(CONTEXT)),
        KeyBinding::new("ctrl-d", ToggleDetails, Some(CONTEXT)),
        KeyBinding::new("ctrl-o", OpenDatabase, Some(CONTEXT)),
        KeyBinding::new("ctrl-n", NewDatabase, Some(CONTEXT)),
        KeyBinding::new("f5", ReloadDatabase, Some(CONTEXT)),
    ]);
}

const NAVIGATION: [(&str, &[ViewMode]); 5] = [
    (
        "ARBRE",
        &[
            ViewMode::Family,
            ViewMode::Ancestors,
            ViewMode::Descendants,
            ViewMode::Hourglass,
        ],
    ),
    (
        "ÉVENTAILS",
        &[ViewMode::FanAncestors, ViewMode::FanDescendants],
    ),
    (
        "EXPLORER",
        &[
            ViewMode::Timeline,
            ViewMode::Records,
            ViewMode::Chronicle,
            ViewMode::Map,
            ViewMode::Kinship,
            ViewMode::Proofs,
            ViewMode::Statistics,
        ],
    ),
    ("EN LIGNE", &[ViewMode::Filae, ViewMode::Geneanet]),
    ("OUTILS", &[ViewMode::Agents]),
];

impl GenealogyApp {
    fn sidebar(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let file = Path::new(self.database_label.as_ref())
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("base locale")
            .to_string();
        let folder = self
            .database_path
            .as_deref()
            .map(crate::database_folder)
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        let groups = NAVIGATION.map(|(heading, modes)| {
            let items = modes
                .iter()
                .map(|&mode| {
                    let selected = self.view == mode;
                    div()
                        .id(theme::element_id(format!("view-{mode:?}")))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .text_sm()
                        .text_color(rgb(if selected {
                            theme::TEXT
                        } else {
                            theme::TEXT_SOFT
                        }))
                        .when(selected, |item| item.bg(rgb(theme::ACCENT_SOFT)))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| this.show_view(mode, cx)))
                        .child(
                            div()
                                .w(px(3.))
                                .h(px(14.))
                                .rounded_full()
                                .when(selected, |mark| mark.bg(rgb(theme::HIGHLIGHT))),
                        )
                        .child(mode.label())
                })
                .collect::<Vec<_>>();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().px_3().child(theme::overline(heading)))
                .children(items)
        });
        div()
            .id("sidebar")
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_4()
            .p_3()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::BAR))
            .child(
                div()
                    .px_3()
                    .pt_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(theme::logo(30.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(theme::title("Généalogie"))
                            .child(theme::overline(theme::count(self.tree.len(), "personne"))),
                    ),
            )
            .children(groups)
            .child(div().flex_1())
            .child(
                div()
                    .px_3()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .text_xs()
                    .text_color(rgb(theme::FAINT))
                    .child(div().truncate().text_color(rgb(theme::MUTED)).child(file))
                    .when(!folder.is_empty(), |box_el| {
                        box_el.child(div().truncate().child(folder))
                    })
                    .child("Fiches modifiables par la vue Filae seulement"),
            )
    }

    fn search_result(&self, person_id: PersonId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let person = self.tree.person(person_id)?;
        let life = self.life_line(person_id);
        Some(
            div()
                .id(theme::element_id(format!("search-result-{person_id}")))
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
                    this.select_person(person_id, window, cx);
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(theme::TEXT))
                        .child(person.full_name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(format!("{life} · n° {person_id}")),
                ),
        )
    }

    fn search_results(&self, cx: &mut Context<Self>) -> Div {
        let mut shown_ids = self
            .tree
            .search(&self.query, SEARCH_LIMIT)
            .into_iter()
            .map(|person| person.id)
            .collect::<Vec<_>>();
        let results = shown_ids
            .iter()
            .copied()
            .filter_map(|id| self.search_result(id, cx))
            .collect::<Vec<_>>();
        let fts_results = if self.tree.has_fts() && self.query.trim().chars().count() >= 2 {
            let mut fts_ids = Vec::new();
            if let Some(path) = self.database_path.as_deref()
                && let Ok(hits) = search_full_text(path, &self.query, 24)
            {
                for hit in hits {
                    if let Some(person_id) = hit.person_id
                        && self.tree.person(person_id).is_some()
                        && !shown_ids.contains(&person_id)
                    {
                        shown_ids.push(person_id);
                        fts_ids.push(person_id);
                        if fts_ids.len() >= 5 {
                            break;
                        }
                    }
                }
            }
            fts_ids
                .into_iter()
                .filter_map(|id| self.search_result(id, cx))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let has_fts_results = !fts_results.is_empty();
        let no_results = results.is_empty() && !has_fts_results;
        theme::card()
            .absolute()
            .top(px(42.))
            .right_0()
            .w(px(560.))
            .p_1()
            .shadow_lg()
            .occlude()
            .children(results)
            .when(has_fts_results, |list| {
                list.child(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .border_t_1()
                        .border_color(rgb(theme::BORDER))
                        .child(theme::overline("AUTRES CORRESPONDANCES (FTS5)")),
                )
                .children(fts_results)
            })
            .when(no_results, |list| {
                list.child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child("Aucune personne ne correspond à cette recherche"),
                )
            })
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let back_enabled = self.history_index > 0;
        let forward_enabled = self.history_index + 1 < self.history.len();
        let show_search = self.search_visible && !self.query.trim().is_empty();
        let name = self
            .tree
            .person(self.current_id)
            .map(|person| person.full_name.clone())
            .unwrap_or_default();
        div()
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::BAR))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        theme::button("file-menu-toggle", "Fichier", self.file_menu_open)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_file_menu(cx))),
                    )
                    .when(self.file_menu_open, |anchor| {
                        anchor.child(deferred(self.file_menu_popover(cx)))
                    }),
            )
            .child(
                theme::control_group()
                    .child(
                        theme::button("history-back", "←", false)
                            .opacity(if back_enabled { 1. } else { 0.35 })
                            .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
                    )
                    .child(
                        theme::button("history-forward", "→", false)
                            .opacity(if forward_enabled { 1. } else { 0.35 })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.go_forward(window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(theme::overline(self.view.label()))
                    .child(theme::section_title(name).truncate()),
            )
            .child(
                div()
                    .relative()
                    .w(px(360.))
                    .flex_none()
                    .child(
                        Input::new(&self.search)
                            .w_full()
                            .cleanable(true)
                            .aria_label("Rechercher une personne"),
                    )
                    // Painted last, so that the results cover the views below.
                    .when(show_search, |field| {
                        field.child(deferred(self.search_results(cx)))
                    }),
            )
            .child(
                theme::button("toggle-details", "Détails", self.details_open)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_details(cx))),
            )
    }

    pub fn show_view(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.tree_scroll_request = self
            .view_needs_centering(mode)
            .then_some((mode, self.current_id));
        self.close_record(cx);
        self.close_chronicle(cx);
        self.view = mode;
        if mode == ViewMode::Filae {
            self.filae_shown(cx);
        }
        self.search_visible = false;
        cx.notify();
    }

    fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.details_open = !self.details_open;
        cx.notify();
    }

    fn zoom_shortcut(&mut self, factor: f32, window: &mut Window, cx: &mut Context<Self>) {
        if self.view_is_zoomable() {
            self.change_zoom(self.view, factor, window, cx);
        }
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.search.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.search_visible = true;
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Escape closes what is on top: menu / root picker / search / record.
        if self.file_menu_open {
            self.file_menu_open = false;
            cx.notify();
            return;
        }
        if self.root_picker_open {
            self.close_root_picker(window, cx);
            return;
        }
        if self.gedcom_state.export_open {
            self.close_export_gedcom(cx);
            return;
        }
        if self.gedcom_state.import_open {
            self.close_import_gedcom(cx);
            return;
        }
        if !self.search_visible && self.query.is_empty() {
            self.close_record(cx);
            self.close_chronicle(cx);
        }
        self.clear_search(window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }
}

impl gpui::Render for GenealogyApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::start_frame();
        self.release_record_images(window, cx);
        // A chosen place or record takes the side panel, even when closed.
        let place_shown = self.view == ViewMode::Map && self.selected_place.is_some();
        let record_shown = self.view == ViewMode::Records && self.records_state.open.is_some();
        let panel_shown = self.details_open || place_shown || record_shown;
        let side_panels = SIDEBAR_WIDTH + if panel_shown { DETAILS_WIDTH } else { 0. };
        self.content_width = f32::from(window.viewport_size().width) - side_panels;
        let root = div()
            .size_full()
            .relative()
            .flex()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.handle_dropped_paths(paths, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.go_back(window, cx)))
            .on_action(cx.listener(|this, _: &Forward, window, cx| this.go_forward(window, cx)))
            .on_action(
                cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismiss(window, cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.zoom_shortcut(GRAPH_ZOOM_STEP, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.zoom_shortcut(1. / GRAPH_ZOOM_STEP, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| this.reset_graph(this.view, cx)))
            .on_action(cx.listener(|this, _: &ToggleDetails, _, cx| this.toggle_details(cx)))
            .on_action(cx.listener(|this, _: &OpenDatabase, window, cx| {
                this.prompt_open_database(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewDatabase, window, cx| {
                this.prompt_new_database(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ReloadDatabase, window, cx| {
                this.reload_database(window, cx);
            }));

        if self.database_path.is_none() {
            return root
                .flex_col()
                .children(self.database_changed_banner(cx))
                .children(self.status_banner(cx))
                .child(self.welcome_screen(cx))
                .when(self.gedcom_state.import_open, |el| {
                    el.child(deferred(self.import_gedcom_overlay(cx)))
                });
        }

        if self.tree.is_empty() {
            return root
                .flex_col()
                .children(self.database_changed_banner(cx))
                .children(self.status_banner(cx))
                .child(self.empty_database_screen(cx))
                .when(self.gedcom_state.import_open, |el| {
                    el.child(deferred(self.import_gedcom_overlay(cx)))
                })
                .when(self.mcp_demande.is_some(), |el| {
                    el.child(deferred(self.mcp_approbation_overlay(cx)))
                });
        }

        let Some(person) = self.tree.person(self.current_id).cloned() else {
            return root
                .flex_col()
                .children(self.database_changed_banner(cx))
                .children(self.status_banner(cx))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child("La personne sélectionnée n’existe plus dans la base"),
                );
        };
        root.child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.top_bar(cx))
                    .children(self.database_changed_banner(cx))
                    .children(self.status_banner(cx))
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .flex()
                            .overflow_hidden()
                            .child(self.render_active_view(person.id, cx))
                            .when(panel_shown, |body| {
                                let panel = place_shown
                                    .then(|| self.place_panel(cx))
                                    .flatten()
                                    .or_else(|| {
                                        record_shown.then(|| self.record_panel(cx)).flatten()
                                    })
                                    .unwrap_or_else(|| self.details_view(&person, cx));
                                body.child(
                                    div()
                                        .w(px(DETAILS_WIDTH))
                                        .h_full()
                                        .flex_none()
                                        .border_l_1()
                                        .border_color(rgb(theme::BORDER))
                                        .bg(rgb(theme::BAR))
                                        .child(
                                            div()
                                                .id("details-scroll")
                                                .size_full()
                                                .overflow_y_scroll()
                                                .child(panel),
                                        ),
                                )
                            }),
                    ),
            )
            .when(self.root_picker_open, |el| {
                el.child(deferred(self.root_picker_overlay(cx)))
            })
            .when(self.gedcom_state.export_open, |el| {
                el.child(deferred(self.export_gedcom_overlay(cx)))
            })
            .when(self.gedcom_state.import_open, |el| {
                el.child(deferred(self.import_gedcom_overlay(cx)))
            })
            .when(self.mcp_demande.is_some(), |el| {
                el.child(deferred(self.mcp_approbation_overlay(cx)))
            })
    }
}
