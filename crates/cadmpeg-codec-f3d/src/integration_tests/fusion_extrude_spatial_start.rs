// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a 5 mm Extrude of a closed loop that lies at z 7,
//! over the root XY plane of its Sketch.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SpatialCurve};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::geometry::InlineCurve;

use crate::test_support::design_facts::{scalar, sole_operation, wire};

const EPS_HEIGHT: f64 = 1.0e-6;

/// Checks the start offset of the Extrude and the heights of its body over the
/// curves that it selects.
fn assert_starts_over_the_curves(bytes: &'static [u8], offset: Option<f64>) {
    let result = super::corpus_decode(bytes);
    let ir = result.ir();
    let mut extrudes = ir.design.features.iter().filter_map(|feature| {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            return None;
        };
        Some(extrude)
    });
    let extrude = extrudes.next().expect("the Extrude");
    assert!(extrudes.next().is_none());

    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("named picks: {extrude:?}")
    };
    assert_eq!(picks.as_slice().len(), 4, "{extrude:?}");
    let heights = picks.as_slice().iter().map(|pick| {
        let PickTarget::SpatialSketchEntity(id) = &pick.target else {
            panic!("a curve of a spatial Sketch: {pick:?}")
        };
        let entity = ir
            .design
            .spatial_sketch_entities
            .iter()
            .find(|entity| entity.id == *id)
            .expect("the picked curve");
        let EntityDefinition::Free(SpatialCurve::Bounded(curve)) = &entity.definition else {
            panic!("a bounded curve: {entity:?}")
        };
        let InlineCurve::Line(line) = &curve.carrier else {
            panic!("a line: {entity:?}")
        };
        line.origin().get().z
    });
    for height in heights {
        assert!((height - 7.0).abs() < EPS_HEIGHT, "{height}");
    }
    let Some(ExtrudeDirection::Along { direction, .. }) = &extrude.direction else {
        panic!("a fixed direction: {extrude:?}")
    };
    let along = direction.resolved.expect("the resolved direction");
    assert!((along.as_raw().z - 1.0).abs() < EPS_HEIGHT, "{along:?}");

    let neutral = wire(ir);
    let origin = &sole_operation(&neutral, "extrude", &result.report().losses)["origin"];
    match offset {
        Some(offset) => {
            assert_eq!(origin["kind"], "offset", "{origin}");
            assert!((scalar(&neutral, &origin["value"]) - offset).abs() < EPS_HEIGHT);
        }
        None => assert_eq!(origin["kind"], "profile_plane", "{origin}"),
    }

    let start = 7.0 + offset.unwrap_or_default();
    let (low, high) = ir
        .geometry
        .points
        .iter()
        .map(|point| point.position().get().z)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), z| {
            (low.min(z), high.max(z))
        });
    assert!((low - start).abs() < EPS_HEIGHT, "{low}");
    assert!((high - (start + 5.0)).abs() < EPS_HEIGHT, "{high}");
}

#[test]
fn an_extrude_of_a_loop_off_the_plane_of_its_sketch_starts_at_the_loop() {
    assert_starts_over_the_curves(
        include_bytes!("../../../../corpus/f3d/extrude_spatial_off_plane.f3d"),
        None,
    );
}

#[test]
fn a_start_offset_of_a_loop_off_the_plane_of_its_sketch_is_measured_from_the_loop() {
    assert_starts_over_the_curves(
        include_bytes!("../../../../corpus/f3d/extrude_spatial_off_plane_offset_start.f3d"),
        Some(2.0),
    );
}
