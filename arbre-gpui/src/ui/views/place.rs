//! Places of the map: one marker per locality, with the public people tied to it.

use std::collections::{BTreeMap, HashMap, HashSet};

use gpui::{Context, Div, div, prelude::*, rgb};

use crate::{
    geo::GeoMatch,
    model::{PersonId, Tree},
    ui::{GenealogyApp, theme},
    view_model::extract_year,
};

/// People listed in the side panel before the list is cut.
const PEOPLE_LIMIT: usize = 200;

/// Events of one person at one place, with their periods.
type Listed = (Vec<String>, u8, EventCounts);

/// Number of events per period, then of undated ones.
type EventCounts = [usize; 5];

/// Periods offered to filter the map; the index is the bit of a period mask.
pub(super) const PERIODS: [&str; 4] = ["Avant 1700", "XVIIIᵉ", "XIXᵉ", "Depuis 1900"];

/// Bit of the period an event of this year belongs to.
pub(super) fn period_bit(year: i32) -> u8 {
    match year {
        ..1700 => 1,
        1700..1800 => 2,
        1800..1900 => 4,
        _ => 8,
    }
}

/// Whether something carrying these period bits shows under the chosen filter.
/// Without a filter everything shows, undated events included.
pub(super) fn in_period(periods: u8, filter: Option<usize>) -> bool {
    filter.is_none_or(|index| periods & (1 << index) != 0)
}

/// A public person tied to a place.
pub(super) struct PlacePerson {
    pub id: PersonId,
    /// The events that tie them to the place.
    pub events: String,
    /// Periods of those events that are dated.
    pub periods: u8,
    pub counts: EventCounts,
}

/// A place label of the database and what the offline gazetteer makes of it.
pub(super) struct LocatedPlace {
    pub raw: String,
    pub count: usize,
    pub result: GeoMatch,
}

/// All the labels that point at one locality.
pub(super) struct MapPlace {
    /// Identifies the selection; unique among places.
    pub key: String,
    pub name: String,
    pub count: usize,
    pub labels: Vec<String>,
    /// Longitude, latitude, and whether the position is approximate.
    pub point: Option<(f64, f64, bool)>,
    /// Sorted by surname.
    pub people: Vec<PlacePerson>,
}

impl MapPlace {
    pub(super) fn people_in(&self, filter: Option<usize>) -> impl Iterator<Item = &PlacePerson> {
        self.people
            .iter()
            .filter(move |person| in_period(person.periods, filter))
    }

    /// Events of the chosen period, all of them without a filter, leaving out
    /// those of the `hidden` people.
    pub(super) fn events_in(&self, filter: Option<usize>, hidden: &HashSet<PersonId>) -> usize {
        self.people
            .iter()
            .filter(|person| !hidden.contains(&person.id))
            .map(|person| match filter {
                Some(period) => person.counts[period],
                None => person.counts.iter().sum(),
            })
            .sum()
    }
}

/// Locality part of a label such as « [Lieu-dit] - Commune, Département ».
fn label_town(label: &str) -> &str {
    label.split(',').next().unwrap_or(label).trim()
}

fn event_summary(kind: &str, date: Option<&str>) -> String {
    match date.and_then(extract_year) {
        Some(year) => format!("{kind} {year}"),
        None => kind.to_string(),
    }
}

/// Groups labels by matched locality and lists the public people of each one.
/// Private people never appear: their places are not shown.
pub(super) fn map_places(tree: &Tree, located: &[LocatedPlace]) -> Vec<MapPlace> {
    let mut places: Vec<MapPlace> = Vec::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut by_label: HashMap<&str, usize> = HashMap::new();
    for label in located {
        let (key, name, point) = match &label.result {
            GeoMatch::Exact { place, .. } | GeoMatch::Approximate { place, .. } => (
                format!("geo-{}", place.id),
                place.nom.clone(),
                Some((
                    place.longitude,
                    place.latitude,
                    matches!(label.result, GeoMatch::Approximate { .. }),
                )),
            ),
            _ => (label.raw.clone(), label_town(&label.raw).to_string(), None),
        };
        let index = *by_key.entry(key.clone()).or_insert_with(|| {
            places.push(MapPlace {
                key,
                name,
                count: 0,
                labels: Vec::new(),
                point,
                people: Vec::new(),
            });
            places.len() - 1
        });
        places[index].count += label.count;
        places[index].labels.push(label.raw.clone());
        by_label.insert(&label.raw, index);
    }

    // Per place, by surname: the events of each person and their periods.
    let mut people: Vec<BTreeMap<(String, PersonId), Listed>> =
        places.iter().map(|_| BTreeMap::new()).collect();
    for person in tree.people() {
        let sort_key = format!(
            "{} {}",
            person.surname.as_deref().unwrap_or(&person.full_name),
            person.given_names.as_deref().unwrap_or_default()
        )
        .to_lowercase();
        for event in tree.events(person.id) {
            let Some(&index) = event.place.as_deref().and_then(|raw| by_label.get(raw)) else {
                continue;
            };
            let (events, periods, counts) = people[index]
                .entry((sort_key.clone(), person.id))
                .or_default();
            events.push(event_summary(&event.kind, event.date.as_deref()));
            let bit = event.date.as_deref().and_then(extract_year).map(period_bit);
            *periods |= bit.unwrap_or(0);
            counts[bit.map_or(4, |bit| bit.trailing_zeros() as usize)] += 1;
        }
    }
    for (place, listed) in places.iter_mut().zip(people) {
        place.people = listed
            .into_iter()
            .map(|((_, id), (events, periods, counts))| PlacePerson {
                id,
                events: events.join(" · "),
                periods,
                counts,
            })
            .collect();
    }
    places.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(left.name.cmp(&right.name))
    });
    places
}

impl GenealogyApp {
    /// Side panel of the place chosen on the map.
    pub(in crate::ui) fn place_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let selected = self.selected_place.as_ref()?;
        let place = self
            .map_data
            .get()?
            .places
            .iter()
            .find(|place| &place.key == selected)?;
        let rows = place
            .people_in(self.map_period)
            .take(PEOPLE_LIMIT)
            .filter_map(|person| {
                let id = person.id;
                let name = self.tree.person(id)?.full_name.clone();
                Some(
                    theme::card()
                        .id(theme::element_id(format!("place-person-{id}")))
                        .w_full()
                        .min_w_0()
                        .p_2()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !theme::selecting(window, cx) {
                                this.selected_place = None;
                                this.select_person(id, window, cx);
                            }
                        }))
                        .child(div().text_sm().child(theme::text(name)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(theme::text(person.events.clone())),
                        ),
                )
            })
            .collect::<Vec<_>>();
        let total = place.people_in(self.map_period).count();
        let events = place.events_in(self.map_period, &HashSet::new());
        let summary = match self.map_period {
            Some(index) => format!(
                "{total} personne(s) · {events} événement(s) · {}",
                PERIODS[index]
            ),
            None => format!("{total} personne(s) · {events} événement(s)"),
        };
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(theme::overline("LIEU"))
                        .child(theme::button("close-place", "Fermer", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.selected_place = None;
                                cx.notify();
                            }),
                        )),
                )
                .child(theme::title(place.name.clone()))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::TEXT_SOFT))
                        .child(theme::text(summary)),
                )
                .children(place.labels.iter().take(4).map(|label| {
                    div()
                        .text_xs()
                        .text_color(rgb(theme::FAINT))
                        .child(theme::text(label.clone()))
                }))
                .children(rows)
                .when(total > PEOPLE_LIMIT, |panel| {
                    panel.child(theme::hint(format!(
                        "Les {PEOPLE_LIMIT} premières personnes sont listées sur {total}."
                    )))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_split_at_the_turn_of_each_century() {
        assert_eq!(period_bit(1699), 1);
        assert_eq!(period_bit(1700), 2);
        assert_eq!(period_bit(1899), 4);
        assert_eq!(period_bit(1900), 8);
        assert!(in_period(0, None));
        assert!(!in_period(0, Some(0)));
        assert!(in_period(period_bit(1750), Some(1)));
    }

    #[test]
    fn events_are_counted_by_period_and_without_hidden_people() {
        let person = |id, counts| PlacePerson {
            id,
            events: String::new(),
            periods: 0,
            counts,
        };
        let place = MapPlace {
            key: String::new(),
            name: String::new(),
            count: 0,
            labels: Vec::new(),
            point: None,
            people: vec![person(1, [2, 0, 1, 0, 3]), person(2, [1, 0, 0, 0, 0])],
        };
        assert_eq!(place.events_in(None, &HashSet::new()), 7);
        assert_eq!(place.events_in(Some(0), &HashSet::new()), 3);
        assert_eq!(place.events_in(Some(0), &HashSet::from([1])), 1);
        assert_eq!(place.events_in(None, &HashSet::from([1, 2])), 0);
    }

    #[test]
    fn town_is_the_first_part_of_a_label() {
        assert_eq!(label_town("Thérondels, Aveyron, France"), "Thérondels");
        assert_eq!(label_town("Malbo"), "Malbo");
    }

    #[test]
    fn event_summary_keeps_the_year_when_there_is_one() {
        assert_eq!(
            event_summary("naissance", Some("30 OCT 1839")),
            "naissance 1839"
        );
        assert_eq!(event_summary("décès", None), "décès");
    }
}
