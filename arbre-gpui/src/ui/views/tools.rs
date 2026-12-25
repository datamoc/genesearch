use std::collections::{BTreeMap, HashMap};

use gpui::{
    AnyElement, Context, Div, PathBuilder, SharedString, Stateful, canvas, div, point, prelude::*,
    px, rgb,
};

use gpui_component::tooltip::Tooltip;

use crate::{
    geo::GeoMatch,
    model::{PersonId, Relative},
    view_model::{
        AlertSeverity, CoherenceAlert, EvidenceCounts, PathDirection, ProofLevel, extract_year,
        kinship, raw_place_counts, shortest_path, siblings, statistics, timeline,
    },
};

use super::{
    super::{GenealogyApp, proof_color, theme},
    place::{LocatedPlace, MapPlace, in_period, map_places, period_bit},
};

const ALERT_DISPLAY_LIMIT: usize = 50;

#[derive(Clone)]
struct Migration {
    from: (f64, f64),
    to: (f64, f64),
    /// Period of the arrival, none when it is undated.
    periods: u8,
}

/// What the map shows, located once: the tree does not change while open.
pub(in crate::ui) struct MapData {
    pub(super) places: Vec<MapPlace>,
    /// Labels matched exactly, approximately, ambiguously, not at all.
    matches: [usize; 4],
    migrations: std::sync::Arc<[Migration]>,
    coordinates: Vec<(f64, f64)>,
}

impl GenealogyApp {
    pub(super) fn proofs_view(&self, _root: PersonId, cx: &mut Context<Self>) -> Div {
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
                    .child(alert.message.clone()),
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
                    .child(format!("Preuve de l’événement enfant : {child_proof}")),
            )
            .child(
                div()
                    .mt_1()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("Preuve de l’événement parent : {parent_proof}")),
            )
            .child(
                div()
                    .mt_1()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("Preuve de la relation : {relation_proof}")),
            )
    }

    pub(super) fn timeline_view(&self, root: PersonId, cx: &mut Context<Self>) -> Div {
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

    pub(super) fn statistics_view(&self, _cx: &mut Context<Self>) -> Div {
        let statistics = self.statistics.get_or_init(|| statistics(&self.tree));
        let (age_count, median_age, ages_summary) = honest_death_ages(&self.tree);
        let trade_families = group_trade_families(&statistics.professions);
        let trade_total: usize = trade_families.iter().map(|(_, c)| *c).sum();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(theme::view_header(
                "Statistiques",
                "Toute la base.",
                [],
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(theme::stat_tile(self.tree.len().to_string(), "Personnes"))
                    .child(theme::stat_tile(
                        self.tree.event_count.to_string(),
                        "Événements",
                    ))
                    .child(theme::stat_tile(
                        self.tree.relation_count.to_string(),
                        "Relations",
                    ))
                    .child(theme::stat_tile(
                        match median_age {
                            Some(age) => format!("{age} ans"),
                            None => "—".to_string(),
                        },
                        format!("Médiane âge décès (n={age_count})"),
                    )),
            )
            .child(
                theme::card()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(theme::section_title("Âge au décès (dates exactes uniquement)"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(ages_summary),
                    )
                    .child(theme::hint(
                        "La médiane d’âge au décès d’un arbre n’est pas l’espérance de vie historique : les ancêtres directs ont vécu assez longtemps pour avoir des enfants et les morts infantiles manquent souvent. Masquée si n < 5.",
                    )),
            )
            .when(!trade_families.is_empty(), |this| {
                let rows = trade_families.iter().map(|(family, count)| {
                    let pct = if trade_total > 0 {
                        (*count as f32 * 100. / trade_total as f32).round() as usize
                    } else {
                        0
                    };
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .text_sm()
                        .child(div().text_color(rgb(theme::TEXT)).child(*family))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(format!("{pct} % ({count}/{trade_total})")),
                        )
                });
                this.child(
                    theme::card()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(theme::section_title("Familles de métiers"))
                        .children(rows),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(stat_section("Noms les plus fréquents", &statistics.names, |key| {
                        key.to_uppercase()
                    }))
                    .child(stat_section("Lieux les plus fréquents", &statistics.places, |key| {
                        key.split(", ").map(capitalized).collect::<Vec<_>>().join(", ")
                    }))
                    .child(stat_section("Professions", &statistics.professions, capitalized))
                    .child(stat_section(
                        "Types d’événements",
                        &statistics.event_types,
                        event_label,
                    )),
            )
            .child(theme::hint(
                "Regroupements sans distinction de casse ni d’accents ; les libellés de la base ne sont pas modifiés.",
            ))
    }

    pub(super) fn kinship_view(&self, root: PersonId, cx: &mut Context<Self>) -> Div {
        let target = if self.kinship_target_pinned {
            self.kinship_target.unwrap_or(root)
        } else {
            root
        };
        let target_label = if self.kinship_target_pinned {
            "Depuis la personne choisie, vers"
        } else {
            "Mémorisez une personne pour la comparer à une autre"
        };
        let target_name = self
            .tree
            .person(target)
            .map(|person| person.full_name.clone())
            .unwrap_or_else(|| format!("n° {target}"));
        let inference = kinship(&self.tree, root, target);
        let path = shortest_path(&self.tree, root, target);
        let mut path_views: Vec<AnyElement> = Vec::new();
        if let Some(card) = self.compact_person_card(root, None, "kinship-start", true, cx) {
            path_views.push(card.into_any_element());
        }
        if let Some(steps) = &path {
            for step in steps {
                let direction = match step.direction {
                    PathDirection::Parent => "parent",
                    PathDirection::Child => "enfant",
                    PathDirection::Spouse => "conjoint",
                };
                let proof = self.relation_proof_text(Relative {
                    relation_id: step.relation_id,
                    person_id: step.to,
                });
                path_views.push(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .py_2()
                        .child(
                            div()
                                .text_color(rgb(theme::ACCENT))
                                .child(format!("↓ {direction}")),
                        )
                        .child(
                            div()
                                .max_w(px(420.))
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(proof),
                        )
                        .into_any_element(),
                );
                if let Some(card) = self.compact_person_card(
                    step.to,
                    None,
                    &format!("kinship-{}", step.relation_id),
                    step.to == target,
                    cx,
                ) {
                    path_views.push(card.into_any_element());
                }
            }
        }
        let sibling_ids = siblings(&self.tree, root);
        let sibling_cards = sibling_ids
            .iter()
            .filter_map(|id| self.compact_person_card(*id, None, "sibling", false, cx))
            .collect::<Vec<Stateful<Div>>>();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(theme::view_header(
                "Parenté",
                format!("{target_label} · {target_name}"),
                [],
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        theme::button(
                            "set-kinship-target",
                            "Mémoriser cette personne",
                            self.kinship_target_pinned,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.kinship_target = Some(root);
                            this.kinship_target_pinned = true;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::button(
                            "follow-kinship-target",
                            "Suivre la personne actuelle",
                            !self.kinship_target_pinned,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.kinship_target = Some(root);
                            this.kinship_target_pinned = false;
                            cx.notify();
                        })),
                    ),
            )
            .child(theme::hint(
                "Mémorisez une personne, puis recherchez l’autre : le chemin le plus court entre les deux s’affiche.",
            ))
            .child(
                theme::card()
                    .child(theme::overline("LIEN DE PARENTÉ · DÉDUCTION (C)"))
                    .child(theme::title(inference.label.to_string())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .children(path_views)
                    .when(path.is_none(), |this| {
                        this.child("Aucun chemin de relation trouvé")
                    }),
            )
            .when(!sibling_ids.is_empty(), |this| this.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT))
                            .child("Frères et sœurs"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child("Déduits d’au moins un parent commun (C), et non d’une relation SQLite directe."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(sibling_cards),
                    ),))
    }

    pub(super) fn map_view(&self, cx: &mut Context<Self>) -> Div {
        let data = self.map_data.get_or_init(|| self.load_map_data());
        let [exact, approximate, ambiguous, not_found] = data.matches;
        let zoom = self.graph_zoom(super::ViewMode::Map);
        let width = (self.content_width - 40.).clamp(480., 1400.) * zoom;
        let height = width * 0.68;
        let projection = MapProjection::new(&data.coordinates, width, height);
        let project = move |longitude: f64, latitude: f64| projection.project(longitude, latitude);
        let boundaries = self.geo.boundaries().clone();
        let period = self.map_period;
        let routes = data
            .migrations
            .iter()
            .filter(|route| in_period(route.periods, period))
            .cloned()
            .collect::<Vec<_>>();
        let route_count = routes.len();
        let points = data
            .places
            .iter()
            .filter_map(|map_place| {
                let (longitude, latitude, approximate) = map_place.point?;
                let (x, y) = project(longitude, latitude);
                if !(0. ..width).contains(&x) || !(0. ..height).contains(&y) {
                    return None;
                }
                let people = map_place.people_in(period).count();
                if period.is_some() && people == 0 {
                    return None;
                }
                let weight = if period.is_some() {
                    people
                } else {
                    map_place.count
                };
                let size = (7. + (weight as f32).sqrt()).min(24.) * zoom;
                let key = map_place.key.clone();
                let tip =
                    SharedString::from(format!("{} · {} personne(s)", map_place.name, people));
                let selected = self.selected_place.as_ref() == Some(&map_place.key);
                let color = if selected {
                    theme::HIGHLIGHT
                } else if approximate {
                    theme::PROOF_B
                } else {
                    theme::PROOF_A
                };
                Some(
                    div()
                        .id(theme::element_id(format!("map-point-{key}")))
                        .absolute()
                        .left(px(x - size / 2.))
                        .top(px(y - size / 2.))
                        .size(px(size))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(if selected { theme::TEXT } else { theme::BAR }))
                        .bg(rgb(color).opacity(0.85))
                        .cursor_pointer()
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_place = Some(key.clone());
                            cx.notify();
                        })),
                )
            })
            .collect::<Vec<_>>();
        let rows = data
            .places
            .iter()
            .filter(|place| period.is_none() || place.people_in(period).next().is_some())
            .take(60)
            .map(|map_place| {
                let key = map_place.key.clone();
                div()
                    .id(theme::element_id(format!("map-row-{key}")))
                    .w_full()
                    .flex()
                    .justify_between()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_place = Some(key.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(map_place.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(format!(
                                "{} personne(s){}{}",
                                map_place.people_in(period).count(),
                                if period.is_some() {
                                    String::new()
                                } else {
                                    format!(" · {} événement(s)", map_place.count)
                                },
                                if map_place.point.is_none() {
                                    " · non placé"
                                } else {
                                    ""
                                }
                            )),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(theme::view_header(
                "Carte des lieux",
                format!(
                    "Lieux : {exact} exact(s) · {approximate} approximatif(s) · {ambiguous} ambigu(s) · {not_found} non trouvé(s)"
                ),
                [],
            ))
            .child(theme::hint(
                "Cliquez sur un point pour voir la commune et ses personnes. Correspondances GeoNames indicatives (C) ; les homonymes ambigus ne sont pas placés.",
            ))
            .when_some(self.geo.error().map(str::to_string), |this, error| {
                this.child(div().text_sm().text_color(rgb(theme::DANGER)).child(error))
            })
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(width))
                    .h(px(height))
                    .overflow_hidden()
                    .rounded_lg()
                    .bg(rgb(theme::SUNKEN))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| {
                                let origin = bounds.origin;
                                for boundary in boundaries.iter() {
                                    let color = if boundary.nom == "France" {
                                        rgb(theme::MUTED)
                                    } else {
                                        rgb(theme::BORDER)
                                    };
                                    for polygon in &boundary.polygons {
                                        for ring in polygon {
                                            let stroke = if boundary.nom == "France" { 1.4 } else { 0.6 };
                                            let mut builder = PathBuilder::stroke(px(stroke * zoom));
                                            let mut previous_longitude = None;
                                            for (longitude, latitude) in ring {
                                                let (x, y) = project(*longitude, *latitude);
                                                if previous_longitude.is_none_or(|previous: f64| {
                                                    crosses_antimeridian(previous, *longitude)
                                                }) {
                                                    builder.move_to(point(origin.x + px(x), origin.y + px(y)));
                                                } else {
                                                    builder.line_to(point(origin.x + px(x), origin.y + px(y)));
                                                }
                                                previous_longitude = Some(*longitude);
                                            }
                                            if let Ok(path) = builder.build() {
                                                window.paint_path(path, color);
                                            }
                                        }
                                    }
                                }
                                for migration in &routes {
                                    for (from, to) in route_segments(migration.from, migration.to) {
                                        let (from_x, from_y) = project(from.0, from.1);
                                        let (to_x, to_y) = project(to.0, to.1);
                                        let mut builder = PathBuilder::stroke(px(1.2 * zoom));
                                        builder.move_to(point(
                                            origin.x + px(from_x),
                                            origin.y + px(from_y),
                                        ));
                                        builder.line_to(point(origin.x + px(to_x), origin.y + px(to_y)));
                                        if let Ok(path) = builder.build() {
                                            window.paint_path(path, rgb(theme::ACCENT).opacity(0.45));
                                        }
                                    }
                                }
                            },
                        )
                        .size_full(),
                    )
                    .children(points),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("{} routes indicatives (C), triées par année extraite. GeoNames CC BY 4.0 · Natural Earth domaine public.", route_count)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT))
                            .child("Les 60 lieux les plus présents"),
                    )
                    .children(rows),
            )
    }

    fn load_map_data(&self) -> MapData {
        let located = raw_place_counts(&self.tree)
            .into_iter()
            .map(|(raw, count)| {
                let result = self.geo.locate(&raw);
                LocatedPlace { raw, count, result }
            })
            .collect::<Vec<_>>();
        let mut matches = [0; 4];
        for place in &located {
            matches[match place.result {
                GeoMatch::Exact { .. } => 0,
                GeoMatch::Approximate { .. } => 1,
                GeoMatch::Ambiguous { .. } => 2,
                GeoMatch::NotFound { .. } => 3,
            }] += 1;
        }
        let cache = located
            .iter()
            .map(|place| (place.raw.clone(), place.result.clone()))
            .collect::<HashMap<_, _>>();
        let places = map_places(&self.tree, &located);
        let coordinates = places
            .iter()
            .filter_map(|place| {
                place
                    .point
                    .map(|(longitude, latitude, _)| (longitude, latitude))
            })
            .collect();
        MapData {
            migrations: self.migration_routes(&cache).into(),
            places,
            matches,
            coordinates,
        }
    }

    fn migration_routes(&self, cache: &HashMap<String, GeoMatch>) -> Vec<Migration> {
        let mut migrations = Vec::new();
        for person in self.tree.people() {
            let mut events = self
                .tree
                .events(person.id)
                .iter()
                .filter_map(|event| {
                    let raw = event.place.as_deref()?;
                    let coordinates = match cache.get(raw)? {
                        GeoMatch::Exact { place, .. } | GeoMatch::Approximate { place, .. } => {
                            (place.longitude, place.latitude)
                        }
                        _ => return None,
                    };
                    Some((
                        event.date.as_deref().and_then(extract_year),
                        raw.to_string(),
                        coordinates,
                    ))
                })
                .collect::<Vec<_>>();
            events.sort_by(|left, right| {
                left.0
                    .is_none()
                    .cmp(&right.0.is_none())
                    .then(left.0.cmp(&right.0))
                    .then(left.1.cmp(&right.1))
            });
            for pair in events.windows(2) {
                if pair[0].1 != pair[1].1 {
                    migrations.push(Migration {
                        from: pair[0].2,
                        to: pair[1].2,
                        periods: pair[1].0.map_or(0, period_bit),
                    });
                    if migrations.len() >= 500 {
                        return migrations;
                    }
                }
            }
        }
        migrations
    }
}

/// One stacked bar with its legend: how far a set of facts is proven.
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

/// First letter of each hyphenated part in capitals.
fn capitalized(text: &str) -> String {
    text.split('-')
        .map(|part| {
            let mut letters = part.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Event kind as written in French; grouping keys have lost their accents.
fn event_label(kind: &str) -> String {
    match kind {
        "deces" => "Décès".to_string(),
        "bapteme" => "Baptême".to_string(),
        "residence" => "Résidence".to_string(),
        other => capitalized(other),
    }
}

fn stat_section(
    title: &'static str,
    counts: &BTreeMap<String, usize>,
    display: impl Fn(&str) -> String,
) -> Div {
    let mut counts = counts
        .iter()
        .map(|(label, count)| (label.clone(), *count))
        .collect::<Vec<_>>();
    counts.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    counts.truncate(10);
    let maximum = counts.iter().map(|(_, count)| *count).max().unwrap_or(1);
    let rows = counts
        .into_iter()
        .map(|(label, count)| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme::TEXT_SOFT))
                                .child(display(&label)),
                        )
                        .child(count.to_string()),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(rgb(theme::SUNKEN))
                        .child(
                            div()
                                .w(gpui::relative(count as f32 / maximum as f32))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme::ACCENT)),
                        ),
                )
        })
        .collect::<Vec<_>>();
    theme::card()
        .flex_1()
        .min_w(px(300.))
        .flex()
        .flex_col()
        .gap_2()
        .child(theme::section_title(title))
        .children(rows)
}

fn normalize_longitude(longitude: f64) -> f64 {
    let normalized = (longitude + 180.).rem_euclid(360.) - 180.;
    if normalized == -180. && longitude > 0. {
        180.
    } else {
        normalized
    }
}

fn crosses_antimeridian(from_longitude: f64, to_longitude: f64) -> bool {
    (normalize_longitude(to_longitude) - normalize_longitude(from_longitude)).abs() > 180.
}

fn route_segments(from: (f64, f64), to: (f64, f64)) -> Vec<((f64, f64), (f64, f64))> {
    let from = (normalize_longitude(from.0), from.1);
    let to = (normalize_longitude(to.0), to.1);
    let delta = to.0 - from.0;
    if delta.abs() <= 180. {
        return vec![(from, to)];
    }

    let adjusted_to_longitude = to.0 - delta.signum() * 360.;
    let boundary = if delta > 0. { -180. } else { 180. };
    let denominator = adjusted_to_longitude - from.0;
    if denominator.abs() <= f64::EPSILON {
        return Vec::new();
    }
    let ratio = ((boundary - from.0) / denominator).clamp(0., 1.);
    let latitude = from.1 + (to.1 - from.1) * ratio;
    let other_boundary = if boundary > 0. { -180. } else { 180. };
    vec![
        (from, (boundary, latitude)),
        ((other_boundary, latitude), to),
    ]
}

fn map_bounds(coordinates: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    if coordinates.is_empty() {
        return (-5., 10., 41., 52.);
    }
    let mut min_lon: f64 = 180.;
    let mut max_lon: f64 = -180.;
    let mut min_lat: f64 = 90.;
    let mut max_lat: f64 = -90.;
    for (longitude, latitude) in coordinates {
        let longitude = normalize_longitude(*longitude);
        min_lon = min_lon.min(longitude);
        max_lon = max_lon.max(longitude);
        min_lat = min_lat.min(*latitude);
        max_lat = max_lat.max(*latitude);
    }
    let lon_padding = ((max_lon - min_lon) * 0.15).max(1.);
    let lat_padding = ((max_lat - min_lat) * 0.15).max(1.);
    (
        (min_lon - lon_padding).max(-180.),
        (max_lon + lon_padding).min(180.),
        (min_lat - lat_padding).max(-90.),
        (max_lat + lat_padding).min(90.),
    )
}

#[derive(Clone, Copy)]
struct MapProjection {
    min_x: f64,
    max_y: f64,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
}

impl MapProjection {
    fn new(coordinates: &[(f64, f64)], width: f32, height: f32) -> Self {
        let (min_lon, max_lon, min_lat, max_lat) = map_bounds(coordinates);
        let (min_x, min_y) = mercator(min_lon, min_lat);
        let (max_x, max_y) = mercator(max_lon, max_lat);
        let span_x = (max_x - min_x).max(f64::EPSILON);
        let span_y = (max_y - min_y).max(f64::EPSILON);
        let scale = (f64::from(width) / span_x).min(f64::from(height) / span_y);
        Self {
            min_x,
            max_y,
            scale,
            offset_x: (f64::from(width) - span_x * scale) / 2.,
            offset_y: (f64::from(height) - span_y * scale) / 2.,
        }
    }

    fn project(self, longitude: f64, latitude: f64) -> (f32, f32) {
        let (x, y) = mercator(longitude, latitude);
        (
            (self.offset_x + (x - self.min_x) * self.scale) as f32,
            (self.offset_y + (self.max_y - y) * self.scale) as f32,
        )
    }
}

fn mercator(longitude: f64, latitude: f64) -> (f64, f64) {
    const MAX_LATITUDE: f64 = 85.05112878;
    let latitude = latitude.clamp(-MAX_LATITUDE, MAX_LATITUDE).to_radians();
    (
        normalize_longitude(longitude).to_radians(),
        (std::f64::consts::FRAC_PI_4 + latitude / 2.).tan().ln(),
    )
}

/// Extract a year ONLY when the date string is not qualified as approximate/bounded.
fn exact_year(date: &str) -> Option<i32> {
    let trimmed = date.trim();
    if trimmed.is_empty() {
        return None;
    }
    let first = trimmed
        .split(|c: char| c.is_whitespace() || c == '.')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    if matches!(
        first.as_str(),
        "abt"
            | "est"
            | "cal"
            | "bet"
            | "from"
            | "to"
            | "bef"
            | "aft"
            | "vers"
            | "v"
            | "env"
            | "environ"
            | "ca"
            | "circa"
            | "entre"
            | "avant"
            | "av"
            | "après"
            | "apres"
            | "ap"
    ) {
        return None;
    }
    extract_year(trimmed)
}

/// Compute death-age summary strictly from exact birth/death dates (S10.3).
/// Hides the median when fewer than 5 people qualify.
fn honest_death_ages(tree: &crate::model::Tree) -> (usize, Option<i32>, String) {
    let mut ages = Vec::new();
    for person in tree.people() {
        let (birth, death) = tree.life_dates(person.id);
        let (Some(b), Some(d)) = (
            birth
                .as_deref()
                .and_then(|s| s.split(" | ").next())
                .and_then(exact_year),
            death
                .as_deref()
                .and_then(|s| s.split(" | ").next())
                .and_then(exact_year),
        ) else {
            continue;
        };
        let age = d - b;
        if (0..=120).contains(&age) {
            ages.push(age);
        }
    }
    ages.sort_unstable();
    let count = ages.len();
    if count < 5 {
        return (
            count,
            None,
            format!(
                "{count} personne(s) avec naissance et décès exacts — médiane masquée (effectif < 5)."
            ),
        );
    }
    let median = if count % 2 == 1 {
        ages[count / 2]
    } else {
        (ages[count / 2 - 1] + ages[count / 2]) / 2
    };
    let min = ages[0];
    let max = ages[count - 1];
    (
        count,
        Some(median),
        format!("Médiane : {median} ans (de {min} à {max} ans, sur n = {count} personnes)."),
    )
}

/// Group normalized occupation labels into broad readable trade families (S10.2).
fn group_trade_families(professions: &BTreeMap<String, usize>) -> Vec<(&'static str, usize)> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (label, count) in professions {
        let lower = label.to_lowercase();
        let family = if [
            "laboureur",
            "cultivateur",
            "agriculteur",
            "vigneron",
            "berger",
            "fermier",
            "journalier",
            "manoeuvre",
            "jardinier",
            "bucheron",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            "Agriculture"
        } else if [
            "menuisier",
            "charpentier",
            "macon",
            "forgeron",
            "cordonnier",
            "tailleur",
            "tisserand",
            "boulanger",
            "boucher",
            "charron",
            "tonnelier",
            "serrurier",
            "meunier",
            "couturier",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            "Artisanat"
        } else if [
            "commercant",
            "marchand",
            "negociant",
            "epicier",
            "aubergiste",
            "cabaretier",
            "hotelier",
            "banquier",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            "Commerce"
        } else if [
            "mineur",
            "ouvrier",
            "metallurg",
            "usine",
            "mecanicien",
            "verrier",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            "Industrie & mines"
        } else if [
            "fonctionnaire",
            "instituteur",
            "professeur",
            "notaire",
            "avocat",
            "maire",
            "employe",
            "secrétaire",
            "secretaire",
            "militaire",
            "gendarme",
            "domestique",
            "servante",
            "medecin",
            "infirmier",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            "Administration, santé & service"
        } else if [
            "voiturier",
            "cocher",
            "marin",
            "batelier",
            "cheminot",
            "chauffeur",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            "Transport"
        } else {
            "Autre"
        };
        *counts.entry(family).or_default() += *count;
    }
    let mut out: Vec<(&'static str, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mercator_projection_uses_the_same_scale_on_both_axes() {
        let projection = MapProjection::new(&[(-1., -1.), (1., 1.)], 1000., 650.);
        let origin = projection.project(0., 0.);
        let east = projection.project(1., 0.);
        let north = projection.project(0., 1.);
        let dx = east.0 - origin.0;
        let dy = origin.1 - north.1;
        assert!((dx - dy).abs() < 0.01, "dx={dx}, dy={dy}");
    }

    #[test]
    fn projection_is_finite_and_centers_the_default_france_bounds() {
        let projection = MapProjection::new(&[], 1000., 650.);
        for (longitude, latitude) in [(-5., 41.), (10., 52.), (2., 48.)] {
            let (x, y) = projection.project(longitude, latitude);
            assert!(x.is_finite() && y.is_finite());
            assert!((0. ..=1000.).contains(&x), "x={x}");
            assert!((0. ..=650.).contains(&y), "y={y}");
        }
    }

    #[test]
    fn longitudes_are_normalized_without_losing_the_antimeridian_sides() {
        assert_eq!(normalize_longitude(190.), -170.);
        assert_eq!(normalize_longitude(-190.), 170.);
        assert_eq!(normalize_longitude(180.), 180.);
        assert_eq!(normalize_longitude(-180.), -180.);
        assert!(crosses_antimeridian(170., -170.));
        assert!(!crosses_antimeridian(10., 20.));
    }

    #[test]
    fn antimeridian_routes_split_at_the_boundary_with_interpolated_latitude() {
        let segments = route_segments((170., 10.), (-170., 20.));
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].0, (170., 10.));
        assert_eq!(segments[0].1, (180., 15.));
        assert_eq!(segments[1].0, (-180., 15.));
        assert_eq!(segments[1].1, (-170., 20.));

        let reverse = route_segments((-170., 20.), (170., 10.));
        assert_eq!(reverse.len(), 2);
        assert_eq!(reverse[0].1, (-180., 15.));
        assert_eq!(reverse[1].0, (180., 15.));
        assert_eq!(route_segments((10., 20.), (20., 30.)).len(), 1);
    }

    #[test]
    fn exact_year_rejects_approximate_dates() {
        assert_eq!(exact_year("1840-05-12"), Some(1840));
        assert_eq!(exact_year("1840"), Some(1840));
        assert_eq!(exact_year("ABT 1840"), None);
        assert_eq!(exact_year("vers 1840"), None);
        assert_eq!(exact_year("BEF 1840"), None);
        assert_eq!(exact_year("BET 1840 AND 1845"), None);
    }

    #[test]
    fn trade_families_group_known_occupations() {
        let mut raw = BTreeMap::new();
        raw.insert("laboureur".to_string(), 4);
        raw.insert("menuisier".to_string(), 2);
        raw.insert("boulanger".to_string(), 1);
        raw.insert("inconnu total".to_string(), 1);
        let grouped = group_trade_families(&raw);
        assert!(grouped.contains(&("Agriculture", 4)));
        assert!(grouped.contains(&("Artisanat", 3)));
        assert!(grouped.contains(&("Autre", 1)));
    }
}
