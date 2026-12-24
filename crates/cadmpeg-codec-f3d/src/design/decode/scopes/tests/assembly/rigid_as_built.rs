// SPDX-License-Identifier: Apache-2.0
//! The 257-byte rigid `As-built` scope: no reference table entries, no
//! parameter owners, and two wide operand-path locators.

use super::compact_wide::{push_header, push_marked, push_wide_operand_path};
use crate::test_support::lp_utf16;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::ops::shared::JointMotion;

#[test]
fn compact_placement_as_built_projects_a_slider_with_resolved_paths() {
    assert_compact_placement(5, false, None);
}

#[test]
fn legacy_placement_as_built_projects_a_slider_with_an_ordinary_locator() {
    assert_compact_placement(4, true, None);
}

#[test]
fn compact_as_built_empty_properties_shift_the_locator_and_owner_run() {
    assert_compact_placement(4, true, Some(&[70, 72, 73, 75, 50, 53, 56, 59, 76]));
    assert_compact_placement(5, true, Some(&[70, 72, 73, 75, 76, 77, 50, 53, 56, 59, 78]));
}

fn assert_compact_placement(
    joint_version: u32,
    ordinary_locator: bool,
    shifted_table: Option<&[u32]>,
) {
    use crate::design::assembly::{project_assembly_joints_with_paths, AS_BUILT_SCOPE_TYPE_GUID};
    use crate::design::components::paths::LocalOccurrencePaths;
    use crate::design::components::ComponentInserts;
    use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::design::decode::scopes::parameter_scope::parse_parameter_scope;
    use crate::layout::assembly_as_built_scope_381_403_prefix as shifted;
    use crate::layout::assembly_wide_operand_path_identity_locator as wide;
    use crate::metastream::IndexedRecordOffsets;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    use crate::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    use crate::records::feature::joint_motion::{DesignJointLimitLanes, DesignJointMotion};
    use crate::records::feature::scope::DesignScopePayloadMut;
    use crate::records::feature::scope_joint::OperandContainer;
    use crate::records::identity::Located;
    use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::Occurrence;
    use cadmpeg_ir::transform::Transform;

    let mut bytes = Vec::new();
    push_header(&mut bytes, b"405", 10);
    bytes.extend_from_slice(&[0; 10]);
    if shifted_table.is_some() {
        bytes[shifted::PROPERTY_PRESENCE] = shifted::PROPERTY_PRESENCE_VALUE;
        bytes.extend_from_slice(&shifted::PROPERTY_COUNT_VALUE.to_le_bytes());
    }
    push_marked(&mut bytes, 70);
    push_marked(&mut bytes, 71);
    let owner_count_offset = bytes.len();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    push_marked(&mut bytes, 64);
    push_marked(&mut bytes, 67);
    push_marked(&mut bytes, 9);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    let members: &[u32] = if let Some(table) = shifted_table {
        table
    } else if ordinary_locator {
        &[70, 72, 73, 75, 76, 50, 53, 56, 59]
    } else {
        &[70, 72, 73, 50, 53, 56, 59]
    };
    bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for &member in members {
        push_marked(&mut bytes, member);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, "As-built");
    push_ordinary_tail(&mut bytes, true, false);
    let scope_length = bytes.len();
    push_header(&mut bytes, b"262", 10);
    bytes.extend_from_slice(&[0; 19]);

    for (index, guid) in [
        (64, "11111111-1111-1111-1111-111111111111"),
        (67, "66666666-6666-6666-6666-666666666666"),
    ] {
        push_header(&mut bytes, b"283", index);
        bytes.extend_from_slice(&[0; 10]);
        if ordinary_locator && index == 64 {
            push_marked(&mut bytes, 75);
            bytes.push(0);
            let mut rows = Transform::identity().rows();
            rows[0][3] = 2.5;
            for value in rows.iter().flatten() {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        } else {
            bytes.extend_from_slice(&[0, 1]);
        }
        bytes.push(0);
        push_marked(&mut bytes, 10);
        push_marked(&mut bytes, index + 2);
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        let mut envelope = Vec::new();
        push_wide_operand_path(&mut envelope, index, 10, guid);
        bytes.extend_from_slice(&envelope[wide::LEN..]);
    }
    push_header(&mut bytes, b"300", 74);
    let records = IndexedRecordOffsets::build(&bytes);
    let mut scope = parse_parameter_scope(
        &bytes,
        &records,
        10,
        &"405".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
    .expect("As-built scope");
    scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
    assert_eq!(
        scope.paired_byte_offset(),
        u64::try_from(scope_length).unwrap()
    );

    let owners: Vec<_> = [(50, 1.0), (53, 2.0), (56, 3.0), (59, 0.0)]
        .into_iter()
        .zip(0_u32..)
        .map(|((index, value), ordinal)| {
            let byte_offset = 1000 + u64::from(ordinal) * 200;
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{byte_offset}"),
                byte_offset,
                frame_length: 103,
                class_tag: "321".to_owned().try_into().unwrap(),
                record_index: index,
                scope_record_index: 10,
                local_ordinal: ordinal,
                evaluated_value: value,
                evaluated_value_offset: byte_offset + 40,
                parameter_record_index: index + 1,
                owned_ordinal: ordinal,
                variant: None,
                companion_record_index: index + 2,
            })
            .unwrap()
        })
        .collect();
    let locator_type = "2E3AC990-483D-4A55-8662-C064B976A957";
    let mut types = crate::design::decode::meta::StreamTypes::from_iter([
        (9, (JOINT_TYPE_GUID, joint_version)),
        (10, (AS_BUILT_SCOPE_TYPE_GUID, 1)),
        (64, (locator_type, 3)),
        (65, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
        (67, (locator_type, 3)),
        (68, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
    ]);
    let read = |bytes: &[u8], types: &crate::design::decode::meta::StreamTypes<'_>| {
        crate::test_support::with_decode_context(|ctx| {
            exact_assembly_alignment_with_types(ctx, bytes, &records, &scope, &owners, types)
                .unwrap()
        })
    };
    let alignment = read(&bytes, &types).expect("compact placement alignment");
    assert_eq!(
        alignment
            .additional_owner_run
            .as_ref()
            .unwrap()
            .count
            .offset,
        u64::try_from(owner_count_offset).unwrap(),
    );
    assert!(alignment.angle().abs() < f64::EPSILON);
    assert!(alignment
        .offset()
        .into_iter()
        .zip([1.0, 2.0, 3.0])
        .all(|(actual, expected)| (actual - expected).abs() < f64::EPSILON));
    let paths = alignment.operand_path_refs().unwrap();
    assert_eq!(paths.map(|path| path.record_index), [65, 68]);
    assert_eq!(
        alignment
            .operand_frames()
            .unwrap()
            .map(|frame| frame.reference_record_index),
        [if ordinary_locator { 75 } else { 64 }, 67]
    );

    if shifted_table.is_some() {
        let mut bad_property_count = bytes.clone();
        bad_property_count[shifted::PROPERTY_COUNT] = 1;
        assert!(read(&bad_property_count, &types).is_none());
    }
    types.remove(&9);
    assert!(read(&bytes, &types).is_none());

    let mut occurrences = [(100, paths[0]), (101, paths[1])].map(|(index, path)| {
        DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
            id: format!("f3d:Design/BulkStream.dat:design-component-occurrence#{index}"),
            class_tag: "271".to_owned().try_into().unwrap(),
            record_index: index,
            byte_offset: 3000 + u64::from(index) * 300,
            component_record_index: u64::from(index) + 3,
            component_guid: path.identity_guids()[0].value.clone(),
            occurrence_guid: path.occurrence_guids()[0].value.clone(),
            placement: DesignComponentOccurrencePlacement::Base,
            owner_entity: 1,
        })
        .unwrap()
    });
    let DesignScopePayloadMut::AsBuilt(slot) = scope.payload_mut() else {
        panic!("As-built alignment slot");
    };
    *slot = Some(alignment);
    if ordinary_locator {
        use crate::design::components::{project_local_components, LocalComponentSources};
        use crate::design::decode::components::{ComponentDefinition, StreamComponents};
        use crate::records::xref::XrefCurrentPose;

        let mut rows = Transform::identity().rows();
        rows[0][3] = 4.0;
        occurrences[0].current_pose = Some(XrefCurrentPose {
            carrier_record_index: 400,
            frame_bytes: Vec::new().into(),
            transform: Some(rows.try_into().unwrap()),
            superseded: false,
        });
        let root = ComponentDefinition {
            root_entity: 1,
            context_uuid: "77777777-7777-7777-7777-777777777777"
                .to_owned()
                .try_into()
                .unwrap(),
            name: None,
        };
        let roots = std::iter::once((1, root))
            .chain(occurrences.iter().map(|carrier| {
                (
                    carrier.component_record_index,
                    ComponentDefinition {
                        root_entity: carrier.component_record_index,
                        context_uuid: carrier.component_guid.clone(),
                        name: None,
                    },
                )
            }))
            .collect();
        let components = [(
            "f3d:Design/BulkStream.dat".into(),
            StreamComponents {
                roots,
                root_component: Some(1),
                ..Default::default()
            },
        )]
        .into();
        let model = project_local_components(&LocalComponentSources {
            scopes: std::slice::from_ref(&scope),
            occurrences: &occurrences,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&Default::default()),
            hidden_bodies: None,
            limits: Default::default(),
        })
        .unwrap();
        let placed = model
            .occurrences
            .iter()
            .find(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(occurrences[0].id.as_str())
            })
            .unwrap();
        assert!((placed.transform.unwrap().rows()[0][3] - 40.0).abs() < f64::EPSILON);
    }
    let motion = DesignJointMotion {
        id: "f3d:Design/BulkStream.dat:design-joint-motion#4000".into(),
        activation: None,
        joint_record_index: 9,
        joint_byte_offset: 2900,
        motion_record_index: 200,
        motion_byte_offset: 4000,
        freedoms: vec![Located {
            value: 8,
            offset: 4092,
        }],
        entry_words: Vec::new(),
        lanes: Vec::new(),
        lanes_malformed: false,
        instances: Vec::new(),
        limits: Some(DesignJointLimitLanes {
            flags_offset: 2931,
            first_flag: 0,
            second_flag: 0,
            maximum: 0.0,
            minimum: 0.0,
            values_offset: 2943,
            rest: None,
            rest_malformed: false,
        }),
    };
    let model_occurrences: [Occurrence; 2] = occurrences.each_ref().map(|carrier| {
        let mut occurrence = Occurrence::new(
            crate::record_ids::neutral_component_occurrence_id(&carrier.occurrence_guid),
            ProductDefinitionId::mint("f3d:model:product-definition#1").unwrap(),
            Some(Transform::identity()),
        );
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(carrier.id.clone());
        occurrence
    });
    let project = |motions: &[DesignJointMotion], projected: &[Occurrence]| {
        let scopes = std::slice::from_ref(&scope);
        project_assembly_joints_with_paths(
            scopes,
            &occurrences,
            &ComponentInserts::default(),
            motions,
            &LocalOccurrencePaths::new(&occurrences, &[], &[], projected, scopes),
            &[],
        )
    };
    let refused = project(std::slice::from_ref(&motion), &model_occurrences[..1]);
    assert!(refused.joints.is_empty());
    assert_eq!(
        crate::test_support::loss_codes(&refused.losses),
        [crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()],
    );
    for (codes, kind) in [
        (&[8][..], JointMotion::Slider { axis: FrameAxis::Z }),
        (
            &[2, 7],
            JointMotion::PinSlot {
                axis: FrameAxis::Z,
                slide: FrameAxis::Y,
            },
        ),
    ] {
        let projected = project(&[freed(&motion, codes)], &model_occurrences);
        let [joint] = projected.joints.as_slice() else {
            panic!("one As-built joint");
        };
        let motion = joint.motion();
        assert_eq!(motion.kind, kind);
        assert!(motion
            .offset
            .iter()
            .zip([10.0, 20.0, 30.0])
            .all(|(actual, expected)| (actual.get() - expected).abs() < f64::EPSILON));
        assert!(joint.connectors.iter().zip(&occurrences).all(|(connector, expected)| {
            matches!(&connector.operand.container, OperandContainer::Occurrence { occurrence, .. }
                if occurrence == &crate::record_ids::neutral_component_occurrence_id(&expected.occurrence_guid))
        }));
        let expected_x = if ordinary_locator { 25.0 } else { 0.0 };
        assert!((joint.connectors[0].frame.rows()[0][3] - expected_x).abs() < f64::EPSILON);
        assert_eq!(
            crate::test_support::loss_codes(&projected.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()],
        );
    }
    // Two translations are no joint kind.
    let unmapped = project(&[freed(&motion, &[6, 7])], &model_occurrences);
    assert!(unmapped.joints.is_empty());
    assert_eq!(
        crate::test_support::loss_codes(&unmapped.losses),
        [crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()],
    );
    assert!(project(&[], &model_occurrences).joints.is_empty());
}

/// `motion` with the freedom `codes` in place of its own.
fn freed(
    motion: &crate::records::feature::joint_motion::DesignJointMotion,
    codes: &[u32],
) -> crate::records::feature::joint_motion::DesignJointMotion {
    let offset = motion.freedoms[0].offset;
    crate::records::feature::joint_motion::DesignJointMotion {
        freedoms: codes
            .iter()
            .map(|&value| crate::records::identity::Located { value, offset })
            .collect(),
        ..motion.clone()
    }
}

/// The nil GUID, an empty reference table, no history state and the
/// `As-built` kind.
fn push_as_built_kind_without_references(bytes: &mut Vec<u8>) {
    lp_utf16(bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(bytes, "As-built");
}

fn push_ordinary_tail(bytes: &mut Vec<u8>, additional_reference: bool, wide_field: bool) {
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 15]);
    push_marked(bytes, 80);
    if additional_reference {
        push_marked(bytes, 83);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes.extend_from_slice(&0.5_f64.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    push_marked(bytes, 81);
    if wide_field {
        bytes.push(1);
    }
    bytes.extend_from_slice(&[0; 2]);
    push_marked(bytes, 82);
    bytes.extend_from_slice(&[0; 2]);
}

/// A 257-byte rigid as-built scope (record 10) whose operand
/// locators are records 64 and 67, then its paired header, the two wide
/// operand paths and the next header.
fn rigid_as_built_stream() -> Vec<u8> {
    let mut bytes = Vec::new();
    push_header(&mut bytes, b"405", 10);
    bytes.resize(22, 0);
    push_marked(&mut bytes, 70);
    bytes.resize(37, 0);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    push_marked(&mut bytes, 64);
    push_marked(&mut bytes, 67);
    push_marked(&mut bytes, 9);
    push_as_built_kind_without_references(&mut bytes);
    push_ordinary_tail(&mut bytes, false, false);
    assert_eq!(bytes.len(), 257);
    push_header(&mut bytes, b"262", 10);
    bytes.resize(257 + 30, 0);
    push_wide_operand_path(&mut bytes, 64, 10, "11111111-1111-1111-1111-111111111111");
    // The second operand names a different construction record.
    let second = bytes.len();
    push_wide_operand_path(&mut bytes, 67, 10, "66666666-6666-6666-6666-666666666666");
    bytes[second + 57..second + 61].copy_from_slice(&901_u32.to_le_bytes());
    push_header(&mut bytes, b"300", 71);
    bytes
}

#[test]
fn rigid_as_built_scope_reads_its_two_wide_operand_paths_without_owners() {
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    let bytes = rigid_as_built_stream();
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let class_tag = crate::records::references::DesignClassTag::try_from("405".to_owned()).unwrap();
    let mut scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        &bytes, &records, 10, &class_tag, 0,
    )
    .unwrap()
    .expect("a scope with an empty reference table");
    assert_eq!(
        scope.kind(),
        crate::records::feature::scope::DesignFeatureKind::AsBuilt
    );
    assert_eq!(scope.frame_length(), 257);
    assert_eq!(scope.reference_members().len(), 0);
    // Class tags are per-file dynamic values: the same scope under other tags
    // is the same rigid form, and the kind and frame length identify it.
    let mut retagged = bytes.clone();
    retagged[4..7].copy_from_slice(b"328");
    retagged[257 + 4..257 + 7].copy_from_slice(b"264");
    let retagged_records = crate::metastream::IndexedRecordOffsets::build(&retagged);
    let retagged_class =
        crate::records::references::DesignClassTag::try_from("328".to_owned()).unwrap();
    let retagged_scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        &retagged,
        &retagged_records,
        10,
        &retagged_class,
        0,
    )
    .unwrap()
    .expect("the rigid form under other class tags");
    assert_eq!(retagged_scope.frame_length(), 257);
    assert_eq!(retagged_scope.reference_members().len(), 0);
    // The empty table is read only for the `As-built` kind.
    let mut other = bytes.clone();
    let kind_at = other
        .windows(4)
        .position(|window| window == [b'A', 0, b's', 0])
        .expect("the kind name");
    other[kind_at] = b'B';
    let other_records = crate::metastream::IndexedRecordOffsets::build(&other);
    assert!(
        crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            &other,
            &other_records,
            10,
            &class_tag,
            0,
        )
        .unwrap()
        .is_none()
    );
    scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();

    let locator = "2E3AC990-483D-4A55-8662-C064B976A957";
    let types = crate::design::decode::meta::StreamTypes::from_iter([
        (64, (locator, 5)),
        (65, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
        (67, (locator, 5)),
        (68, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
    ]);
    let alignment = crate::test_support::with_decode_context(|ctx| {
        exact_assembly_alignment_with_types(ctx, &bytes, &records, &scope, &[], &types)
    })
    .unwrap()
    .expect("rigid as-built alignment");
    assert_eq!(alignment.angle(), 0.0);
    assert_eq!(alignment.offset(), [0.0; 3]);
    let frames = alignment
        .operand_frames()
        .expect("identity frames at the flags");
    assert!(
        frames
            .iter()
            .all(|frame| frame.transform.rows()
                == cadmpeg_ir::transform::Transform::identity().rows())
    );
    let paths = alignment.operand_path_refs().expect("both operand paths");
    assert_eq!(
        paths.map(|path| path.occurrence_guids()[0].value.as_str().to_owned()),
        [
            "11111111-1111-1111-1111-111111111111".to_owned(),
            "66666666-6666-6666-6666-666666666666".to_owned()
        ]
    );
}

#[test]
fn rigid_group_operand_in_the_root_component_takes_its_current_pose() {
    use crate::design::components::{project_local_components, LocalComponentSources};
    use crate::design::decode::components::{ComponentDefinition, StreamComponents};
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    use crate::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    use crate::records::feature::scope::DesignScopePayloadMut;
    use crate::records::xref::XrefCurrentPose;

    let bytes = rigid_as_built_stream();
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let class_tag = crate::records::references::DesignClassTag::try_from("405".to_owned()).unwrap();
    let mut scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        &bytes, &records, 10, &class_tag, 0,
    )
    .unwrap()
    .unwrap();
    scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
    let locator = "2E3AC990-483D-4A55-8662-C064B976A957";
    let types = crate::design::decode::meta::StreamTypes::from_iter([
        (64, (locator, 5)),
        (65, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
        (67, (locator, 5)),
        (68, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
    ]);
    let alignment = crate::test_support::with_decode_context(|ctx| {
        exact_assembly_alignment_with_types(ctx, &bytes, &records, &scope, &[], &types)
    })
    .unwrap()
    .unwrap();
    let DesignScopePayloadMut::AsBuilt(slot) = scope.payload_mut() else {
        panic!("As-built alignment slot");
    };
    *slot = Some(alignment.clone());
    let paths = alignment.operand_path_refs().unwrap();
    // The second carrier is in the root component (entity 1). `first_owner`
    // is the entity that contains the first carrier, and `posed` states
    // whether a component path stores its current pose.
    let project = |first_owner: u64, posed: bool| {
        let mut occurrences =
            [(100, paths[0], first_owner), (101, paths[1], 1)].map(|(index, path, owner)| {
                DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                    id: format!("f3d:Design/BulkStream.dat:design-component-occurrence#{index}"),
                    class_tag: "271".to_owned().try_into().unwrap(),
                    record_index: index,
                    byte_offset: 3000 + u64::from(index) * 300,
                    component_record_index: u64::from(index) + 3,
                    component_guid: path.identity_guids()[0].value.clone(),
                    occurrence_guid: path.occurrence_guids()[0].value.clone(),
                    placement: DesignComponentOccurrencePlacement::Base,
                    owner_entity: owner,
                })
                .unwrap()
            });
        if posed {
            let mut rows = cadmpeg_ir::transform::Transform::identity().rows();
            rows[0][3] = 4.0;
            occurrences[0].current_pose = Some(XrefCurrentPose {
                carrier_record_index: 400,
                frame_bytes: Vec::new().into(),
                transform: Some(rows.try_into().unwrap()),
                superseded: false,
            });
        }
        let root = ComponentDefinition {
            root_entity: 1,
            context_uuid: "77777777-7777-7777-7777-777777777777"
                .to_owned()
                .try_into()
                .unwrap(),
            name: None,
        };
        let roots = std::iter::once((1, root))
            .chain(occurrences.iter().map(|carrier| {
                (
                    carrier.component_record_index,
                    ComponentDefinition {
                        root_entity: carrier.component_record_index,
                        context_uuid: carrier.component_guid.clone(),
                        name: None,
                    },
                )
            }))
            .collect();
        let components = [(
            "f3d:Design/BulkStream.dat".into(),
            StreamComponents {
                roots,
                root_component: Some(1),
                ..Default::default()
            },
        )]
        .into();
        let model = project_local_components(&LocalComponentSources {
            scopes: std::slice::from_ref(&scope),
            occurrences: &occurrences,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&Default::default()),
            hidden_bodies: None,
            limits: Default::default(),
        })
        .unwrap();
        let x = model
            .occurrences
            .iter()
            .find(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(occurrences[0].id.as_str())
            })
            .unwrap()
            .transform
            .unwrap()
            .rows()[0][3];
        let codes = crate::test_support::loss_codes(&model.losses);
        let applied = codes.contains(&crate::loss::F3dLossCode::LocalOccurrenceCurrentPose.kind());
        let native =
            codes.contains(&crate::loss::F3dLossCode::LocalOccurrenceCurrentPoseNative.kind());
        assert_eq!(applied, posed && !native);
        (x, applied)
    };
    let (x, applied) = project(1, true);
    assert!((x - 40.0).abs() < f64::EPSILON);
    assert!(applied);
    // The first carrier inside the second carrier's component keeps its
    // stored placement.
    let (x, applied) = project(104, true);
    assert!(x.abs() < f64::EPSILON);
    assert!(!applied);
    let (x, applied) = project(1, false);
    assert!(x.abs() < f64::EPSILON);
    assert!(!applied);
}

/// A 268-byte rigid group of three members (record 10, class tags 328/264)
/// whose locators are records 64, 67, and 73.
fn three_member_rigid_group_stream() -> Vec<u8> {
    let mut bytes = Vec::new();
    push_header(&mut bytes, b"328", 10);
    bytes.resize(22, 0);
    push_marked(&mut bytes, 70);
    bytes.resize(37, 0);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    push_marked(&mut bytes, 64);
    push_marked(&mut bytes, 67);
    push_marked(&mut bytes, 73);
    push_marked(&mut bytes, 9);
    push_as_built_kind_without_references(&mut bytes);
    push_ordinary_tail(&mut bytes, false, false);
    assert_eq!(bytes.len(), 268);
    push_header(&mut bytes, b"264", 10);
    bytes.resize(268 + 30, 0);
    push_wide_operand_path(&mut bytes, 64, 10, "11111111-1111-1111-1111-111111111111");
    for (locator, construction, guid) in [
        (67, 901_u32, "66666666-6666-6666-6666-666666666666"),
        (73, 902_u32, "77777777-7777-7777-7777-777777777777"),
    ] {
        let start = bytes.len();
        push_wide_operand_path(&mut bytes, locator, 10, guid);
        bytes[start + 57..start + 61].copy_from_slice(&construction.to_le_bytes());
    }
    push_header(&mut bytes, b"300", 77);
    bytes
}

#[test]
fn rigid_group_reads_every_member_after_its_first_two() {
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::records::feature::assembly::{
        DesignAssemblyOperandQualifier, TYPED_OCCURRENCE_PATH_TYPE_GUID,
    };
    let bytes = three_member_rigid_group_stream();
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let class_tag = crate::records::references::DesignClassTag::try_from("328".to_owned()).unwrap();
    let mut scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        &bytes, &records, 10, &class_tag, 0,
    )
    .unwrap()
    .expect("a three-member rigid group");
    assert_eq!(scope.frame_length(), 268);
    assert_eq!(scope.reference_members().len(), 0);
    // The empty table's count sits 11 bytes past a two-member group's.
    let mut moved = scope.clone();
    assert!(moved
        .try_edit(|draft| draft.reference_count_offset = 153)
        .is_err());
    assert!(moved
        .try_edit(|draft| draft.reference_count_offset = 164)
        .is_ok());
    scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();

    let locator = "2E3AC990-483D-4A55-8662-C064B976A957";
    let types = [64, 67, 73]
        .into_iter()
        .flat_map(|index| {
            [
                (index, (locator, 5)),
                (index + 1, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
            ]
        })
        .collect::<crate::design::decode::meta::StreamTypes<'_>>();
    let alignment = crate::test_support::with_decode_context(|ctx| {
        exact_assembly_alignment_with_types(ctx, &bytes, &records, &scope, &[], &types)
    })
    .unwrap()
    .expect("rigid group alignment");
    let paths = alignment
        .operand_path_refs()
        .expect("the first two members");
    assert_eq!(
        paths.map(|path| path.occurrence_guids()[0].value.as_str().to_owned()),
        [
            "11111111-1111-1111-1111-111111111111".to_owned(),
            "66666666-6666-6666-6666-666666666666".to_owned()
        ]
    );
    let [third] = alignment.additional_members.as_slice() else {
        panic!("one member after the first two");
    };
    let DesignAssemblyOperandQualifier::OccurrencePath { path } = &third.qualifier else {
        panic!("an occurrence path");
    };
    assert_eq!(
        path.occurrence_guids()[0].value.as_str(),
        "77777777-7777-7777-7777-777777777777"
    );
    assert_eq!(
        third.frame.transform.rows(),
        cadmpeg_ir::transform::Transform::identity().rows()
    );

    // A locator count that disagrees with the frame length is no rigid group.
    let mut miscounted = bytes.clone();
    miscounted[37..41].copy_from_slice(&2_u32.to_le_bytes());
    let miscounted_records = crate::metastream::IndexedRecordOffsets::build(&miscounted);
    assert!(
        crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            &miscounted,
            &miscounted_records,
            10,
            &class_tag,
            0,
        )
        .unwrap()
        .is_none()
    );
}

fn typed_rigid_group_stream() -> Vec<u8> {
    fn reference(bytes: &mut Vec<u8>, target: u32) {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(target).to_le_bytes());
        bytes.extend_from_slice(&36_u32.to_le_bytes());
        bytes.extend_from_slice(b"11111111-2222-3333-4444-555555555555");
        bytes.extend_from_slice(&[0; 2]);
    }
    let ordinary = three_member_rigid_group_stream();
    let mut bytes = ordinary[..22].to_vec();
    reference(&mut bytes, 70);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    for index in [64, 67, 73, 9] {
        reference(&mut bytes, index);
    }
    push_as_built_kind_without_references(&mut bytes);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 15]);
    reference(&mut bytes, 80);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0_f64.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    reference(&mut bytes, 81);
    bytes.extend_from_slice(&[0; 2]);
    reference(&mut bytes, 82);
    bytes.extend_from_slice(&[0; 2]);
    assert_eq!(bytes.len(), 435 + 51 * 3);
    bytes.extend_from_slice(&ordinary[268..]);
    bytes
}

#[test]
fn typed_rigid_group_closes_with_its_stored_count_and_reference_width() {
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    let bytes = typed_rigid_group_stream();
    let class = "328".to_owned().try_into().unwrap();
    let parse = |bytes: &[u8]| {
        let records = crate::metastream::IndexedRecordOffsets::build(bytes);
        crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            bytes, &records, 10, &class, 0,
        )
        .unwrap()
    };
    let mut scope = parse(&bytes).unwrap();
    scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
    assert_eq!(scope.frame_length(), 588);
    assert!(scope.reference_members().is_empty());
    let layout =
        crate::records::feature::scope_layout::RigidGroupLayout::for_scope(&scope).unwrap();
    assert_eq!(
        (layout.members, layout.first_reference, layout.stride),
        (3, 81, 51)
    );
    let types = [64, 67, 73]
        .into_iter()
        .flat_map(|index| {
            [
                (index, ("2E3AC990-483D-4A55-8662-C064B976A957", 5)),
                (index + 1, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
            ]
        })
        .collect();
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let alignment = crate::test_support::with_decode_context(|ctx| {
        exact_assembly_alignment_with_types(ctx, &bytes, &records, &scope, &[], &types)
    })
    .unwrap()
    .unwrap();
    assert!(alignment.operand_path_refs().is_some());
    assert_eq!(alignment.additional_members.len(), 1);
    for at in [77, 81, 81 + 49, 588 - 196 + 19] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert!(parse(&bad).is_none(), "mutation at {at}");
    }
    for length in [587, 589] {
        let mut bad = bytes.clone();
        if length == 587 {
            bad.remove(587);
        } else {
            bad.insert(588, 0);
        }
        assert!(parse(&bad).is_none());
    }
}

#[test]
fn typed_rigid_group_takes_the_alternate_prologue() {
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::layout::assembly_alternate_rigid_group_prefix as prefix;
    use crate::layout::assembly_rigid_as_built_scope as canonical;
    use crate::layout::assembly_typed_alternate_rigid_group_prefix as typed_alternate;
    use crate::layout::assembly_typed_rigid_group_scope as typed;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    let mut bytes = typed_rigid_group_stream();
    let mut prologue = vec![0; prefix::PATHLESS_LOCATOR_REFERENCE - prefix::ZERO_RUN_8];
    prologue[prefix::PROPERTY_BLOCK_PRESENCE - prefix::ZERO_RUN_8] =
        prefix::PROPERTY_BLOCK_PRESENCE_VALUE;
    bytes.splice(
        prefix::ZERO_RUN_8..canonical::PATHLESS_LOCATOR_REFERENCE,
        prologue,
    );
    let shift = prefix::PATHLESS_LOCATOR_REFERENCE - canonical::PATHLESS_LOCATOR_REFERENCE;
    let class = "328".to_owned().try_into().unwrap();
    let parse = |bytes: &[u8]| {
        let records = crate::metastream::IndexedRecordOffsets::build(bytes);
        crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            bytes, &records, 10, &class, 0,
        )
        .unwrap()
    };
    let mut scope = parse(&bytes).unwrap();
    scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
    assert_eq!(scope.frame_length(), 439 + 51 * 3);
    assert!(scope.reference_members().is_empty());
    let layout =
        crate::records::feature::scope_layout::RigidGroupLayout::for_scope(&scope).unwrap();
    assert_eq!(
        (
            layout.members,
            layout.pathless_reference,
            layout.count_at,
            layout.first_reference,
            layout.stride,
            layout.empty_table,
        ),
        (
            3,
            typed_alternate::PATHLESS_LOCATOR_REFERENCE,
            typed_alternate::LOCATOR_COUNT,
            typed_alternate::FIRST_LOCATOR_REFERENCE,
            51,
            typed::REFERENCE_COUNT + shift + 51,
        )
    );
    let types = [64, 67, 73]
        .into_iter()
        .flat_map(|index| {
            [
                (index, ("2E3AC990-483D-4A55-8662-C064B976A957", 5)),
                (index + 1, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
            ]
        })
        .collect();
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let alignment = crate::test_support::with_decode_context(|ctx| {
        exact_assembly_alignment_with_types(ctx, &bytes, &records, &scope, &[], &types)
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        alignment
            .operand_path_refs()
            .unwrap()
            .map(|path| path.link().locator_record_index),
        [64, 67]
    );
    assert_eq!(alignment.additional_members.len(), 1);
    for at in [
        prefix::LEADING_BLOCK_PRESENCE,
        prefix::PROPERTY_BLOCK_PRESENCE,
        prefix::PROPERTY_COUNT,
        prefix::ZERO_SEPARATOR,
        typed_alternate::ZERO_RUN_8,
        typed_alternate::PATHLESS_LOCATOR_REFERENCE,
        typed_alternate::ZERO_RUN_77,
        typed_alternate::LOCATOR_COUNT,
        typed_alternate::FIRST_LOCATOR_REFERENCE,
        typed_alternate::SECOND_LOCATOR_REFERENCE,
    ] {
        let mut bad = bytes.clone();
        bad[at] ^= 2;
        assert!(parse(&bad).is_none(), "mutation at {at}");
    }
    let end = 439 + 51 * 3;
    let mut short = bytes.clone();
    short.remove(end - 1);
    assert!(parse(&short).is_none());
    let mut long = bytes.clone();
    long.insert(end, 0);
    assert!(parse(&long).is_none());
}

#[test]
fn rigid_group_tail_selects_between_equal_frame_lengths() {
    use crate::records::feature::scope_layout::RigidGroupLayout;
    for (frame, members) in [(541, 2), (1051, 12)] {
        let layout = RigidGroupLayout::new(frame, 196).unwrap();
        assert_eq!((layout.members, layout.first_reference), (members, 85));
    }
    assert_eq!(RigidGroupLayout::new(537, 196).unwrap().first_reference, 81);
    assert!(RigidGroupLayout::new(540, 196).is_none());
    assert_eq!(RigidGroupLayout::new(741, 76).unwrap().members, 46);
    assert_eq!(RigidGroupLayout::new(741, 196).unwrap().members, 6);
    assert_eq!(RigidGroupLayout::new(537, 88).unwrap().members, 26);
    assert_eq!(RigidGroupLayout::new(537, 196).unwrap().members, 2);
    assert_eq!(RigidGroupLayout::new(269, 88).unwrap().members, 2);
    assert_eq!(RigidGroupLayout::new(269, 77).unwrap().members, 3);
    assert_eq!(RigidGroupLayout::new(279, 76).unwrap().members, 4);
    assert_eq!(RigidGroupLayout::new(258, 77).unwrap().members, 2);
    assert_eq!(RigidGroupLayout::new(268, 87).unwrap().members, 2);
}

#[test]
fn rigid_group_lengths_and_dynamic_classes_do_not_select_owner_generations() {
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    for members in [13_u32, 17, 19] {
        let mut bytes = rigid_as_built_stream();
        bytes.truncate(bytes.len() - 11);
        let mut references = Vec::new();
        for ordinal in 0..members - 2 {
            push_marked(&mut references, 73 + 3 * ordinal);
        }
        bytes.splice(63..63, references);
        bytes[4..7].copy_from_slice(b"283");
        bytes[37..41].copy_from_slice(&members.to_le_bytes());
        let length = 235 + 11 * usize::try_from(members).unwrap();
        bytes[length + 4..length + 7].copy_from_slice(b"264");
        let mut locators = vec![64, 67];
        for ordinal in 0..members - 2 {
            let locator = 73 + 3 * ordinal;
            locators.push(locator);
            push_wide_operand_path(
                &mut bytes,
                locator,
                10,
                "77777777-7777-7777-7777-777777777777",
            );
        }
        push_header(&mut bytes, b"300", 5000);
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let class = "283".to_owned().try_into().unwrap();
        let mut scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            &bytes, &records, 10, &class, 0,
        )
        .unwrap()
        .unwrap();
        scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
        assert_eq!(scope.frame_length(), u64::try_from(length).unwrap());
        assert!(!crate::design::assembly::placement_ordered_as_built_scope(
            &scope
        ));
        let types = locators
            .into_iter()
            .map(u64::from)
            .flat_map(|index| {
                [
                    (index, ("2E3AC990-483D-4A55-8662-C064B976A957", 5)),
                    (index + 1, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
                ]
            })
            .collect();
        let alignment = crate::test_support::with_decode_context(|ctx| {
            exact_assembly_alignment_with_types(ctx, &bytes, &records, &scope, &[], &types)
        })
        .unwrap()
        .unwrap();
        assert_eq!(alignment.angle(), 0.0);
        assert_eq!(alignment.offset(), [0.0; 3]);
        assert!(alignment.owners.is_empty());
        assert!(alignment.additional_owner_run.is_none());
        assert_eq!(
            alignment.additional_members.len(),
            usize::try_from(members - 2).unwrap()
        );
    }
}

#[test]
fn ordinary_rigid_group_zero_tag_uses_exact_tail_length() {
    use crate::layout::ordinary_rigid_group_tail_76 as short;
    use crate::records::feature::scope_layout::OrdinaryRigidGroupTail;
    let mut tail = Vec::new();
    push_ordinary_tail(&mut tail, false, false);
    assert!(OrdinaryRigidGroupTail::read(&tail).is_some());
    tail.push(0);
    assert!(OrdinaryRigidGroupTail::read(&tail).is_none());
    tail.pop();
    tail.insert(short::PREVIOUS_HISTORY_STATE_ID, 0);
    let layout = OrdinaryRigidGroupTail::read(&tail).unwrap();
    assert_eq!(
        layout.previous_history,
        short::PREVIOUS_HISTORY_STATE_ID + 1
    );
    tail.push(0);
    assert!(OrdinaryRigidGroupTail::read(&tail).is_none());
}

#[test]
fn ordinary_rigid_group_tail_checks_its_references_and_zero_fields() {
    use crate::layout::assembly_alternate_rigid_group_prefix as prefix;
    use crate::layout::assembly_rigid_as_built_scope as canonical;
    let parse = |bytes: &[u8]| {
        let records = crate::metastream::IndexedRecordOffsets::build(bytes);
        let class = "405".to_owned().try_into().unwrap();
        crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            bytes, &records, 10, &class, 0,
        )
        .unwrap()
    };
    for ((tail_length, frame_length, references, zero_tail), alternate) in [
        (76, 257, vec![19, 50, 63], 74),
        (77, 258, vec![19, 50, 64], 75),
        (87, 268, vec![19, 30, 61, 74], 85),
        (88, 269, vec![19, 30, 61, 75], 86),
    ]
    .into_iter()
    .flat_map(|case| {
        [false, true]
            .into_iter()
            .map(move |alternate| (case.clone(), alternate))
    }) {
        let mut bytes = rigid_as_built_stream();
        let mut tail = Vec::new();
        push_ordinary_tail(
            &mut tail,
            tail_length >= 87,
            tail_length == 77 || tail_length == 88,
        );
        assert_eq!(tail.len(), tail_length);
        bytes.splice(canonical::SCOPE_TAIL..canonical::LEN, tail);
        let shift = if alternate {
            let mut prologue = vec![0; prefix::PATHLESS_LOCATOR_REFERENCE - prefix::ZERO_RUN_8];
            prologue[prefix::PROPERTY_BLOCK_PRESENCE - prefix::ZERO_RUN_8] =
                prefix::PROPERTY_BLOCK_PRESENCE_VALUE;
            bytes.splice(
                prefix::ZERO_RUN_8..canonical::PATHLESS_LOCATOR_REFERENCE,
                prologue,
            );
            prefix::PATHLESS_LOCATOR_REFERENCE - canonical::PATHLESS_LOCATOR_REFERENCE
        } else {
            0
        };
        let tail_at = canonical::SCOPE_TAIL + shift;
        let mut scope = parse(&bytes).unwrap();
        scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
        assert_eq!(
            scope.frame_length(),
            frame_length + u64::try_from(shift).unwrap()
        );
        assert_eq!(
            scope.paired_byte_offset() - scope.feature_ordinal_offset(),
            u64::try_from(tail_length).unwrap()
        );
        assert_eq!(
            scope.previous_history_state_id_offset(),
            Some(u64::try_from(tail_at).unwrap() + if tail_length < 80 { 30 } else { 41 })
        );
        let layout =
            crate::records::feature::scope_layout::RigidGroupLayout::for_scope(&scope).unwrap();
        assert_eq!(
            layout.count_at,
            if alternate {
                prefix::LOCATOR_COUNT
            } else {
                canonical::LOCATOR_COUNT
            }
        );
        assert_eq!(
            layout.first_reference,
            if alternate {
                prefix::FIRST_LOCATOR_REFERENCE
            } else {
                canonical::FIRST_LOCATOR_REFERENCE
            }
        );
        assert_eq!(layout.empty_table, canonical::REFERENCE_COUNT + shift);
        if alternate {
            assert!(scope
                .try_edit(|draft| draft.reference_count_offset -= u64::try_from(shift).unwrap())
                .is_err());
        }
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let types = [64, 67]
            .into_iter()
            .flat_map(|index| {
                [
                    (index, ("2E3AC990-483D-4A55-8662-C064B976A957", 5)),
                    (
                        index + 1,
                        (
                            crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID,
                            4,
                        ),
                    ),
                ]
            })
            .collect();
        let alignment = crate::test_support::with_decode_context(|ctx| {
            crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types(
                ctx,
                &bytes,
                &records,
                &scope,
                &[],
                &types,
            )
        })
        .unwrap()
        .unwrap();
        assert_eq!(
            alignment
                .operand_path_refs()
                .unwrap()
                .map(|path| path.link().locator_record_index),
            [64, 67]
        );
        assert!(alignment.additional_members.is_empty());
        if tail_length == 77 || tail_length == 88 {
            let mut payload = bytes.clone();
            let field = tail_at + if tail_length == 77 { 61 } else { 72 };
            payload[field + 1..field + 3].copy_from_slice(&[1, 1]);
            assert!(parse(&payload).is_some());
        }
        if tail_length < 80 {
            let mut ambiguous_marker = bytes.clone();
            ambiguous_marker[tail_at + 30..tail_at + 34].copy_from_slice(&1_u32.to_le_bytes());
            ambiguous_marker[tail_at + 34..tail_at + 38].fill(0);
            ambiguous_marker[tail_at + 38..tail_at + 41].fill(0);
            assert!(
                crate::bytes::local_reference_target(&ambiguous_marker, tail_at + 30, false)
                    .is_some()
            );
            let admitted = parse(&ambiguous_marker).unwrap();
            assert_eq!(admitted.previous_history_state_id(), Some(1));
            assert_eq!(
                admitted.previous_history_state_id_offset(),
                Some(u64::try_from(tail_at + 30).unwrap())
            );
        }
        for at in references.into_iter().chain([4, zero_tail]) {
            let mut bad = bytes.clone();
            bad[tail_at + at] ^= 1;
            assert!(
                parse(&bad).is_none(),
                "tail length {tail_length}, mutation {at}"
            );
        }
    }
}

#[test]
fn ordinary_rigid_group_tail_takes_a_null_slot_and_a_flagged_two_byte_field() {
    use crate::layout::assembly_rigid_as_built_scope as canonical;
    use crate::layout::ordinary_rigid_group_null_tail_77 as null;
    #[derive(Clone, Copy, PartialEq)]
    enum Slot {
        Absent,
        Null,
        Present,
    }
    let parse = |bytes: &[u8]| {
        let records = crate::metastream::IndexedRecordOffsets::build(bytes);
        let class = "405".to_owned().try_into().unwrap();
        crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            bytes, &records, 10, &class, 0,
        )
        .unwrap()
    };
    for (slot, field, tail_length, history_at) in [
        (
            Slot::Null,
            &[0_u8, 0][..],
            null::LEN,
            null::PREVIOUS_HISTORY_STATE_ID,
        ),
        (
            Slot::Null,
            &[1, 1],
            null::LEN,
            null::PREVIOUS_HISTORY_STATE_ID,
        ),
        (Slot::Null, &[1, 0, 0], 78, null::PREVIOUS_HISTORY_STATE_ID),
        (Slot::Absent, &[1, 0, 0], 77, 30),
        (Slot::Present, &[1, 0, 0], 88, 41),
        (Slot::Absent, &[1, 1], 76, 30),
        (Slot::Present, &[1, 1], 87, 41),
    ] {
        let mut tail = Vec::new();
        tail.extend_from_slice(&1_u32.to_le_bytes());
        tail.extend_from_slice(&[0; 15]);
        push_marked(&mut tail, 80);
        match slot {
            Slot::Absent => {}
            Slot::Null => tail.push(0),
            Slot::Present => push_marked(&mut tail, 83),
        }
        assert_eq!(tail.len(), history_at);
        tail.extend_from_slice(&5_u32.to_le_bytes());
        tail.extend_from_slice(&4_u32.to_le_bytes());
        tail.extend_from_slice(&0.5_f64.to_le_bytes());
        tail.extend_from_slice(&4_u32.to_le_bytes());
        push_marked(&mut tail, 81);
        let field_at = tail.len();
        tail.extend_from_slice(field);
        let final_reference = tail.len();
        push_marked(&mut tail, 82);
        tail.extend_from_slice(&[0; 2]);
        assert_eq!(tail.len(), tail_length);
        if slot == Slot::Null && field.len() == 2 {
            assert_eq!(
                (field_at, final_reference, final_reference + 11),
                (
                    null::REFERENCE_PREFIX,
                    null::THIRD_REFERENCE,
                    null::ZERO_TAIL
                )
            );
        }
        let mut bytes = rigid_as_built_stream();
        bytes.splice(canonical::SCOPE_TAIL..canonical::LEN, tail);
        let tail_at = canonical::SCOPE_TAIL;
        let scope = parse(&bytes).unwrap();
        assert_eq!(
            scope.frame_length(),
            u64::try_from(tail_at + tail_length).unwrap()
        );
        assert_eq!(
            scope.previous_history_state_id_offset(),
            Some(u64::try_from(tail_at + history_at).unwrap())
        );
        assert_eq!(scope.previous_history_state_id(), Some(5));
        assert!(
            crate::records::feature::scope_layout::RigidGroupLayout::for_scope(&scope).is_some()
        );
        let mut mutations = vec![field_at, final_reference, final_reference + 11];
        if slot == Slot::Null {
            mutations.push(null::NULL_REFERENCE);
        }
        for at in mutations {
            let mut bad = bytes.clone();
            bad[tail_at + at] ^= 2;
            assert!(
                parse(&bad).is_none(),
                "tail length {tail_length}, mutation {at}"
            );
        }
        if field.len() == 3 {
            let mut bad = bytes.clone();
            bad[tail_at + field_at] = 0;
            assert!(
                parse(&bad).is_none(),
                "tail length {tail_length}, tag 0 with three bytes"
            );
        }
    }
}

#[test]
fn unadmitted_rigid_group_frames_emit_a_loss() {
    use crate::design::decode::scopes::parameter_scope::{
        decode_parameter_scopes, ParameterScopeSources,
    };
    use crate::layout::assembly_alternate_rigid_group_prefix as prefix;
    for (frame, tail, prologue_mutation, nonempty_properties) in [
        (257, 76, None, false),
        (258, 77, None, false),
        (259, 78, None, false),
        (268, 87, None, false),
        (269, 88, None, false),
        (273, 88, Some(prefix::LEADING_BLOCK_PRESENCE), false),
        (273, 88, Some(prefix::PROPERTY_BLOCK_PRESENCE), false),
        (273, 88, Some(prefix::PROPERTY_COUNT), false),
        (273, 88, Some(prefix::ZERO_SEPARATOR), false),
        (313, 88, None, true),
    ] {
        let mut bytes = rigid_as_built_stream();
        let alternate = prologue_mutation.is_some() || nonempty_properties;
        let mut property_width = 0;
        if alternate {
            let mut long_tail = Vec::new();
            push_ordinary_tail(&mut long_tail, true, true);
            bytes.splice(181..257, long_tail);
            let mut prologue = vec![0; 9];
            prologue.push(1);
            prologue.extend_from_slice(&[0; 5]);
            bytes.splice(11..22, prologue);
            if let Some(at) = prologue_mutation {
                bytes[at] = 2;
            }
            if nonempty_properties {
                bytes[prefix::PROPERTY_COUNT..prefix::ZERO_SEPARATOR]
                    .copy_from_slice(&1_u32.to_le_bytes());
                let mut property = Vec::new();
                for value in ["x", "IntrinsicMetaTypeuint64"] {
                    property.extend_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
                    property.extend_from_slice(value.as_bytes());
                }
                property.extend_from_slice(&0_u64.to_le_bytes());
                property_width = property.len();
                bytes.splice(prefix::ZERO_SEPARATOR..prefix::ZERO_SEPARATOR, property);
            }
        } else {
            let mut replacement = Vec::new();
            push_ordinary_tail(&mut replacement, tail >= 87, tail != 76 && tail != 87);
            if tail == 78 {
                replacement.insert(
                    crate::layout::ordinary_rigid_group_null_tail_77::NULL_REFERENCE,
                    0,
                );
            }
            replacement[match tail {
                76 | 77 => 61,
                78 => 62,
                _ => 72,
            }] = 2;
            bytes.splice(181..257, replacement);
        }
        assert_eq!(
            frame - 181 - if alternate { 4 } else { 0 } - property_width,
            tail
        );
        let archive = crate::test_support::zip_fixture::f3d_with_configuration(
            &[],
            "FusionAssetName[Active]/Design1/BulkStream.dat",
            &bytes,
        );
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let decoded = decode_parameter_scopes(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                &ParameterScopeSources::default(),
            )
            .unwrap();
            assert!(decoded.scopes.is_empty());
            assert!(decoded.losses.is_empty(), "{:?}", decoded.losses);
            // §3.3: the record header through the paired header is the frame
            // the decoder gives up as a part.
            let [part] = decoded.given_up.as_slice() else {
                panic!("one given-up part: {:?}", decoded.given_up);
            };
            assert_eq!(
                part.kind(),
                crate::design::decode::record::DESIGN_RECORD_PART
            );
            assert!(
                part.loss().message.starts_with(&format!(
                    "part design-record stream=\"FusionAssetName[Active]/Design1/BulkStream.dat\" offset=0 length={frame} record={}: ",
                    part.id()
                )),
                "{}",
                part.loss().message
            );
            assert_eq!(
                part.loss().code,
                cadmpeg_ir::unknown::part::record_undecoded_kind()
            );
        });
    }
}

#[test]
fn five_member_rigid_group_zero_tag_reaches_scope_reader() {
    let mut bytes = Vec::new();
    push_header(&mut bytes, b"420", 852);
    bytes.resize(22, 0);
    push_marked(&mut bytes, 868);
    bytes.resize(37, 0);
    bytes.extend_from_slice(&5_u32.to_le_bytes());
    for member in [853, 856, 859, 862, 865] {
        push_marked(&mut bytes, member);
    }
    push_marked(&mut bytes, 851);
    push_as_built_kind_without_references(&mut bytes);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 15]);
    push_marked(&mut bytes, 873);
    bytes.push(0);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&95_u32.to_le_bytes());
    bytes.extend_from_slice(&0.001_195_000_000_000_001_6_f64.to_le_bytes());
    bytes.extend_from_slice(&95_u32.to_le_bytes());
    push_marked(&mut bytes, 872);
    bytes.extend_from_slice(&[0; 2]);
    push_marked(&mut bytes, 871);
    bytes.extend_from_slice(&[0; 2]);
    assert_eq!(bytes.len(), 291);
    push_header(&mut bytes, b"260", 852);
    assert_eq!(bytes.len(), 302);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let headers =
        crate::design::decode::scopes::parameter_scope::parameter_scope_candidate_headers(
            &bytes, &records,
        )
        .unwrap();
    assert!(headers
        .iter()
        .any(|header| header.record_index == 852 && header.byte_offset == 0));
    let class_tag = crate::records::references::DesignClassTag::try_from("420".to_owned()).unwrap();
    let scope =
        crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid(
            &bytes,
            &records,
            852,
            &class_tag,
            0,
            Some(crate::design::assembly::AS_BUILT_SCOPE_TYPE_GUID),
        )
        .unwrap()
        .unwrap();
    let layout =
        crate::records::feature::scope_layout::RigidGroupLayout::for_scope(&scope).unwrap();
    assert_eq!(layout.members, 5);
    assert_eq!(scope.previous_history_state_id_offset(), Some(245));
    assert_eq!(scope.previous_history_state_id(), None);
    for (ordinal, member) in [853, 856, 859, 862, 865].into_iter().enumerate() {
        assert_eq!(
            crate::bytes::local_reference_target(
                &bytes,
                layout.first_reference + ordinal * layout.stride,
                false,
            ),
            Some(member)
        );
    }
}

#[test]
fn ordinary_rigid_group_tail_retains_suppression_state() {
    use crate::layout::ordinary_rigid_group_tail_76 as short;
    use crate::layout::ordinary_rigid_group_tail_88 as long;
    use crate::records::feature::scope_layout::OrdinaryRigidGroupTail;
    let mut tail = Vec::new();
    push_ordinary_tail(&mut tail, true, true);
    assert_eq!(tail.len(), long::LEN);
    for (offset, target) in [
        (long::FIRST_REFERENCE, 80),
        (long::ADDITIONAL_REFERENCE, 83),
        (long::SECOND_REFERENCE, 81),
        (long::THIRD_REFERENCE, 82),
    ] {
        assert_eq!(
            crate::bytes::local_reference_target(&tail, offset, false),
            Some(target)
        );
    }
    tail[short::STATE_BYTES] = 1;
    tail[long::REFERENCE_PREFIX_PAYLOAD] = 1;
    let layout = OrdinaryRigidGroupTail::read(&tail).unwrap();
    assert_eq!(
        layout.state_and_flags(),
        (short::STATE_BYTES, long::REFERENCE_PREFIX_PAYLOAD)
    );
    assert_eq!(tail[short::STATE_BYTES], 1);
    let mut bytes = rigid_as_built_stream();
    bytes.splice(181..257, tail.iter().copied());
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        &bytes,
        &records,
        10,
        &"405".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
    .unwrap();
    assert_eq!(scope.stored_suppression(), Some(true));
    assert!(scope.tail_flags.unwrap().no_result);
    tail[short::STATE_BYTES] = 2;
    assert!(OrdinaryRigidGroupTail::read(&tail).is_none());
}

#[test]
fn ownerless_as_built_reads_registered_wide_connectors() {
    for (count, null_construction) in [(0, false), (0, true), (2, false)] {
        assert_ownerless_connectors(count, null_construction, false, false, 5);
    }
    for (count, empty_properties) in [(0, false), (0, true), (2, true)] {
        assert_ownerless_connectors(count, true, true, empty_properties, 5);
    }
    assert_ownerless_connectors(2, true, true, true, 4);
}

fn assert_ownerless_connectors(
    count: u32,
    null_construction: bool,
    alignment_owners: bool,
    empty_properties: bool,
    locator_version: u32,
) {
    use crate::design::assembly::AS_BUILT_SCOPE_TYPE_GUID;
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::design::decode::scopes::parameter_scope::parse_parameter_scope;
    use crate::metastream::IndexedRecordOffsets;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    use crate::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    use crate::records::feature::joint_motion::DesignJointMotion;
    use crate::records::feature::scope::DesignScopePayloadMut;
    use crate::records::feature::scope_joint::OperandContainer;
    use crate::records::identity::Located;
    use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

    let alignment_count = if alignment_owners { 4 } else { 0 };
    let shift = usize::from(empty_properties) * 4;
    let count_len = usize::try_from(count).unwrap();
    let alignment_len = usize::try_from(alignment_count).unwrap();

    let mut bytes = Vec::new();
    push_header(&mut bytes, b"405", 10);
    bytes.extend([0; 10]);
    if empty_properties {
        bytes[20] = 1;
        bytes.extend(0_u32.to_le_bytes());
    }
    push_marked(&mut bytes, 70);
    push_marked(&mut bytes, 71);
    bytes.extend(count.to_le_bytes());
    for ordinal in 0..count {
        push_marked(&mut bytes, 90 + 3 * (alignment_count + ordinal));
    }
    bytes.extend(2_u32.to_le_bytes());
    push_marked(&mut bytes, 64);
    push_marked(&mut bytes, 67);
    push_marked(&mut bytes, 9);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend([0; 3]);
    assert_eq!(bytes.len(), 163 + 11 * count_len + shift);
    bytes.extend((5 + count + alignment_count).to_le_bytes());
    for member in [70, 72, 73, 75, 76] {
        push_marked(&mut bytes, member);
    }
    for ordinal in 0..count + alignment_count {
        push_marked(&mut bytes, 90 + 3 * ordinal);
    }
    bytes.extend(u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, "As-built");
    assert_eq!(
        bytes.len(),
        246 + 22 * count_len + 11 * alignment_len + shift
    );
    push_ordinary_tail(&mut bytes, true, true);
    assert_eq!(
        bytes.len(),
        334 + 22 * count_len + 11 * alignment_len + shift
    );
    push_header(&mut bytes, b"262", 10);
    bytes.extend([0; 19]);
    for (index, guid) in [
        (64, "11111111-1111-1111-1111-111111111111"),
        (67, "66666666-6666-6666-6666-666666666666"),
    ] {
        let start = bytes.len();
        push_wide_operand_path(&mut bytes, index, 10, guid);
        if index == 67 {
            bytes[start + 57..start + 61].copy_from_slice(&901_u32.to_le_bytes());
        }
        bytes[start + 67] = 0;
        let mut rows = cadmpeg_ir::transform::Transform::identity().rows();
        if index == 67 {
            rows[0][3] = 7.0;
        }
        let matrix: Vec<_> = rows
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        bytes.splice(start + 68..start + 68, matrix);
        if null_construction {
            bytes.splice(start + 56..start + 67, [0]);
        }
        assert_eq!(
            bytes.len() - start,
            (if null_construction { 215 } else { 225 }) + 425 + 37
        );
    }
    push_header(&mut bytes, b"300", 74);
    let records = IndexedRecordOffsets::build(&bytes);
    let mut scope = parse_parameter_scope(
        &bytes,
        &records,
        10,
        &"405".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
    .unwrap();
    scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
    let types = crate::design::decode::meta::StreamTypes::from_iter([
        (10, (AS_BUILT_SCOPE_TYPE_GUID, 1)),
        (
            64,
            ("2E3AC990-483D-4A55-8662-C064B976A957", locator_version),
        ),
        (
            67,
            ("2E3AC990-483D-4A55-8662-C064B976A957", locator_version),
        ),
        (65, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
        (68, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
    ]);
    let owners: Vec<_> = (0..count + alignment_count)
        .map(|ordinal| {
            let at = 5000 + u64::from(ordinal) * 200;
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{at}"),
                byte_offset: at,
                frame_length: 103,
                class_tag: "321".to_owned().try_into().unwrap(),
                record_index: 90 + 3 * ordinal,
                scope_record_index: 10,
                local_ordinal: ordinal,
                evaluated_value: match ordinal.cmp(&alignment_count) {
                    std::cmp::Ordering::Less => 0.0,
                    std::cmp::Ordering::Equal => -0.4,
                    std::cmp::Ordering::Greater => 1.1,
                },
                evaluated_value_offset: at + 40,
                parameter_record_index: 91 + 3 * ordinal,
                owned_ordinal: ordinal,
                variant: None,
                companion_record_index: 92 + 3 * ordinal,
            })
            .unwrap()
        })
        .collect();
    let read = |bytes: &[u8], types: &crate::design::decode::meta::StreamTypes<'_>| {
        crate::test_support::with_decode_context(|ctx| {
            exact_assembly_alignment_with_types(ctx, bytes, &records, &scope, &owners, types)
                .unwrap()
        })
    };
    assert_eq!(
        crate::design::assembly::ownerless_as_built_scope(&scope),
        !alignment_owners
    );
    assert_eq!(
        crate::design::assembly::placement_ordered_as_built_scope(&scope),
        alignment_owners
    );
    let alignment = read(&bytes, &types).unwrap();
    assert!(alignment.angle().abs() < f64::EPSILON);
    assert!(alignment.offset().iter().all(|v| v.abs() < f64::EPSILON));
    assert_eq!(
        alignment
            .operand_path_refs()
            .unwrap()
            .map(|p| p.record_index),
        [65, 68]
    );
    if count != 0 {
        let run = alignment.additional_owner_run.as_ref().unwrap();
        assert_eq!(run.count.value, count);
        assert_eq!(run.count.offset, 43 + u64::try_from(shift).unwrap());
        assert_eq!(
            run.references.iter().map(|r| r.value).collect::<Vec<_>>(),
            vec![90 + 3 * alignment_count, 93 + 3 * alignment_count]
        );
        let mut wrong_reference = bytes.clone();
        wrong_reference[48 + shift..52 + shift].copy_from_slice(&95_u32.to_le_bytes());
        assert!(read(&wrong_reference, &types).is_none());
    }
    let frames = alignment.operand_frames().unwrap();
    assert!(frames[0].transform.rows()[0][3].abs() < f64::EPSILON);
    assert!((frames[1].transform.rows()[0][3] - 7.0).abs() < f64::EPSILON);
    if empty_properties {
        let mut malformed_properties = bytes.clone();
        malformed_properties[21] = 1;
        assert!(read(&malformed_properties, &types).is_none());
    }
    let mut unregistered = types.clone();
    unregistered.remove(&10);
    if !alignment_owners {
        assert!(read(&bytes, &unregistered).is_none());
    }
    let mut wrong_owner_count = bytes.clone();
    wrong_owner_count[43 + shift..47 + shift].copy_from_slice(&(count + 1).to_le_bytes());
    assert!(read(&wrong_owner_count, &types).is_none());
    let mut wrong_joint = bytes.clone();
    wrong_joint[74 + 11 * count_len + shift..78 + 11 * count_len + shift]
        .copy_from_slice(&8_u32.to_le_bytes());
    assert!(read(&wrong_joint, &types).is_none());

    let occurrences: Vec<_> = alignment
        .operand_path_refs()
        .unwrap()
        .into_iter()
        .enumerate()
        .map(|(ordinal, path)| {
            let index = 100 + u32::try_from(ordinal).unwrap();
            DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                id: format!("f3d:Design/BulkStream.dat:design-component-occurrence#{index}"),
                class_tag: "271".to_owned().try_into().unwrap(),
                record_index: index,
                byte_offset: 3000 + u64::from(index) * 300,
                component_record_index: u64::from(index) + 3,
                component_guid: path.identity_guids()[0].value.clone(),
                occurrence_guid: path.occurrence_guids()[0].value.clone(),
                placement: DesignComponentOccurrencePlacement::Base,
                owner_entity: 1,
            })
            .unwrap()
        })
        .collect();
    let DesignScopePayloadMut::AsBuilt(slot) = scope.payload_mut() else {
        panic!("As-built scope")
    };
    *slot = Some(alignment);
    let motion = DesignJointMotion {
        id: "f3d:Design/BulkStream.dat:design-joint-motion#0".into(),
        activation: None,
        joint_record_index: 9,
        joint_byte_offset: 0,
        motion_record_index: 90,
        motion_byte_offset: 0,
        freedoms: vec![Located {
            value: if count == 2 { 8 } else { 2 },
            offset: 0,
        }],
        entry_words: Vec::new(),
        lanes: Vec::new(),
        lanes_malformed: false,
        instances: Vec::new(),
        limits: (count == 2).then_some(
            crate::records::feature::joint_motion::DesignJointLimitLanes {
                flags_offset: 0,
                first_flag: 1,
                second_flag: 1,
                maximum: 1.1,
                minimum: -0.4,
                values_offset: 0,
                rest: None,
                rest_malformed: false,
            },
        ),
    };
    for motions in [&[][..], std::slice::from_ref(&motion)] {
        let projection = crate::design::assembly::project_assembly_joints(
            std::slice::from_ref(&scope),
            &occurrences,
            &crate::design::components::ComponentInserts::default(),
            motions,
        );
        assert_eq!(projection.joints.len(), 1);
        assert_eq!(
            projection
                .losses
                .iter()
                .any(|loss| loss.code
                    == crate::loss::F3dLossCode::AssemblyJointMotionUndecoded.kind()),
            motions.is_empty() && (alignment_owners || count != 0)
        );
        let joint = &projection.joints[0];
        assert!(joint
            .connectors
            .iter()
            .all(|c| matches!(c.operand.container, OperandContainer::Occurrence { .. })));
        assert_ne!(
            joint.connectors[0].operand.container,
            joint.connectors[1].operand.container
        );
        let axis = FrameAxis::Z;
        let kind = if motions.is_empty() {
            JointMotion::Rigid
        } else if count == 2 {
            JointMotion::Slider { axis }
        } else {
            JointMotion::Revolute { axis }
        };
        assert_eq!(joint.motion().kind, kind);
    }
}

#[test]
fn expanded_rigid_groups_read_null_construction_member_frames() {
    use crate::design::decode::scopes::assembly_alignment::exact_assembly_alignment_with_types;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    for member_count in [2_u32, 3] {
        let mut bytes = Vec::new();
        push_header(&mut bytes, b"405", 10);
        bytes.extend([0; 10]);
        bytes[20] = 1;
        bytes.extend(0_u32.to_le_bytes());
        bytes.push(0);
        push_marked(&mut bytes, 90);
        bytes.extend([0; 4]);
        bytes.extend(member_count.to_le_bytes());
        for ordinal in 0..member_count {
            push_marked(&mut bytes, 64 + 3 * ordinal);
        }
        push_marked(&mut bytes, 9);
        push_as_built_kind_without_references(&mut bytes);
        push_ordinary_tail(&mut bytes, true, true);
        assert_eq!(
            bytes.len(),
            273 + 11 * (usize::try_from(member_count).unwrap() - 2)
        );
        push_header(&mut bytes, b"262", 10);
        bytes.extend([0; 19]);
        let mut types = crate::design::decode::meta::StreamTypes::default();
        for ordinal in 0..member_count {
            let index = 64 + 3 * ordinal;
            let start = bytes.len();
            push_wide_operand_path(
                &mut bytes,
                index,
                10,
                [
                    "11111111-1111-1111-1111-111111111111",
                    "66666666-6666-6666-6666-666666666666",
                    "77777777-7777-7777-7777-777777777777",
                ][usize::try_from(ordinal).unwrap()],
            );
            bytes[start + 67] = 0;
            let rows = cadmpeg_ir::transform::Transform::identity().rows();
            bytes.splice(
                start + 68..start + 68,
                rows.iter().flatten().flat_map(|value| value.to_le_bytes()),
            );
            bytes.splice(start + 56..start + 67, [0]);
            types.insert(
                u64::from(index),
                ("2E3AC990-483D-4A55-8662-C064B976A957", 5),
            );
            types.insert(u64::from(index + 1), (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4));
        }
        push_header(&mut bytes, b"300", 80);
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let mut scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            &bytes,
            &records,
            10,
            &"405".to_owned().try_into().unwrap(),
            0,
        )
        .unwrap()
        .unwrap();
        scope.id = "f3d:Design/BulkStream.dat:design-parameter-scope#0".into();
        assert!(crate::design::assembly::rigid_as_built_scope(&scope));
        let alignment = crate::test_support::with_decode_context(|ctx| {
            exact_assembly_alignment_with_types(ctx, &bytes, &records, &scope, &[], &types)
                .unwrap()
                .unwrap()
        });
        assert!(alignment.operand_frames().is_some());
        assert_eq!(
            alignment.additional_members.len(),
            usize::try_from(member_count).unwrap() - 2
        );
    }
}
