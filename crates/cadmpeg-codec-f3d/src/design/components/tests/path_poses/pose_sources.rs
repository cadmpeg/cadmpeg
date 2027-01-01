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
        last_operation_record_index: None,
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
        placed
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(name.as_str())
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrenceCurrentPoseNative
    ));
}

#[test]
fn every_path_to_a_carrier_out_of_range_is_counted() {
    const FAR: f64 = 1.0e307;
    let (mut carriers, components) = fixture(1);
    let sub = u32::try_from(SUB_MODULE).unwrap();
    let leaf = u32::try_from(LEAF).unwrap();
    let mut far = carrier(
        SUB_MODULE,
        "00000000-0000-4000-8000-000000000005",
        placed(3, pose(EYE, [FAR, 0.0, 0.0])),
        101,
    );
    far.component_record_index = SUB_COMPONENT;
    *carriers
        .iter_mut()
        .find(|carrier| carrier.record_index == sub)
        .unwrap() = far;
    let elements = [(159, Kind::Component), (LEAF, Kind::Occurrence)];
    let paths = [900, 901].map(|carrier| path(carrier, &elements, pose(EYE, [0.0, 2.0, 0.0])));
    let bodies = BTreeSet::new();
    let sources = super::super::super::LocalComponentSources {
        scopes: &[],
        occurrences: &carriers,
        paths: &paths,
        components: &components,
        body_bindings: &[],
        bodies: Some(&bodies),
        hidden_bodies: None,
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    };
    let mut projector = super::super::super::Projector::new(&sources);
    projector.place_root_contained_carriers();
    projector.attach_root_occurrences();
    projector.expand_nested_carriers();
    projector.apply_path_poses();
    assert_eq!(
        projector.path_poses.unresolved,
        paths.iter().map(|path| path.id.as_str()).collect()
    );
    assert_eq!(projector.path_poses.unresolved.count(), 2);
    let projection = project(&carriers, &components, &paths);
    let id = instance(&carriers, &[100, sub, leaf]);
    assert!(projection.occurrences.iter().all(|item| item.id != id));
    for code in [
        F3dLossCode::LocalOccurrenceUnplaced,
        F3dLossCode::LocalOccurrencePathPoseUnresolved,
    ] {
        assert!(has(&projection, code), "{code:?}");
    }
}
