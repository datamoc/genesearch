use gpui::{Context, Div, Stateful, div, prelude::*, px, rgb};

use crate::model::{PersonId, Relative};
use crate::ui::GenealogyApp;
use crate::ui::theme::{self, proof_color};
use crate::view_model::{AlertSeverity, CoherenceAlert, EvidenceCounts, ProofLevel};

const ALERT_DISPLAY_LIMIT: usize = 50;

impl GenealogyApp {
    pub(in crate::ui) fn proofs_view(&self, _root: PersonId, cx: &mut Context<Self>) -> Div {
        let contradictions = self
            .coherence_alerts
            .iter()
            .filter(|alert| alert.severity == AlertSeverity::Contradiction)
            .count();
        let total = self.coherence_alerts.len();
        let reviews = total - contradictions;
        let alert_views = self
            .coherence_alerts
            .iter()
            .take(ALERT_DISPLAY_LIMIT)
            .enumerate()
            .map(|(index, alert)| self.alert_view(alert, index, cx))
            .collect::<Vec<_>>();

        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(theme::view_header(
                "Preuves et cohérence",
                "Ce qui est prouvé, ce qui reste à lire, ce qui se contredit.",
                [],
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(coverage_card(
                        "Liens de famille",
                        "Relations parent et conjoint",
                        &self.proof_index.relations,
                    ))
                    .child(coverage_card(
                        "Personnes",
                        "Selon leurs propres événements",
                        &self.proof_index.people,
                    ))
                    .child(coverage_card(
                        "Événements",
                        "Rattachés à une personne",
                        &self.proof_index.events,
                    )),
            )
            .child(theme::hint("Les preuves réfutées sont exclues."))
            .child(theme::view_header(
                "Alertes de cohérence",
                format!("{contradictions} contradiction(s) · {reviews} à revoir"),
                [],
            ))
            .child(theme::hint(
                "Signaux de niveau C, jamais des corrections automatiques. Seules les dates exactes sont comparées : naissance après décès, parent né après l’enfant, écart de naissance hors de 16–60 ans.",
            ))
            .children(alert_views)
            .when(total == 0, |this| {
                this.child(
                    theme::card()
                        .text_sm()
                        .text_color(rgb(theme::SUCCESS))
                        .child("Aucune alerte avec les dates exactes analysées. Cela ne prouve pas l’absence d’erreur."),
                )
            })
            .when(total > ALERT_DISPLAY_LIMIT, |this| {
                this.child(theme::hint(format!(
                    "Les {ALERT_DISPLAY_LIMIT} premières alertes sont affichées sur {total}."
                )))
            })
    }

    fn alert_view(&self, alert: &CoherenceAlert, index: usize, cx: &mut Context<Self>) -> Div {
        let child_name = self
            .tree
            .person(alert.child_id)
            .map(|person| person.full_name.clone())
            .unwrap_or_else(|| format!("n° {}", alert.child_id));
        let parent_name = self
            .tree
            .person(alert.parent_id)
            .map(|person| person.full_name.clone())
            .unwrap_or_else(|| format!("n° {}", alert.parent_id));
        let child_proof = self.event_proof_text(alert.child_event_id);
        let parent_proof = self.event_proof_text(alert.parent_event_id);
        let relation_proof = self.relation_proof_text(Relative {
            relation_id: alert.relation_id,
            person_id: alert.parent_id,
        });
        let (color, background) = match alert.severity {
            AlertSeverity::Contradiction => (rgb(theme::DANGER), rgb(theme::DANGER_SOFT)),
            AlertSeverity::Review => (rgb(theme::WARNING), rgb(theme::WARNING_SOFT)),
        };

        div()
            .w_full()
            .min_w_0()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(color.opacity(0.5))
            .bg(background)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_3()
                    .child(div().text_sm().text_color(color).child(format!(
                        "{} · {} · niveau {}",
                        alert.kind.label(),
                        alert.severity.label(),
                        alert.certainty
                    )))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(format!("#{}", index + 1)),
                    ),
            )
            .child(
                div()
                    .mt_1()
                    .text_sm()
                    .text_color(rgb(theme::TEXT))
                    .child(theme::text(alert.message.clone())),
            )
            .child(
                div()
                    .mt_2()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(alert_person_link(
                        format!("alert-child-{index}"),
                        alert.child_id,
                        format!("Enfant · {child_name}"),
                        cx,
                    ))
                    .child(alert_person_link(
                        format!("alert-parent-{index}"),
                        alert.parent_id,
                        format!("Parent · {parent_name}"),
                        cx,
                    )),
            )
            .child(
                div()
                    .mt_2()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SOFT))
                    .child(format!(
                        "Dates brutes : enfant « {} » · parent « {} »",
                        alert.child_date, alert.parent_date
                    )),
            )
            .child(
                div()
                    .mt_1()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(theme::text(format!(
                        "Preuve de l’événement enfant : {child_proof}"
                    ))),
            )
            .child(
                div()
                    .mt_1()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(theme::text(format!(
                        "Preuve de l’événement parent : {parent_proof}"
                    ))),
            )
            .child(
                div()
                    .mt_1()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(theme::text(format!(
                        "Preuve de la relation : {relation_proof}"
                    ))),
            )
    }
}

fn coverage_card(heading: &'static str, context: &'static str, counts: &EvidenceCounts) -> Div {
    let segments = [
        ProofLevel::A,
        ProofLevel::B,
        ProofLevel::C,
        ProofLevel::Unrecognized,
        ProofLevel::None,
    ]
    .map(|level| (level.label(), proof_color(level), counts.count(level)))
    .into_iter()
    .filter(|(_, _, count)| *count > 0)
    .collect::<Vec<_>>();
    let share = |count: usize| {
        if counts.total == 0 {
            0.
        } else {
            count as f32 / counts.total as f32
        }
    };
    let bar =
        div()
            .w_full()
            .h(px(10.))
            .flex()
            .overflow_hidden()
            .rounded_full()
            .bg(rgb(theme::SUNKEN))
            .children(segments.iter().map(|(_, color, count)| {
                div().w(gpui::relative(share(*count))).h_full().bg(*color)
            }));
    let legend = segments.iter().map(|(label, color, count)| {
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .child(div().size(px(8.)).flex_none().rounded_full().bg(*color))
            .child(
                div()
                    .flex_1()
                    .text_color(rgb(theme::TEXT_SOFT))
                    .child(*label),
            )
            .child(format!("{count} · {:.0} %", share(*count) * 100.))
    });
    theme::card()
        .flex_1()
        .min_w(px(280.))
        .flex()
        .flex_col()
        .gap_2()
        .child(theme::section_title(heading))
        .child(theme::overline(context))
        .child(
            div()
                .font_family(theme::SERIF)
                .text_2xl()
                .child(counts.total.to_string()),
        )
        .child(bar)
        .children(legend)
}

fn alert_person_link(
    id: String,
    person_id: PersonId,
    label: String,
    cx: &mut Context<GenealogyApp>,
) -> Stateful<Div> {
    theme::button(id, label, false).on_click(cx.listener(move |this, _, window, cx| {
        this.select_person(person_id, window, cx);
    }))
}
