// SPDX-License-Identifier: Apache-2.0
//! Regions beside a spline or an elliptical arc.

use super::idle_regions::cut_between;
use super::{
    block, body, edge_sample, lines, sketch, AsmHistoricalTopology, SketchEntity, SketchEntityId,
    SketchGeometry,
};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalFaceSample, HistoricalFaceSurface, SharedHistoricalNurbsSurface,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength, UnitVector2};
use std::collections::BTreeSet;
use std::f64::consts::PI;

/// A spline and half an ellipse over the line from (1, 1) to (2, 1).
fn arches() -> [SketchGeometry; 2] {
    let spline = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(1.0, 1.0),
            Point2::new(1.5, 1.6),
            Point2::new(2.0, 1.0),
        ],
        None::<Vec<f64>>,
        false,
    )
    .unwrap();
    let ellipse = PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(1.5, 1.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [0.5, 0.3].map(|radius| PositiveLength::new(radius).unwrap()),
        range: Some([0.0, PI].map(|angle| Angle::new(angle).unwrap())),
    };
    [PlanarCurve::Nurbs(spline), ellipse].map(SketchGeometry::Curve)
}

/// Three cells side by side, the middle one under `arch`.
fn cells_under(arch: SketchGeometry) -> Vec<SketchEntity> {
    let mut entities = lines(&[
        ("bottom", (0.0, 0.0), (3.0, 0.0)),
        ("right", (3.0, 0.0), (3.0, 1.0)),
        ("last-top", (3.0, 1.0), (2.0, 1.0)),
        ("first-top", (1.0, 1.0), (0.0, 1.0)),
        ("left", (0.0, 1.0), (0.0, 0.0)),
        ("first", (1.0, 0.0), (1.0, 1.0)),
        ("second", (2.0, 0.0), (2.0, 1.0)),
    ]);
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:curve#arch").unwrap(),
        sketch().id,
        arch,
    ));
    entities
}

fn region(curves: &[&str]) -> BTreeSet<String> {
    curves.iter().map(|curve| (*curve).to_owned()).collect()
}

/// Gives the block 12 the wall under the spline of [`arches`] in place of its
/// wall at y 1.
fn bulge(topology: &mut AsmHistoricalTopology, [bottom, top]: [f64; 2]) {
    const WALL: i64 = 12_004;
    const EDGES: [(i64, i64); 2] = [(12_501, 12_516), (12_506, 12_518)];
    let poles = [(1.0, 1.0), (1.5, 1.6), (2.0, 1.0)];
    let rows = poles.map(|(x, y)| [bottom, top].map(|z| Point3::new(x, y, z)).to_vec());
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(rows.to_vec(), None),
        false,
    )
    .unwrap();
    topology
        .surface_planes
        .retain(|plane| plane.surface != WALL + 300);
    topology.face_samples.push(AsmHistoricalFaceSample {
        face: WALL,
        surface: HistoricalFaceSurface::Nurbs(SharedHistoricalNurbsSurface(surface.into())),
        reversed: false,
    });
    for ((cap_edge, wall_edge), z) in EDGES.into_iter().zip([bottom, top]) {
        for coedge in &mut topology.coedge_topology {
            if coedge.edge == wall_edge {
                coedge.edge = cap_edge;
            }
        }
        topology
            .curve_axes
            .retain(|axis| axis.curve != cap_edge + 100);
        let interior = Point3::new(1.5, 1.3, z);
        topology
            .edge_samples
            .push(edge_sample(cap_edge, interior, None));
    }
}

const ARCHED: [&str; 4] = ["arch", "bottom", "first", "second"];

/// The part of the middle cell under the arch lies over air.
#[test]
fn a_cut_shows_a_region_beside_a_curve_that_is_no_line_and_no_arc() {
    for arch in arches() {
        let states = [
            body(&[block(10, [0.0, 3.0], -1.0, 2.0)]),
            body(&[
                block(11, [0.0, 1.0], -1.0, 2.0),
                block(12, [2.0, 3.0], -1.0, 2.0),
            ]),
        ];
        assert_eq!(
            cut_between(&cells_under(arch), states, None),
            Some((vec![region(&ARCHED)], 0))
        );
    }
}

/// The Cut takes a block with a spline wall. The area between the arch and the
/// line under it is a region of its own.
#[test]
fn a_spline_wall_bounds_the_material_that_a_cut_removes() {
    let [arch, _] = arches();
    let mut entities = cells_under(arch);
    entities.extend(lines(&[("middle-top", (2.0, 1.0), (1.0, 1.0))]));
    let outer = [
        block(11, [0.0, 1.0], -1.0, 2.0),
        block(13, [2.0, 3.0], -1.0, 2.0),
    ];
    let mut full = body(&[outer[0], block(12, [1.0, 2.0], -1.0, 2.0), outer[1]]);
    let regions = [
        region(&["bottom", "first", "middle-top", "second"]),
        region(&["arch", "middle-top"]),
    ];
    let shown = |full: &AsmHistoricalTopology| {
        cut_between(&entities, [full.clone(), body(&outer)], None)
            .map(|(shown, _)| shown.into_iter().collect::<BTreeSet<_>>())
    };
    assert_eq!(shown(&full), None);
    bulge(&mut full, [-1.0, 2.0]);
    assert_eq!(shown(&full), Some(BTreeSet::from(regions)));
}

#[test]
fn a_cut_leaves_a_region_beside_a_curve_that_is_no_line_and_no_arc() {
    for arch in arches() {
        let states = [
            body(&[block(10, [0.0, 3.0], -1.0, 2.0)]),
            body(&[block(11, [1.0, 3.0], -1.0, 2.0)]),
        ];
        let first = region(&["bottom", "first", "first-top", "left"]);
        assert_eq!(
            cut_between(&cells_under(arch), states, None),
            Some((vec![first], 0))
        );
    }
}

/// The first cell lies over air.
#[test]
fn rings_that_name_a_spline_or_an_ellipse_rule_out_a_region_over_air() {
    for arch in arches() {
        let states = [
            body(&[block(10, [1.0, 3.0], -1.0, 2.0)]),
            body(&[block(12, [2.0, 3.0], -1.0, 2.0)]),
        ];
        assert_eq!(
            cut_between(&cells_under(arch), states, Some((&ARCHED, &["left"]))),
            Some((vec![region(&ARCHED)], 1))
        );
    }
}
