//! Side panel: identity, events, family links and the proofs behind them.

use gpui::{Context, Div, Stateful, div, prelude::*, px, rgb};

use super::{GenealogyApp, private_proof_color, proof_color, theme};

/// Notes longer than this are folded until asked for.
const NOTE_PREVIEW: usize = 140;
use crate::{
    model::{Evidence, Person, Relative},
    view_model::ProofLevel,
};

fn initials(person: &Person) -> String {
    [person.given_names.as_deref(), person.surname.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(|name| name.chars().find(|letter| letter.is_alphabetic()))
        .flat_map(char::to_uppercase)
        .collect()
}

fn level_meaning(level: ProofLevel) -> &'static str {
    match level {
        ProofLevel::A => "acte vu",
        ProofLevel::B => "notice secondaire",
        ProofLevel::C => "déduction",
        ProofLevel::Unrecognized => "niveau non reconnu",
        ProofLevel::None => "sans preuve courante",
    }
}

fn private_notice() -> Div {
    theme::card()
        .text_sm()
        .text_color(private_proof_color())
        .child("Personne privée : dates, lieux et preuves masqués. Les documents sont conservés par la famille.")
}

impl GenealogyApp {
    fn evidence_view(&self, evidence: &Evidence, cx: &mut Context<Self>) -> Div {
        let level = ProofLevel::from_certainty(&evidence.certainty);
        let color = proof_color(level);
        let label = if level == ProofLevel::Unrecognized {
            format!("? ({})", evidence.certainty)
        } else {
            format!("{} · {}", level.short_label(), level_meaning(level))
        };
        let reference = evidence
            .source_reference
            .as_ref()
            .map(|reference| format!(" · {reference}"))
            .unwrap_or_default();
        div()
            .w_full()
            .min_w_0()
            .mt_2()
            .pl_2()
            .border_l_2()
            .border_color(color)
            .flex()
            .flex_col()
            .gap_1()
            .child(div().flex().child(theme::pill(label, color)))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SOFT))
                    .child(evidence.claim.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("{}{reference}", evidence.source_label)),
            )
            .when(evidence.is_refuted(), |this| {
                this.child(div().text_xs().text_color(rgb(theme::DANGER)).child(
                    "Preuve réfutée : exclue du niveau courant, conservée dans l’historique.",
                ))
            })
            .when_some(
                evidence
                    .source_id
                    .filter(|source| self.records.get(*source).is_some()),
                |this, source| {
                    this.child(
                        div()
                            .id(theme::element_id(format!(
                                "open-record-{source}-{}",
                                evidence.claim
                            )))
                            .text_xs()
                            .text_color(rgb(theme::ACCENT))
                            .cursor_pointer()
                            .hover(|style| style.underline())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // The card around it would select the person.
                                cx.stop_propagation();
                                this.open_record(source, cx);
                            }))
                            .child("Voir l’acte"),
                    )
                },
            )
            .children(
                evidence
                    .notes
                    .as_ref()
                    .map(|notes| self.note_view(notes, cx)),
            )
    }

    pub(super) fn note_view(&self, notes: &str, cx: &mut Context<Self>) -> Div {
        let long = notes.chars().count() > NOTE_PREVIEW;
        let open = self.open_notes.contains(notes);
        let text = if long && !open {
            let start = notes.chars().take(NOTE_PREVIEW).collect::<String>();
            format!("{}…", start.trim_end())
        } else {
            notes.to_string()
        };
        let key = notes.to_string();
        let view = div()
            .flex()
            .flex_col()
            .text_xs()
            .text_color(rgb(theme::MUTED))
            .child(text);
        if !long {
            return view;
        }
        view.child(
            div()
                .id(theme::element_id(format!("note-{notes}")))
                .text_color(rgb(theme::ACCENT))
                .cursor_pointer()
                .hover(|style| style.underline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open_notes.remove(&key) {
                        this.open_notes.insert(key.clone());
                    }
                    cx.notify();
                }))
                .child(if open { "Replier" } else { "Lire la note" }),
        )
    }

    fn event_cards(&self, person: &Person, cx: &mut Context<Self>) -> Vec<Div> {
        self.tree
            .events(person.id)
            .iter()
            .map(|event| {
                let proofs = self
                    .tree
                    .event_evidence(event.id)
                    .iter()
                    .map(|proof| self.evidence_view(proof, cx))
                    .collect::<Vec<_>>();
                let unproven = proofs.is_empty();
                let date = event.date.as_deref().unwrap_or("Date non renseignée");
                let place = event.place.as_deref().unwrap_or("Lieu non renseigné");
                theme::card()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .child(theme::overline(event.kind.to_uppercase()))
                    .child(
                        div()
                            .font_family(theme::SERIF)
                            .text_base()
                            .child(date.to_string()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(place.to_string()),
                    )
                    .when_some(event.details.clone(), |this, details| {
                        this.child(
                            div()
                                .mt_1()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(details),
                        )
                    })
                    .children(proofs)
                    .when(unproven, |this| {
                        this.child(
                            div()
                                .mt_2()
                                .text_xs()
                                .text_color(rgb(theme::FAINT))
                                .child("Aucune preuve liée dans la base"),
                        )
                    })
            })
            .collect()
    }

    /// One family link with its proofs; a link to a private person shows none.
    fn link_card(
        &self,
        role: &'static str,
        relative: Relative,
        person_private: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let other = relative.person_id;
        let name = self.tree.person(other)?.full_name.clone();
        let private = person_private || self.tree.is_private(other);
        let (label, color) = if private {
            ("privé".to_string(), private_proof_color())
        } else {
            let level = self.proof_index.relation_level(relative.relation_id);
            (level.short_label().to_string(), proof_color(level))
        };
        let proofs = if private {
            Vec::new()
        } else {
            self.tree
                .relation_evidence(relative.relation_id)
                .iter()
                .map(|proof| self.evidence_view(proof, cx))
                .collect()
        };
        Some(
            theme::card()
                .id(theme::element_id(format!(
                    "link-{}-{other}",
                    relative.relation_id
                )))
                .w_full()
                .min_w_0()
                .p_3()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_person(other, window, cx);
                }))
                .child(theme::overline(role))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().min_w_0().text_sm().child(name))
                        .child(theme::pill(label, color)),
                )
                .children(proofs),
        )
    }

    pub(super) fn details_view(&self, person: &Person, cx: &mut Context<Self>) -> Div {
        let private = self.tree.is_private(person.id);
        let identity = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .size(px(44.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(theme::ACCENT_SOFT))
                    .font_family(theme::SERIF)
                    .child(initials(person)),
            )
            .child(
                div()
                    .min_w_0()
                    .child(theme::section_title(person.full_name.clone()))
                    .child(div().text_xs().text_color(rgb(theme::MUTED)).child(format!(
                        "{} · n° {}",
                        self.life_line(person.id),
                        person.id
                    ))),
            );
        let panel = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(identity);
        // A private person keeps the family links, without any date or proof.
        let events = if private {
            Vec::new()
        } else {
            self.event_cards(person, cx)
        };
        let relatives = [
            ("PARENT", self.tree.parents(person.id)),
            ("CONJOINT", self.tree.spouses(person.id)),
            ("ENFANT", self.tree.children(person.id)),
        ];
        let links = relatives
            .into_iter()
            .flat_map(|(role, list)| list.into_iter().map(move |relative| (role, relative)))
            .filter_map(|(role, relative)| self.link_card(role, relative, private, cx))
            .collect::<Vec<_>>();
        let no_events = events.is_empty();
        let no_links = links.is_empty();
        let empty = |text: &'static str| div().text_sm().text_color(rgb(theme::FAINT)).child(text);
        panel
            .when(private, |this| this.child(private_notice()))
            .when(!private, |this| {
                this.child(theme::overline("ÉVÉNEMENTS"))
                    .children(events)
                    .when(no_events, |this| this.child(empty("Aucun événement")))
            })
            .child(theme::overline("LIENS DE FAMILLE"))
            .children(links)
            .when(no_links, |this| this.child(empty("Aucun lien renseigné")))
            .child(theme::hint(
                "A = acte vu · B = notice secondaire · C = déduction. Dates et lieux recopiés de la base.",
            ))
    }
}
