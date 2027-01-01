//! Tests de ui::views::tools, extraits du module inline.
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
