//! Side panel: identity, events, family links and the proofs behind them.

use gpui::{Context, Div, Stateful, div, prelude::*, px, rgb};

use super::{GenealogyApp, proof_color, theme};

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

impl GenealogyApp {
    pub(super) fn evidence_view(&self, evidence: &Evidence, cx: &mut Context<Self>) -> Div {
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
                    .child(theme::text(evidence.claim.clone())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(theme::text(format!("{}{reference}", evidence.source_label))),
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
            .child(theme::text(text));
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
                            .child(theme::text(date.to_string())),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(theme::text(place.to_string())),
                    )
                    .when_some(event.details.clone(), |this, details| {
                        this.child(
                            div()
                                .mt_1()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(theme::text(details)),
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
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let other = relative.person_id;
        let name = self.tree.person(other)?.full_name.clone();
        let level = self.proof_index.relation_level(relative.relation_id);
        let (label, color) = (level.short_label().to_string(), proof_color(level));
        let link_meta = match role {
            "PARENT" | "ENFANT" => self
                .tree
                .parentage_type(relative.relation_id)
                .filter(|kind| !kind.eq_ignore_ascii_case("inconnu"))
                .map(|kind| format!("Filiation : {kind}")),
            "CONJOINT" => {
                let mut parts = Vec::new();
                if let Some(details) = self.tree.union_details(relative.relation_id) {
                    parts.push(details.union_type.clone());
                    if let Some(date) = details.date_text.as_deref().filter(|s| !s.is_empty()) {
                        parts.push(date.to_string());
                    }
                    if let Some(place) = details.place.as_deref().filter(|s| !s.is_empty()) {
                        parts.push(place.to_string());
                    }
                }
                let child_count = self.tree.union_children(relative.relation_id).len();
                if child_count > 0 {
                    let noun = if child_count == 1 {
                        "enfant rattaché"
                    } else {
                        "enfants rattachés"
                    };
                    parts.push(format!("{child_count} {noun}"));
                }
                (!parts.is_empty()).then(|| parts.join(" · "))
            }
            _ => None,
        };
        let proofs = self
            .tree
            .relation_evidence(relative.relation_id)
            .iter()
            .map(|proof| self.evidence_view(proof, cx))
            .collect::<Vec<_>>();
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
                    if !theme::selecting(window, cx) {
                        this.select_person(other, window, cx);
                    }
                }))
                .child(theme::overline(role))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().min_w_0().text_sm().child(theme::text(name)))
                        .child(theme::pill(label, color)),
                )
                .when_some(link_meta, |this, meta| {
                    this.child(
                        div()
                            .mt_1()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(theme::text(meta)),
                    )
                })
                .children(proofs),
        )
    }

    pub(super) fn details_view(&self, person: &Person, cx: &mut Context<Self>) -> Div {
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
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(theme::text(format!(
                                "{} · n° {}",
                                self.life_line(person.id),
                                person.id
                            ))),
                    ),
            );
        let panel = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(identity);
        // The app is local: events and proofs are shown for every person.
        let events = self.event_cards(person, cx);
        let relatives = [
            ("PARENT", self.tree.parents(person.id)),
            ("CONJOINT", self.tree.spouses(person.id)),
            ("ENFANT", self.tree.children(person.id)),
        ];
        let links = relatives
            .into_iter()
            .flat_map(|(role, list)| list.into_iter().map(move |relative| (role, relative)))
            .filter_map(|(role, relative)| self.link_card(role, relative, cx))
            .collect::<Vec<_>>();
        let chronicle = self.person_chronicle(person.id, cx);
        let no_events = events.is_empty();
        let no_links = links.is_empty();
        let empty = |text: &'static str| div().text_sm().text_color(rgb(theme::FAINT)).child(text);
        panel
            .child(theme::overline("ÉVÉNEMENTS"))
            .children(events)
            .when(no_events, |this| this.child(empty("Aucun événement")))
            .when(!chronicle.is_empty(), |this| {
                this.child(theme::overline("LIEUX ET RÉCITS")).children(chronicle)
            })
            .child(theme::overline("LIENS DE FAMILLE"))
            .children(links)
            .when(no_links, |this| this.child(empty("Aucun lien renseigné")))
            .child(theme::hint(
                "A = acte vu · B = notice secondaire · C = déduction. Dates et lieux recopiés de la base.",
            ))
    }
}
