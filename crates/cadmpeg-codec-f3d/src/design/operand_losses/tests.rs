// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;

use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::report::loss::LossNote;

use super::OperandOwners;
use crate::loss::F3dLossCode;
use crate::record_ids::neutral_feature_id;
use crate::test_support::history::{bounded_face_member, operand_group_wire};

const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
const OTHER_STREAM_FACE: &str = "f3d:Design/Other.dat:design-face-operand#110";

fn about(subject: &str) -> LossNote {
    F3dLossCode::FeatureFaceRecipeOwnNameAssumed
        .note(format!("operand {subject}: assumed."))
        .about(subject)
}

#[test]
fn a_loss_about_an_operand_states_the_feature_of_its_scope() {
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#42",
        DesignFeatureKind::Extrude,
        42,
    )
    .unwrap();
    let group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, 42, &[110])).unwrap();
    let face = bounded_face_member(100, 110, 0);
    let mut other = bounded_face_member(100, 110, 0);
    other.id = OTHER_STREAM_FACE.into();
    let feature = neutral_feature_id(&scope).as_str().to_owned();
    let notes = [
        about(&face.id),
        about(GROUP),
        about(&face.id).with_entity("f3d:model:feature#7"),
        about("f3d:Design/BulkStream.dat:design-face-operand#111"),
        about(OTHER_STREAM_FACE),
    ];
    let messages = notes.each_ref().map(|note| note.message.clone());
    let stated = |timeline: &HashSet<String>| {
        let mut losses = notes.clone();
        OperandOwners {
            scopes: std::slice::from_ref(&scope),
            timeline_scopes: timeline,
            groups: std::slice::from_ref(&group),
            faces: &[face.clone(), other.clone()],
        }
        .state_features(&mut losses);
        assert_eq!(losses.each_ref().map(|loss| loss.message.clone()), messages);
        losses.map(|loss| loss.entity)
    };
    let held = Some("f3d:model:feature#7".to_owned());
    assert_eq!(
        stated(&HashSet::from([scope.id.clone()])),
        [
            Some(feature.clone()),
            Some(feature),
            held.clone(),
            None,
            None
        ]
    );
    assert_eq!(stated(&HashSet::new()), [None, None, held, None, None]);
}
