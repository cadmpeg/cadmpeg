// SPDX-License-Identifier: Apache-2.0
//! Regions with a spline on their boundary.

use super::{block, body, lines, names, regions_between, sketch, Block};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{SketchEntity, SketchGeometry};
use crate::test_support::extrusion::travel;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use std::collections::BTreeSet;

/// Three cells side by side. The middle one ends in a spline that reaches 1.2.
fn cells() -> Vec<SketchEntity> {
    let mut entities = lines(&[
        ("bottom", (0.0, 0.0), (3.0, 0.0)),
        ("right", (3.0, 0.0), (3.0, 1.0)),
        ("last", (3.0, 1.0), (2.0, 1.0)),
        ("next", (1.0, 1.0), (0.0, 1.0)),
        ("left", (0.0, 1.0), (0.0, 0.0)),
        ("first", (1.0, 0.0), (1.0, 1.0)),
        ("second", (2.0, 0.0), (2.0, 1.0)),
    ]);
    let poles = [(2.0, 1.0), (1.5, 1.4), (1.0, 1.0)].map(|(u, v)| Point2::new(u, v));
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let spline = PcurveNurbs::from_lanes(2, knots, poles.to_vec(), None, false).unwrap();
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:curve#spline").unwrap(),
        sketch().id,
        SketchGeometry::Curve(PlanarCurve::Nurbs(spline)),
    ));
    entities
}

/// The regions of a Cut that takes the middle block, which ends at `far`.
fn cut(far: f64) -> Option<Vec<BTreeSet<String>>> {
    let blocks = [
        block(11, [0.0, 1.0], -1.0, 2.0),
        Block {
            y: [0.0, far],
            ..block(12, [1.0, 2.0], -1.0, 2.0)
        },
        block(13, [2.0, 3.0], -1.0, 2.0),
    ];
    let states = [&blocks[..], &[blocks[0], blocks[2]]].map(|blocks| (body(blocks), Vec::new()));
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let regions = regions_between(&cells(), states, &through)?;
    Some(
        regions
            .iter()
            .flat_map(SketchProfileRegion::trimmed_uses)
            .map(|use_| names(std::slice::from_ref(use_)))
            .collect(),
    )
}

#[test]
fn a_region_with_a_spline_side_is_read_from_the_material_over_it() {
    let sides = ["bottom", "first", "second", "spline"];
    let mut shown = cut(1.0).expect("the middle cell");
    shown.sort();
    assert_eq!(shown, sides.map(|side| BTreeSet::from([side.to_owned()])));
}

#[test]
fn material_that_changes_beyond_a_spline_side_refuses_the_region() {
    assert_eq!(cut(3.0), None);
}
