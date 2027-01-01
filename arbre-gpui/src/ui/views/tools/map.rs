use std::collections::HashMap;

use gpui::{Context, Div, PathBuilder, SharedString, canvas, div, point, prelude::*, px, rgb};

use gpui_component::tooltip::Tooltip;

use crate::geo::GeoMatch;
use crate::ui::GenealogyApp;
use crate::ui::theme;
use crate::ui::views::place::{LocatedPlace, MapPlace, in_period, map_places, period_bit};
use crate::view_model::{extract_year, raw_place_counts};

#[derive(Clone)]
struct Migration {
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
    coordinates: Vec<(f64, f64)>,
}

impl GenealogyApp {
    pub(in crate::ui) fn map_view(&self, cx: &mut Context<Self>) -> Div {
        let data = self.map_data.get_or_init(|| self.load_map_data());
        let [exact, approximate, ambiguous, not_found] = data.matches;
        let zoom = self.graph_zoom(super::super::ViewMode::Map);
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
