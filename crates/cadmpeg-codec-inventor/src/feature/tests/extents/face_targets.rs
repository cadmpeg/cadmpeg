// SPDX-License-Identifier: Apache-2.0
//! Face targets named by an extrusion record.
use super::*;

fn count(extent: &Extent, test: impl Fn(&Termination) -> bool) -> usize {
    let one = |side: &Side| usize::from(test(&side.termination));
    match extent {
        Extent::One(side) | Extent::Symmetric(side) => one(side),
        Extent::Two { first, second } => one(first) + one(second),
    }
}

pub(super) fn native_selected_face_targets(operation: &Operation) -> usize {
    let Operation::Extrude { extent, .. } = operation else {
        return 0;
    };
    count(extent, |term| matches!(term, Termination::ToFace { .. }))
}

pub(super) fn native_face_targets(operation: &Operation) -> usize {
    let Operation::Extrude { origin, extent, .. } = operation else {
        return 0;
    };
    usize::from(
        matches!(origin, ExtrudeOrigin::Plane(target) if target.source == PlaneSource::FaceSurface),
    ) + count(
        extent,
        |term| matches!(term, Termination::ToPlane(target) if target.source == PlaneSource::FaceSurface),
    )
}

/// Asserts that `feature` extrudes one side from its profile plane to the
/// native face of `face`, which `source` selects.
#[track_caller]
pub(super) fn assert_native_face_termination(
    feature: &Operation,
    face: &PmDcFeatureProperty,
    source: crate::feature::operation::FaceSelection,
) {
    let (extent, start) = extrude_definition(feature);
    assert!(matches!(start, ExtrudeOrigin::ProfilePlane));
    let Extent::One(side) = extent else {
        panic!("one-sided extrusion")
    };
    let Termination::ToFace {
        native,
        source: selected,
    } = &side.termination
    else {
        panic!("native face termination")
    };
    assert_eq!(*native, face.id());
    assert_eq!(*selected, source);
    assert_eq!(native_selected_face_targets(feature), 1);
    assert_eq!(native_face_targets(feature), 0);
}
