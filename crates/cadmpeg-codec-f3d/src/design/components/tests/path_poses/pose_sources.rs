// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_current_pose_and_a_path_of_one_occurrence_place_it_together() {
    let (mut carriers, mut components) = fixture(1);
    components.get_mut(STREAM).unwrap().roots.insert(
        170,
        ComponentDefinition {
            root_entity: 171,
            context_uuid: guid("00000000-0000-4000-8000-000000000170"),
            name: Some("Spare".to_owned()),
        },
    );
    let saved = pose(EYE, [2.0, 3.0, 5.0]);
    let mut posed = carrier(
        700,
        "00000000-0000-4000-8000-000000000007",
        DesignComponentOccurrencePlacement::Base,
        super::super::DOCUMENT_ROOT,
    );
    posed.current_pose = Some(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: Vec::new().into(),
        transform: Some(saved.try_into().unwrap()),
        superseded: false,
    });
    let mut uninstanced = carrier(
        701,
        "00000000-0000-4000-8000-000000000008",
        DesignComponentOccurrencePlacement::Base,
        171,
    );
    uninstanced.record_index = posed.record_index;
    let name = posed.id.clone();
    carriers.extend([posed, uninstanced]);
    let projection = project(&carriers, &components, &[bare(901, 700, saved)]);
    assert_close(
        world(&projection, &instance(&carriers, &[700])),
        millimetres(saved),
    );
    assert!(has(&projection, F3dLossCode::LocalOccurrenceCurrentPose));
    let id = instance(&carriers, &[700]);
    let placed = projection
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == id)
        .unwrap();
    assert_eq!(
        placed.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str),
        Some(name.as_str())
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrenceCurrentPoseNative
    ));
}
