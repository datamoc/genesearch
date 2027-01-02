//! Places and stories: the list of both, then a page for each one.

use gpui::{Context, Div, ObjectFit, Stateful, div, img, prelude::*, px, rgb};

use super::ViewMode;
use crate::{
    chronicle::{DateKey, Subject, date_key},
    model::PersonId,
    ui::{GenealogyApp, theme},
};

/// Widest column of text that stays comfortable to read.
const TEXT_WIDTH: f32 = 820.;
/// Characters of a narrative shown in the list.
const PREVIEW: usize = 160;

fn page() -> Div {
    div().w_full().p_6().flex().flex_col().gap_4()
}

/// A heading and its content; nothing when there is no content.
fn section(heading: String, content: Vec<impl IntoElement>) -> Option<Div> {
    (!content.is_empty()).then(|| {
        div()
            .w_full()
            .max_w(px(TEXT_WIDTH))
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::overline(heading))
            .children(content)
    })
}

fn paragraphs(text: &str) -> Vec<Div> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            div()
                .w_full()
                .max_w(px(TEXT_WIDTH))
                .text_base()
                .text_color(rgb(theme::TEXT_SOFT))
                .child(theme::text(line.trim().to_string()))
        })
        .collect()
}

fn soft(text: impl Into<String>) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::MUTED))
        .child(theme::text(text.into()))
}

fn start_of(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() <= PREVIEW {
        return line.to_string();
    }
    let start: String = line.chars().take(PREVIEW).collect();
    format!("{}…", start.trim_end())
}

impl GenealogyApp {
    /// Shows the page of a place or of a story.
    pub(in crate::ui) fn open_chronicle(&mut self, subject: Subject, cx: &mut Context<Self>) {
        self.show_view(ViewMode::Chronicle, cx);
        self.chronicle_open = Some(subject);
        self.tree_scrolls[&ViewMode::Chronicle].set_offset(Default::default());
        cx.notify();
    }

    pub(super) fn chronicle_view(&self, cx: &mut Context<Self>) -> Div {
        match self.chronicle_open {
            Some(Subject::Place(id)) if self.tree.chronicle().place(id).is_some() => {
                self.place_page(id, cx)
            }
            Some(Subject::Story(id)) if self.tree.chronicle().story(id).is_some() => {
                self.story_page(id, cx)
            }
            _ => self.chronicle_list(cx),
        }
    }

    fn chronicle_list(&self, cx: &mut Context<Self>) -> Div {
        let chronicle = self.tree.chronicle();
        let (places, stories) = (chronicle.places(), chronicle.stories());
        let empty = if !chronicle.available {
            Some(
                "Cette base est antérieure aux lieux et récits : lancer migrate_v0140_to_v0150.py.",
            )
        } else if places.is_empty() && stories.is_empty() {
            Some(
                "Aucun lieu ni récit pour l’instant. Un agent peut en créer par le connecteur (creer_lieu, creer_recit).",
            )
        } else {
            None
        };
        let subtitle = format!(
            "{} · {}",
            theme::count(places.len(), "lieu").replace("lieus", "lieux"),
            theme::count(stories.len(), "récit")
        );
        let stories = stories
            .into_iter()
            .map(|story| {
                let date = story.date.clone().unwrap_or_else(|| "Sans date".into());
                self.chronicle_card(
                    Subject::Story(story.id),
                    format!("{} · {date}", story.kind),
                    story.title.clone(),
                    story.narrative.as_deref(),
                    cx,
                )
            })
            .collect();
        let places = places
            .into_iter()
            .map(|place| {
                self.chronicle_card(
                    Subject::Place(place.id),
                    place.kind.clone(),
                    chronicle.full_name(place.id),
                    place.history.as_deref(),
                    cx,
                )
            })
            .collect();
        page()
            .child(theme::view_header("Lieux et récits", subtitle, []))
            .children(empty.map(|text| {
                theme::card()
                    .text_sm()
                    .text_color(rgb(theme::MUTED))
                    .child(text)
            }))
            .children(section("RÉCITS".into(), stories))
            .children(section("LIEUX".into(), places))
    }

    fn chronicle_card(
        &self,
        subject: Subject,
        over: String,
        name: String,
        text: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        theme::card()
            .id(theme::element_id(format!("chronicle-{subject:?}")))
            .w_full()
            .min_w_0()
            .p_3()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !theme::selecting(window, cx) {
                    this.open_chronicle(subject, cx);
                }
            }))
            .child(theme::overline(over.to_uppercase()))
            .child(
                div()
                    .font_family(theme::SERIF)
                    .text_base()
                    .child(theme::text(name)),
            )
            .children(text.map(|text| soft(start_of(text))))
    }

    fn page_header(&self, name: String, subtitle: String, cx: &mut Context<Self>) -> Div {
        let back = theme::button("chronicle-back", "← Lieux et récits", false).on_click(
            cx.listener(|this, _, _, cx| {
                this.close_chronicle(cx);
            }),
        );
        theme::view_header(name, subtitle, [div().child(back)])
    }

    /// Back to the list. Tells whether a page was open.
    pub(in crate::ui) fn close_chronicle(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.chronicle_open.take().is_some();
        if was_open {
            self.tree_scrolls[&ViewMode::Chronicle].set_offset(Default::default());
            cx.notify();
        }
        was_open
    }

    fn place_page(&self, id: i64, cx: &mut Context<Self>) -> Div {
        let chronicle = self.tree.chronicle();
        let Some(place) = chronicle.place(id) else {
            return page();
        };
        let subtitle = [Some(place.kind.clone()), place.address.clone()];
        let stays = chronicle
            .stays_at(id)
            .into_iter()
            .map(|stay| {
                let role = match &stay.date {
                    Some(date) => format!("{} · {date}", stay.role),
                    None => stay.role.clone(),
                };
                self.participant_card(stay.person_id, role, Subject::Stay(stay.id), cx)
                    .children(stay.notes.as_deref().map(soft))
            })
            .collect();
        let around = place
            .parent
            .into_iter()
            .filter_map(|id| chronicle.place(id));
        let around = around
            .chain(chronicle.inner_places(id))
            .map(|other| self.place_link(other.id, None, cx))
            .collect();
        page()
            .child(
                self.page_header(
                    chronicle.full_name(id),
                    subtitle
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · "),
                    cx,
                ),
            )
            .children(self.illustrations(Subject::Place(id)))
            .children(paragraphs(place.history.as_deref().unwrap_or_default()))
            .children(place.notes.as_deref().map(soft))
            .children(self.proof_section(Subject::Place(id), cx))
            .children(section("CHRONIQUE".into(), self.place_timeline(id, cx)))
            .children(section("HABITANTS ET PROPRIÉTAIRES".into(), stays))
            .children(section("LIEUX VOISINS DANS LA HIÉRARCHIE".into(), around))
    }

    /// Stories and personal events of a place, oldest first.
    fn place_timeline(&self, id: i64, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let chronicle = self.tree.chronicle();
        let mut lines: Vec<(DateKey, Stateful<Div>)> = chronicle
            .stories_at(id)
            .into_iter()
            .map(|story| {
                let date = story.date.as_deref();
                let over = format!("{} · {}", date.unwrap_or("Sans date"), story.kind);
                let card = self.chronicle_card(
                    Subject::Story(story.id),
                    over,
                    story.title.clone(),
                    story.narrative.as_deref(),
                    cx,
                );
                (date_key(date), card)
            })
            .collect();
        lines.extend(self.dated_events(chronicle.events_at(id), cx));
        lines.sort_by_key(|(key, _)| *key);
        lines.into_iter().map(|(_, card)| card).collect()
    }

    fn dated_events(
        &self,
        events: &[(PersonId, i64)],
        cx: &mut Context<Self>,
    ) -> Vec<(DateKey, Stateful<Div>)> {
        events
            .iter()
            .filter_map(|&(person_id, event_id)| {
                let event = self
                    .tree
                    .events(person_id)
                    .iter()
                    .find(|event| event.id == event_id)?;
                let date = event.date.as_deref();
                let over = format!("{} · {}", date.unwrap_or("Sans date"), event.kind);
                let card = self
                    .person_link(format!("event-{event_id}"), person_id, over, cx)
                    .children(event.details.as_deref().map(soft));
                Some((date_key(date), card))
            })
            .collect()
    }

    fn story_page(&self, id: i64, cx: &mut Context<Self>) -> Div {
        let chronicle = self.tree.chronicle();
        let Some(story) = chronicle.story(id) else {
            return page();
        };
        let subtitle = [Some(story.kind.clone()), story.date.clone()];
        let people = chronicle
            .people_of(id)
            .map(|part| {
                let subject = Subject::Participation(part.id);
                self.participant_card(part.person_id, part.role.clone(), subject, cx)
            })
            .collect();
        let places = chronicle
            .steps_of(id)
            .map(|step| self.place_link(step.place_id, Some(&step.role), cx))
            .collect();
        let mut events = self.dated_events(chronicle.events_told(id), cx);
        events.sort_by_key(|(key, _)| *key);
        let related = story.parent.and_then(|parent| chronicle.story(parent));
        let related = related
            .into_iter()
            .chain(chronicle.chapters(id))
            .map(|other| {
                let over = if Some(other.id) == story.parent {
                    "Fait partie de"
                } else {
                    "Chapitre"
                };
                self.chronicle_card(
                    Subject::Story(other.id),
                    over.into(),
                    other.title.clone(),
                    None,
                    cx,
                )
            })
            .collect();
        page()
            .child(
                self.page_header(
                    story.title.clone(),
                    subtitle
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · "),
                    cx,
                ),
            )
            .children(self.illustrations(Subject::Story(id)))
            .children(paragraphs(story.narrative.as_deref().unwrap_or_default()))
            .children(self.proof_section(Subject::Story(id), cx))
            .children(section("PARTICIPANTS".into(), people))
            .children(section("LIEUX".into(), places))
            .children(section(
                "ÉVÉNEMENTS DES FICHES".into(),
                events.into_iter().map(|(_, card)| card).collect(),
            ))
            .children(section("RÉCITS LIÉS".into(), related))
    }

    /// A person, clickable, with the proofs of what ties them to the page.
    fn participant_card(
        &self,
        person_id: PersonId,
        role: String,
        subject: Subject,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let proofs = self.proofs_of(subject, cx);
        let unproven = proofs.is_empty();
        self.person_link(format!("{subject:?}"), person_id, role, cx)
            .children(proofs)
            .when(unproven, |card| {
                card.child(soft("Aucune preuve liée dans la base"))
            })
    }

    fn person_link(
        &self,
        key: String,
        person_id: PersonId,
        over: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = self
            .tree
            .person(person_id)
            .map(|person| person.full_name.clone());
        theme::card()
            .id(theme::element_id(format!("chronicle-person-{key}")))
            .w_full()
            .min_w_0()
            .p_3()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !theme::selecting(window, cx) {
                    this.select_person(person_id, window, cx);
                }
            }))
            .child(theme::overline(over.to_uppercase()))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().text_sm().child(theme::text(name.unwrap_or_default())))
                    .child(soft(self.life_line(person_id))),
            )
    }

    fn place_link(&self, id: i64, role: Option<&str>, cx: &mut Context<Self>) -> Stateful<Div> {
        let chronicle = self.tree.chronicle();
        let kind = chronicle.place(id).map_or("", |place| place.kind.as_str());
        let over = role.map_or_else(|| kind.to_string(), |role| format!("{role} · {kind}"));
        self.chronicle_card(Subject::Place(id), over, chronicle.full_name(id), None, cx)
    }

    fn proofs_of(&self, subject: Subject, cx: &mut Context<Self>) -> Vec<Div> {
        self.tree
            .chronicle()
            .proofs(subject)
            .iter()
            .map(|proof| self.evidence_view(proof, cx))
            .collect()
    }

    fn proof_section(&self, subject: Subject, cx: &mut Context<Self>) -> Option<Div> {
        section("PREUVES".into(), self.proofs_of(subject, cx))
    }

    fn illustrations(&self, subject: Subject) -> Option<Div> {
        let folder = crate::database_folder(self.database_path.as_deref()?).to_path_buf();
        let images = self.tree.chronicle().images(subject);
        (!images.is_empty()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_4()
                .children(images.iter().map(|image| {
                    div()
                        .w(px(320.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            img(crate::inside_folder(&folder, &image.file).unwrap_or_default())
                                .w_full()
                                .h(px(230.))
                                .object_fit(ObjectFit::Contain)
                                .image_cache(&self.wall_images)
                                .with_fallback(|| {
                                    soft("Image illisible ou absente").into_any_element()
                                }),
                        )
                        .children(image.caption.as_deref().map(soft))
                }))
        })
    }

    /// Stories and places of one person, for the side panel.
    pub(in crate::ui) fn person_chronicle(
        &self,
        person_id: PersonId,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let chronicle = self.tree.chronicle();
        let mut cards: Vec<(DateKey, Stateful<Div>)> = chronicle
            .stories_of(person_id)
            .map(|(part, story)| {
                let date = story.date.as_deref();
                let over = format!("{} · {}", date.unwrap_or("Sans date"), part.role);
                let card = self
                    .chronicle_card(
                        Subject::Story(story.id),
                        over,
                        story.title.clone(),
                        None,
                        cx,
                    )
                    .children(self.proofs_of(Subject::Participation(part.id), cx));
                (date_key(date), card)
            })
            .collect();
        cards.extend(chronicle.stays_of(person_id).map(|(stay, place)| {
            let date = stay.date.as_deref();
            let over = format!("{} · {}", date.unwrap_or("Sans date"), stay.role);
            let card = self
                .chronicle_card(
                    Subject::Place(place.id),
                    over,
                    chronicle.full_name(place.id),
                    None,
                    cx,
                )
                .children(self.proofs_of(Subject::Stay(stay.id), cx));
            // Someone can have several ties to the same place: one id for each.
            let id = theme::element_id(format!("stay-{}", stay.id));
            (date_key(date), div().id(id).w_full().child(card))
        }));
        cards.sort_by_key(|(key, _)| *key);
        cards.into_iter().map(|(_, card)| card).collect()
    }
}
