//! Ancestor fan chart, « paper » style: light cells, a coloured branch arc
//! whose opacity carries the proof level of the parent-child link, a dark root
//! disc and life dates in the labels.

use gpui::{
    Context, Div, ElementId, SharedString, Stateful, canvas, div, point, prelude::*, px, rgb,
};

use super::{
    FAN_ARC, FAN_CELL, FAN_ROOT_DISC, FIRST_RADIUS, RING_STEP, ROOT_RADIUS, Sector, paint_disc,
    paint_ring_slice, route_key, sector_layout,
};
use crate::{
    model::PersonId,
    ui::{GenealogyApp, theme},
    view_model::{BranchDirection, ProofLevel, ancestor_coverage, branch, grandparent_branch},
};

const BACKGROUND: u32 = theme::SUNKEN;
const BRANCHES: [u32; 4] = [0xe8776b, 0x4fbfa8, 0x6f9cf0, 0xc084e0];
const INK: u32 = theme::BAR;
const PAPER: u32 = theme::TEXT;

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

/// First four-digit year of a free-form date, « ? » when there is none.
fn year_of(date: Option<&str>) -> String {
    let Some(date) = date else {
        return "?".to_string();
    };
    let chars: Vec<char> = date.chars().collect();
    for window in chars.windows(4) {
        if window.iter().all(|c| c.is_ascii_digit()) {
            return window.iter().collect();
        }
    }
    "?".to_string()
}

/// « 1831 – 1913 », with « ? » for an unknown date.
fn life_years(birth: Option<&str>, death: Option<&str>) -> String {
    format!("{} – {}", year_of(birth), year_of(death))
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
        let dates = life_years(birth.as_deref(), death.as_deref());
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
        let scale_of = |generation: usize| match generation {
            1..=2 => 1.,
            3..=5 => 0.88,
            _ => 0.76,
        };
        let (root_width, root_height) = (LABEL.0 * zoom, LABEL.1 * zoom);
        // Placed label rectangles (left, top, right, bottom); the root comes
        // first so that no neighbour covers it.
        let mut placed = vec![(
            center - root_width / 2.,
            center - root_height / 2.,
            center + root_width / 2.,
            center + root_height / 2.,
        )];
        let mut labels = Vec::new();
        for (sector, (fill, badge)) in sectors.iter().zip(slices) {
            let scale = scale_of(sector.generation);
            let (width, height) = (LABEL.0 * zoom * scale, LABEL.1 * zoom * scale);
            let radius =
                (FIRST_RADIUS + (sector.generation - 1) as f32 * RING_STEP + RING_WIDTH / 2.)
                    * zoom;
            let angle = (sector.start + sector.end) / 2.;
            // A label must not spill far over its neighbours' colours.
            let needed = angle.sin().abs() * width + angle.cos().abs() * height;
            if (sector.end - sector.start) * radius < needed * 0.65 {
                continue;
            }
            let left = center + angle.cos() * radius - width / 2.;
            let top = center + angle.sin() * radius - height / 2.;
            let rect = (left, top, left + width, top + height);
            if placed
                .iter()
                .any(|(l, t, r, b)| rect.0 < *r && rect.2 > *l && rect.1 < *b && rect.3 > *t)
            {
                continue;
            }
            placed.push(rect);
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
            return legend.child("Cellules claires ; arc coloré = branche de grands-parents.");
        }
        legend
            .child("Arc = branche ; opacité = preuve du lien vers l’enfant :")
            .child(chip(shade(ProofLevel::A), "A · acte lu"))
            .child(chip(shade(ProofLevel::B), "B · notice"))
            .child(chip(shade(ProofLevel::C), "C · déduction"))
            .child(chip(shade(ProofLevel::None), "— · sans preuve"))
    }

    pub(super) fn ancestor_fan_view(&self, root: PersonId, cx: &mut Context<Self>) -> Div {
        let nodes = branch(
            &self.tree,
            root,
            BranchDirection::Ancestors,
            self.generation_limit,
            1023,
        );
        let coverage = ancestor_coverage(&self.tree, &self.proof_index, root);
        let max_generation = nodes.iter().map(|node| node.generation).max().unwrap_or(0);
        let radius = if max_generation == 0 {
            ROOT_RADIUS
        } else {
            FIRST_RADIUS + (max_generation - 1) as f32 * RING_STEP + RING_WIDTH
        };
        let zoom = self.fitted_zoom(2. * (radius + 30.));
        let diameter = 2. * (radius + 30.) * zoom;
        let center = diameter / 2.;
        let sectors = sector_layout(&nodes);
        let slices = sectors
            .iter()
            .map(|sector| self.slice(sector))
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

        div()
            .flex_none()
            .w(px((diameter + 32.).max(self.content_width)))
            .flex()
            .flex_col()
            .gap(px(12. * zoom))
            .p(px(16. * zoom))
            .child(theme::view_header(
                "Anneau d’ascendance",
                format!("{max_generation} générations"),
                [],
            ))
            .child(theme::section_title(format!(
                "{} liens parent-enfant, dont {} lus sur un acte (toutes générations)",
                coverage.public + coverage.private,
                coverage.read
            )))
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
                                paint_disc(window, middle, ROOT_RADIUS * zoom, rgb(FAN_ROOT_DISC));
                            },
                        )
                        .size_full(),
                    )
                    .children(labels),
            )
            .child(self.ring_directory(&nodes, root, cx))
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
        assert_eq!(year_of(Some("vers 1880")), "1880");
        assert_eq!(year_of(Some("13 OCT 2002")), "2002");
        assert_eq!(year_of(Some("sans date")), "?");
        assert_eq!(year_of(None), "?");
        assert_eq!(life_years(Some("1831"), Some("1913")), "1831 – 1913");
        assert_eq!(life_years(Some("2002"), None), "2002 – ?");
    }
}
