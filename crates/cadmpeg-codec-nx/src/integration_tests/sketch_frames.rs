// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the coordinate systems that place sketches.

use cadmpeg_ir::design::construction::{InputReference, InputRole, Relation, Subject};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_test_support::losses::charged_kind;

use crate::loss::NxLossCode;
use crate::test_support::{decode_prt, timeline_features};

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

#[test]
fn ctc_03_sketches_lie_on_their_coordinate_systems() {
    let result = decode_prt(CTC_03.to_vec());
    let design = &result.ir().design;
    let features = timeline_features(design);
    let place = |id| features.iter().position(|feature| feature.id == id);
    for sketch in &design.sketches {
        let SketchPlane::Placed(plane) = &sketch.plane else {
            panic!("a placed sketch");
        };
        let [input] = plane.inputs.as_slice() else {
            panic!("one input");
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("a selection");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("a named coordinate system of {}", sketch.id);
        };
        let [pick] = picks.as_slice() else {
            panic!("one pick");
        };
        let PickTarget::Datum { feature, part } = &pick.target else {
            panic!("a datum: {:?}", pick.target);
        };
        let role = InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        };
        assert_eq!((input.role.as_ref(), part), (Some(&role), &None));
        let datum = place(feature.clone()).expect("the datum is a feature");
        assert_eq!(features[datum].name.as_deref(), Some("DATUM_CSYS"));
        assert!(Some(datum) < place(sketch.owner.clone()));
    }
    assert_eq!(design.sketches.len(), 21);
    // Off-plane external reference entities are excluded rather than charged as unprojected.
    let partly_read = features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Sketch(_)))
        .filter(|feature| feature.unstated == Some(Unstated::Members))
        .count();
    assert_eq!(partly_read, 0);
    assert_eq!(
        charged_kind(
            &result.report().losses,
            &NxLossCode::SketchDesignUnprojected.kind()
        )
        .len(),
        0
    );
    assert_eq!(
        charged_kind(
            &result.report().losses,
            &NxLossCode::SketchConstraintsUnread.kind()
        ),
        ["The decoder does not read every constraint or dimension of the 19 NX sketch(es)."]
    );
    assert!(!design.sketch_constraints.is_empty());
}
