// SPDX-License-Identifier: Apache-2.0
//! Points of one sketch that store the same persistent identity.

use super::super::sketches::validate_sketch_geometry_identities;
use super::findings_of;
use crate::design::test_support::sketch_point_draft;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointRecordForm,
};

/// The number of findings about two points of the sketch 40 that store the
/// identity 5, with the record indices `records` and the incident curves `curves`.
fn findings(records: [u32; 2], curves: [&[u32]; 2]) -> usize {
    let mut native = F3dNative::default();
    for ((ordinal, record), curves) in (0..).zip(records).zip(curves) {
        let id = format!("f3d:Design/BulkStream.dat:sketch-point#{ordinal}");
        let mut draft = sketch_point_draft(id, record);
        draft.owner_reference = Some(40);
        draft.record_form = SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(5).unwrap(),
            SketchPointClosure::Selector0State0,
            Some(2),
            0.0,
        );
        draft.companion.incident_curves = curves.to_vec();
        native
            .sketch_points
            .push(SketchPoint::try_from(draft).unwrap());
    }
    findings_of(&native, validate_sketch_geometry_identities).len()
}

#[test]
fn two_points_of_a_sketch_can_store_one_persistent_identity() {
    for curves in [
        [&[90][..], &[90]],
        [&[90, 91], &[91, 92]],
        [&[90], &[90, 91]],
    ] {
        assert_eq!(findings([70, 71], curves), 0, "{curves:?}");
        assert_eq!(findings([70, 70], curves), 1, "{curves:?}");
    }
}
