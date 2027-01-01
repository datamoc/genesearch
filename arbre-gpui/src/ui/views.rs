mod chronicle;
mod fan;
mod place;
mod records;
mod tools;

use std::{
    collections::{HashMap, HashSet},
    f32::consts::{PI, TAU},
};

use gpui::{
    Background, Context, Div, ElementId, Half, PathBuilder, Pixels, Point, SharedString, Stateful,
    Window, canvas, div, point, prelude::*, px, rgb,
};

use gpui_component::scroll::{Scrollbar, ScrollbarMode};

use crate::{
    model::PersonId,
    view_model::{BranchDirection, BranchLink, BranchNode, ProofLevel, branch, subtree_layout},
};

pub(super) use fan::FanData;
pub(super) use records::RecordsState;
pub(super) use tools::MapData;

use self::fan::{blend, label_places, strength};
use super::{GenealogyApp, proof_color, theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViewMode {
    Family,
    Ancestors,
    Descendants,
    Hourglass,
    FanAncestors,
    FanDescendants,
    Timeline,
    Records,
    Chronicle,
    Statistics,
    Proofs,
    Kinship,
    Map,
    Filae,
    Geneanet,
    Agents,
}

impl ViewMode {
    pub const ALL: [Self; 16] = [
        Self::Family,
        Self::Ancestors,
        Self::Descendants,
        Self::Hourglass,
        Self::FanAncestors,
        Self::FanDescendants,
        Self::Timeline,
        Self::Records,
        Self::Chronicle,
        Self::Statistics,
        Self::Proofs,
        Self::Kinship,
        Self::Map,
        Self::Filae,
        Self::Geneanet,
        Self::Agents,
    ];

    pub fn is_tree(self) -> bool {
        matches!(self, Self::Ancestors | Self::Descendants | Self::Hourglass)
    }

    pub fn is_zoomable(self) -> bool {
        matches!(
            self,
            Self::Family
                | Self::Ancestors
                | Self::Descendants
                | Self::Hourglass
                | Self::FanAncestors
                | Self::FanDescendants
                | Self::Kinship
                | Self::Map
        )
    }

    /// Name accepted by `--vue`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Family => "famille",
            Self::Ancestors => "ascendance",
            Self::Descendants => "descendance",
            Self::Hourglass => "sablier",
            Self::FanAncestors => "eventail",
            Self::FanDescendants => "eventail-descendants",
            Self::Timeline => "frise",
            Self::Records => "actes",
            Self::Chronicle => "recits",
            Self::Statistics => "statistiques",
            Self::Proofs => "preuves",
            Self::Kinship => "parente",
            Self::Map => "carte",
            Self::Filae => "filae",
            Self::Geneanet => "geneanet",
            Self::Agents => "agents",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Family => "Famille",
            Self::Ancestors => "Ascendance",
            Self::Descendants => "Descendance",
            Self::Hourglass => "Sablier",
            Self::FanAncestors => "Anneau ancêtres",
            Self::FanDescendants => "Anneau descendants",
            Self::Timeline => "Frise",
            Self::Records => "Actes",
            Self::Chronicle => "Lieux et récits",
            Self::Statistics => "Statistiques",
            Self::Proofs => "Preuves",
            Self::Kinship => "Parenté / graphe",
            Self::Map => "Carte",
            Self::Filae => "Filae",
            Self::Geneanet => "Geneanet",
            Self::Agents => "Agents",
        }
    }
}

fn tree_needs_centering(
    roots: &HashMap<ViewMode, PersonId>,
    mode: ViewMode,
    current_id: PersonId,
) -> bool {
    mode.is_tree() && roots.get(&mode) != Some(&current_id)
}

fn sector_bounds(parent_start: f32, parent_end: f32, index: usize, count: usize) -> (f32, f32) {
    let step = (parent_end - parent_start) / count.max(1) as f32;
    let pad = 0.008_f32.min(step * 0.25).max(0.);
    (
        parent_start + index as f32 * step + pad,
        parent_start + (index + 1) as f32 * step - pad,
    )
}

const ROOT_RADIUS: f32 = 62.;
const FIRST_RADIUS: f32 = 90.;
const RING_STEP: f32 = 85.;

/// Inner radius of a generation, before zoom.
fn ring_inner(generation: usize) -> f32 {
    FIRST_RADIUS + generation.saturating_sub(1) as f32 * RING_STEP
}

/// Style des éventails, inspiré d'un éventail « papier » : cellules claires,
/// arc de branche coloré dont l'opacité porte le niveau de preuve, disque
/// central sombre. Partagé entre l'ascendance et la descendance.
pub(super) const FAN_CELL: u32 = 0xf7f1e8;
pub(super) const FAN_ROOT_DISC: u32 = 0x2b2a4a;
pub(super) const FAN_ARC: f32 = 7.;

fn route_key(route: &[usize]) -> String {
    route
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join("-")
}

/// Fills the part of a ring between two angles; wide slices get more segments.
#[allow(clippy::too_many_arguments)]
fn paint_ring_slice(
    window: &mut Window,
    center: Point<Pixels>,
    inner: f32,
    outer: f32,
    start: f32,
    end: f32,
    colour: impl Into<Background>,
) {
    let steps = ((end - start) / (PI / 90.)).ceil().max(2.) as usize;
    let angle = |index: usize| start + (end - start) * index as f32 / steps as f32;
    let at = |radius: f32, angle: f32| {
        center + point(px(angle.cos() * radius), px(angle.sin() * radius))
    };
    let mut builder = PathBuilder::fill();
    builder.move_to(at(outer, start));
    for index in 1..=steps {
        builder.line_to(at(outer, angle(index)));
    }
    for index in (0..=steps).rev() {
        builder.line_to(at(inner, angle(index)));
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

fn paint_disc(
    window: &mut Window,
    center: Point<Pixels>,
    radius: f32,
    colour: impl Into<Background>,
) {
    paint_ring_slice(window, center, 0., radius, 0., TAU, colour);
}

/// Angular slice of one ancestor: the father's side on the left, the mother's on
/// the right. Each parent keeps half of their child's slice, even alone.
fn ancestor_bounds(route: &[usize]) -> (f32, f32) {
    route
        .iter()
        .fold((PI / 2., PI / 2. + TAU), |(start, end), &side| {
            sector_bounds(start, end, side, 2)
        })
}

fn ancestor_sectors(nodes: &[BranchNode]) -> Vec<Sector> {
    nodes
        .iter()
        .skip(1)
        .map(|node| {
            let (start, end) = ancestor_bounds(&node.route);
            Sector {
                person_id: node.person_id,
                generation: node.generation,
                route: node.route.clone(),
                link: node.link,
                start,
                end,
            }
        })
        .collect()
}

/// Dashed outlines of ring slices (inner, outer, start, end), as a single path.
fn paint_dashed_slices(
    window: &mut Window,
    center: Point<Pixels>,
    slices: &[(f32, f32, f32, f32)],
    colour: impl Into<Background>,
) {
    const DASH: f32 = 5.;
    const STEP: f32 = 10.;
    const HALF_WIDTH: f32 = 0.6;
    let mut builder = PathBuilder::fill();
    let mut dash = |inner: f32, outer: f32, start: f32, end: f32| {
        let at = |radius: f32, angle: f32| {
            center + point(px(angle.cos() * radius), px(angle.sin() * radius))
        };
        builder.move_to(at(inner, start));
        builder.line_to(at(outer, start));
        builder.line_to(at(outer, end));
        builder.line_to(at(inner, end));
        builder.close();
    };
    for &(inner, outer, start, end) in slices {
        for radius in [inner, outer] {
            let mut angle = start;
            while angle < end {
                let stop = (angle + DASH / radius).min(end);
                dash(radius - HALF_WIDTH, radius + HALF_WIDTH, angle, stop);
                angle += STEP / radius;
            }
        }
        for angle in [start, end] {
            let mut radius = inner;
            while radius < outer {
                let half = HALF_WIDTH / radius;
                let stop = (radius + DASH).min(outer);
                dash(radius, stop, angle - half, angle + half);
                radius += STEP;
            }
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

/// Angular slice of every descendant around the root.
fn sector_layout(nodes: &[BranchNode]) -> Vec<Sector> {
    let mut sectors = HashMap::from([(Vec::new(), (-PI / 2., -PI / 2. + TAU))]);
    let mut child_counts: HashMap<Vec<usize>, usize> = HashMap::new();
    let mut child_indices: HashMap<Vec<usize>, usize> = HashMap::new();
    for node in nodes.iter().skip(1) {
        let parent = node.parent_route.clone().unwrap_or_default();
        let index = child_counts.entry(parent.clone()).or_insert(0);
        child_indices.insert(node.route.clone(), *index);
        *index += 1;
    }
    for node in nodes.iter().skip(1) {
        let parent = node.parent_route.clone().unwrap_or_default();
        let Some((parent_start, parent_end)) = sectors.get(&parent).copied() else {
            continue;
        };
        let index = child_indices.get(&node.route).copied().unwrap_or(0);
        let count = child_counts.get(&parent).copied().unwrap_or(1);
        let (start, end) = sector_bounds(parent_start, parent_end, index, count);
        sectors.insert(node.route.clone(), (start, end));
    }
    nodes
        .iter()
        .skip(1)
        .filter_map(|node| {
            let (start, end) = sectors.get(&node.route).copied()?;
            Some(Sector {
                person_id: node.person_id,
                generation: node.generation,
                route: node.route.clone(),
                link: node.link,
                start,
                end,
            })
        })
        .collect()
}

#[derive(Clone, Copy)]
enum TreeKind {
    Ancestors,
    Descendants,
    Hourglass,
}

#[derive(Clone)]
struct PositionedNode {
    branch: u8,
    person_id: PersonId,
    route: Vec<usize>,
    parent_route: Option<Vec<usize>>,
    link: Option<BranchLink>,
    generation: isize,
    x: f32,
    y: f32,
}

#[derive(Clone)]
struct Sector {
    person_id: PersonId,
    generation: usize,
    route: Vec<usize>,
    link: Option<BranchLink>,
    start: f32,
    end: f32,
}

impl GenealogyApp {
    pub(super) fn view_needs_centering(&self, mode: ViewMode) -> bool {
        tree_needs_centering(&self.tree_roots, mode, self.current_id)
    }

    pub(super) fn render_active_view(&mut self, root: PersonId, cx: &mut Context<Self>) -> Div {
        let view = self.view;
        if !view.is_tree() {
            self.tree_scroll_request = None;
        }
        let content = match view {
            ViewMode::Family => {
                let parents = self.tree.parents(root);
                let spouses = self.tree.spouses(root);
                let children = self.tree.children(root);
                self.family_view(root, &parents, &spouses, &children, cx)
            }
            ViewMode::Ancestors => self.tree_view(root, TreeKind::Ancestors, cx),
            ViewMode::Descendants => self.tree_view(root, TreeKind::Descendants, cx),
            ViewMode::Hourglass => self.tree_view(root, TreeKind::Hourglass, cx),
            ViewMode::FanAncestors => self.ancestor_fan_view(root, cx),
            ViewMode::FanDescendants => self.descendant_fan_view(root, cx),
            ViewMode::Timeline => self.timeline_view(root, cx),
            ViewMode::Records => self.records_view(cx),
            ViewMode::Chronicle => self.chronicle_view(cx),
            ViewMode::Statistics => self.statistics_view(cx),
            ViewMode::Proofs => self.proofs_view(root, cx),
            ViewMode::Kinship => self.kinship_view(root, cx),
            ViewMode::Map => self.map_view(cx),
            ViewMode::Filae => self.filae_view(root, cx),
            ViewMode::Geneanet => self.geneanet_view(cx),
            ViewMode::Agents => self.agents_view(cx),
        };
        let zoomable = self.view_is_zoomable();
        let content = if zoomable {
            self.graph_scroll_interactions(content, view, cx)
        } else {
            content
        };
        let scroll_handle = self.tree_scrolls.get(&view).cloned().unwrap_or_default();
        let container = div()
            .id(theme::element_id(format!("active-view-{view:?}")))
            .size_full()
            .overflow_scroll()
            .track_scroll(&scroll_handle)
            // In a row, a drawing keeps its own width instead of the view's, so
            // that the scroll range covers all of it.
            .when(zoomable, |container| container.flex().items_start())
            .child(content);
        let container = if zoomable {
            self.graph_interactions(container, view, cx)
        } else {
            container
        };
        // Visible bars, so that a drawing wider than the window can be reached.
        let scroll_area = div()
            .relative()
            .flex_1()
            .w_full()
            .min_h_0()
            .child(container)
            .child(Scrollbar::new(&scroll_handle).mode(ScrollbarMode::Always));
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(zoomable || view == ViewMode::Records, |column| {
                column.child(self.view_toolbar(cx))
            })
            .child(scroll_area)
            .when(view == ViewMode::Records, |column| {
                column.children(self.records_ruler(cx))
            })
    }

    /// Controls of the drawing, fixed above it: they never scroll out of sight.
    fn view_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let generations = self.view.is_tree()
            || matches!(self.view, ViewMode::FanAncestors | ViewMode::FanDescendants);
        div()
            .w_full()
            .flex_none()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .when(self.view == ViewMode::Map, |bar| {
                bar.child(self.period_controls(cx))
            })
            .when(self.view == ViewMode::Records, |bar| {
                bar.children(self.records_controls(cx))
            })
            .when(self.view_is_zoomable(), |bar| {
                bar.child(self.zoom_controls(self.view, cx))
            })
            .when(generations, |bar| bar.child(self.generation_controls(cx)))
            .when(self.view == ViewMode::FanAncestors, |bar| {
                bar.child(
                    theme::control_group()
                        .child(self.fan_mode_button(true, "Preuves", cx))
                        .child(self.fan_mode_button(false, "Branches", cx)),
                )
                .child(
                    theme::control_group().child(
                        theme::button("fan-missing", "Cases manquantes", self.fan_shows_missing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fan_shows_missing = !this.fan_shows_missing;
                                cx.notify();
                            })),
                    ),
                )
            })
    }

    /// Filter of the map by the date of the events.
    fn period_controls(&self, cx: &mut Context<Self>) -> Div {
        let choices = std::iter::once((None, "Toutes dates")).chain(
            place::PERIODS
                .iter()
                .enumerate()
                .map(|(index, label)| (Some(index), *label)),
        );
        theme::control_group().children(choices.map(|(period, label)| {
            theme::button(format!("period-{label}"), label, self.map_period == period).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.map_period = period;
                    cx.notify();
                }),
            )
        }))
    }

    fn generation_controls(&self, cx: &mut Context<Self>) -> Div {
        let step = |this: &mut Self, delta: isize, cx: &mut Context<Self>| {
            let limit = this
                .generation_limit
                .saturating_add_signed(delta)
                .clamp(2, 12);
            if limit == this.generation_limit {
                return;
            }
            this.generation_limit = limit;
            this.app_config
                .generations_by_view
                .insert("default".to_string(), this.generation_limit);
            let _ = this.app_config.save();
            this.tree_scroll_request = Some((this.view, this.current_id));
            cx.notify();
        };
        theme::control_group()
            .child(
                theme::button("generations-minus", "−", false)
                    .on_click(cx.listener(move |this, _, _, cx| step(this, -1, cx))),
            )
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SOFT))
                    .child(format!("{} générations", self.generation_limit)),
            )
            .child(
                theme::button("generations-plus", "+", false)
                    .on_click(cx.listener(move |this, _, _, cx| step(this, 1, cx))),
            )
    }

    fn compact_person_card(
        &self,
        person_id: PersonId,
        link: Option<BranchLink>,
        context: &str,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let person = self.tree.person(person_id)?;
        let zoom = self.graph_zoom(self.view);
        let proof_level = self.link_level(link);
        let accent = if link.is_some() {
            proof_color(proof_level)
        } else {
            rgb(theme::BORDER)
        };
        let identifier = if link.is_some() {
            format!("n° {person_id} · lien {}", proof_level.short_label())
        } else {
            format!("n° {person_id}")
        };
        // Given names and surname on their own lines, so that neither is cut.
        let (first_line, second_line) = match (&person.given_names, &person.surname) {
            (Some(given), Some(surname)) => (given.clone(), surname.clone()),
            _ => (person.full_name.clone(), String::new()),
        };
        let name_line = |text: String| {
            div()
                .truncate()
                .text_size(px(12. * zoom))
                .text_color(rgb(theme::TEXT))
                .child(text)
        };
        Some(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "compact-{context}-{person_id}"
                ))))
                .w(px(148. * zoom))
                .h(px(70. * zoom))
                .flex()
                .flex_col()
                .justify_center()
                .px(px(8. * zoom))
                .rounded_md()
                .border_1()
                .border_color(if selected {
                    rgb(theme::HIGHLIGHT)
                } else {
                    accent.opacity(0.6)
                })
                .bg(rgb(if selected {
                    theme::HIGHLIGHT_SOFT
                } else {
                    theme::SURFACE
                }))
                .shadow_sm()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_person(person_id, window, cx);
                }))
                .child(name_line(first_line))
                .child(name_line(second_line).font_family(theme::SERIF))
                .child(
                    div()
                        .text_size(px(12. * zoom))
                        .text_color(proof_color(proof_level))
                        .child(identifier),
                ),
        )
    }

    fn tree_view(&mut self, root: PersonId, kind: TreeKind, cx: &mut Context<Self>) -> Div {
        let scroll_handle = self
            .tree_scrolls
            .get(&self.view)
            .cloned()
            .unwrap_or_default();
        let center_root = self.tree_scroll_request == Some((self.view, root));
        self.tree_roots.insert(self.view, root);
        if center_root {
            self.tree_scroll_request = None;
        }
        let zoom = self.graph_zoom(self.view);
        let card_width = 148. * zoom;
        let card_height = 70. * zoom;
        let sibling_gap = 22. * zoom;
        let row_height = 120. * zoom;
        let margin = 32. * zoom;
        let directions: Vec<(u8, BranchDirection)> = match kind {
            TreeKind::Ancestors => vec![(0, BranchDirection::Ancestors)],
            TreeKind::Descendants => vec![(1, BranchDirection::Descendants)],
            TreeKind::Hourglass => vec![
                (0, BranchDirection::Ancestors),
                (1, BranchDirection::Descendants),
            ],
        };
        let mut branches = Vec::new();
        for (branch_id, direction) in directions {
            let branch_nodes = branch(&self.tree, root, direction, self.generation_limit, 1023);
            let layout = subtree_layout(&branch_nodes, card_width, sibling_gap);
            branches.push((branch_id, branch_nodes, layout));
        }
        let root_x = |branch_id: u8| {
            branches
                .iter()
                .find(|(candidate, _, _)| *candidate == branch_id)
                .and_then(|(_, branch_nodes, layout)| {
                    branch_nodes
                        .first()
                        .and_then(|node| layout.get(&node.route))
                })
                .copied()
                .unwrap_or(0.)
        };
        let descendant_offset = if matches!(kind, TreeKind::Hourglass) {
            root_x(0) - root_x(1)
        } else {
            0.
        };

        let mut nodes = Vec::new();
        for (branch_id, branch_nodes, layout) in branches {
            let branch_offset = if branch_id == 1 {
                descendant_offset
            } else {
                0.
            };
            for node in branch_nodes {
                if matches!(kind, TreeKind::Hourglass) && branch_id == 1 && node.generation == 0 {
                    continue;
                }
                let sign = if branch_id == 0 { -1. } else { 1. };
                let x = layout.get(&node.route).copied().unwrap_or(0.) + branch_offset;
                nodes.push(PositionedNode {
                    branch: branch_id,
                    person_id: node.person_id,
                    route: node.route,
                    parent_route: node.parent_route,
                    link: node.link,
                    generation: if branch_id == 0 {
                        -(node.generation as isize)
                    } else {
                        node.generation as isize
                    },
                    x,
                    y: sign * node.generation as f32,
                });
            }
        }

        let node_count = nodes
            .iter()
            .map(|node| node.person_id)
            .collect::<HashSet<_>>()
            .len();
        let min_x = nodes
            .iter()
            .map(|node| node.x)
            .reduce(f32::min)
            .unwrap_or(0.);
        let max_x = nodes
            .iter()
            .map(|node| node.x)
            .reduce(f32::max)
            .unwrap_or(0.);
        let x_offset = margin + card_width / 2. - min_x;
        for node in &mut nodes {
            node.x += x_offset;
        }
        let width = (max_x - min_x + card_width + 2. * margin).max(600. * zoom);
        let max_up = nodes
            .iter()
            .map(|node| -node.generation)
            .max()
            .unwrap_or(0)
            .max(0) as f32;
        let max_down = nodes
            .iter()
            .map(|node| node.generation)
            .max()
            .unwrap_or(0)
            .max(0) as f32;
        let project = |x: f32, y: f32| (x, 50. * zoom + (y + max_up) * row_height);
        let mut positions = HashMap::new();
        for node in &nodes {
            positions.insert((node.branch, node.route.clone()), (node.x, node.y));
        }
        if matches!(kind, TreeKind::Hourglass)
            && let Some(root_position) = positions.get(&(0, Vec::new())).copied()
        {
            positions.insert((1, Vec::new()), root_position);
        }
        let mut links = Vec::new();
        for node in &nodes {
            let Some(parent_route) = &node.parent_route else {
                continue;
            };
            let Some(parent) = positions.get(&(node.branch, parent_route.clone())) else {
                continue;
            };
            let (parent_x, parent_y) = project(parent.0, parent.1);
            let (node_x, node_y) = project(node.x, node.y);
            let direction = if node.branch == 0 { -1. } else { 1. };
            let from_y = parent_y + direction * card_height / 2.;
            let to_y = node_y - direction * card_height / 2.;
            let bus_y = (from_y + to_y) / 2.;
            links.push((parent_x, from_y, node_x, to_y, bus_y));
        }
        let height = 100. * zoom + (max_up + max_down + 1.) * row_height;
        let cards = nodes
            .iter()
            .filter_map(|node| {
                let (x, y) = project(node.x, node.y);
                let route = route_key(&node.route);
                self.compact_person_card(
                    node.person_id,
                    node.link,
                    &format!("tree-{}-{route}", node.branch),
                    node.person_id == root,
                    cx,
                )
                .map(|card| {
                    card.absolute()
                        .left(px(x - card_width / 2.))
                        .top(px(y - card_height / 2.))
                })
            })
            .collect::<Vec<_>>();
        // Absolute cards do not reliably expand the scrollable area. This
        // invisible canvas reports the root bounds for centering next frame.
        let center_marker = if center_root {
            nodes
                .iter()
                .find(|node| node.person_id == root && node.route.is_empty())
                .map(|node| {
                    let (x, y) = project(node.x, node.y);
                    let scroll_handle = scroll_handle.clone();
                    canvas(
                        move |bounds, window, _| {
                            let content_origin = bounds.origin - window.element_offset();
                            // The first frame after opening has no scroll range
                            // yet: wait for one more before centring.
                            let scroll_handle = scroll_handle.clone();
                            window.on_next_frame(move |window, _| {
                                window.refresh();
                                window.on_next_frame(move |window, _| {
                                    let viewport = scroll_handle.bounds();
                                    if viewport.size.width <= px(0.)
                                        || viewport.size.height <= px(0.)
                                    {
                                        return;
                                    }
                                    let centered_origin = viewport.origin
                                        + point(
                                            (viewport.size.width - bounds.size.width).half(),
                                            (viewport.size.height - bounds.size.height).half(),
                                        );
                                    let offset = centered_origin - content_origin;
                                    let max_offset = scroll_handle.max_offset();
                                    let new_offset = point(
                                        offset.x.clamp(-max_offset.x, px(0.)),
                                        offset.y.clamp(-max_offset.y, px(0.)),
                                    );
                                    scroll_handle.set_offset(new_offset);
                                    window.refresh();
                                });
                            });
                        },
                        move |_, _, _, _| {},
                    )
                    .absolute()
                    .left(px(x - card_width / 2.))
                    .top(px(y - card_height / 2.))
                    .w(px(card_width))
                    .h(px(card_height))
                })
        } else {
            None
        };
        let title = match kind {
            TreeKind::Ancestors => "Arbre d’ascendance",
            TreeKind::Descendants => "Arbre de descendance",
            TreeKind::Hourglass => "Sablier : ancêtres et descendants",
        };
        // The outer scroll container measures this immediate child, including
        // its explicit width, rather than overflow from the nested canvas.
        div()
            .w(px(width + 32. * zoom))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(12. * zoom))
            .p(px(16. * zoom))
            .child(theme::view_header(
                title,
                theme::count(node_count, "personne"),
                [],
            ))
            .child(theme::hint(
                "Couleur : preuve du lien parent-enfant (A, B, C). Application locale : toutes les personnes sont affichées.",
            ))
            // Flex shrinking would hide the canvas overflow and disable scrolling.
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(width))
                    .h(px(height))
                    .child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| {
                                let origin = bounds.origin;
                                for (from_x, from_y, to_x, to_y, bus_y) in &links {
                                    let mut builder = PathBuilder::stroke(px(1.5 * zoom));
                                    builder.move_to(point(
                                        origin.x + px(*from_x),
                                        origin.y + px(*from_y),
                                    ));
                                    builder.line_to(point(
                                        origin.x + px(*from_x),
                                        origin.y + px(*bus_y),
                                    ));
                                    builder.line_to(point(
                                        origin.x + px(*to_x),
                                        origin.y + px(*bus_y),
                                    ));
                                    builder.line_to(point(
                                        origin.x + px(*to_x),
                                        origin.y + px(*to_y),
                                    ));
                                    if let Ok(path) = builder.build() {
                                        window.paint_path(path, rgb(theme::FAINT));
                                    }
                                }
                            },
                        )
                        .size_full(),
                    )
                    .children(cards)
                    .when_some(center_marker, |this, marker| this.child(marker)),
            )
    }

    /// Zoom at which a drawing of this width fits the view at 100 %; names stay
    /// readable, so it never shrinks below 70 %.
    fn fitted_zoom(&self, natural_width: f32) -> f32 {
        let fit = ((self.content_width - 40.) / natural_width).clamp(0.7, 1.2);
        self.graph_zoom(self.view) * fit
    }

    fn link_level(&self, link: Option<BranchLink>) -> ProofLevel {
        link.map_or(ProofLevel::None, |link| {
            self.proof_index.relation_level(link.relation_id)
        })
    }

    /// Everyone on a fan, as cards: labels are omitted where they do not fit.
    fn ring_directory(&self, nodes: &[BranchNode], root: PersonId, cx: &mut Context<Self>) -> Div {
        let cards = nodes
            .iter()
            .filter_map(|node| {
                self.compact_person_card(
                    node.person_id,
                    node.link,
                    &format!("fan-list-{}", route_key(&node.route)),
                    node.person_id == root,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::TEXT))
                    .child("Personnes de l’anneau"),
            )
            .child(div().flex().flex_wrap().gap_2().children(cards))
    }

    fn descendant_fan_view(&self, root: PersonId, cx: &mut Context<Self>) -> Div {
        let nodes = branch(
            &self.tree,
            root,
            BranchDirection::Descendants,
            self.generation_limit,
            1023,
        );
        let max_generation = nodes.iter().map(|node| node.generation).max().unwrap_or(0);
        let radius = if max_generation == 0 {
            ROOT_RADIUS
        } else {
            ring_inner(max_generation) + 75.
        };
        let zoom = self.fitted_zoom(2. * (radius + 45.));
        let diameter = 2. * (radius + 45.) * zoom;
        let center = diameter / 2.;
        let sector_values = sector_layout(&nodes);
        const PALETTE: [u32; 8] = [
            0x8a4560, 0x6a63b0, 0x3f8f7a, 0x9c8034, 0xab6b40, 0xac5661, 0x3f8099, 0x6f6b7d,
        ];
        const RING: f32 = 75.;
        let slices = sector_values
            .iter()
            .map(|sector| {
                let level = self.link_level(sector.link);
                let share = if self.fan_shows_proofs {
                    strength(level)
                } else {
                    1.
                };
                (
                    FAN_CELL,
                    blend(FAN_CELL, PALETTE[sector.generation % PALETTE.len()], share),
                    format!("lien {}", level.short_label()),
                )
            })
            .collect::<Vec<_>>();
        let paint = sector_values
            .iter()
            .zip(&slices)
            .map(|(sector, (cell, arc, _))| {
                (sector.generation, sector.start, sector.end, *cell, *arc)
            })
            .collect::<Vec<_>>();
        let badges = slices
            .into_iter()
            .map(|(cell, _, badge)| (cell, badge))
            .collect();
        let labels = self.ring_labels(
            root,
            &sector_values,
            &label_places(&sector_values),
            badges,
            center,
            zoom,
            cx,
        );
        div()
            .flex_none()
            .w(px((diameter + 32.).max(self.content_width)))
            .flex()
            .flex_col()
            .gap(px(12. * zoom))
            .p(px(16. * zoom))
            .child(theme::view_header(
                "Anneau de descendance",
                format!("{max_generation} générations"),
                [],
            ))
            .child(theme::hint(
                "Un anneau par génération ; arc coloré = génération, d'autant plus opaque que le lien est prouvé. Les étiquettes qui se chevaucheraient sont omises ; la liste complète suit.",
            ))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(diameter))
                    .h(px(diameter))
                    .rounded_lg()
                    .bg(rgb(theme::SUNKEN))
                    .child(
                        canvas(
                            move |_, _, _| {},
                            move |bounds, _, window, _| {
                                let middle = bounds.origin + point(px(center), px(center));
                                for (generation, start, end, cell, arc) in &paint {
                                    let inner = ring_inner(*generation) * zoom;
                                    let outer = inner + RING * zoom;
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
    fn tree_recentering_is_limited_to_first_visit_or_a_new_root() {
        let mut roots = HashMap::new();
        assert!(tree_needs_centering(&roots, ViewMode::Ancestors, 1));
        assert!(!tree_needs_centering(&roots, ViewMode::Timeline, 1));

        roots.insert(ViewMode::Ancestors, 1);
        assert!(!tree_needs_centering(&roots, ViewMode::Ancestors, 1));
        assert!(tree_needs_centering(&roots, ViewMode::Ancestors, 2));
        assert!(tree_needs_centering(&roots, ViewMode::Descendants, 1));
    }

    #[test]
    fn father_is_left_and_mother_right() {
        let middle = |route: &[usize]| {
            let (start, end) = ancestor_bounds(route);
            assert!(start < end);
            (start + end) / 2.
        };
        assert!(middle(&[0]).cos() < 0.);
        assert!(middle(&[1]).cos() > 0.);
        assert!(middle(&[0, 1]).cos() < 0. && middle(&[1, 0]).cos() > 0.);
    }

    #[test]
    fn sector_padding_never_collapses_narrow_sectors() {
        let (start, end) = sector_bounds(0., 0.01, 0, 1);
        assert!(start >= 0.);
        assert!(end <= 0.01);
        assert!(start < end, "start={start}, end={end}");
        assert!((end - start - 0.005).abs() < 1e-6);

        let (start, end) = sector_bounds(0., 1., 0, 1000);
        assert!(start < end);
        assert!((start - 0.00025).abs() < 1e-6);
    }
}
