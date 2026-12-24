// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::scalar::{Angle, Length};
use std::f64::consts::FRAC_PI_2;

const TOLERANCE: f64 = 1.0e-6;
const RADII: [f64; 2] = [1.0, 25.0];
/// Largest rounding of a point of the test sketches, in millimetres.
const ROUNDING_MM: f64 = 1.0e-12;
/// Offset of a rounded tangent line from its circle, as a share of the radius.
const TANGENT_ROUNDING: f64 = 32.0 * f64::EPSILON;

fn sketch() -> Sketch {
    Sketch {
        id: SketchId::mint("synthetic:test:id#tangent-cuts").unwrap(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }
}

fn entity(name: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        sketch().id,
        geometry,
    )
}

fn line(name: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity {
    entity(
        name,
        SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
    )
}

fn circle(radius: f64) -> SketchEntity {
    entity(
        "circle",
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap()).unwrap(),
    )
}

fn quarter_arc(radius: f64) -> SketchEntity {
    entity(
        "arc",
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(radius).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(FRAC_PI_2).unwrap(),
        )
        .unwrap(),
    )
}

fn boundary_use(entity: &SketchEntity, range: [f64; 2]) -> SketchProfileBoundaryUse {
    SketchProfileBoundaryUse {
        entity: entity.id().clone(),
        parameter_range: DirectedParameterRange::new(range).unwrap(),
        reversed: false,
    }
}

/// The data of `entities` with `crossing` as the one computed crossing.
fn data_with_crossing(entities: &[SketchEntity], crossing: (f64, f64)) -> TrimmedSketchData {
    let mut data = TrimmedSketchData::build(&sketch(), entities, TOLERANCE).unwrap();
    let others = data.points.split_off(data.ends.start);
    data.points = vec![Point2::new(crossing.0, crossing.1)];
    data.points.extend(others);
    data.ends = 1..1 + data.ends.len();
    data
}

/// The points at which the pieces of a curve state their starts.
fn stated_starts(data: &TrimmedSketchData, index: usize) -> Vec<Point2> {
    data.pieces(index)
        .unwrap()
        .iter()
        .map(|piece| data.curves[index].1.point_at(piece.stated[0]).unwrap())
        .collect()
}

#[test]
fn a_tangent_line_is_cut_at_the_end_of_the_arc() {
    for radius in RADII {
        let top = radius * (1.0 - TANGENT_ROUNDING);
        let left = -2.0 * radius;
        let entities = [
            line("base", (left, 0.0), (radius, 0.0)),
            quarter_arc(radius),
            line("top", (2.0 * radius, top), (left, top)),
            line("side", (left, top), (left, 0.0)),
        ];
        let end = TrimmedCurve::from_entity(&entities[1])
            .and_then(|arc| arc.endpoints())
            .unwrap()[1];
        let data = TrimmedSketchData::build(&sketch(), &entities, TOLERANCE).unwrap();
        assert!(
            data.points[..data.ends.start].iter().any(|crossing| {
                let off = point_distance(*crossing, end);
                off > 1.0e-8 && off < EPS_CUT_MM
            }),
            "the computed crossing misses the arc end"
        );

        let outer = [
            boundary_use(&entities[0], [0.0, 1.0]),
            boundary_use(&entities[1], [0.0, FRAC_PI_2]),
            boundary_use(&entities[2], [0.5, 1.0]),
            boundary_use(&entities[3], [0.0, 1.0]),
        ];
        let region = trimmed_sketch_region(&sketch(), &entities, &outer, &[], TOLERANCE).unwrap();
        assert_eq!(region.outer.len(), 4);
        let fragment = region.outer[2].fragment.as_ref().unwrap();
        assert_eq!((fragment.index, fragment.count), (1, 2));
        let [start, last] = fragment.ends.unwrap().map(FinitePoint2::get);
        assert!(
            point_distance(start, end) <= ROUNDING_MM,
            "radius {radius}: {start:?} is not {end:?}"
        );
        assert!(point_distance(last, Point2::new(left, top)) <= ROUNDING_MM);
    }
}

#[test]
fn both_tangent_curves_are_cut_at_the_end_of_a_third_curve() {
    for radius in RADII {
        let entities = [
            circle(radius),
            line("tangent", (2.0 * radius, radius), (-2.0 * radius, radius)),
            line("spoke", (0.0, 0.0), (0.0, radius)),
        ];
        let data = data_with_crossing(&entities, (1.0e-7 * radius, radius));
        let end = Point2::new(0.0, radius);
        let on_circle = stated_starts(&data, 0);
        let on_line = stated_starts(&data, 1);
        assert_eq!((on_circle.len(), on_line.len()), (2, 2));
        assert!(point_distance(on_circle[0], end) <= ROUNDING_MM);
        assert!(point_distance(on_line[1], end) <= ROUNDING_MM);
    }
}

#[test]
fn a_circle_cut_moves_back_across_the_parameter_start() {
    for radius in RADII {
        let below = -1.0e-7 * radius;
        let entities = [
            circle(radius),
            line("tangent", (radius, -radius), (radius, radius)),
            line("spoke", (0.0, 0.0), (radius, below)),
            line("opposite", (0.0, 0.0), (-radius, 0.0)),
        ];
        let data = data_with_crossing(&entities, (radius, -below));
        let pieces = data.pieces(0).unwrap();
        assert_eq!(pieces.len(), 2);
        assert!(pieces[0].from > 0.0 && pieces[0].stated[0] < 0.0);
        assert_eq!(pieces[1].stated[1], pieces[0].stated[0] + TAU);
        let start = stated_starts(&data, 0)[0];
        assert!(point_distance(start, Point2::new(radius, below)) <= ROUNDING_MM);
    }
}

#[test]
fn the_nearest_of_several_ends_gives_the_cut() {
    for radius in RADII {
        let entities = [
            circle(radius),
            line("tangent", (2.0 * radius, radius), (-2.0 * radius, radius)),
            line("far", (radius, radius), (-4.0e-6, radius)),
            line("near", (0.0, radius), (-radius, radius)),
        ];
        let data = data_with_crossing(&entities, (1.0e-7 * radius, radius));
        assert_eq!(
            data.stated_crossing(data.points[0]),
            Point2::new(0.0, radius)
        );
    }
}

#[test]
fn a_transverse_crossing_keeps_its_point() {
    let overshoot = [
        line("base", (-1.0, 0.0), (1.0, 0.0)),
        line("slant", (-1.0, -1.0), (3.0e-6, 3.0e-6)),
    ];
    let beside = [
        line("base", (-1.0, 0.0), (1.0, 0.0)),
        line("across", (0.0, -1.0), (0.0, 1.0)),
        line("stop", (5.0e-6, 1.0), (5.0e-6, 0.0)),
    ];
    for entities in [&overshoot[..], &beside[..]] {
        let data = data_with_crossing(entities, (0.0, 0.0));
        assert_eq!(data.stated_crossing(data.points[0]), data.points[0]);
        assert_eq!(data.pieces(0).unwrap()[0].stated, [0.0, 0.5]);
    }
}

#[test]
fn a_tangent_line_is_cut_at_the_end_of_a_spline() {
    let spline = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(1.0, 0.0),
            Point2::new(1.0, 1.0),
            Point2::new(0.0, 1.0),
        ],
        None,
        false,
    )
    .unwrap();
    let entities = [
        entity("spline", SketchGeometry::Curve(PlanarCurve::Nurbs(spline))),
        line("tangent", (2.0, 1.0), (-2.0, 1.0)),
    ];
    let data = data_with_crossing(&entities, (2.0e-6, 1.0 - 1.0e-12));
    let cut = stated_starts(&data, 1)[1];
    assert!(point_distance(cut, Point2::new(0.0, 1.0)) <= ROUNDING_MM);
}
