// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion component mirrors: one across an origin plane, and one whose
//! source component lost one of its two nested components before the mirror.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::assembly::MirrorComponents;
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picked, Picks, StepRef};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{decode, EditableDecodeResult};
use crate::loss::F3dLossCode;

const OUTER_MIRROR: &str = "7284026e-3689-4cdb-908d-6df9ac4761f9";
const INNER_MIRROR: &str = "601f1223-9b43-49dc-88d8-05099dbf5b20";
const INNER_TWO_MIRROR: &str = "2ab07a8d-2cae-478c-b882-d256cff3fb76";

#[test]
fn a_component_mirror_leaves_the_copy_of_a_removed_component_out_of_the_product() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/mirror_component_with_removed_child.f3d").to_vec(),
    );
    let suppressed = |guid: &str| {
        let mut named = result
            .ir()
            .model
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.id.as_str().ends_with(guid));
        let occurrence = named.next().expect("a mirrored occurrence");
        assert!(named.next().is_none());
        occurrence.suppressed
    };
    assert_eq!(suppressed(OUTER_MIRROR), None);
    assert_eq!(suppressed(INNER_TWO_MIRROR), None);
    assert_eq!(suppressed(INNER_MIRROR), Some(true));
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(
                |loss| loss.code == F3dLossCode::FeatureDerivedInstanceUnplacedSuppressed.kind()
            )
            .count(),
        1
    );
}

fn mirrors(result: &EditableDecodeResult) -> Vec<(&Feature, &MirrorComponents)> {
    result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::MirrorComponents(mirror) => Some((feature, mirror.as_ref())),
            _ => None,
        })
        .collect()
}

fn sole(picks: &Picks<cadmpeg_ir::design::selection::Ordered>) -> &Picked {
    let Picks::Named(picks) = picks else {
        panic!("named picks")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    pick
}

/// Check the one mirror of `result`: the keys that end the ids of its seed
/// and its copy, and the x of its plane. Returns the target of the plane.
fn sole_mirror(result: &EditableDecodeResult, seed: &str, copy: &str, x: f64) -> PickTarget {
    let mirrors = mirrors(result);
    let [(feature, mirror)] = mirrors.as_slice() else {
        panic!("one component mirror")
    };
    assert!(feature.component.is_none(), "the root holds the mirror");
    let picked = sole(&mirror.seeds.picks);
    assert_eq!(picked.target, PickTarget::Component);
    let Some(PickContext::Occurrence(path)) = &picked.context else {
        panic!("the seed names an occurrence")
    };
    let [step] = path.0.as_slice() else {
        panic!("a top-level seed")
    };
    let StepRef::Occurrence(occurrence) = &step.occurrence else {
        panic!("a step names an occurrence")
    };
    assert!(occurrence.as_str().ends_with(seed));
    let [placed] = mirror.results.as_slice() else {
        panic!("one result")
    };
    assert!(placed.occurrence.as_str().ends_with(copy));
    assert!(placed.orientation.is_none());
    let plane = mirror.plane.resolved.as_ref().expect("the mirror plane");
    assert_eq!(plane.origin.get(), Point3::new(x, 0.0, 0.0));
    assert_eq!(*plane.normal.as_raw(), Vector3::new(1.0, 0.0, 0.0));
    let [input] = mirror.plane.inputs.as_slice() else {
        panic!("one plane input")
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("the plane input picks")
    };
    assert!(!result.report().losses.iter().any(|loss| loss.code
        == F3dLossCode::FeatureDerivedInstanceContextTransformAssumed.kind()
        || loss.code == F3dLossCode::FeatureMirrorPlaneFrameAssumed.kind()));
    sole(&selection.picks).target.clone()
}

#[test]
fn a_component_mirror_across_an_origin_plane_states_its_seed_and_its_copy() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/mirror_component_origin_plane.f3d").to_vec());
    let plane = sole_mirror(
        &result,
        "e5b0e24b-e89e-4452-90d4-8e3ae86f3e42",
        "a24910d2-62de-40a6-a67a-d012a753ce73",
        0.0,
    );
    assert_eq!(
        plane,
        PickTarget::Principal {
            entity: cadmpeg_ir::design::selection::PrincipalEntity::YzPlane,
            container: None,
        }
    );
}

#[test]
fn a_component_mirror_leaves_the_copies_of_nested_components_as_placements() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/mirror_component_with_removed_child.f3d").to_vec(),
    );
    let plane = sole_mirror(
        &result,
        "77058b0c-463c-4f3c-a43c-03e30b7d0afc",
        OUTER_MIRROR,
        50.0,
    );
    let PickTarget::Datum { feature, .. } = plane else {
        panic!("the plane is a work plane")
    };
    assert!(feature.as_str().ends_with(":646"));
    assert!(result.ir().design.features.iter().any(|feature| matches!(
        &feature.definition.operation,
        FeatureOperation::Place(place)
            if place.occurrence.as_str().ends_with(INNER_TWO_MIRROR)
    )));
}
