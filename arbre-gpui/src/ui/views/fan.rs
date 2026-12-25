//! Ancestor fan chart, « paper » style: light cells, a coloured branch arc
//! whose opacity carries the proof level of the parent-child link, a dark root
//! disc and life dates in the labels.

use std::collections::HashSet;

use gpui::{
    Context, Div, ElementId, SharedString, Stateful, Window, canvas, div, point, prelude::*, px,
    rgb,
};

use super::{
    FAN_ARC, FAN_CELL, FAN_ROOT_DISC, FIRST_RADIUS, RING_STEP, ROOT_RADIUS, Sector,
    ancestor_bounds, ancestor_sectors, paint_dashed_slices, paint_disc, paint_ring_slice,
    route_key,
};
use crate::{
    atlas::probably_living,
    model::{PersonId, Tree},
    ui::{GenealogyApp, theme},
    view_model::{ProofLevel, ancestor_coverage, ancestor_fan, grandparent_branch},
};

const BACKGROUND: u32 = theme::SUNKEN;
const BRANCHES: [u32; 4] = [0xe8776b, 0x4fbfa8, 0x6f9cf0, 0xc084e0];
const INK: u32 = theme::BAR;
const PAPER: u32 = theme::TEXT;

/// Shown in a shared SVG instead of someone who may be alive.
const MASKED_LABEL: &str = "Masqué";

const RING_WIDTH: f32 = 78.;
const LABEL: (f32, f32) = (92., 64.);

/// Share of the branch hue kept in the arc: full for a record that was read.
pub(super) fn strength(level: ProofLevel) -> f32 {
    match level {
        ProofLevel::A => 1.,
        ProofLevel::B => 0.55,
        ProofLevel::C | ProofLevel::Unrecognized => 0.38,
        ProofLevel::None => 0.2,
    }
}

pub(super) fn blend(from: u32, to: u32, share: f32) -> u32 {
    let share = share.clamp(0., 1.);
    [16, 8, 0].into_iter().fold(0, |colour, shift| {
        let start = ((from >> shift) & 0xff) as f32;
        let end = ((to >> shift) & 0xff) as f32;
        colour | (((start + (end - start) * share).round() as u32) << shift)
    })
}

/// Dark text on light fills, light text on dark ones.
fn text_on(fill: u32) -> u32 {
    let channel = |shift: u32| ((fill >> shift) & 0xff) as f32 / 255.;
    let luminance = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    if luminance > 0.42 { INK } else { PAPER }
}

/// What a sector looks like: light cell, coloured branch arc (its opacity
/// carries the proof level) and badge text.
struct Slice {
    cell: u32,
    arc: u32,
    badge: String,
}

/// Year of the first recorded date, « ? » when there is none. An approximate
/// date never looks like a certain one: « v. 1749 », « av. 1766 », « ap. 1807 ».
fn year_of(date: Option<&str>) -> String {
    let date = date.unwrap_or_default();
    let date = date.split(" | ").next().unwrap_or_default().trim();
    let digits: Vec<char> = date.chars().collect();
    let Some(year) = digits
        .windows(4)
        .find(|window| window.iter().all(char::is_ascii_digit))
    else {
        return "?".to_string();
    };
    let year: String = year.iter().collect();
    let word = date
        .split(|c: char| c.is_whitespace() || c == '.')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let prefix = match word.as_str() {
        "abt" | "est" | "cal" | "bet" | "from" | "to" | "vers" | "v" | "env" | "environ" | "ca"
        | "circa" | "entre" => "v. ",
        "bef" | "avant" | "av" => "av. ",
        "aft" | "après" | "apres" | "ap" => "ap. ",
        _ => "",
    };
    format!("{prefix}{year}")
}

/// « 1831 – 1913 », with « ? » for an unknown date.
fn life_years(birth: Option<&str>, death: Option<&str>) -> String {
    format!("{} – {}", year_of(birth), year_of(death))
}

/// Full raw dates (S5.4), falling back to `?` when missing.
fn full_life_dates(birth: Option<&str>, death: Option<&str>) -> String {
    fn pick(raw: Option<&str>) -> &str {
        raw.and_then(|s| s.split(" | ").next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("?")
    }
    format!("{} – {}", pick(birth), pick(death))
}

fn hex_color(color: u32) -> String {
    format!("#{color:06x}")
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Build an SVG annulus sector path between `inner` and `outer` radii.
fn svg_arc_path(cx: f32, cy: f32, inner: f32, outer: f32, start: f32, end: f32) -> String {
    let span = end - start;
    if span >= std::f32::consts::TAU - 0.001 {
        let mid = start + std::f32::consts::PI;
        return format!(
            "{} {}",
            svg_arc_path(cx, cy, inner, outer, start, mid),
            svg_arc_path(cx, cy, inner, outer, mid, end)
        );
    }
    let large = if span > std::f32::consts::PI { 1 } else { 0 };
    let (s_cos, s_sin) = (start.cos(), start.sin());
    let (e_cos, e_sin) = (end.cos(), end.sin());
    format!(
        "M {:.2} {:.2} A {:.2} {:.2} 0 {large} 1 {:.2} {:.2} L {:.2} {:.2} A {:.2} {:.2} 0 {large} 0 {:.2} {:.2} Z",
        cx + outer * s_cos,
        cy + outer * s_sin,
        outer,
        outer,
        cx + outer * e_cos,
        cy + outer * e_sin,
        cx + inner * e_cos,
        cy + inner * e_sin,
        inner,
        inner,
        cx + inner * s_cos,
        cy + inner * s_sin,
    )
}

/// Where the name of a sector is written, and how much it is reduced.
#[derive(Clone, Copy)]
struct LabelPlace {
    scale: f32,
    left: f32,
    top: f32,
}

/// Place of each label, `None` when there is no room. All the names of a ring
/// have the same size: the largest one that writes the most names.
fn label_places(sectors: &[Sector], center: f32, zoom: f32) -> Vec<Option<LabelPlace>> {
    type Rect = (f32, f32, f32, f32);
    let mut places = vec![None; sectors.len()];
    let half = (LABEL.0 * zoom / 2., LABEL.1 * zoom / 2.);
    // The root comes first so that no neighbour covers it.
    let mut placed: Vec<Rect> = vec![(
        center - half.0,
        center - half.1,
        center + half.0,
        center + half.1,
    )];
    let last = sectors.iter().map(|s| s.generation).max().unwrap_or(0);
    for generation in 1..=last {
        let ring = sectors
            .iter()
            .enumerate()
            .filter(|(_, sector)| sector.generation == generation)
            .collect::<Vec<_>>();
        let scales: &[f32] = match generation {
            1..=2 => &[1., 0.88, 0.76],
            3..=5 => &[0.88, 0.76],
            _ => &[0.76],
        };
        let radius = (FIRST_RADIUS + (generation - 1) as f32 * RING_STEP + RING_WIDTH / 2.) * zoom;
        let mut best: Vec<(usize, LabelPlace, Rect)> = Vec::new();
        for &scale in scales {
            let (width, height) = (LABEL.0 * zoom * scale, LABEL.1 * zoom * scale);
            let mut trial: Vec<(usize, LabelPlace, Rect)> = Vec::new();
            for &(index, sector) in &ring {
                let angle = (sector.start + sector.end) / 2.;
                // A label must not spill far over its neighbours' colours.
                let needed = angle.sin().abs() * width + angle.cos().abs() * height;
                if (sector.end - sector.start) * radius < needed * 0.65 {
                    continue;
                }
                let left = center + angle.cos() * radius - width / 2.;
                let top = center + angle.sin() * radius - height / 2.;
                let rect = (left, top, left + width, top + height);
                let free = placed
                    .iter()
                    .chain(trial.iter().map(|(_, _, other)| other))
                    .all(|(l, t, r, b)| {
                        rect.0 >= *r || rect.2 <= *l || rect.1 >= *b || rect.3 <= *t
                    });
                if free {
                    trial.push((index, LabelPlace { scale, left, top }, rect));
                }
            }
            if trial.len() > best.len() {
                best = trial;
            }
            if best.len() == ring.len() {
                break;
            }
        }
        for (index, place, rect) in best {
            places[index] = Some(place);
            placed.push(rect);
        }
    }
    places
}

/// The fan as a standalone SVG file. People in `hidden` keep their cell, without
/// name nor dates.
fn fan_svg(
    tree: &Tree,
    root: PersonId,
    sectors: &[Sector],
    slices: &[Slice],
    hidden: &HashSet<PersonId>,
    full_dates: bool,
) -> String {
    let max_gen = sectors
        .iter()
        .map(|sector| sector.generation)
        .max()
        .unwrap_or(0);
    let radius = if max_gen == 0 {
        ROOT_RADIUS
    } else {
        FIRST_RADIUS + (max_gen - 1) as f32 * RING_STEP + RING_WIDTH
    };
    let margin = 40.0_f32;
    let size = 2. * (radius + margin);
    let center = size / 2.;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size:.0}\" height=\"{size:.0}\" viewBox=\"0 0 {size:.0} {size:.0}\" font-family=\"Georgia, serif\">\n\
             <rect width=\"100%\" height=\"100%\" fill=\"{}\"/>\n",
        hex_color(BACKGROUND)
    );
    for (sector, slice) in sectors.iter().zip(slices) {
        let inner = FIRST_RADIUS + (sector.generation - 1) as f32 * RING_STEP;
        let outer = inner + RING_WIDTH;
        let cell_d = svg_arc_path(center, center, inner, outer, sector.start, sector.end);
        let arc_d = svg_arc_path(
            center,
            center,
            outer - FAN_ARC,
            outer,
            sector.start,
            sector.end,
        );
        svg.push_str(&format!(
            "<path d=\"{cell_d}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>\n",
            hex_color(slice.cell),
            hex_color(BACKGROUND)
        ));
        svg.push_str(&format!(
            "<path d=\"{arc_d}\" fill=\"{}\"/>\n",
            hex_color(slice.arc)
        ));
        let mid_r = (inner + outer - FAN_ARC) / 2.;
        let angle = (sector.start + sector.end) / 2.;
        if (sector.end - sector.start) * mid_r >= 48.
            && let Some(person) = tree.person(sector.person_id)
        {
            let masked = hidden.contains(&person.id);
            let (birth, death) = tree.life_dates(person.id);
            let (name, dates) = if masked {
                (MASKED_LABEL, String::new())
            } else if full_dates {
                (
                    person.full_name.as_str(),
                    full_life_dates(birth.as_deref(), death.as_deref()),
                )
            } else {
                (
                    person.full_name.as_str(),
                    life_years(birth.as_deref(), death.as_deref()),
                )
            };
            let tx = center + angle.cos() * mid_r;
            let ty = center + angle.sin() * mid_r;
            let color = hex_color(text_on(slice.cell));
            svg.push_str(&format!(
                    "<text x=\"{tx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"10\" fill=\"{color}\">{}</text>\n\
                     <text x=\"{tx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"8\" fill=\"{color}\">{}</text>\n",
                    ty - 2.,
                    xml_escape(name),
                    ty + 10.,
                    xml_escape(&dates)
                ));
        }
    }
    svg.push_str(&format!(
        "<circle cx=\"{center:.1}\" cy=\"{center:.1}\" r=\"{ROOT_RADIUS:.1}\" fill=\"{}\"/>\n",
        hex_color(FAN_ROOT_DISC)
    ));
    if let Some(root_person) = tree.person(root) {
        let name = if hidden.contains(&root) {
            MASKED_LABEL
        } else {
            root_person.full_name.as_str()
        };
        svg.push_str(&format!(
                "<text x=\"{center:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"12\" fill=\"{}\">{}</text>\n",
                center + 4.,
                hex_color(PAPER),
                xml_escape(name)
            ));
    }
    svg.push_str("</svg>\n");
    svg
}

impl GenealogyApp {
    fn slice(&self, sector: &Sector) -> Slice {
        let level = self.link_level(sector.link);
        let hue = BRANCHES[grandparent_branch(&sector.route).unwrap_or(0)];
        let share = if self.fan_shows_proofs {
            strength(level)
        } else {
            1.
        };
        Slice {
            cell: FAN_CELL,
            arc: blend(FAN_CELL, hue, share),
            badge: format!("lien {}", level.short_label()),
        }
    }

    /// Clickable name written directly on the sector, so that its colour stays visible.
    /// `scale` shrinks the label on the outer rings so that more generations
    /// keep a readable label.
    #[allow(clippy::too_many_arguments)]
    fn fan_label(
        &self,
        person_id: PersonId,
        badge: String,
        fill: u32,
        scale: f32,
        context: &str,
        left: f32,
        top: f32,
        zoom: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let person = self.tree.person(person_id)?;
        let given = person
            .given_names
            .as_deref()
            .and_then(|names| names.split_whitespace().next());
        let (first_line, second_line) = match (given, person.surname.as_deref()) {
            (Some(given), Some(surname)) => (given.to_string(), surname.to_string()),
            _ => (person.full_name.clone(), String::new()),
        };
        let (birth, death) = self.tree.life_dates(person_id);
        let dates = if self.fan_full_dates {
            full_life_dates(birth.as_deref(), death.as_deref())
        } else {
            life_years(birth.as_deref(), death.as_deref())
        };
        let line = |text: String| {
            div()
                .w_full()
                .truncate()
                .text_center()
                .child(SharedString::from(text))
        };
        Some(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "{context}-{person_id}"
                ))))
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(LABEL.0 * zoom * scale))
                .h(px(LABEL.1 * zoom * scale))
                .flex()
                .flex_col()
                .justify_center()
                .text_size(px(11. * zoom * scale))
                .text_color(rgb(text_on(fill)))
                .cursor_pointer()
                .hover(|style| style.underline())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_person(person_id, window, cx);
                }))
                .child(line(first_line))
                .child(line(second_line))
                .child(line(dates).text_size(px(9. * zoom * scale)))
                .child(line(badge).text_size(px(9. * zoom * scale))),
        )
    }

    /// Names written on the sectors that have room for them, then the root.
    /// Outer rings get smaller labels (scale) and the spill tolerance is
    /// relaxed, so that more generations keep a readable label. The app is
    /// local: private persons are shown like the others (masking applies to
    /// exports, not to this screen).
    pub(super) fn ring_labels(
        &self,
        root: PersonId,
        sectors: &[Sector],
        slices: Vec<(u32, String)>,
        center: f32,
        zoom: f32,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let (root_width, root_height) = (LABEL.0 * zoom, LABEL.1 * zoom);
        let mut labels = Vec::new();
        for ((sector, (fill, badge)), place) in sectors
            .iter()
            .zip(slices)
            .zip(label_places(sectors, center, zoom))
        {
            let Some(LabelPlace { scale, left, top }) = place else {
                continue;
            };
            labels.extend(self.fan_label(
                sector.person_id,
                badge,
                fill,
                scale,
                &format!("fan-{}", route_key(&sector.route)),
                left,
                top,
                zoom,
                cx,
            ));
        }
        labels.extend(self.fan_label(
            root,
            "racine".to_string(),
            FAN_ROOT_DISC,
            1.,
            "fan-root",
            center - root_width / 2.,
            center - root_height / 2.,
            zoom,
            cx,
        ));
        labels
    }

    /// SVG of the fan and number of people hidden in it.
    fn render_ancestor_fan_svg(&self, root: PersonId) -> (String, usize) {
        let fan = ancestor_fan(&self.tree, root, self.generation_limit, 1023);
        let sectors = ancestor_sectors(&fan.nodes);
        let slices = sectors
            .iter()
            .map(|sector| self.slice(sector))
            .collect::<Vec<_>>();
        let mut hidden = if self.fan_svg_shows_living {
            HashSet::new()
        } else {
            probably_living(&self.tree)
        };
        let shown = fan
            .nodes
            .iter()
            .map(|node| node.person_id)
            .collect::<HashSet<_>>();
        hidden.retain(|id| shown.contains(id));
        let svg = fan_svg(
            &self.tree,
            root,
            &sectors,
            &slices,
            &hidden,
            self.fan_full_dates,
        );
        (svg, hidden.len())
    }

    fn prompt_export_fan_svg(
        &mut self,
        root: PersonId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (svg, hidden) = self.render_ancestor_fan_svg(root);
        let private = self.fan_svg_shows_living;
        let directory = self
            .database_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(std::path::Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(
            &directory,
            Some(if private {
                "eventail_ancetres_PRIVE.svg"
            } else {
                "eventail_ancetres.svg"
            }),
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(raw_path))) = receiver.await else {
                return;
            };
            let path = if raw_path.extension().is_none() {
                raw_path.with_extension("svg")
            } else {
                raw_path
            };
            let res = std::fs::write(&path, svg);
            let _ = this.update_in(cx, |app, _, cx| {
                match res {
                    Ok(()) => {
                        let privacy = if private {
                            "vivants visibles, à ne pas partager".to_string()
                        } else {
                            format!(
                                "{} sans nom ni date car probablement en vie",
                                theme::count(hidden, "personne")
                            )
                        };
                        app.set_status_info(format!(
                            "Éventail SVG exporté : {} ({privacy}).",
                            path.display()
                        ))
                    }
                    Err(error) => app.set_status_error(format!("Échec export SVG : {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn fan_mode_button(
        &self,
        proofs: bool,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        theme::button(label, label, self.fan_shows_proofs == proofs).on_click(cx.listener(
            move |this, _, _, cx| {
                this.fan_shows_proofs = proofs;
                cx.notify();
            },
        ))
    }

    fn fan_legend(&self) -> Div {
        let chip = |colour: u32, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().w(px(14.)).h(px(14.)).rounded_sm().bg(rgb(colour)))
                .child(text)
        };
        let shade = |level| blend(FAN_CELL, BRANCHES[0], strength(level));
        let legend = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .text_xs()
            .text_color(rgb(theme::TEXT_SOFT));
        if !self.fan_shows_proofs {
            return legend
                .child("Arc coloré = branche de grands-parents ; père à gauche, mère à droite.")
                .child("= : ancêtre présent à plusieurs places");
        }
        legend
            .child("Arc = branche ; opacité = preuve du lien vers l’enfant :")
            .child(chip(shade(ProofLevel::A), "A · acte lu"))
            .child(chip(shade(ProofLevel::B), "B · notice"))
            .child(chip(shade(ProofLevel::C), "C · déduction"))
            .child(chip(shade(ProofLevel::None), "— · sans preuve"))
            .child("Père à gauche, mère à droite")
            .child("= : ancêtre présent à plusieurs places")
    }

    pub(super) fn ancestor_fan_view(&self, root: PersonId, cx: &mut Context<Self>) -> Div {
        let fan = ancestor_fan(&self.tree, root, self.generation_limit, 1023);
        let nodes = &fan.nodes;
        // Each person once, however many places they have.
        let people = nodes
            .iter()
            .filter(|node| !fan.repeated.contains(&node.route))
            .cloned()
            .collect::<Vec<_>>();
        // Every place of a common ancestor is marked, the first one included.
        let common = nodes
            .iter()
            .filter(|node| fan.repeated.contains(&node.route))
            .map(|node| node.person_id)
            .collect::<HashSet<_>>();
        let missing: &[Vec<usize>] = if self.fan_shows_missing {
            &fan.missing
        } else {
            &[]
        };
        let coverage = ancestor_coverage(&self.tree, &self.proof_index, root);
        let max_generation = nodes.iter().map(|node| node.generation).max().unwrap_or(0);
        let rings = missing
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(max_generation);
        let radius = if rings == 0 {
            ROOT_RADIUS
        } else {
            FIRST_RADIUS + (rings - 1) as f32 * RING_STEP + RING_WIDTH
        };
        let zoom = self.fitted_zoom(2. * (radius + 30.));
        let diameter = 2. * (radius + 30.) * zoom;
        let center = diameter / 2.;
        let sectors = ancestor_sectors(nodes);
        let slices = sectors
            .iter()
            .map(|sector| {
                let mut slice = self.slice(sector);
                if common.contains(&sector.person_id) {
                    slice.badge = format!("= {}", slice.badge);
                }
                slice
            })
            .collect::<Vec<_>>();
        let paint = sectors
            .iter()
            .zip(&slices)
            .map(|(sector, slice)| {
                (
                    sector.generation,
                    sector.start,
                    sector.end,
                    slice.cell,
                    slice.arc,
                )
            })
            .collect::<Vec<_>>();

        let badges = slices
            .into_iter()
            .map(|slice| (slice.cell, slice.badge))
            .collect();
        let labels = self.ring_labels(root, &sectors, badges, center, zoom, cx);
        let gaps = missing
            .iter()
            .map(|route| {
                let inner = (FIRST_RADIUS + (route.len() - 1) as f32 * RING_STEP) * zoom;
                let (start, end) = ancestor_bounds(route);
                (inner, inner + RING_WIDTH * zoom, start, end)
            })
            .collect::<Vec<_>>();
        let question_marks = gaps
            .iter()
            .filter_map(|&(inner, outer, start, end)| {
                let (radius, angle) = ((inner + outer) / 2., (start + end) / 2.);
                let size = 20. * zoom;
                ((end - start) * radius > size).then(|| {
                    div()
                        .absolute()
                        .left(px(center + angle.cos() * radius - size / 2.))
                        .top(px(center + angle.sin() * radius - size / 2.))
                        .w(px(size))
                        .h(px(size))
                        .text_center()
                        .text_size(px(13. * zoom))
                        .text_color(rgb(theme::MUTED))
                        .child("?")
                })
            })
            .collect::<Vec<_>>();

        div()
            .flex_none()
            .w(px((diameter + 32.).max(self.content_width)))
            .flex()
            .flex_col()
            .gap(px(12. * zoom))
            .p(px(16. * zoom))
            .child(theme::view_header(
                "Anneau d’ascendance",
                format!(
                    "{} · {} · {}",
                    theme::count(max_generation, "génération"),
                    theme::count(people.len(), "personne"),
                    theme::count(nodes.len(), "place")
                ),
                [],
            ))
            .child(theme::section_title(format!(
                "{} liens parent-enfant, dont {} lus sur un acte (toutes générations)",
                coverage.public, coverage.read
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        theme::button("fan-full-dates", "Dates complètes", self.fan_full_dates)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fan_full_dates = !this.fan_full_dates;
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button("fan-export-svg", "Exporter SVG…", false).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.prompt_export_fan_svg(root, window, cx);
                            }),
                        ),
                    )
                    .child(
                        theme::button(
                            "fan-svg-living",
                            if self.fan_svg_shows_living {
                                "SVG : vivants visibles (privé)"
                            } else {
                                "SVG : vivants masqués"
                            },
                            self.fan_svg_shows_living,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fan_svg_shows_living = !this.fan_svg_shows_living;
                            cx.notify();
                        })),
                    ),
            )
            .child(self.fan_legend())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(diameter))
                    .h(px(diameter))
                    .rounded_lg()
                    .bg(rgb(BACKGROUND))
                    .child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| {
                                let middle = bounds.origin + point(px(center), px(center));
                                for (generation, start, end, cell, arc) in &paint {
                                    let inner =
                                        (FIRST_RADIUS + (generation - 1) as f32 * RING_STEP) * zoom;
                                    let outer = inner + RING_WIDTH * zoom;
                                    paint_ring_slice(
                                        window,
                                        middle,
                                        inner,
                                        outer,
                                        *start,
                                        *end,
                                        rgb(*cell),
                                    );
                                    paint_ring_slice(
                                        window,
                                        middle,
                                        outer - FAN_ARC * zoom,
                                        outer,
                                        *start,
                                        *end,
                                        rgb(*arc),
                                    );
                                }
                                paint_dashed_slices(window, middle, &gaps, rgb(theme::FAINT));
                                paint_disc(window, middle, ROOT_RADIUS * zoom, rgb(FAN_ROOT_DISC));
                            },
                        )
                        .size_full(),
                    )
                    .children(question_marks)
                    .children(labels),
            )
            .child(self.ring_directory(&people, root, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_links_are_paler_than_read_ones() {
        assert!(strength(ProofLevel::A) > strength(ProofLevel::B));
        assert!(strength(ProofLevel::B) > strength(ProofLevel::C));
        assert!(strength(ProofLevel::C) > strength(ProofLevel::None));
        assert_eq!(blend(FAN_CELL, BRANCHES[0], 1.), BRANCHES[0]);
        assert_eq!(blend(FAN_CELL, BRANCHES[0], 0.), FAN_CELL);
    }

    #[test]
    fn label_text_contrasts_with_its_fill() {
        assert_eq!(text_on(FAN_CELL), INK);
        assert_eq!(text_on(FAN_ROOT_DISC), PAPER);
    }

    #[test]
    fn years_are_extracted_from_free_form_dates() {
        assert_eq!(year_of(Some("1831-05-06")), "1831");
        assert_eq!(year_of(Some("vers 1880")), "v. 1880");
        assert_eq!(year_of(Some("ABT 1749")), "v. 1749");
        assert_eq!(year_of(Some("BET 1459 AND 1460")), "v. 1459");
        assert_eq!(year_of(Some("BEF 12 MAR 1766")), "av. 1766");
        assert_eq!(year_of(Some("AFT 1807")), "ap. 1807");
        assert_eq!(year_of(Some("1831 | ABT 1830")), "1831");
        assert_eq!(year_of(Some("13 OCT 2002")), "2002");
        assert_eq!(year_of(Some("sans date")), "?");
        assert_eq!(year_of(None), "?");
        assert_eq!(life_years(Some("1831"), Some("1913")), "1831 – 1913");
        assert_eq!(life_years(Some("2002"), None), "2002 – ?");
        assert_eq!(
            full_life_dates(Some("12 mai 1831"), Some("4 mars 1913")),
            "12 mai 1831 – 4 mars 1913"
        );
    }

    fn ring(generation: usize, count: usize) -> Vec<Sector> {
        let step = std::f32::consts::TAU / count as f32;
        (0..count)
            .map(|index| Sector {
                person_id: index as PersonId + 1,
                generation,
                route: vec![index],
                link: None,
                start: index as f32 * step - std::f32::consts::FRAC_PI_2,
                end: (index + 1) as f32 * step - std::f32::consts::FRAC_PI_2,
            })
            .collect()
    }

    #[test]
    fn crowded_ring_uses_smaller_names_instead_of_dropping_them() {
        let nine = label_places(&ring(1, 9), 300., 1.);
        assert!(nine.iter().all(Option::is_some));
        assert!(nine.iter().flatten().all(|place| place.scale < 1.));
        let two = label_places(&ring(1, 2), 300., 1.);
        assert!(two.iter().flatten().all(|place| place.scale == 1.));
        assert_eq!(two.iter().flatten().count(), 2);
    }

    #[test]
    fn svg_hides_living_people_and_keeps_their_cell() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(include_str!("../../../data/schema.sql"))
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO persons (id, full_name) VALUES (1, 'Zoé EXEMPLE'), (2, 'Luc EXEMPLE'), (3, 'Jeanne MODELE');
                 INSERT INTO events (person_id, kind, date) VALUES
                    (1, 'naissance', '2001'), (2, 'naissance', '1971'),
                    (3, 'naissance', '1880'), (3, 'décès', '1950');",
            )
            .unwrap();
        let tree = Tree::from_connection(&connection).unwrap();
        let mut sectors = ring(1, 2);
        for (sector, id) in sectors.iter_mut().zip([2, 3]) {
            sector.person_id = id;
        }
        let slices = sectors
            .iter()
            .map(|_| Slice {
                cell: FAN_CELL,
                arc: BRANCHES[0],
                badge: String::new(),
            })
            .collect::<Vec<_>>();
        let shared = fan_svg(&tree, 1, &sectors, &slices, &probably_living(&tree), true);
        for secret in ["Zoé", "Luc", "EXEMPLE", "2001", "1971"] {
            assert!(!shared.contains(secret), "{secret}");
        }
        assert!(shared.contains("Jeanne MODELE") && shared.contains("1880 – 1950"));
        assert_eq!(shared.matches(MASKED_LABEL).count(), 2);
        assert_eq!(shared.matches("<path").count(), 4);
        let private = fan_svg(&tree, 1, &sectors, &slices, &HashSet::new(), false);
        assert!(private.contains("Zoé EXEMPLE") && private.contains("1971"));
    }

    #[test]
    fn svg_arc_path_produces_closed_path() {
        let d = svg_arc_path(200., 200., 100., 150., 0., 1.2);
        assert!(d.starts_with("M "));
        assert!(d.ends_with(" Z"));
    }
}
