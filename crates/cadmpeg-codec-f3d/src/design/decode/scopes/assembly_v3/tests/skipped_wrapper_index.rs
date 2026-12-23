use super::*;
use crate::design::assembly::{project_assembly_joints_with_paths, AssemblyJointProjection};
use crate::design::components::paths::LocalOccurrencePaths;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::records::feature::scope_joint::{OperandContainer, ScopeJoint};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

const NESTED_KEYS: [&str; 3] = [
    "aaaaaaaa-1111-4111-8111-111111111111",
    "aaaaaaaa-2222-4222-8222-222222222222",
    "aaaaaaaa-3333-4333-8333-333333333333",
];
const PLAIN_KEY: &str = "bbbbbbbb-1111-4111-8111-111111111111";

/// Append the locator at `locator`, one path record of `keys`, and a wrapper
/// that stores index `wrapper`.
fn append_path(
    bytes: &mut Vec<u8>,
    types: &mut StreamTypes<'static>,
    locator: u32,
    wrapper: u32,
    keys: &[&str],
) {
    indexed_header(bytes, *b"497", locator);
    bytes.extend([0; 10]);
    reference(bytes, 10, false);
    bytes.extend([1, 0]);
    reference(bytes, 30, false);
    reference(bytes, wrapper, false);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0; 2]);
    indexed_header(bytes, *b"496", locator + 1);
    bytes.extend([0; 10]);
    bytes.extend(u32::try_from(keys.len()).unwrap().to_le_bytes());
    for key in keys.iter().chain(&[OTHER_GUID; 2]) {
        bytes.extend(crate::bytes::lp_utf16_bytes(key).unwrap());
    }
    // The word after the first identity pair is 1.
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    for _ in 0..2 {
        bytes.extend(crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap());
    }
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0; 8]);
    indexed_header(bytes, *b"495", wrapper);
    bytes.extend([0; 10]);
    bytes.push(1);
    bytes.extend(1_u32.to_le_bytes());
    reference(bytes, locator + 1, false);
    for (index, guid, version) in [
        (
            locator,
            super::super::super::assembly_operand_paths::WIDE_PATH_LOCATOR_TYPE_GUID,
            3,
        ),
        (
            locator + 1,
            crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID,
            4,
        ),
        (wrapper, "FF415D89-A1DB-44AC-B824-E9A772B86ED4", 1),
    ] {
        types.insert(u64::from(index), (guid, version));
    }
}

/// Append a path of three keys in one record, whose wrapper skips index 42, and
/// a path of one key.
fn append_paths(bytes: &mut Vec<u8>, types: &mut StreamTypes<'static>) {
    append_path(bytes, types, 40, 43, &NESTED_KEYS);
    types.remove(&42);
    append_path(bytes, types, 50, 52, &[PLAIN_KEY]);
    indexed_header(bytes, *b"494", 200);
}

/// An `Assemble` scope whose first connector path has three keys in one record
/// and a wrapper two indexes after it.
fn scope_with_skipped_index() -> DesignParameterScope {
    let (mut bytes, mut scope, owners, mut types) = fixture(false, true, true, 8);
    append_paths(&mut bytes, &mut types);
    let records = IndexedRecordOffsets::build(&bytes);
    let decoded = crate::test_support::with_decode_context(|ctx| {
        alignment(ctx, &bytes, &records, &scope, &owners, &types)
    })
    .unwrap()
    .unwrap();
    assert!(matches!(
        decoded.form,
        Some(DesignAssemblyAlignmentForm::Qualified(_))
    ));
    assert!(valid_alignment(&scope, &decoded, &types, &owners));
    if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
        *slot = Some(decoded);
    }
    scope
}

/// The scope of `scope_with_skipped_index` with a frame of 627 bytes, whose
/// alignment is read without its facing.
fn scope_without_facing() -> DesignParameterScope {
    let (mut bytes, mut scope, mut owners, mut types) =
        versioned_fixture(3, 4, false, true, false, 0);
    owners.truncate(4);
    append_paths(&mut bytes, &mut types);
    assert_eq!(scope.frame_length(), 627);
    let decoded = crate::test_support::with_decode_context(|ctx| {
        super::super::super::assembly_alignment::exact_assembly_alignment_with_types(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &scope,
            &owners,
            &types,
        )
    })
    .unwrap()
    .unwrap();
    assert!(matches!(
        decoded.form,
        Some(DesignAssemblyAlignmentForm::Qualified(_))
    ));
    assert_eq!(decoded.frame_sense, None);
    assert_eq!(
        decoded.operand_frames().unwrap(),
        parse(&bytes, &scope, &types).unwrap().frames
    );
    if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
        *slot = Some(decoded);
    }
    scope
}

fn occurrence_id(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("f3d:model:occurrence#{key}")).unwrap()
}

/// Project `scope` in a document that stores `keys`: the nested keys place
/// each component in the one before it.
fn project(scope: DesignParameterScope, keys: &[&str]) -> AssemblyJointProjection {
    let stream = native_stream(&scope.id).unwrap().to_owned();
    let mut carriers = Vec::new();
    let mut occurrences = Vec::new();
    let mut definitions = Vec::new();
    let identity: [[f64; 4]; 4] =
        std::array::from_fn(|row| std::array::from_fn(|column| f64::from(u8::from(row == column))));
    for (ordinal, key) in (300_u32..).zip(keys) {
        let id = format!("{stream}:design-component-occurrence#{ordinal}");
        let prototype =
            ProductDefinitionId::mint(format!("f3d:model:component#{ordinal}")).unwrap();
        let mut definition = ProductDefinition::new(prototype.clone(), Storage::Embedded);
        if let Some(child) = NESTED_KEYS
            .iter()
            .position(|nested| nested == key)
            .and_then(|at| NESTED_KEYS.get(at + 1))
            .filter(|child| keys.contains(child))
        {
            definition.occurrences.push(occurrence_id(child));
        }
        definitions.push(definition);
        let mut occurrence = Occurrence::new(
            occurrence_id(key),
            prototype,
            Some(cadmpeg_ir::transform::Transform::identity()),
        );
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(id.clone());
        occurrences.push(occurrence);
        carriers.push(
            DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                id,
                class_tag: "339".to_owned().try_into().unwrap(),
                record_index: ordinal,
                byte_offset: u64::from(ordinal),
                component_record_index: u64::from(ordinal) + 100,
                component_guid: OTHER_GUID.to_owned().try_into().unwrap(),
                occurrence_guid: (*key).to_owned().try_into().unwrap(),
                placement: DesignComponentOccurrencePlacement::Explicit {
                    ordinal: std::num::NonZeroU32::new(1).unwrap(),
                    transform: identity.try_into().unwrap(),
                },
                owner_entity: 6,
            })
            .unwrap(),
        );
    }
    let scopes = [scope];
    let paths = LocalOccurrencePaths::new(&carriers, &[], &definitions, &occurrences, &scopes);
    project_assembly_joints_with_paths(
        &scopes,
        &carriers,
        &crate::design::components::ComponentInserts::decide(&[], &[], &[]),
        &[],
        &paths,
    )
}

fn charges(projection: &AssemblyJointProjection, code: F3dLossCode) -> bool {
    projection
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

fn names_innermost_occurrences(joint: &ScopeJoint) {
    for (connector, key) in joint.connectors.iter().zip([NESTED_KEYS[2], PLAIN_KEY]) {
        assert_eq!(
            connector.operand.container,
            OperandContainer::Occurrence {
                occurrence: occurrence_id(key),
                occurrence_path: Vec::new(),
            }
        );
        assert!(connector.operand.subelements.is_empty());
    }
}

#[test]
fn a_path_whose_wrapper_skips_an_index_names_its_innermost_occurrence() {
    let projection = project(
        scope_with_skipped_index(),
        &[NESTED_KEYS[0], NESTED_KEYS[1], NESTED_KEYS[2], PLAIN_KEY],
    );
    let [joint] = projection.joints.as_slice() else {
        panic!("one joint");
    };
    names_innermost_occurrences(joint);
    assert_eq!(joint.sense, Some(DesignJointFrameSense::Opposed));
    let rows = joint.connectors[1].frame.rows();
    for (row, expected) in rows.iter().zip([30.0, -20.0, 40.0]) {
        assert!((row[3] - expected).abs() < EPS_ALIGNMENT);
    }
    assert!(!charges(
        &projection,
        F3dLossCode::AssemblyConnectorOperandsAssumed
    ));
    assert!(!charges(
        &projection,
        F3dLossCode::AssemblyMotionBindingAssumed
    ));
    assert!(charges(
        &projection,
        F3dLossCode::AssemblyOperandPathWordAssumed
    ));
}

#[test]
fn an_incomplete_path_with_a_skipped_index_keeps_the_native_connectors() {
    let without_leaf = [NESTED_KEYS[0], NESTED_KEYS[1], PLAIN_KEY];
    let without_nested = [PLAIN_KEY];
    let without_plain = NESTED_KEYS;
    for keys in [&without_leaf[..], &without_nested, &without_plain] {
        let projection = project(scope_with_skipped_index(), keys);
        let [joint] = projection.joints.as_slice() else {
            panic!("the joint is kept: {:?}", projection.losses);
        };
        for (connector, record) in joint.connectors.iter().zip([10, 20]) {
            assert_eq!(
                connector.operand.container,
                OperandContainer::External { document: None }
            );
            assert_eq!(connector.operand.object, joint.scope);
            assert_eq!(
                connector.operand.subelements,
                [format!("construction-record#{record}")]
            );
        }
        assert!(joint.has_native_connector());
        assert!(charges(
            &projection,
            F3dLossCode::AssemblyConnectorOperandsAssumed
        ));
        assert!(charges(
            &projection,
            F3dLossCode::AssemblyMotionBindingAssumed
        ));
        assert!(!charges(&projection, F3dLossCode::AssemblyJointUnprojected));
        assert!(!charges(
            &projection,
            F3dLossCode::AssemblyOperandPathWordAssumed
        ));
    }
}

#[test]
fn a_skipped_index_joint_without_a_facing_projects_with_complete_paths() {
    let projection = project(
        scope_without_facing(),
        &[NESTED_KEYS[0], NESTED_KEYS[1], NESTED_KEYS[2], PLAIN_KEY],
    );
    let [joint] = projection.joints.as_slice() else {
        panic!("one joint: {:?}", projection.losses);
    };
    names_innermost_occurrences(joint);
    assert_eq!(joint.sense, None);
    for (connector, translation) in joint.connectors.iter().zip([[0.0; 3], [30.0, -20.0, 40.0]]) {
        for (row, expected) in connector.frame.rows().iter().zip(translation) {
            assert!((row[3] - expected).abs() < EPS_ALIGNMENT);
        }
    }

    let without_leaf = [NESTED_KEYS[0], NESTED_KEYS[1], PLAIN_KEY];
    for keys in [&without_leaf[..], &[PLAIN_KEY], &NESTED_KEYS] {
        let projection = project(scope_without_facing(), keys);
        assert!(projection.joints.is_empty());
        assert!(charges(&projection, F3dLossCode::AssemblyJointUnprojected));
        assert!(!charges(
            &projection,
            F3dLossCode::AssemblyConnectorOperandsAssumed
        ));
    }
}
