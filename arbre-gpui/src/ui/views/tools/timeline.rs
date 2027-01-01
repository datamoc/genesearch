use gpui::{Context, Div, div, prelude::*, px, rgb};

use crate::model::PersonId;
use crate::ui::GenealogyApp;
use crate::ui::theme;
use crate::view_model::timeline;

use super::capitalized;

impl GenealogyApp {
    pub(in crate::ui) fn timeline_view(&self, root: PersonId, cx: &mut Context<Self>) -> Div {
        let entries = timeline(&self.tree, root);
        let rows = entries
            .iter()
            .take(250)
            .map(|entry| {
                let person_id = entry.person_id;
                let person = self
                    .tree
                    .person(person_id)
                    .map(|person| person.full_name.clone())
                    .unwrap_or_else(|| format!("n° {person_id}"));
                let year = entry
                    .sort_year
                    .map(|year| year.to_string())
                    .unwrap_or_else(|| "?".to_string());
                let date = entry.date.as_deref().unwrap_or("Date non renseignée");
                let place = entry.place.as_deref().unwrap_or("Lieu non renseigné");
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .font_family(theme::SERIF)
                            .text_lg()
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(year),
                    )
                    .child(
                        div().w(px(16.)).flex_none().flex().justify_center().child(
                            div()
                                .size(px(9.))
                                .rounded_full()
                                .bg(rgb(if person_id == root {
                                    theme::HIGHLIGHT
                                } else {
                                    theme::ACCENT
                                })),
                        ),
                    )
                    .child(
                        theme::card()
                            .id(theme::element_id(format!("timeline-{}", entry.event_id)))
                            .flex_1()
                            .min_w_0()
                            .my_1()
                            .p_3()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_person(person_id, window, cx);
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .child(format!("{} · {person}", capitalized(&entry.kind))),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("{date} · {place}")),
                            ),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .w_full()
            .max_w(px(820.))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(theme::view_header(
                "Frise de la famille proche",
                format!("{} événements", entries.len()),
                [],
            ))
            .child(theme::hint(
                "Tri approximatif par année extraite (C) ; les dates affichées restent celles de la base. Les événements sans date sont en fin de liste.",
            ))
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .left(px(83.))
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(rgb(theme::BORDER)),
                    )
                    .children(rows),
            )
    }
}
