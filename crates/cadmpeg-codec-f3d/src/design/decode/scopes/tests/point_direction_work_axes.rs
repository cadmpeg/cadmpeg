// SPDX-License-Identifier: Apache-2.0

use crate::loss::F3dLossCode;
use crate::test_support::indexed_header;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::work_axes::DesignWorkAxisConstruction;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;
use std::collections::HashMap;

const CARRIER: u32 = 40;
const FIRST_INPUT: u32 = 41;
const SECOND_INPUT: u32 = 42;

/// A version-4 carrier with plain references to `inputs`.
fn write_carrier(bytes: &mut Vec<u8>, values: [f64; 8], reference_type: u32, inputs: &[u32]) {
    indexed_header(bytes, *b"421", CARRIER);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&reference_type.to_le_bytes());
    bytes.push(0);
    for value in [-1.0_f64; 3] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&u32::try_from(inputs.len()).unwrap().to_le_bytes());
    for input in inputs {
        crate::test_support::push_reference_u64(bytes, u64::from(*input));
    }
    bytes.extend_from_slice(&[0, 0, 1, 0, 0, 0]);
    indexed_header(bytes, *b"260", CARRIER);
}

fn work_axis_scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:test/BulkStream.dat:work-axis#1",
        DesignFeatureKind::WorkAxis,
        1,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                    CARRIER,
                    FIRST_INPUT,
                    SECOND_INPUT,
                ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

fn carrier_types(version: u32) -> crate::design::decode::meta::StreamTypes<'static> {
    crate::design::decode::meta::StreamTypes::from_iter([(
        u64::from(CARRIER),
        (POINT_DIRECTION_TYPE_GUID, version),
    )])
}

struct ReadAxis {
    evidence: DesignWorkAxisConstruction,
    stated: crate::design::datum::axis::Axis,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

fn read(bytes: &[u8], types: &crate::design::decode::meta::StreamTypes<'_>) -> ReadAxis {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, source) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut scope = work_axis_scope();
    let mut parts = Vec::new();
    let carrier_version = types.get(u64::from(CARRIER)).map_or(1, |(_, v)| v);
    let point_version = types.get(u64::from(FIRST_INPUT)).map_or(1, |(_, v)| v);
    let classes = HashMap::from([
        (421, (POINT_DIRECTION_TYPE_GUID, carrier_version)),
        (443, (POINT_DIRECTION_TYPE_GUID, carrier_version)),
        (433, (POINT_DATA_TYPE_GUID, point_version)),
    ]);
    let evidence = super::super::work_axes::decode_work_axis(
        &ctx,
        source,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        &scope,
        "test/BulkStream.dat",
        super::super::work_axes::WorkAxisRegistrations {
            entities: types,
            classes: &classes,
        },
        &mut parts,
    )
    .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::WorkAxis(slot) =
        scope.payload_mut()
    {
        *slot = Some(evidence.clone());
    }
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut fidelity = cadmpeg_ir::SourceFidelity::for_root(source);
    let mut losses = Vec::new();
    let stated = crate::design::datum::axis::read(&ctx, &scope, &mut losses).unwrap();
    for part in parts {
        losses.push(part.commit(&ctx, &mut ir, &mut fidelity).unwrap());
    }
    ctx.finish_session().unwrap();
    ReadAxis {
        evidence,
        stated,
        losses,
    }
}

/// Two locators with the poses of
/// [`crate::test_support::direction_frame::located_direction`].
fn write_locators(
    bytes: &mut Vec<u8>,
    types: &mut crate::design::decode::meta::StreamTypes<'static>,
) {
    use crate::test_support::direction_frame::{push_locator, Locator};
    let owner = [
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let source = [
        [0.0, 0.0, 1.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for (record, pose) in [(140, owner), (141, source)] {
        let locator = Locator {
            prefix: Some(3),
            table: Some(20),
            pose: Some(pose),
        };
        push_locator(bytes, record, 1, locator);
        types.insert(
            u64::from(record),
            ("2E3AC990-483D-4A55-8662-C064B976A957", 5),
        );
    }
    indexed_header(bytes, *b"257", 142);
}

fn locator_pair() -> Vec<u8> {
    let mut pair = Vec::new();
    crate::test_support::push_reference_u64(&mut pair, 140);
    crate::test_support::push_reference_u64(&mut pair, 141);
    pair
}

/// A version-3 point-data record whose tail names the two locators.
fn write_located_point(bytes: &mut Vec<u8>, record_index: u32, point: [f64; 3]) {
    indexed_header(bytes, *b"433", record_index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 17]);
    for value in point {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    for value in [-1.0_f64; 3] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    crate::test_support::push_reference_u64(bytes, 77);
    bytes.extend_from_slice(&locator_pair());
    bytes.extend_from_slice(&[1, 0, 0, 0]);
    indexed_header(bytes, *b"260", record_index);
}

#[track_caller]
fn assert_line(read: &ReadAxis, origin: [f64; 3], direction: [f64; 3]) {
    let line = read.stated.line.as_ref().unwrap();
    let at = line.origin.get();
    let along = *line.direction.as_raw();
    for (value, expected) in [at.x, at.y, at.z, along.x, along.y, along.z]
        .into_iter()
        .zip(origin.into_iter().chain(direction))
    {
        assert!((value - expected).abs() < 1.0e-9, "{at:?} {along:?}");
    }
}

/// An edge along Z of a component with a quarter turn about Y runs along X of a
/// component with a quarter turn about X.
#[test]
fn an_axis_along_an_edge_of_another_component_has_the_frame_of_its_own() {
    let mut bytes = Vec::new();
    let edge = [0.3, 0.5, 0.7, 0.0, 0.0, 1.4, 0.0, 0.0];
    write_carrier(&mut bytes, edge, 8, &[FIRST_INPUT]);
    // The writer ends the carrier with two null references, a word, and the
    // paired header.
    let references = bytes.len() - 17;
    assert_eq!(bytes[references..references + 6], [0, 0, 1, 0, 0, 0]);
    let own = read(&bytes, &carrier_types(4));
    assert_line(&own, [3.0, 5.0, 7.0], [0.0, 0.0, 1.0]);
    bytes.splice(references..references + 2, locator_pair());
    let mut types = carrier_types(4);
    write_locators(&mut bytes, &mut types);
    let located = read(&bytes, &types);
    assert_line(&located, [57.0, -3.0, -5.0], [1.0, 0.0, 0.0]);
    let candidate = &located.evidence.candidates[0];
    assert_eq!(
        candidate.frame,
        crate::test_support::direction_frame::located_direction()
    );
    assert_eq!(candidate.origin, own.evidence.candidates[0].origin);
}

/// The carrier stores the line in the frame of the axis, and each point record
/// stores its point in the frame of the picked vertex.
#[test]
fn the_points_of_another_component_corroborate_a_two_point_axis() {
    let mut bytes = Vec::new();
    let points = [5.7, -0.3, -0.5, 1.4, -1.0, -1.2, 0.0, 0.0];
    write_carrier(&mut bytes, points, 12, &[FIRST_INPUT, SECOND_INPUT]);
    let mut types = carrier_types(4);
    for (record, point) in [
        (FIRST_INPUT, [0.3, 0.5, 0.7]),
        (SECOND_INPUT, [1.3, 1.7, 2.1]),
    ] {
        write_located_point(&mut bytes, record, point);
        types.insert(u64::from(record), (POINT_DATA_TYPE_GUID, 3));
    }
    write_locators(&mut bytes, &mut types);
    let read = read(&bytes, &types);
    let length = 4.4_f64.sqrt();
    assert_line(
        &read,
        [57.0, -3.0, -5.0],
        [1.4 / length, -1.0 / length, -1.2 / length],
    );
    let conflict = F3dLossCode::FeatureWorkAxisTwoPointConflictSolvedAssumed.kind();
    assert!(read.losses.iter().all(|loss| loss.code != conflict));
    assert!(read.stated.inputs.iter().all(|input| {
        input.role.as_ref().is_some_and(|role| {
            role.relation == cadmpeg_ir::design::construction::Relation::Coincident
        })
    }));
}
