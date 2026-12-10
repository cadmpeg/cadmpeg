// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::work_constructions::construction_reference;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut, DesignWorkPlaneReference,
    DesignWorkPlaneTransform,
};
use crate::records::identity::ReferenceRun;
use crate::records::placement_construction::{DesignPlacementConstruction, PlacementReference};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn plane(members: Vec<u32>, frame_reference: Option<u32>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#406"),
        DesignFeatureKind::WorkPlane,
        406,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 430;
            draft.paired_byte_offset = 430;
            draft.reference_count_offset = 235;
            draft.reference_members = ReferenceRun::unlocated(members);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let DesignScopePayloadMut::WorkPlane(slot) = scope.payload_mut() {
        *slot = Some(DesignWorkPlaneTransform {
            work_plane_transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
            work_plane_transform_offset: 0,
            reference: frame_reference.map(|work_plane_reference| DesignWorkPlaneReference {
                work_plane_reference,
                work_plane_reference_offset: 0,
            }),
            work_plane_construction: None,
            input_selections: None,
        });
    }
    scope
}

fn placement(record_index: u64, extra_offset: Option<u32>) -> DesignPlacementConstruction {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../test_support/placement_construction/extra-scalar-v14.json"
    ))
    .unwrap();
    let mut placement: DesignPlacementConstruction =
        json::from_value(fixture["native"].clone()).unwrap();
    placement.id = format!("{STREAM}:design-placement-construction#{record_index}");
    placement.record_index = record_index;
    placement.fields.extra_offset = Some(match extra_offset {
        Some(target) => {
            let mut encoding = vec![1];
            encoding.extend_from_slice(&target.to_le_bytes());
            encoding.extend_from_slice(&[0; 6]);
            PlacementReference::new(0, encoding).unwrap()
        }
        None => PlacementReference::null(),
    });
    placement
}

#[test]
fn a_frame_without_a_reference_takes_the_extra_offset_of_its_first_placement() {
    let scope = plane(vec![407, 410, 415, 420, 429], None);
    assert_eq!(
        construction_reference(&scope, &[placement(407, Some(429))]),
        Some(429)
    );
}

#[test]
fn a_frame_reference_wins_over_the_placement() {
    let scope = plane(vec![407, 410, 415, 420, 429], Some(429));
    assert_eq!(
        construction_reference(&scope, &[placement(407, Some(500))]),
        Some(429)
    );
    assert_eq!(construction_reference(&scope, &[]), Some(429));
}

#[test]
fn a_frame_without_a_reference_and_without_one_first_placement_has_none() {
    let scope = plane(vec![407, 410, 415, 420, 429], None);
    assert_eq!(construction_reference(&scope, &[]), None);
    assert_eq!(
        construction_reference(
            &scope,
            &[placement(407, Some(429)), placement(410, Some(429))]
        ),
        None
    );
    assert_eq!(
        construction_reference(&scope, &[placement(410, Some(429))]),
        None
    );
    assert_eq!(
        construction_reference(&scope, &[placement(407, None)]),
        None
    );
    let mut foreign = placement(407, Some(429));
    foreign.id = "f3d:Other/BulkStream.dat:design-placement-construction#407".to_owned();
    assert_eq!(construction_reference(&scope, &[foreign]), None);
}
