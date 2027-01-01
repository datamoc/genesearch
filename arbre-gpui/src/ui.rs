mod agents_ui;
mod database;
mod details;
mod filae_ui;
mod gedcom_ui;
mod geneanet_ui;
mod mcp_ui;
mod shell;
mod theme;
mod views;

use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use gpui::{
    Context, Div, ElementId, Entity, FocusHandle, MouseButton, RetainAllImageCache, ScrollDelta,
    ScrollHandle, SharedString, Stateful, Subscription, Window, div, point, prelude::*, px, rgb,
};
use gpui_component::input::{InputEvent, InputState};

use crate::{
    model::{Evidence, PersonId, Relative, Tree},
    view_model::ProofLevel,
};

pub use shell::init;
use theme::proof_color;
pub use views::ViewMode;

const SEARCH_LIMIT: usize = 8;
const COUPLE_CARD_WIDTH: f32 = 260.;
const MIN_GRAPH_ZOOM: f32 = 0.5;
const MAX_GRAPH_ZOOM: f32 = 2.5;
const GRAPH_ZOOM_STEP: f32 = 1.15;
const MAX_PAN_DELTA_PX: f32 = 100.;

#[derive(Clone, Copy)]
struct PanState {
    mode: views::ViewMode,
    button: MouseButton,
    last_position: gpui::Point<gpui::Pixels>,
}

pub struct GenealogyApp {
    tree: Arc<Tree>,
    database_path: Option<PathBuf>,
    database_label: SharedString,
    disk_state: crate::services::DiskState,
    /// Another program changed the database since it was read.
    database_changed: bool,
    app_config: crate::config::AppConfig,
    file_menu_open: bool,
    root_picker_open: bool,
    gedcom_state: gedcom_ui::GedcomUiState,
    filae: filae_ui::FilaeUi,
    geneanet: geneanet_ui::GeneanetUi,
    root_search: Entity<InputState>,
    root_picker_query: String,
    status_message: Option<(SharedString, database::StatusMessage)>,
    /// Demande d'écriture MCP en attente de décision (phase 2).
    mcp_demande: Option<crate::mcp::approbation::Demande>,
    /// Onglet Agents (phase 2b) : nom saisi et portées cochées.
    agent_nom: Entity<InputState>,
    agent_portee_mcp: bool,
    agent_portee_scripts: bool,
    current_id: PersonId,
    history: Vec<PersonId>,
    history_index: usize,
    search: Entity<InputState>,
    query: String,
    search_visible: bool,
    view: views::ViewMode,
    tree_scrolls: HashMap<views::ViewMode, ScrollHandle>,
    tree_roots: HashMap<views::ViewMode, PersonId>,
    tree_scroll_request: Option<(views::ViewMode, PersonId)>,
    graph_zooms: HashMap<views::ViewMode, f32>,
    pan: Option<PanState>,
    generation_limit: usize,
    /// Ancestor fan: fade links that were not read on a record.
    fan_shows_proofs: bool,
    /// Ancestor fan: draw a dotted cell for each unknown parent.
    fan_shows_missing: bool,
    /// Ancestor fan: show full raw dates instead of years only (S5.4).
    fan_full_dates: bool,
    /// Names of living people in the exported SVG; hidden unless asked for.
    fan_svg_shows_living: bool,
    kinship_target: Option<PersonId>,
    kinship_target_pinned: bool,
    selected_place: Option<String>,
    /// The map frames every town, however far.
    map_shows_all: bool,
    /// Index in the map's periods; none shows every date.
    map_period: Option<usize>,
    proof_index: crate::view_model::ProofIndex,
    coherence_alerts: Vec<crate::view_model::CoherenceAlert>,
    geo: crate::geo::GeoData,
    records: crate::records::Records,
    records_state: views::RecordsState,
    wall_images: Entity<RetainAllImageCache>,
    /// Place or story whose page is open.
    chronicle_open: Option<crate::chronicle::Subject>,
    open_images: Entity<RetainAllImageCache>,
    /// Keyboard shortcuts are received while the focus is inside the window.
    focus: FocusHandle,
    details_open: bool,
    /// Width left to the active view, so that fans and map fit without cropping.
    content_width: f32,
    /// Proof notes shown in full.
    open_notes: HashSet<String>,
    /// Computed on first use, and again after a reload.
    statistics: OnceCell<crate::view_model::Statistics>,
    map_data: OnceCell<views::MapData>,
    /// Pays GeoNames en cours de téléchargement à la demande (codes ISO).
    geo_downloading: Option<String>,
    /// Note du dernier téléchargement à la demande (affichée sur la carte).
    geo_download_note: Option<String>,
    /// Pays déjà tentés dans cette session (pas de boucle sur échec).
    geo_attempted: HashSet<String>,
    /// Last ancestor fan drawn.
    fan: RefCell<Option<Rc<views::FanData>>>,
    _search_subscription: Subscription,
    _root_search_subscription: Subscription,
    _activation_subscription: Subscription,
}

impl GenealogyApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        tree: Arc<Tree>,
        database_path: Option<PathBuf>,
        current_id: Option<PersonId>,
        app_config: crate::config::AppConfig,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Rechercher un nom ou un n°  (Ctrl + F)")
        });
        let agent_nom = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Nom de l'agent (client MCP, script Python…)")
        });
        let search_subscription = cx.subscribe_in(
            &search,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    this.query = input.read(cx).value().to_string();
                    this.search_visible = true;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(person) = this.tree.search(&this.query, 1).first() {
                        let id = person.id;
                        this.select_person(id, window, cx);
                    }
                }
                _ => {}
            },
        );
        let root_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher la personne racine…"));
        let root_search_subscription = cx.subscribe_in(
            &root_search,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    this.root_picker_query = input.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(person) = this.tree.search(&this.root_picker_query, 1).first() {
                        let id = person.id;
                        this.choose_root_person(id, window, cx);
                    }
                }
                _ => {}
            },
        );
        let database_label = database_path
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let disk_state = database_path
            .as_deref()
            .map(crate::services::disk_state)
            .unwrap_or_default();
        let activation_subscription = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.check_database_on_disk(cx);
            }
        });
        let records = match database_path.as_deref() {
            Some(path) => crate::records::Records::build(&tree, crate::database_folder(path)),
            None => crate::records::Records::build(&tree, std::path::Path::new(".")),
        };
        let filae = filae_ui::FilaeUi::new(database_path.as_deref(), window, cx);
        let mut geneanet = geneanet_ui::GeneanetUi::new(window, cx);
        geneanet.sync_from_db(database_path.as_deref());
        let proof_index = crate::view_model::ProofIndex::build(&tree);
        let coherence_alerts = crate::view_model::coherence_alerts(&tree);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let history = current_id.into_iter().collect::<Vec<_>>();
        let resolved_id = current_id.unwrap_or(0);
        let generation_limit = app_config
            .generations_by_view
            .get("default")
            .copied()
            .unwrap_or(4)
            .clamp(2, 12);

        let mut app = Self {
            focus,
            details_open: true,
            content_width: 800.,
            open_notes: HashSet::new(),
            statistics: OnceCell::new(),
            map_data: OnceCell::new(),
            geo_downloading: None,
            geo_download_note: None,
            geo_attempted: HashSet::new(),
            fan: RefCell::default(),
            tree,
            database_path,
            database_label: database_label.into(),
            disk_state,
            database_changed: false,
            app_config,
            file_menu_open: false,
            root_picker_open: false,
            gedcom_state: gedcom_ui::GedcomUiState::default(),
            filae,
            geneanet,
            root_search,
            root_picker_query: String::new(),
            status_message: None,
            mcp_demande: None,
            agent_nom,
            agent_portee_mcp: false,
            agent_portee_scripts: false,
            current_id: resolved_id,
            history,
            history_index: 0,
            search,
            query: String::new(),
            search_visible: false,
            view: views::ViewMode::Family,
            tree_scrolls: views::ViewMode::ALL
                .into_iter()
                .map(|mode| (mode, ScrollHandle::new()))
                .collect(),
            tree_roots: HashMap::new(),
            tree_scroll_request: None,
            graph_zooms: HashMap::new(),
            pan: None,
            generation_limit,
            fan_shows_proofs: true,
            fan_shows_missing: true,
            fan_full_dates: false,
            fan_svg_shows_living: false,
            kinship_target: current_id,
            kinship_target_pinned: false,
            selected_place: None,
            map_period: None,
            map_shows_all: false,
            records,
            records_state: Default::default(),
            wall_images: RetainAllImageCache::new(cx),
            chronicle_open: None,
            open_images: RetainAllImageCache::new(cx),
            proof_index,
            coherence_alerts,
            geo: crate::geo::GeoData::load_default()
                .unwrap_or_else(|error| crate::geo::GeoData::unavailable(error.to_string())),
            _search_subscription: search_subscription,
            _root_search_subscription: root_search_subscription,
            _activation_subscription: activation_subscription,
        };
        app.geo_scan_countries(cx);
        app.mcp_poller_demarrer(cx);
        app
    }

    /// Télécharge à la demande les dumps GeoNames des pays mentionnés dans
    /// les lieux de la base qui ne localisent pas (règle du 31/12/2026) :
    /// GET seuls vers download.geonames.org, aucune donnée personnelle ne
    /// sort. Les fichiers atterrissent dans data/ et seront rechargés sans
    /// réseau aux prochains démarrages. Tâche de fond ; la carte est
    /// invalidée puis recalculée à la fin.
    pub(crate) fn geo_scan_countries(&mut self, cx: &mut Context<Self>) {
        if self.geo_downloading.is_some() || self.geo.error().is_some() {
            return;
        }
        let Some(data_dir) = crate::geo::data_dir() else {
            return;
        };
        let mut codes: Vec<&'static str> = Vec::new();
        for place in crate::view_model::raw_place_counts(&self.tree).keys() {
            if !matches!(
                self.geo.locate(place),
                crate::geo::GeoMatch::NotFound { .. }
            ) {
                continue;
            }
            let Some(code) = crate::geo::country_hint(place) else {
                continue;
            };
            if self.geo_attempted.contains(code)
                || codes.contains(&code)
                || data_dir.join(format!("{code}.txt")).exists()
            {
                continue;
            }
            codes.push(code);
        }
        if codes.is_empty() {
            return;
        }
        for code in &codes {
            self.geo_attempted.insert((*code).to_string());
        }
        self.geo_downloading = Some(codes.join(", "));
        self.geo_download_note = None;
        cx.spawn(async move |this, cx| {
            let outcomes = cx
                .background_executor()
                .spawn(async move {
                    codes
                        .iter()
                        .map(|code| (*code, crate::geo::download_country(&data_dir, code)))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let mut added = Vec::new();
                let mut failed = Vec::new();
                for (code, result) in outcomes {
                    match result {
                        Ok(_) => added.push(code),
                        Err(error) => failed.push(format!("{code} : {error:#}")),
                    }
                }
                if !added.is_empty() {
                    app.geo = crate::geo::GeoData::load_default().unwrap_or_else(|error| {
                        crate::geo::GeoData::unavailable(error.to_string())
                    });
                    // La carte est recalculée avec les nouvelles localités.
                    app.map_data = OnceCell::new();
                }
                app.geo_downloading = None;
                app.geo_download_note = Some(if failed.is_empty() {
                    format!("GeoNames : {} ajouté(s) à la carte.", added.join(", "))
                } else if added.is_empty() {
                    format!(
                        "GeoNames : téléchargement impossible ({}).",
                        failed.join(" ; ")
                    )
                } else {
                    format!(
                        "GeoNames : {} ajouté(s) ; échecs : {}.",
                        added.join(", "),
                        failed.join(" ; ")
                    )
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn graph_zoom(&self, mode: views::ViewMode) -> f32 {
        self.graph_zooms.get(&mode).copied().unwrap_or(1.)
    }

    fn change_zoom(
        &mut self,
        mode: views::ViewMode,
        factor: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.graph_zoom(mode);
        let zoom = next_graph_zoom(current, factor);
        if zoom != current {
            let scroll = self.tree_scrolls.get(&mode).cloned().unwrap_or_default();
            let desired_offset =
                zoom_centered_scroll_offset(scroll.offset(), scroll.bounds().size, current, zoom);
            scroll.set_offset(clamp_scroll_offset(desired_offset, scroll.max_offset()));
            self.graph_zooms.insert(mode, zoom);
            self.pan = None;
            let next_scroll = scroll.clone();
            window.on_next_frame(move |window, _| {
                // The first callback runs before the draw that measures the new
                // zoomed content. Defer once more so max_offset belongs to that
                // new layout rather than to the previous zoom level.
                let layout_scroll = next_scroll.clone();
                window.on_next_frame(move |window, _| {
                    layout_scroll.set_offset(clamp_scroll_offset(
                        desired_offset,
                        layout_scroll.max_offset(),
                    ));
                    window.refresh();
                });
            });
            cx.notify();
        }
    }

    fn reset_graph(&mut self, mode: views::ViewMode, cx: &mut Context<Self>) {
        self.graph_zooms.insert(mode, 1.);
        self.pan = None;
        if mode.is_tree() {
            self.tree_scroll_request = Some((mode, self.current_id));
        }
        if let Some(scroll) = self.tree_scrolls.get(&mode) {
            scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }

    fn zoom_controls(&self, mode: views::ViewMode, cx: &mut Context<Self>) -> Div {
        theme::control_group()
            .child(
                theme::button(format!("zoom-out-{mode:?}"), "−", false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.change_zoom(mode, 1. / GRAPH_ZOOM_STEP, window, cx);
                    },
                )),
            )
            .child(
                div()
                    .w(px(52.))
                    .text_center()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SOFT))
                    .child(format!("{:.0} %", self.graph_zoom(mode) * 100.)),
            )
            .child(
                theme::button(format!("zoom-in-{mode:?}"), "+", false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.change_zoom(mode, GRAPH_ZOOM_STEP, window, cx);
                    },
                )),
            )
            .child(
                theme::button(format!("zoom-reset-{mode:?}"), "Ajuster", false)
                    .on_click(cx.listener(move |this, _, _, cx| this.reset_graph(mode, cx))),
            )
    }

    fn graph_scroll_interactions(
        &self,
        content: Div,
        mode: views::ViewMode,
        cx: &mut Context<Self>,
    ) -> Div {
        // GPUI runs the native scroll listener before a listener attached to the
        // same element. Handling Ctrl+wheel on a descendant lets us stop the
        // event before the native overflow container also scrolls it.
        div()
            .min_w_full()
            .min_h_full()
            .flex_none()
            .child(content)
            .on_scroll(
                cx.listener(move |this, event: &gpui::ScrollEvent, window, cx| {
                    if !event.modifiers.control && !event.modifiers.platform {
                        return;
                    }
                    cx.stop_propagation();
                    let delta = match event.delta {
                        ScrollDelta::Pixels(delta) => f32::from(delta.y),
                        ScrollDelta::Lines(delta) => delta.y * 40.,
                    };
                    if delta == 0. {
                        return;
                    }
                    let factor = if delta < 0. {
                        GRAPH_ZOOM_STEP
                    } else {
                        1. / GRAPH_ZOOM_STEP
                    };
                    this.change_zoom(mode, factor, window, cx);
                }),
            )
    }

    fn graph_interactions(
        &self,
        element: Stateful<Div>,
        mode: views::ViewMode,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        element
            .capture_any_mouse_down(cx.listener(
                move |this, event: &gpui::MouseDownEvent, _, cx| {
                    // An open record has nothing to click: a plain drag moves it.
                    let shift_left = event.button == MouseButton::Left
                        && (event.modifiers.shift || mode == views::ViewMode::Records);
                    if event.button != MouseButton::Middle && !shift_left {
                        return;
                    }
                    this.pan = Some(PanState {
                        mode,
                        button: event.button,
                        last_position: event.position,
                    });
                    // Do not let a card record this press as a future click.
                    cx.stop_propagation();
                    cx.notify();
                },
            ))
            .capture_any_mouse_up(cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                if this
                    .pan
                    .is_some_and(|pan| pan.mode == mode && pan.button == event.button)
                {
                    this.pan = None;
                    // In particular, prevent navigation after Shift+drag on a map point.
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, window, _| {
                    let Some(pan) = this.pan else {
                        return;
                    };
                    if pan.mode != mode {
                        return;
                    }
                    if event.pressed_button != Some(pan.button) {
                        this.pan = None;
                        return;
                    }
                    let delta = clamped_pan_delta(event.position - pan.last_position);
                    let scroll = this.tree_scrolls.get(&mode).cloned().unwrap_or_default();
                    scroll.set_offset(pan_scroll_offset(
                        scroll.offset(),
                        delta,
                        scroll.max_offset(),
                    ));
                    this.pan = Some(PanState {
                        last_position: event.position,
                        ..pan
                    });
                    window.refresh();
                }),
            )
            .on_mouse_exit(cx.listener(move |this, _: &gpui::MouseExitEvent, _, cx| {
                if this.pan.is_some_and(|pan| pan.mode == mode) {
                    this.pan = None;
                    cx.notify();
                }
            }))
            .on_pinch(
                cx.listener(move |this, event: &gpui::PinchEvent, window, cx| {
                    cx.stop_propagation();
                    this.change_zoom(mode, 1. + event.delta, window, cx);
                }),
            )
    }

    fn navigate(&mut self, id: PersonId, cx: &mut Context<Self>) {
        if self.tree.person(id).is_none() {
            return;
        }
        self.search_visible = false;
        self.close_record(cx);
        if id != self.current_id {
            self.history.truncate(self.history_index + 1);
            self.history.push(id);
            self.history_index += 1;
            self.current_id = id;
        }
        self.tree_scroll_request = self.view.is_tree().then_some((self.view, id));
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.query.clear();
        self.search_visible = false;
    }

    fn select_person(&mut self, id: PersonId, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search(window, cx);
        self.navigate(id, cx);
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_index > 0 {
            self.history_index -= 1;
            self.current_id = self.history[self.history_index];
            self.close_record(cx);
            self.tree_scroll_request = self.view.is_tree().then_some((self.view, self.current_id));
            self.clear_search(window, cx);
            cx.notify();
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_index + 1 < self.history.len() {
            self.history_index += 1;
            self.current_id = self.history[self.history_index];
            self.close_record(cx);
            self.tree_scroll_request = self.view.is_tree().then_some((self.view, self.current_id));
            self.clear_search(window, cx);
            cx.notify();
        }
    }

    fn relation_proof_text(&self, relative: Relative) -> String {
        current_proof_text(
            self.tree.relation_evidence(relative.relation_id),
            "Lien sans preuve courante (réfutées exclues)",
        )
    }

    fn event_proof_text(&self, event_id: i64) -> String {
        current_proof_text(
            self.tree.event_evidence(event_id),
            "Événement sans preuve courante (réfutées exclues)",
        )
    }

    fn person_card(
        &self,
        person_id: PersonId,
        relation: Option<Relative>,
        context: &str,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let person = self.tree.person(person_id)?.clone();
        let zoom = self.graph_zoom(views::ViewMode::Family);
        let proof_level = relation
            .map(|relative| self.proof_index.relation_level(relative.relation_id))
            .unwrap_or(ProofLevel::None);
        let accent = if relation.is_some() {
            proof_color(proof_level)
        } else {
            rgb(theme::BORDER)
        };
        let proof_label = match (context, relation) {
            ("parent" | "child", Some(_)) => {
                format!("lien {}", proof_level.short_label())
            }
            ("spouse", Some(_)) => format!("union {}", proof_level.short_label()),
            _ => "racine".to_string(),
        };
        let relation_id = relation.map(|relative| relative.relation_id);
        let id = ElementId::Name(SharedString::from(format!(
            "person-{context}-{person_id}-{}",
            relation_id.unwrap_or(0)
        )));
        let life = self.life_line(person_id);
        let identifier = format!("n° {}", person.id);
        let pill_color = if relation.is_some() {
            accent
        } else {
            rgb(theme::HIGHLIGHT)
        };

        Some(
            div()
                .id(id)
                .w(px((if selected { 292. } else { 248. }) * zoom))
                .flex()
                .flex_col()
                .gap(px(4. * zoom))
                .p(px(14. * zoom))
                .rounded_lg()
                .border_2()
                .border_color(if selected {
                    rgb(theme::HIGHLIGHT)
                } else {
                    accent.opacity(0.45)
                })
                .bg(rgb(if selected {
                    theme::HIGHLIGHT_SOFT
                } else {
                    theme::SURFACE
                }))
                .shadow_md()
                .cursor_pointer()
                .hover(|style| style.border_color(rgb(theme::ACCENT)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_person(person_id, window, cx);
                }))
                .child(
                    div()
                        .font_family(theme::SERIF)
                        .text_size(px(16. * zoom))
                        .text_color(rgb(theme::TEXT))
                        .child(person.full_name),
                )
                .child(
                    div()
                        .text_size(px(13. * zoom))
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(life),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(theme::pill(proof_label, pill_color).text_size(px(11. * zoom)))
                        .child(
                            div()
                                .text_size(px(11. * zoom))
                                .text_color(rgb(theme::FAINT))
                                .child(identifier),
                        ),
                ),
        )
    }

    /// Dates of a person (the app is local: nothing is hidden).
    fn life_line(&self, person_id: PersonId) -> String {
        let (birth, death) = self.tree.life_dates(person_id);
        format!(
            "{} – {}",
            birth.unwrap_or_else(|| "?".to_string()),
            death.unwrap_or_else(|| "?".to_string())
        )
    }

    fn family_section(
        &self,
        title: &'static str,
        relatives: &[Relative],
        context: &str,
        empty_label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let cards: Vec<Stateful<Div>> = relatives
            .iter()
            .filter_map(|relative| {
                self.person_card(relative.person_id, Some(*relative), context, false, cx)
            })
            .collect();
        let is_empty = cards.is_empty();
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(div().text_xs().text_color(rgb(theme::MUTED)).child(title))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_3()
                    .children(cards),
            )
            .when(is_empty, |this| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::FAINT))
                        .child(empty_label),
                )
            })
    }

    fn are_spouses(&self, left: PersonId, right: PersonId) -> bool {
        self.tree
            .spouses(left)
            .iter()
            .any(|relative| relative.person_id == right)
    }

    fn family_view(
        &self,
        person_id: PersonId,
        parents: &[Relative],
        spouses: &[Relative],
        children: &[Relative],
        cx: &mut Context<Self>,
    ) -> Div {
        let zoom = self.graph_zoom(views::ViewMode::Family);
        let couple_width = COUPLE_CARD_WIDTH * zoom;
        let parents_view = if let [left, right] = parents
            && self.are_spouses(left.person_id, right.person_id)
        {
            let left_card = self
                .person_card(left.person_id, Some(*left), "parent", false, cx)
                .map(|card| card.w(px(couple_width)));
            let right_card = self
                .person_card(right.person_id, Some(*right), "parent", false, cx)
                .map(|card| card.w(px(couple_width)));
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child("PARENTS"),
                )
                .child(horizontal_pair(left_card, right_card, zoom))
        } else {
            self.family_section("PARENTS", parents, "parent", "Aucun parent renseigné", cx)
        };

        let child_link_needs_caveat = match spouses {
            [spouse] => children.iter().any(|child| {
                !self
                    .tree
                    .parents(child.person_id)
                    .iter()
                    .any(|parent| parent.person_id == spouse.person_id)
            }),
            _ => false,
        };
        let multiple_spouses = spouses.len() > 1;
        let has_union_children = multiple_spouses
            && spouses
                .iter()
                .any(|spouse| !self.tree.union_children(spouse.relation_id).is_empty());
        let current_card = self.person_card(person_id, None, "current", true, cx);
        let current_view = match spouses {
            [spouse] => {
                let current = current_card.map(|card| card.w(px(couple_width)));
                let spouse_card = self
                    .person_card(spouse.person_id, Some(*spouse), "spouse", false, cx)
                    .map(|card| card.w(px(couple_width)));
                horizontal_pair(current, spouse_card, zoom)
            }
            _ => div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .when_some(current_card, |this, card| this.child(card))
                .when(spouses.is_empty(), |this| {
                    this.child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::FAINT))
                            .child("Aucun conjoint renseigné"),
                    )
                })
                .when(multiple_spouses, |this| {
                    this.child(connector(20. * zoom, zoom))
                        .child(self.family_section(
                            "CONJOINT(S)",
                            spouses,
                            "spouse",
                            "Aucun conjoint renseigné",
                            cx,
                        ))
                }),
        };

        div()
            .min_w(px(640. * zoom))
            .min_h_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(24. * zoom))
            .child(parents_view)
            .child(connector(20. * zoom, zoom))
            .child(current_view)
            .child(connector(20. * zoom, zoom))
            .child(self.family_section(
                "ENFANTS",
                children,
                "child",
                "Aucun enfant renseigné",
                cx,
            ))
            .when(child_link_needs_caveat, |this| {
                this.child(
                    div()
                        .max_w(px(720.))
                        .pt_2()
                        .text_xs()
                        .text_color(rgb(theme::ACCENT))
                        .child("Au moins un enfant n’a pas de lien direct avec le conjoint : la descente depuis le couple est indicative (C)."),
                )
            })
            .when(multiple_spouses, |this| {
                let message = if has_union_children {
                    "Plusieurs unions : voir le détail de chaque conjoint pour les enfants rattachés par union."
                } else {
                    "Plusieurs unions : aucun enfant n’est rattaché arbitrairement à un couple."
                };
                this.child(
                    div()
                        .max_w(px(720.))
                        .pt_2()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(message),
                )
            })
            .child(
                div()
                    .pt_4()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("Ctrl + molette : zoom · Maj + molette : défilement horizontal · Maj + glisser : déplacement."),
            )
    }
}

fn current_proof_text(evidence: &[Evidence], empty_label: &str) -> String {
    let current = evidence
        .iter()
        .filter(|proof| !proof.is_refuted())
        .cloned()
        .collect::<Vec<_>>();
    if current.is_empty() && !evidence.is_empty() {
        "Preuves réfutées : exclues du niveau courant".to_string()
    } else {
        format_evidence(&current, empty_label)
    }
}

fn format_evidence(evidence: &[Evidence], empty_label: &str) -> String {
    if evidence.is_empty() {
        return empty_label.to_string();
    }
    evidence
        .iter()
        .map(|proof| {
            let level = ProofLevel::from_certainty(&proof.certainty);
            let certainty = if level == ProofLevel::Unrecognized {
                format!("? ({})", proof.certainty)
            } else {
                level.short_label().to_string()
            };
            let refuted = if proof.is_refuted() {
                " · RÉFUTÉ (exclu du niveau courant)"
            } else {
                ""
            };
            let reference = proof
                .source_reference
                .as_ref()
                .map(|reference| format!(" · {reference}"))
                .unwrap_or_default();
            format!(
                "{} · {}{} · {}{}",
                proof.claim, certainty, refuted, proof.source_label, reference
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn next_graph_zoom(current: f32, factor: f32) -> f32 {
    if !factor.is_finite() || factor <= 0. {
        return current.clamp(MIN_GRAPH_ZOOM, MAX_GRAPH_ZOOM);
    }
    (current * factor).clamp(MIN_GRAPH_ZOOM, MAX_GRAPH_ZOOM)
}

fn clamped_pan_delta(delta: gpui::Point<gpui::Pixels>) -> gpui::Point<gpui::Pixels> {
    point(
        px(f32::from(delta.x).clamp(-MAX_PAN_DELTA_PX, MAX_PAN_DELTA_PX)),
        px(f32::from(delta.y).clamp(-MAX_PAN_DELTA_PX, MAX_PAN_DELTA_PX)),
    )
}

fn clamp_scroll_offset(
    offset: gpui::Point<gpui::Pixels>,
    max_offset: gpui::Point<gpui::Pixels>,
) -> gpui::Point<gpui::Pixels> {
    point(
        px(f32::from(offset.x).clamp(-f32::from(max_offset.x).max(0.), 0.)),
        px(f32::from(offset.y).clamp(-f32::from(max_offset.y).max(0.), 0.)),
    )
}

fn pan_scroll_offset(
    offset: gpui::Point<gpui::Pixels>,
    delta: gpui::Point<gpui::Pixels>,
    max_offset: gpui::Point<gpui::Pixels>,
) -> gpui::Point<gpui::Pixels> {
    clamp_scroll_offset(point(offset.x + delta.x, offset.y + delta.y), max_offset)
}

fn zoom_centered_scroll_offset(
    offset: gpui::Point<gpui::Pixels>,
    viewport: gpui::Size<gpui::Pixels>,
    current_zoom: f32,
    new_zoom: f32,
) -> gpui::Point<gpui::Pixels> {
    if !current_zoom.is_finite() || !new_zoom.is_finite() || current_zoom <= 0. || new_zoom <= 0. {
        return offset;
    }
    let ratio = new_zoom / current_zoom;
    let x = f32::from(offset.x) * ratio + f32::from(viewport.width) * 0.5 * (1. - ratio);
    let y = f32::from(offset.y) * ratio + f32::from(viewport.height) * 0.5 * (1. - ratio);
    point(px(x), px(y))
}

fn connector(height: f32, zoom: f32) -> Div {
    div()
        .w(px(2. * zoom))
        .h(px(height))
        .flex_none()
        .bg(rgb(theme::FAINT))
}

fn horizontal_pair(left: Option<Stateful<Div>>, right: Option<Stateful<Div>>, zoom: f32) -> Div {
    div()
        .flex()
        .items_stretch()
        .justify_center()
        .when_some(left, |this, card| this.child(card))
        .child(couple_connector(zoom))
        .when_some(right, |this, card| this.child(card))
}

fn couple_connector(zoom: f32) -> Div {
    div()
        .w(px(64. * zoom))
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .child(div().flex_1())
        .child(
            div()
                .w_full()
                .h(px(2. * zoom))
                .flex_none()
                .bg(rgb(theme::FAINT)),
        )
        .child(
            div()
                .w_full()
                .flex_1()
                .flex()
                .justify_center()
                .child(div().w(px(2. * zoom)).h_full().bg(rgb(theme::FAINT))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_zoom_is_finite_and_clamped() {
        assert_eq!(next_graph_zoom(1., GRAPH_ZOOM_STEP), GRAPH_ZOOM_STEP);
        assert_eq!(next_graph_zoom(2.4, 2.), MAX_GRAPH_ZOOM);
        assert_eq!(next_graph_zoom(0.6, 0.1), MIN_GRAPH_ZOOM);
        assert_eq!(next_graph_zoom(1., f32::NAN), 1.);
        assert_eq!(next_graph_zoom(1., 0.), 1.);
    }

    #[test]
    fn pan_offsets_are_clamped_to_the_scroll_bounds() {
        let offset = pan_scroll_offset(
            point(px(-10.), px(-20.)),
            point(px(5.), px(-50.)),
            point(px(100.), px(40.)),
        );
        assert_eq!(offset, point(px(-5.), px(-40.)));
    }

    #[test]
    fn pan_deltas_are_capped_to_avoid_reentry_jumps() {
        assert_eq!(
            clamped_pan_delta(point(px(250.), px(-120.))),
            point(px(100.), px(-100.))
        );
        assert_eq!(
            clamped_pan_delta(point(px(20.), px(-30.))),
            point(px(20.), px(-30.))
        );
    }

    #[test]
    fn zoom_offset_preserves_the_viewport_center() {
        let offset = zoom_centered_scroll_offset(
            point(px(-100.), px(-50.)),
            gpui::size(px(800.), px(600.)),
            1.,
            2.,
        );
        assert_eq!(offset, point(px(-600.), px(-400.)));
        assert_eq!(
            clamp_scroll_offset(offset, point(px(500.), px(300.))),
            point(px(-500.), px(-300.))
        );
    }
}
