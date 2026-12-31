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
        let depth = crate::view_model::depth_stats(&self.tree, self.current_id);
        let ages = &statistics.death_ages;
        let ext = &statistics.extended;
        let fmt_tenths = |v: i32| {
            let sign = if v < 0 { "−" } else { "" };
            let abs = v.abs();
            format!("{sign}{},{}", abs / 10, abs % 10)
        };
        let fmt_summary =
            |s: &crate::view_model::SummaryStats, unit: &str| match (s.mean_tenths, s.median) {
                (Some(mean), Some(median)) => format!(
                    "Moy. {} {unit} · Méd. {median} {unit} (de {} à {}, n = {})",
                    fmt_tenths(mean),
                    s.min,
                    s.max,
                    s.count
                ),
                _ => format!("Effectif insuffisant (n = {}, masqué si < 5).", s.count),
            };
        let stat_row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_sm()
                .child(div().text_color(rgb(theme::TEXT)).child(label))
                .child(div().text_xs().text_color(rgb(theme::MUTED)).child(value))
        };
        let ages_summary = match (ages.mean_tenths, ages.median) {
            (Some(mean), Some(median)) => format!(
                "Moyenne : {} ans · Médiane : {median} ans (de {} à {} ans, sur n = {} personnes).",
                fmt_tenths(mean),
                ages.min,
                ages.max,
                ages.count
            ),
            _ => format!(
                "{} personne(s) avec naissance et décès exacts — moyenne et médiane masquées (effectif < 5).",
                ages.count
            ),
        };
        let months = [
            "Janv.", "Févr.", "Mars", "Avr.", "Mai", "Juin", "Juil.", "Août", "Sept.", "Oct.",
            "Nov.", "Déc.",
        ];
        let month_card = |title: &'static str, counts: &[usize; 12]| {
            let max_v = counts.iter().copied().max().unwrap_or(0).max(1);
            let total: usize = counts.iter().sum();
            let rows = months.iter().enumerate().map(|(i, label)| {
                let c = counts[i];
                let width = ((c as f32 / max_v as f32) * 140.).round();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child(div().w(px(42.)).text_color(rgb(theme::MUTED)).child(*label))
                    .child(
                        div()
                            .w(px(140.))
                            .h(px(8.))
                            .rounded(px(4.))
                            .bg(rgb(theme::SURFACE_HOVER))
                            .child(
                                div()
                                    .w(px(width))
                                    .h(px(8.))
                                    .rounded(px(4.))
                                    .bg(rgb(theme::ACCENT)),
                            ),
                    )
                    .child(div().text_color(rgb(theme::TEXT)).child(c.to_string()))
            });
            theme::card()
                .flex_1()
                .min_w(px(230.))
                .flex()
                .flex_col()
                .gap_1()
                .child(theme::section_title(format!("{title} (n = {total})")))
                .children(rows)
        };
        let ranking_card = |title: &'static str, items: &[(String, i32)], unit: &'static str| {
            let rows = items.iter().map(|(label, val)| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .text_sm()
                    .child(div().text_color(rgb(theme::TEXT)).child(label.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(format!("{val} {unit}")),
                    )
            });
            theme::card()
                .flex_1()
                .min_w(px(280.))
                .flex()
                .flex_col()
                .gap_2()
                .child(theme::section_title(title))
                .children(rows)
        };
        let trade_families = &statistics.trade_families;
        let trade_total: usize = trade_families.iter().map(|(_, c)| *c).sum();
        let bracket_total: usize = ext.death_age_brackets.iter().map(|(_, c)| *c).sum();
        let century_total: usize = ext.births_by_century.iter().map(|(_, c)| *c).sum();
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
                        format!("{} / {}", ext.sex_male, ext.sex_female),
                        "Hommes / Femmes",
                    ))
                    .child(theme::stat_tile(
                        match ages.mean_tenths {
                            Some(mean) => format!("{} ans", fmt_tenths(mean)),
                            None => "—".to_string(),
                        },
                        format!("Âge moyen décès (n={})", ages.count),
                    ))
                    .child(theme::stat_tile(
                        match ages.median {
                            Some(age) => format!("{age} ans"),
                            None => "—".to_string(),
                        },
                        format!("Médiane âge décès (n={})", ages.count),
                    ))
                    .child(theme::stat_tile(
                        match ext.children_per_mother.mean_tenths {
                            Some(mean) => fmt_tenths(mean),
                            None => "—".to_string(),
                        },
                        format!(
                            "Enfants / femme (n={})",
                            ext.children_per_mother.count
                        ),
                    ))
                    .child(theme::stat_tile(
                        match ext.marriage_age_female.mean_tenths {
                            Some(mean) => format!("{} ans", fmt_tenths(mean)),
                            None => "—".to_string(),
                        },
                        format!(
                            "Âge mariage F (n={})",
                            ext.marriage_age_female.count
                        ),
                    ))
                    .child(theme::stat_tile(
                        format!("G{}", depth.highest_full_gen),
                        "Gén. complète max",
                    ))
                    .child(theme::stat_tile(
                        format!("G{}", depth.max_gen),
                        format!("Profondeur ({} anc.)", depth.direct_ancestors),
                    )),
            )
            .child(
                theme::card()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(theme::section_title(format!(
                        "Profondeur & complétude (depuis {})",
                        depth.root_name
                    )))
                    .child(stat_row(
                        "Ancêtre le plus ancien (toutes preuves)",
                        match &depth.oldest_any {
                            Some((name, y, g)) => format!("{name} — {y} (G{g})"),
                            None => "—".to_string(),
                        },
                    ))
                    .child(stat_row(
                        "Ancêtre le plus ancien (preuve A lue)",
                        match &depth.oldest_record_a {
                            Some((name, y, g)) => format!("{name} — {y} (G{g})"),
                            None => "—".to_string(),
                        },
                    ))
                    .children(depth.generations.iter().map(|(g, theo, filled, uniq)| {
                        let pct = (*filled as f32 * 100. / (*theo).max(1) as f32).round() as usize;
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .text_xs()
                            .child(div().text_color(rgb(theme::TEXT)).child(format!("G{g}")))
                            .child(div().text_color(rgb(theme::MUTED)).child(format!(
                                "{filled}/{theo} ({pct} %) · {uniq} unique(s)"
                            )))
                    })),
            )
            .child(
                theme::card()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(theme::section_title("Démographie (dates exactes uniquement)"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SOFT))
                            .child(ages_summary),
                    )
                    .child(stat_row(
                        "Âge au décès — Hommes",
                        fmt_summary(&ext.death_age_male, "ans"),
                    ))
                    .child(stat_row(
                        "Âge au décès — Femmes",
                        fmt_summary(&ext.death_age_female, "ans"),
                    ))
                    .child(stat_row(
                        "Enfants par femme",
                        fmt_summary(&ext.children_per_mother, "enf."),
                    ))
                    .child(stat_row(
                        "Enfants par homme",
                        fmt_summary(&ext.children_per_father, "enf."),
                    ))
                    .child(stat_row(
                        "Âge au 1er mariage (tous)",
                        fmt_summary(&ext.marriage_age_all, "ans"),
                    ))
                    .child(stat_row(
                        "Âge au 1er mariage — Hommes",
                        fmt_summary(&ext.marriage_age_male, "ans"),
                    ))
                    .child(stat_row(
                        "Âge au 1er mariage — Femmes",
                        fmt_summary(&ext.marriage_age_female, "ans"),
                    ))
                    .child(stat_row(
                        "Écart d’âge mari − femme",
                        fmt_summary(&ext.spouse_age_gap, "ans"),
                    ))
                    .child(stat_row(
                        "Âge à la naissance du 1er enfant (mère)",
                        fmt_summary(&ext.first_child_age_mother, "ans"),
                    ))
                    .child(stat_row(
                        "Âge à la naissance du 1er enfant (père)",
                        fmt_summary(&ext.first_child_age_father, "ans"),
                    ))
                    .child(theme::hint(
                        "La moyenne et la médiane d’âge au décès d’un arbre ne sont pas l’espérance de vie historique : les ancêtres directs ont vécu assez longtemps pour avoir des enfants et les morts infantiles manquent souvent. Masquées si n < 5.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        theme::card()
                            .flex_1()
                            .min_w(px(240.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(theme::section_title("Tranches d’âge au décès"))
                            .children(ext.death_age_brackets.iter().map(|(label, c)| {
                                let pct = if bracket_total > 0 {
                                    (*c as f32 * 100. / bracket_total as f32).round() as usize
                                } else {
                                    0
                                };
                                stat_row(label, format!("{pct} % ({c}/{bracket_total})"))
                            })),
                    )
                    .child(
                        theme::card()
                            .flex_1()
                            .min_w(px(240.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(theme::section_title("Naissances par siècle"))
                            .children(ext.births_by_century.iter().map(|(label, c)| {
                                let pct = if century_total > 0 {
                                    (*c as f32 * 100. / century_total as f32).round() as usize
                                } else {
                                    0
                                };
                                stat_row(label, format!("{pct} % ({c}/{century_total})"))
                            })),
                    ),
            )
            .when(
                !ext.oldest_people.is_empty()
                    || !ext.largest_families.is_empty()
                    || !ext.longest_marriages.is_empty(),
                |this| {
                    let largest: Vec<(String, i32)> = ext
                        .largest_families
                        .iter()
                        .map(|(n, c)| (n.clone(), *c as i32))
                        .collect();
                    this.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .when(!ext.oldest_people.is_empty(), |d| {
                                d.child(ranking_card("Doyen(ne)s (dates exactes)", &ext.oldest_people, "ans"))
                            })
                            .when(!largest.is_empty(), |d| {
                                d.child(ranking_card("Familles les plus nombreuses", &largest, "enf."))
                            })
                            .when(!ext.longest_marriages.is_empty(), |d| {
                                d.child(ranking_card("Mariages les plus longs", &ext.longest_marriages, "ans"))
                            }),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(month_card("Naissances par mois", &ext.births_by_month))
                    .child(month_card("Mariages par mois", &ext.marriages_by_month))
                    .child(month_card("Décès par mois", &ext.deaths_by_month)),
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
                    .child(stat_section("Prénoms les plus courants (hommes)", &ext.first_names_male, capitalized))
                    .child(stat_section("Prénoms les plus courants (femmes)", &ext.first_names_female, capitalized))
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
            .when_some(self.geo_downloading.clone(), |this, codes| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::ACCENT))
                        .child(format!("Téléchargement GeoNames en cours : {codes}…")),
                )
            })
            .when_some(self.geo_download_note.clone(), |this, note| {
                this.child(div().text_sm().text_color(rgb(theme::MUTED)).child(note))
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
}
