//! Wall of the records read, oldest first, and the page of a chosen record.

use std::path::Path;

use gpui::{
    Context, Div, ObjectFit, Stateful, Window, div, img, point, prelude::*, px, relative, rgb,
};

use super::ViewMode;
use crate::{
    records::{Record, RecordKind},
    ui::{GenealogyApp, theme},
    view_model::ProofLevel,
};

/// Images are decoded at full size: a page bounds what is kept in memory.
const PAGE: usize = 24;
const TILE_WIDTH: f32 = 212.;
const RULER_HEIGHT: f32 = 40.;

/// State of the wall and of the record shown over it.
#[derive(Default)]
pub(in crate::ui) struct RecordsState {
    kind: Option<RecordKind>,
    /// Only the records that name the current person.
    current_only: bool,
    page: usize,
    pub(in crate::ui) open: Option<i64>,
    /// Where to come back when the record is closed.
    wall_offset: gpui::Point<gpui::Pixels>,
    /// Images held by the caches, to release them when the choice changes.
    cached_page: Vec<i64>,
    cached_open: Option<i64>,
}

fn page_count(total: usize) -> usize {
    total.div_ceil(PAGE).max(1)
}

/// Decades from the first dated record to the last, with their totals.
fn decades(records: &[&Record]) -> Vec<(i32, usize)> {
    let years = || records.iter().filter_map(|record| record.year);
    let (Some(first), Some(last)) = (years().min(), years().max()) else {
        return Vec::new();
    };
    (first.div_euclid(10)..=last.div_euclid(10))
        .map(|decade| {
            let count = years().filter(|year| year.div_euclid(10) == decade).count();
            (decade * 10, count)
        })
        .collect()
}

/// A register page fills its tile; a kept file is often a strip cut around the
/// record, unreadable once cropped again.
fn thumbnail_fit(path: &Path) -> ObjectFit {
    if path.iter().any(|part| part == "cache_web") {
        ObjectFit::Cover
    } else {
        ObjectFit::Contain
    }
}

fn empty_image(text: &'static str) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .text_color(rgb(theme::FAINT))
        .child(text)
}

impl GenealogyApp {
    /// Drawings and an open record can be zoomed and moved.
    pub(in crate::ui) fn view_is_zoomable(&self) -> bool {
        self.view.is_zoomable()
            || (self.view == ViewMode::Records && self.records_state.open.is_some())
    }

    fn in_scope(&self, record: &Record) -> bool {
        !self.records_state.current_only || record.people.contains(&self.current_id)
    }

    fn shown_records(&self) -> Vec<&Record> {
        self.records
            .list
            .iter()
            .filter(|record| self.in_scope(record))
            .filter(|record| {
                self.records_state
                    .kind
                    .is_none_or(|kind| record.kind == kind)
            })
            .collect()
    }

    fn records_page(&self, total: usize) -> usize {
        self.records_state.page.min(page_count(total) - 1)
    }

    /// Frees the images that are no longer on the page or in the open record.
    pub(in crate::ui) fn release_record_images(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.view != ViewMode::Records {
            return;
        }
        let shown = self.shown_records();
        let page = self.records_page(shown.len());
        let ids = shown
            .iter()
            .skip(page * PAGE)
            .take(PAGE)
            .map(|record| record.source_id)
            .collect::<Vec<_>>();
        if ids != self.records_state.cached_page {
            self.wall_images
                .update(cx, |cache, cx| cache.clear(window, cx));
            self.records_state.cached_page = ids;
        }
        if self.records_state.open != self.records_state.cached_open {
            self.open_images
                .update(cx, |cache, cx| cache.clear(window, cx));
            self.records_state.cached_open = self.records_state.open;
        }
    }

    pub(in crate::ui) fn open_record(&mut self, source_id: i64, cx: &mut Context<Self>) {
        let scroll = self.tree_scrolls[&ViewMode::Records].clone();
        if self.records_state.open.is_none() {
            self.records_state.wall_offset = scroll.offset();
        }
        self.view = ViewMode::Records;
        self.search_visible = false;
        self.records_state.open = Some(source_id);
        self.graph_zooms.insert(ViewMode::Records, 1.);
        scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Back to the wall, where it was left. Tells whether a record was open.
    pub(in crate::ui) fn close_record(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.records_state.open.take().is_some();
        if was_open {
            self.pan = None;
            self.tree_scrolls[&ViewMode::Records].set_offset(self.records_state.wall_offset);
            cx.notify();
        }
        was_open
    }

    fn show_records_page(&mut self, page: usize, cx: &mut Context<Self>) {
        self.records_state.page = page;
        self.tree_scrolls[&ViewMode::Records].set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Filters of the wall, or navigation between open records.
    pub(super) fn records_controls(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let shown = self.shown_records();
        if let Some(open) = self.records_state.open {
            let position = shown.iter().position(|record| record.source_id == open);
            let neighbour = |step: isize| {
                position
                    .and_then(|index| index.checked_add_signed(step))
                    .and_then(|index| shown.get(index))
                    .map(|record| record.source_id)
            };
            let step = |id: &'static str, label: &'static str, target: Option<i64>| {
                theme::button(id, label, false)
                    .opacity(if target.is_some() { 1. } else { 0.35 })
                    .when_some(target, |button, target| {
                        button.on_click(
                            cx.listener(move |this, _, _, cx| this.open_record(target, cx)),
                        )
                    })
            };
            return vec![
                theme::control_group().child(
                    theme::button("record-close", "Retour au mur", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.close_record(cx);
                        },
                    )),
                ),
                theme::control_group()
                    .child(step("record-previous", "Acte précédent", neighbour(-1)))
                    .child(step("record-next", "Acte suivant", neighbour(1))),
            ];
        }

        let kinds = std::iter::once(None).chain(RecordKind::ALL.map(Some));
        let kind_buttons = kinds.filter_map(|kind| {
            let count = self
                .records
                .list
                .iter()
                .filter(|record| self.in_scope(record))
                .filter(|record| kind.is_none_or(|kind| record.kind == kind))
                .count();
            let selected = self.records_state.kind == kind;
            if count == 0 && kind.is_some() && !selected {
                return None;
            }
            let label = kind.map_or("Tout", RecordKind::label);
            Some(
                theme::button(
                    format!("records-{label}"),
                    format!("{label}  {count}"),
                    selected,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.records_state.kind = kind;
                    this.show_records_page(0, cx);
                })),
            )
        });
        let scopes = [(false, "Tout l’arbre"), (true, "Personne choisie")].map(|(only, label)| {
            theme::button(
                format!("records-scope-{only}"),
                label,
                self.records_state.current_only == only,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.records_state.current_only = only;
                this.show_records_page(0, cx);
            }))
        });
        let pages = page_count(shown.len());
        let page = self.records_page(shown.len());
        let turn = |id: &'static str, label: &'static str, target: Option<usize>| {
            theme::button(id, label, false)
                .opacity(if target.is_some() { 1. } else { 0.35 })
                .when_some(target, |button, target| {
                    button.on_click(
                        cx.listener(move |this, _, _, cx| this.show_records_page(target, cx)),
                    )
                })
        };
        vec![
            theme::control_group().children(kind_buttons),
            theme::control_group().children(scopes),
            theme::control_group()
                .child(turn("records-previous", "‹", page.checked_sub(1)))
                .child(
                    div()
                        .w(px(84.))
                        .text_center()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(format!("page {} / {pages}", page + 1)),
                )
                .child(turn(
                    "records-next",
                    "›",
                    Some(page + 1).filter(|next| *next < pages),
                )),
        ]
    }

    pub(super) fn records_view(&self, cx: &mut Context<Self>) -> Div {
        match self
            .records_state
            .open
            .and_then(|open| self.records.get(open))
        {
            Some(record) => self.record_page(record),
            None => self.records_wall(cx),
        }
    }

    fn records_wall(&self, cx: &mut Context<Self>) -> Div {
        let shown = self.shown_records();
        let page = self.records_page(shown.len());
        let tiles = shown
            .iter()
            .skip(page * PAGE)
            .take(PAGE)
            .map(|record| self.record_tile(record, cx))
            .collect::<Vec<_>>();
        let private = match self.records.private {
            0 => String::new(),
            count => format!(" · {count} masqué(s), personne privée"),
        };
        div()
            .w_full()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(theme::view_header(
                "Mur des actes",
                format!(
                    "{} actes lus, dont {} avec image · du plus ancien au plus récent{private}",
                    self.records.list.len(),
                    self.records.with_image(),
                ),
                [],
            ))
            .when(tiles.is_empty(), |wall| {
                wall.child(
                    theme::card()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child("Aucun acte lu ne correspond à ce choix."),
                )
            })
            .child(div().w_full().flex().flex_wrap().gap_4().children(tiles))
    }

    fn record_tile(&self, record: &Record, cx: &mut Context<Self>) -> Stateful<Div> {
        let source_id = record.source_id;
        let year = record
            .year
            .map_or_else(|| "Sans date".to_string(), |year| year.to_string());
        div()
            .id(theme::element_id(format!("record-{source_id}")))
            .w(px(TILE_WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_lg()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
            .on_click(cx.listener(move |this, _, _, cx| this.open_record(source_id, cx)))
            .child(
                div()
                    .w_full()
                    .h(px(190.))
                    .overflow_hidden()
                    .rounded_md()
                    .bg(rgb(theme::SUNKEN))
                    .child(match record.images.first() {
                        Some(path) => div().size_full().child(
                            img(path.clone())
                                .size_full()
                                .object_fit(thumbnail_fit(path))
                                .image_cache(&self.wall_images)
                                .with_fallback(|| {
                                    empty_image("Image illisible").into_any_element()
                                }),
                        ),
                        None => empty_image("Image non conservée"),
                    }),
            )
            .child(
                div()
                    .font_family(theme::SERIF)
                    .text_base()
                    .text_color(rgb(theme::TEXT))
                    .child(year),
            )
            .child(
                div()
                    .h(px(50.))
                    .text_xs()
                    .line_height(relative(1.35))
                    .line_clamp(3)
                    .text_ellipsis()
                    .text_color(rgb(theme::TEXT_SOFT))
                    .child(record.label.clone()),
            )
    }

    /// Decades of the wall; a click turns to the page where one starts.
    pub(super) fn records_ruler(&self, cx: &mut Context<Self>) -> Option<Div> {
        let shown = self.shown_records();
        let decades = decades(&shown);
        if self.records_state.open.is_some() || decades.len() < 2 {
            return None;
        }
        let page = self.records_page(shown.len());
        let mut visible = shown
            .iter()
            .skip(page * PAGE)
            .take(PAGE)
            .filter_map(|record| record.year);
        let first = visible.next();
        let last = visible.next_back().or(first);
        let most = decades.iter().map(|(_, count)| *count).max().unwrap_or(1);
        let columns = decades.into_iter().map(|(decade, count)| {
            let on_page = first.is_some_and(|first| first < decade + 10)
                && last.is_some_and(|last| last >= decade);
            let target = shown
                .iter()
                .position(|record| record.year.is_some_and(|year| year >= decade))
                .unwrap_or(0)
                / PAGE;
            let height = if count == 0 {
                1.
            } else {
                (RULER_HEIGHT * count as f32 / most as f32).max(3.)
            };
            div()
                .id(theme::element_id(format!("decade-{decade}")))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .justify_end()
                .rounded_md()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                .on_click(cx.listener(move |this, _, _, cx| this.show_records_page(target, cx)))
                .child(div().mx(px(1.)).h(px(height)).bg(rgb(if on_page {
                    theme::ACCENT
                } else {
                    theme::BORDER
                })))
                .child(
                    div()
                        .h(px(16.))
                        .text_xs()
                        .whitespace_nowrap()
                        .text_color(rgb(theme::MUTED))
                        .when(decade % 50 == 0, |label| label.child(decade.to_string())),
                )
        });
        Some(
            div()
                .w_full()
                .flex_none()
                .h(px(RULER_HEIGHT + 32.))
                .flex()
                .px_4()
                .py_2()
                .border_t_1()
                .border_color(rgb(theme::BORDER))
                .bg(rgb(theme::BAR))
                .children(columns),
        )
    }

    fn record_page(&self, record: &Record) -> Div {
        let width = (self.content_width - 48.).max(320.) * self.graph_zoom(ViewMode::Records);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .cursor_grab()
            .children(record.images.iter().map(|path| {
                img(path.clone())
                    .w(px(width))
                    .flex_none()
                    .image_cache(&self.open_images)
                    .with_fallback(|| empty_image("Image illisible").into_any_element())
            }))
            .when(record.images.is_empty(), |page| {
                page.child(
                    theme::card()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child("L’image de cet acte n’est pas conservée à côté de la base. La cote, à droite, permet de le retrouver."),
                )
            })
    }

    /// Side panel of the open record: shelf mark, people, notes and claims.
    pub(in crate::ui) fn record_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let record = self.records.get(self.records_state.open?)?;
        let people = record.people.iter().filter_map(|&id| {
            let name = self.tree.person(id)?.full_name.clone();
            Some(
                theme::card()
                    .id(theme::element_id(format!("record-person-{id}")))
                    .w_full()
                    .min_w_0()
                    .p_2()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_person(id, window, cx);
                    }))
                    .child(div().text_sm().child(name))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(self.life_line(id)),
                    ),
            )
        });
        let claims = record.claims.iter().map(|claim| {
            let level = ProofLevel::from_certainty(&claim.certainty);
            div()
                .w_full()
                .flex()
                .items_start()
                .gap_2()
                .child(theme::pill(level.short_label(), theme::proof_color(level)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(claim.text.clone()),
                )
        });
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .child(theme::overline("ACTE"))
                .child(theme::section_title(record.label.clone()))
                .when_some(record.reference.clone(), |panel, reference| {
                    panel.child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(reference),
                    )
                })
                .child(theme::overline("PERSONNES"))
                .children(people)
                .when(!record.notes.is_empty(), |panel| {
                    panel
                        .child(theme::overline("TRANSCRIPTION ET NOTES"))
                        .children(record.notes.iter().map(|note| {
                            theme::card()
                                .w_full()
                                .min_w_0()
                                .p_2()
                                .child(self.note_view(note, cx))
                        }))
                })
                .child(theme::overline("CE QUE L’ACTE PROUVE"))
                .children(claims),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(year: Option<i32>) -> Record {
        Record {
            source_id: 1,
            label: String::new(),
            reference: None,
            year,
            kind: RecordKind::Other,
            images: Vec::new(),
            claims: Vec::new(),
            notes: Vec::new(),
            people: Vec::new(),
        }
    }

    #[test]
    fn decades_keep_the_empty_ones_and_skip_undated_records() {
        let records = [Some(1699), Some(1701), Some(1722), None].map(record);
        let records = records.iter().collect::<Vec<_>>();
        assert_eq!(
            decades(&records),
            vec![(1690, 1), (1700, 1), (1710, 0), (1720, 1)]
        );
        assert!(decades(&records[3..]).is_empty());
    }

    #[test]
    fn an_empty_wall_still_has_one_page() {
        assert_eq!(page_count(0), 1);
        assert_eq!(page_count(PAGE), 1);
        assert_eq!(page_count(PAGE + 1), 2);
    }
}
