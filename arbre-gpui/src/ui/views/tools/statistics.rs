use std::collections::BTreeMap;

use gpui::{Context, Div, div, prelude::*, px, rgb};

use crate::ui::GenealogyApp;
use crate::ui::theme;
use crate::view_model::statistics;

use super::capitalized;

impl GenealogyApp {
    pub(in crate::ui) fn statistics_view(&self, _cx: &mut Context<Self>) -> Div {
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
}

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
