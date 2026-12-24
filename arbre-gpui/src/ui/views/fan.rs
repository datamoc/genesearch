//! Ancestor fan chart: one hue per grandparent branch, faded when the
//! parent-child link was not read on a record.

use gpui::{
    Context, Div, ElementId, SharedString, Stateful, canvas, div, point, prelude::*, px, rgb,
};

use super::{
    FIRST_RADIUS, RING_STEP, ROOT_RADIUS, Sector, paint_disc, paint_ring_slice, route_key,
    sector_layout,
};
use crate::{
    model::PersonId,
    ui::{GenealogyApp, theme},
    view_model::{BranchDirection, ProofLevel, ancestor_coverage, branch, grandparent_branch},
};

const BACKGROUND: u32 = theme::SUNKEN;
const BRANCHES: [u32; 4] = [0xe8776b, 0x4fbfa8, 0x6f9cf0, 0xc084e0];
const PRIVATE: u32 = theme::PRIVATE;
/// Yellow is reserved for the selected person.
const SELECTED: u32 = theme::HIGHLIGHT;
const INK: u32 = theme::BAR;
const PAPER: u32 = theme::TEXT;

const RING_WIDTH: f32 = 78.;
const LABEL: (f32, f32) = (92., 46.);

/// Share of the branch hue kept in a sector: full for a record that was read.
fn strength(level: ProofLevel) -> f32 {
    match level {
        ProofLevel::A => 1.,
        ProofLevel::B => 0.55,
        ProofLevel::C | ProofLevel::Unrecognized => 0.38,
        ProofLevel::None => 0.2,
    }
}

fn blend(from: u32, to: u32, share: f32) -> u32 {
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

/// What a sector looks like, both for its paint and for its label.
struct Slice {
    fill: u32,
    badge: String,
}

impl GenealogyApp {
    fn slice(&self, sector: &Sector) -> Slice {
        if self.tree.is_private(sector.person_id) || self.link_is_private(sector.link) {
            return Slice {
                fill: PRIVATE,
                badge: "privé".to_string(),
            };
        }
        let level = self.link_level(sector.link);
        let hue = BRANCHES[grandparent_branch(&sector.route).unwrap_or(0)];
        let share = if self.fan_shows_proofs {
            strength(level)
        } else {
            1.
        };
        Slice {
            fill: blend(BACKGROUND, hue, share),
            badge: format!("lien {}", level.short_label()),
        }
    }

    /// Clickable name written directly on the sector, so that its colour stays visible.
    #[allow(clippy::too_many_arguments)]
    fn fan_label(
        &self,
        person_id: PersonId,
        badge: String,
        fill: u32,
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
                .w(px(LABEL.0 * zoom))
                .h(px(LABEL.1 * zoom))
                .flex()
                .flex_col()
                .justify_center()
                .text_size(px(11. * zoom))
                .text_color(rgb(text_on(fill)))
                .cursor_pointer()
                .hover(|style| style.underline())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_person(person_id, window, cx);
                }))
                .child(line(first_line))
                .child(line(second_line))
                .child(line(badge).text_size(px(9. * zoom))),
        )
    }

    /// Names written on the sectors that have room for them, then the root.
    pub(super) fn ring_labels(
        &self,
        root: PersonId,
        sectors: &[Sector],
        slices: Vec<(u32, String)>,
        center: f32,
        zoom: f32,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let (width, height) = (LABEL.0 * zoom, LABEL.1 * zoom);
        // The root comes first so that no neighbour covers it.
        let mut placed = vec![(center - width / 2., center - height / 2.)];
        let mut labels = Vec::new();
        for (sector, (fill, badge)) in sectors.iter().zip(slices) {
            let radius =
                (FIRST_RADIUS + (sector.generation - 1) as f32 * RING_STEP + RING_WIDTH / 2.)
                    * zoom;
            let angle = (sector.start + sector.end) / 2.;
            // A label must not spill far over its neighbours' colours.
            let needed = angle.sin().abs() * width + angle.cos().abs() * height;
            if (sector.end - sector.start) * radius < needed * 0.8 {
                continue;
            }
            let left = center + angle.cos() * radius - width / 2.;
            let top = center + angle.sin() * radius - height / 2.;
            if placed.iter().any(|(other_left, other_top)| {
                (left - other_left).abs() < width && (top - other_top).abs() < height
            }) {
                continue;
            }
            placed.push((left, top));
            labels.extend(self.fan_label(
                sector.person_id,
                badge,
                fill,
                &format!("fan-{}", route_key(&sector.route)),
                left,
                top,
                zoom,
                cx,
            ));
        }
        let root_badge = if self.tree.is_private(root) {
            "privé"
        } else {
            "racine"
        };
        labels.extend(self.fan_label(
            root,
            root_badge.to_string(),
            SELECTED,
            "fan-root",
            center - width / 2.,
            center - height / 2.,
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
        let shade = |level| blend(BACKGROUND, BRANCHES[0], strength(level));
        let legend = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .text_xs()
            .text_color(rgb(theme::TEXT_SOFT));
        if !self.fan_shows_proofs {
            return legend
                .child("Une couleur par branche de grands-parents.")
                .child(chip(PRIVATE, "privé"));
        }
        legend
            .child("Lien vers l’enfant :")
            .child(chip(shade(ProofLevel::A), "A · acte lu"))
            .child(chip(shade(ProofLevel::B), "B · notice"))
            .child(chip(shade(ProofLevel::C), "C · déduction"))
            .child(chip(shade(ProofLevel::None), "— · sans preuve"))
            .child(chip(PRIVATE, "privé (documents gardés par la famille)"))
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
            .map(|(sector, slice)| (sector.generation, sector.start, sector.end, slice.fill))
            .collect::<Vec<_>>();

        let badges = slices
            .into_iter()
            .map(|slice| (slice.fill, slice.badge))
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
                "{} liens parent-enfant sur {} lus sur un acte, plus {} privés (toutes générations)",
                coverage.read, coverage.public, coverage.private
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
                                for (generation, start, end, fill) in &paint {
                                    let inner = (FIRST_RADIUS
                                        + (generation - 1) as f32 * RING_STEP)
                                        * zoom;
                                    paint_ring_slice(
                                        window,
                                        middle,
                                        inner,
                                        inner + RING_WIDTH * zoom,
                                        *start,
                                        *end,
                                        rgb(*fill),
                                    );
                                }
                                paint_disc(window, middle, ROOT_RADIUS * zoom, rgb(SELECTED));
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
        assert_eq!(blend(BACKGROUND, BRANCHES[0], 1.), BRANCHES[0]);
        assert_eq!(blend(BACKGROUND, BRANCHES[0], 0.), BACKGROUND);
    }

    #[test]
    fn label_text_contrasts_with_its_fill() {
        assert_eq!(text_on(BACKGROUND), PAPER);
        assert_eq!(text_on(SELECTED), INK);
    }
}
