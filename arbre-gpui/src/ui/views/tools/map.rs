use std::collections::{HashMap, HashSet};

use gpui::{
    Context, Div, PathBuilder, SharedString, Window, canvas, div, point, prelude::*, px, rgb,
};

use gpui_component::tooltip::Tooltip;

use crate::atlas::{escape_markup, probably_living};
use crate::geo::{Boundary, GeoData, GeoMatch};
use crate::model::{PersonId, Tree};
use crate::services;
use crate::ui::GenealogyApp;
use crate::ui::theme;
use crate::ui::views::place::{LocatedPlace, MapPlace, PERIODS, in_period, map_places, period_bit};
use crate::view_model::{extract_year, raw_place_counts};

#[derive(Clone)]
struct Migration {
    person_id: PersonId,
    from: (f64, f64),
    to: (f64, f64),
    /// Period of the arrival, none when it is undated.
    periods: u8,
}

/// What the map shows, located once: the tree does not change while open.
pub(in crate::ui) struct MapData {
    pub(in crate::ui::views) places: Vec<MapPlace>,
    /// Labels matched exactly, approximately, ambiguously, not at all.
    matches: [usize; 4],
    migrations: std::sync::Arc<[Migration]>,
}

/// A located town: longitude, latitude, events.
type Town = (f64, f64, usize);

impl MapData {
    fn load(tree: &Tree, geo: &GeoData) -> Self {
        let located = raw_place_counts(tree)
            .into_iter()
            .map(|(raw, count)| {
                let result = geo.locate(&raw);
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
        let places = map_places(tree, &located);
        Self {
            migrations: migration_routes(tree, &cache).into(),
            places,
            matches,
        }
    }

    /// Towns placed on the map that have events.
    fn towns(&self, period: Option<usize>, hidden: &HashSet<PersonId>) -> Vec<Town> {
        self.places
            .iter()
            .filter_map(|place| {
                let (longitude, latitude, _) = place.point?;
                let events = place.events_in(period, hidden);
                (events > 0).then_some((longitude, latitude, events))
            })
            .collect()
    }
}

fn migration_routes(tree: &Tree, cache: &HashMap<String, GeoMatch>) -> Vec<Migration> {
    let mut migrations = Vec::new();
    for person in tree.people() {
        let mut events = tree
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
                    person_id: person.id,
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

fn coordinates(towns: &[Town]) -> Vec<(f64, f64)> {
    towns.iter().map(|town| (town.0, town.1)).collect()
}

/// Value in the middle of the events, not of the towns.
fn middle(towns: &[Town], value: fn(&Town) -> f64) -> f64 {
    let mut sorted = towns
        .iter()
        .map(|town| (value(town), town.2))
        .collect::<Vec<_>>();
    sorted.sort_by(|left, right| left.0.total_cmp(&right.0));
    let half = sorted.iter().map(|(_, events)| events).sum::<usize>() / 2;
    let mut seen = 0;
    sorted
        .iter()
        .find(|(_, events)| {
            seen += events;
            seen > half
        })
        .map_or(0., |(value, _)| *value)
}

/// The towns to frame and how many are left out: a few events on another
/// continent would otherwise shrink all the rest. A place that matters stays.
fn frame(towns: &[Town]) -> (Vec<(f64, f64)>, usize) {
    const FAR_LONGITUDE: f64 = 30.;
    const FAR_LATITUDE: f64 = 20.;
    /// Share of the events above which far towns are framed too.
    const MINOR: f64 = 0.05;
    let centre = (middle(towns, |town| town.0), middle(towns, |town| town.1));
    let (far, near): (Vec<Town>, Vec<Town>) = towns.iter().partition(|town| {
        normalize_longitude(town.0 - centre.0).abs() > FAR_LONGITUDE
            || (town.1 - centre.1).abs() > FAR_LATITUDE
    });
    let events = |list: &[Town]| list.iter().map(|town| town.2).sum::<usize>() as f64;
    if events(&far) > MINOR * events(towns) {
        return (coordinates(towns), 0);
    }
    (coordinates(&near), far.len())
}

/// Pure blue for one event, white half-way, pure red for the maximum. The scale
/// is logarithmic: on a linear one a few big towns would leave all others blue.
pub(crate) fn heat(events: usize, max: usize) -> u32 {
    if max <= 1 {
        return heat_at(0.);
    }
    heat_at((events.max(1) as f32).ln() / (max as f32).ln())
}

/// Colour at a position of the scale, from 0 (blue) to 1 (red).
fn heat_at(position: f32) -> u32 {
    let position = position.clamp(0., 1.);
    let fade = |share: f32| (share * 255.).round() as u32;
    if position <= 0.5 {
        let light = fade(position * 2.);
        (light << 16) | (light << 8) | 0xff
    } else {
        let light = fade((1. - position) * 2.);
        0xff0000 | (light << 8) | light
    }
}

fn point_size(events: usize) -> f32 {
    (7. + (events as f32).sqrt()).min(24.)
}

/// Values written under the colour scale: one, the white middle, the maximum.
fn heat_marks(max: usize) -> [usize; 3] {
    [1, (max.max(1) as f32).sqrt().round() as usize, max.max(1)]
}

fn heat_legend(max: usize) -> Div {
    const STEPS: usize = 48;
    let marks = heat_marks(max);
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .text_color(rgb(theme::TEXT_SOFT))
        .child("Événements par ville :")
        .child(marks[0].to_string())
        .child(
            div()
                .flex()
                .rounded_sm()
                .overflow_hidden()
                .children((0..STEPS).map(|step| {
                    div()
                        .w(px(4.))
                        .h(px(12.))
                        .bg(rgb(heat_at(step as f32 / (STEPS - 1) as f32)))
                })),
        )
        .child(marks[2].to_string())
        .child(format!("(blanc : environ {})", marks[1]))
}

const SVG_WIDTH: f32 = 1400.;
const SVG_HEIGHT: f32 = 952.;
/// Towns named on the exported map, the busiest first, when there is room.
const SVG_LABELS: usize = 40;

/// The map as a standalone file, without the events of the `hidden` people.
fn map_svg(
    data: &MapData,
    boundaries: &[Boundary],
    period: Option<usize>,
    whole: bool,
    hidden: &HashSet<PersonId>,
) -> String {
    let mut towns = data
        .places
        .iter()
        .filter_map(|place| Some((place, place.point?, place.events_in(period, hidden))))
        .filter(|(_, _, events)| *events > 0)
        .collect::<Vec<_>>();
    towns.sort_by_key(|(_, _, events)| std::cmp::Reverse(*events));
    let max = towns.first().map_or(0, |(_, _, events)| *events);
    let located = data.towns(period, hidden);
    let (main, _) = frame(&located);
    let coordinates = if whole { coordinates(&located) } else { main };
    let projection = MapProjection::new(&coordinates, SVG_WIDTH, SVG_HEIGHT);
    let hex = |colour: u32| format!("#{colour:06x}");
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{SVG_WIDTH}\" height=\"{SVG_HEIGHT}\" \
         viewBox=\"0 0 {SVG_WIDTH} {SVG_HEIGHT}\" font-family=\"Georgia, serif\">\n\
         <title>Carte des lieux</title>\n<rect width=\"100%\" height=\"100%\" fill=\"{}\"/>\n",
        hex(theme::SUNKEN)
    );
    for boundary in boundaries {
        let (colour, stroke) = if boundary.nom == "France" {
            (theme::MUTED, 1.4)
        } else {
            (theme::BORDER, 0.8)
        };
        let mut path = String::new();
        for ring in boundary.polygons.iter().flatten() {
            let points = ring
                .iter()
                .map(|(longitude, latitude)| projection.project(*longitude, *latitude))
                .collect::<Vec<_>>();
            if outside(&points) {
                continue;
            }
            let mut previous = None;
            for ((longitude, _), (x, y)) in ring.iter().zip(&points) {
                let jump = previous.is_none_or(|last| crosses_antimeridian(last, *longitude));
                path.push_str(&format!("{}{x:.1} {y:.1}", if jump { 'M' } else { 'L' }));
                previous = Some(*longitude);
            }
        }
        if !path.is_empty() {
            svg.push_str(&format!(
                "<path d=\"{path}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{stroke}\"/>\n",
                hex(colour)
            ));
        }
    }
    let routes = data
        .migrations
        .iter()
        .filter(|route| in_period(route.periods, period) && !hidden.contains(&route.person_id));
    let mut path = String::new();
    for (from, to) in routes.flat_map(|route| route_segments(route.from, route.to)) {
        let ((from_x, from_y), (to_x, to_y)) = (
            projection.project(from.0, from.1),
            projection.project(to.0, to.1),
        );
        path.push_str(&format!("M{from_x:.1} {from_y:.1}L{to_x:.1} {to_y:.1}"));
    }
    if !path.is_empty() {
        svg.push_str(&format!(
            "<path d=\"{path}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.35\" stroke-width=\"1\"/>\n",
            hex(theme::ACCENT)
        ));
    }
    // The busiest towns last, on top of the others.
    for (place, (longitude, latitude, _), events) in towns.iter().rev() {
        let (x, y) = projection.project(*longitude, *latitude);
        svg.push_str(&format!(
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{:.1}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\">\
             <title>{} · {events} événement(s)</title></circle>\n",
            point_size(*events) / 2.,
            hex(heat(*events, max)),
            hex(theme::BAR),
            escape_markup(&place.name)
        ));
    }
    svg.push_str(&svg_labels(&towns, projection));
    if max > 1 {
        svg.push_str(&svg_legend(max, period));
    }
    svg.push_str("</svg>\n");
    svg
}

/// Whether a line stays entirely on one side of the drawing.
fn outside(points: &[(f32, f32)]) -> bool {
    points.iter().all(|(x, _)| *x < 0.)
        || points.iter().all(|(x, _)| *x > SVG_WIDTH)
        || points.iter().all(|(_, y)| *y < 0.)
        || points.iter().all(|(_, y)| *y > SVG_HEIGHT)
}

/// Names of the busiest towns; one that would cover another is left out.
fn svg_labels(towns: &[(&MapPlace, (f64, f64, bool), usize)], projection: MapProjection) -> String {
    const HEIGHT: f32 = 14.;
    let mut taken: Vec<(f32, f32, f32)> = Vec::new();
    let mut labels = String::new();
    for (place, (longitude, latitude, _), events) in towns {
        let (x, y) = projection.project(*longitude, *latitude);
        let left = x + point_size(*events) / 2. + 3.;
        let right = left + place.name.chars().count() as f32 * 6.5;
        let free = taken
            .iter()
            .all(|(l, r, line)| right < *l || left > *r || (y - line).abs() > HEIGHT);
        if !free || left < 0. || right > SVG_WIDTH || !(0. ..SVG_HEIGHT).contains(&y) {
            continue;
        }
        taken.push((left, right, y));
        labels.push_str(&format!(
            "<text x=\"{left:.1}\" y=\"{:.1}\" font-size=\"12\" fill=\"#{:06x}\" stroke=\"#{:06x}\" \
             stroke-width=\"3\" paint-order=\"stroke\">{}</text>\n",
            y + 4.,
            theme::TEXT,
            theme::SUNKEN,
            escape_markup(&place.name)
        ));
        if taken.len() == SVG_LABELS {
            break;
        }
    }
    labels
}

fn svg_legend(max: usize, period: Option<usize>) -> String {
    let (left, top) = (24., SVG_HEIGHT - 64.);
    let marks = heat_marks(max);
    let stops = [0., 0.5, 1.]
        .map(|at| {
            format!(
                "<stop offset=\"{at}\" stop-color=\"#{:06x}\"/>",
                heat_at(at)
            )
        })
        .concat();
    let mut legend = format!(
        "<defs><linearGradient id=\"echelle\">{stops}</linearGradient></defs>\n\
         <rect x=\"12\" y=\"{:.0}\" width=\"250\" height=\"76\" rx=\"6\" fill=\"#{:06x}\" fill-opacity=\"0.9\"/>\n\
         <rect x=\"{left}\" y=\"{top:.0}\" width=\"220\" height=\"12\" fill=\"url(#echelle)\"/>\n",
        top - 26.,
        theme::BAR
    );
    let mut text = |x: f32, y: f32, anchor: &str, size: u32, content: &str| {
        legend.push_str(&format!(
            "<text x=\"{x:.0}\" y=\"{y:.0}\" text-anchor=\"{anchor}\" font-size=\"{size}\" fill=\"#{:06x}\">{content}</text>\n",
            theme::TEXT_SOFT
        ));
    };
    let span = period.map_or(String::new(), |index| format!(" · {}", PERIODS[index]));
    text(
        left,
        top - 8.,
        "start",
        12,
        &format!("Événements par ville{span}"),
    );
    for (mark, (x, anchor)) in marks.iter().zip([
        (left, "start"),
        (left + 110., "middle"),
        (left + 220., "end"),
    ]) {
        text(x, top + 26., anchor, 11, &mark.to_string());
    }
    text(
        left,
        top + 42.,
        "start",
        9,
        "GeoNames CC BY 4.0 · Natural Earth",
    );
    legend
}

impl GenealogyApp {
    pub(in crate::ui) fn map_view(&self, cx: &mut Context<Self>) -> Div {
        let data = self
            .map_data
            .get_or_init(|| MapData::load(&self.tree, &self.geo));
        let [exact, approximate, ambiguous, not_found] = data.matches;
        let zoom = self.graph_zoom(super::super::ViewMode::Map);
        let period = self.map_period;
        let width = (self.content_width - 40.).clamp(480., 1400.) * zoom;
        let height = width * 0.68;
        let nobody = HashSet::new();
        let located = data.towns(period, &nobody);
        let (main, far) = frame(&located);
        let whole = self.map_shows_all || far == 0;
        let shown = if whole { coordinates(&located) } else { main };
        let projection = MapProjection::new(&shown, width, height);
        let project = move |longitude: f64, latitude: f64| projection.project(longitude, latitude);
        let boundaries = self.geo.boundaries().clone();
        let routes = data
            .migrations
            .iter()
            .filter(|route| in_period(route.periods, period))
            .cloned()
            .collect::<Vec<_>>();
        let route_count = routes.len();
        let max = located.iter().map(|town| town.2).max().unwrap_or(0);
        // The busiest towns are painted last, on top of the others.
        let mut towns = data
            .places
            .iter()
            .map(|place| (place, place.events_in(period, &nobody)))
            .collect::<Vec<_>>();
        towns.sort_by_key(|(_, events)| *events);
        let points = towns
            .into_iter()
            .filter_map(|(map_place, events)| {
                let (longitude, latitude, approximate) = map_place.point?;
                let (x, y) = project(longitude, latitude);
                if !(0. ..width).contains(&x) || !(0. ..height).contains(&y) {
                    return None;
                }
                let people = map_place.people_in(period).count();
                if period.is_some() && people == 0 {
                    return None;
                }
                let size = point_size(events) * zoom;
                let key = map_place.key.clone();
                let tip = SharedString::from(format!(
                    "{} · {events} événement(s) · {people} personne(s){}",
                    map_place.name,
                    if approximate {
                        " · position approximative"
                    } else {
                        ""
                    }
                ));
                let selected = self.selected_place.as_ref() == Some(&map_place.key);
                let color = if selected {
                    theme::HIGHLIGHT
                } else {
                    heat(events, max)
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
                        .bg(rgb(color).opacity(0.9))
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
                                    format!(
                                        " · {} événement(s)",
                                        map_place.events_in(period, &nobody)
                                    )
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
                [div().child(
                    theme::button("map-export-svg", "Exporter SVG…", false).on_click(
                        cx.listener(|this, _, window, cx| this.prompt_export_map_svg(window, cx)),
                    ),
                )],
            ))
            .when(max > 1, |this| this.child(heat_legend(max)))
            .when(far > 0, |this| {
                let label = if whole {
                    "Cadrer sur l’essentiel".to_string()
                } else {
                    format!("Voir aussi {} au loin", theme::count(far, "ville"))
                };
                this.child(div().flex().child(
                    theme::button("map-frame", label, whole).on_click(cx.listener(|this, _, _, cx| {
                        this.map_shows_all = !this.map_shows_all;
                        cx.notify();
                    })),
                ))
            })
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

    /// Saves the map shown. Like the other shared files, it leaves out people who
    /// may be alive: a town could tell where they live.
    fn prompt_export_map_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = self
            .map_data
            .get_or_init(|| MapData::load(&self.tree, &self.geo));
        let svg = map_svg(
            data,
            self.geo.boundaries(),
            self.map_period,
            self.map_shows_all,
            &probably_living(&self.tree),
        );
        self.prompt_export("carte_des_lieux.svg", window, cx, move |path| {
            services::write_atomically(path, &svg)?;
            Ok(format!(
                "Carte SVG exportée : {} (sans les événements des personnes probablement en vie).",
                path.display()
            ))
        });
    }
}

pub(crate) fn normalize_longitude(longitude: f64) -> f64 {
    let normalized = (longitude + 180.).rem_euclid(360.) - 180.;
    if normalized == -180. && longitude > 0. {
        180.
    } else {
        normalized
    }
}

pub(crate) fn crosses_antimeridian(from_longitude: f64, to_longitude: f64) -> bool {
    (normalize_longitude(to_longitude) - normalize_longitude(from_longitude)).abs() > 180.
}

pub(crate) fn route_segments(from: (f64, f64), to: (f64, f64)) -> Vec<((f64, f64), (f64, f64))> {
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
pub(crate) struct MapProjection {
    min_x: f64,
    max_y: f64,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
}

impl MapProjection {
    pub(crate) fn new(coordinates: &[(f64, f64)], width: f32, height: f32) -> Self {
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

    pub(crate) fn project(self, longitude: f64, latitude: f64) -> (f32, f32) {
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
    use crate::ui::views::place::PlacePerson;

    #[test]
    fn heat_goes_from_blue_through_white_to_red() {
        assert_eq!(heat(1, 400), 0x0000ff);
        assert_eq!(heat(20, 400), 0xffffff);
        assert_eq!(heat(400, 400), 0xff0000);
        // Only towns with one event: all blue, none is a maximum.
        assert_eq!(heat(1, 1), 0x0000ff);
        assert_eq!(heat_marks(400), [1, 20, 400]);
    }

    #[test]
    fn a_few_distant_events_do_not_shrink_the_map() {
        let europe = [(2., 45., 60), (6., 49., 40)];
        let with = |events| [europe.as_slice(), &[(-80., 35., events)]].concat();
        assert_eq!(frame(&europe), (vec![(2., 45.), (6., 49.)], 0));
        assert_eq!(frame(&with(1)), (vec![(2., 45.), (6., 49.)], 1));
        // A branch that settled there is part of the map.
        assert_eq!(frame(&with(30)).0.len(), 3);
        assert_eq!(frame(&[]), (Vec::new(), 0));
    }

    fn town(name: &str, longitude: f64, people: &[(PersonId, usize)]) -> MapPlace {
        MapPlace {
            key: name.into(),
            name: name.into(),
            count: 0,
            labels: Vec::new(),
            point: Some((longitude, 45., false)),
            people: people
                .iter()
                .map(|&(id, events)| PlacePerson {
                    id,
                    events: String::new(),
                    periods: 2,
                    counts: [0, events, 0, 0, 0],
                })
                .collect(),
        }
    }

    #[test]
    fn exported_map_leaves_out_hidden_people() {
        let data = MapData {
            places: vec![
                town("Aurillac", 2.4, &[(1, 9), (2, 1)]),
                town("Metz & Cie", 6.2, &[(1, 1)]),
                town("Secret", 4., &[(2, 5)]),
            ],
            matches: [0; 4],
            migrations: vec![Migration {
                person_id: 2,
                from: (2.4, 45.),
                to: (4., 45.),
                periods: 2,
            }]
            .into(),
        };
        let svg = map_svg(&data, &[], None, false, &HashSet::from([2]));
        assert!(svg.contains("Aurillac · 9 événement(s)"));
        assert!(svg.contains("Metz &amp; Cie"));
        assert!(svg.contains("fill=\"#ff0000\"") && svg.contains("fill=\"#0000ff\""));
        assert!(!svg.contains("Secret") && !svg.contains("stroke-opacity"));
        let all = map_svg(&data, &[], Some(1), false, &HashSet::new());
        assert!(all.contains("Secret") && all.contains("stroke-opacity"));
        // Nothing in the period: still a valid, empty map.
        let empty = map_svg(&data, &[], Some(0), false, &HashSet::new());
        assert!(!empty.contains("<circle") && empty.ends_with("</svg>\n"));
    }

    /// `ARBRE_TEST_BASE=base.db ARBRE_TEST_SVG=carte.svg cargo test map_of_a_real -- --ignored`
    #[test]
    #[ignore]
    fn map_of_a_real_database() {
        let base = std::env::var("ARBRE_TEST_BASE").unwrap();
        let tree = Tree::load(std::path::Path::new(&base)).unwrap();
        let geo = GeoData::load_default().unwrap();
        let data = MapData::load(&tree, &geo);
        let svg = map_svg(
            &data,
            geo.boundaries(),
            None,
            false,
            &probably_living(&tree),
        );
        std::fs::write(std::env::var("ARBRE_TEST_SVG").unwrap(), svg).unwrap();
    }
}
