// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for what the operands of extrudes refer to.

use cadmpeg_ir::design::construction::{InputReference, Relation};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_test_support::losses::charged_kind;

use crate::loss::NxLossCode;
use crate::test_support::decode_prt;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

fn text(direction: &ExtrudeDirection) -> String {
    let direction = match direction {
        ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        } => return format!("profile normal, reversed {reversed}"),
        ExtrudeDirection::Along { direction, .. } => direction,
        other @ ExtrudeDirection::ProfileNormal { .. } => panic!("a stated direction: {other:?}"),
    };
    let [input] = direction.inputs.as_slice() else {
        assert!(direction.inputs.is_empty());
        return "fixed".to_owned();
    };
    assert_eq!(
        input.role.as_ref().map(|role| &role.relation),
        Some(&Relation::Parallel)
    );
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a pick");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick");
    };
    let PickTarget::Entity(TopoName::Generated { index, .. }) = &picks.as_slice()[0].target else {
        panic!("a face");
    };
    format!("face {index:?}, reversed {:?}", input.reversed)
}

#[test]
fn ctc_03_states_the_operands_of_each_extrude() {
    let result = decode_prt(CTC_03.to_vec());
    let mut directions = Vec::new();
    for feature in &result.ir().design.features {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            continue;
        };
        assert_eq!(feature.unstated, None);
        directions.push(text(extrude.direction.as_ref().expect("a direction")));
    }
    directions.sort();
    let mut expected = vec!["face Some(200), reversed Some(true)"];
    expected.extend(["fixed"; 6]);
    expected.extend(["profile normal, reversed true"; 2]);
    assert_eq!(directions, expected);

    let losses = &result.report().losses;
    let charged = |code: NxLossCode| charged_kind(losses, &code.kind());
    assert!(charged(NxLossCode::FeatureExtrudeOperandUnread).is_empty());
    assert!(charged(NxLossCode::FeatureVersionObjectAssumed).is_empty());
    let incomplete = charged(NxLossCode::FeatureConstructionIncomplete);
    assert!(incomplete.iter().all(|loss| !loss.contains("EXTRUDE (")));
}
