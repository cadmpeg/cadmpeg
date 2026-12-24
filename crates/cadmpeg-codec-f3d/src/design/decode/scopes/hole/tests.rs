// SPDX-License-Identifier: Apache-2.0
use crate::design::decode::meta::StreamTypes;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use super::exact_hole_construction as exact_hole_construction_with_ctx;
use super::exact_hole_face_selection;
use super::HOLE_FACE_SELECTION_TYPE_GUID;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;
use crate::test_support::indexed_header;
use crate::test_support::lp_utf16;

const EPS_HOLE_TEST_VALUE: f64 = 1.0e-12;

fn exact_hole_construction(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<crate::records::feature::hole::DesignHoleConstruction> {
    crate::test_support::with_decode_context(|ctx| {
        exact_hole_construction_with_ctx(
            ctx,
            bytes,
            records,
            scope,
            stream_types,
            &crate::records::feature::scope::DesignFeatureKind::Hole,
        )
    })
    .unwrap()
    .map(|hole| hole.construction)
}

#[test]
fn hole_carrier_reads_borrowed_as_built_scope() {
    let (bytes, mut scope, _, _) = hole_point_stream();
    scope
        .try_edit(|draft| {
            draft.payload = crate::records::feature::scope::DesignFeatureKind::AsBuilt
                .try_into()
                .unwrap();
        })
        .unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        55_u64,
        (POINT_DIRECTION_TYPE_GUID, 4),
    )]);
    let construction = crate::test_support::with_decode_context(|ctx| {
        exact_hole_construction_with_ctx(
            ctx,
            &bytes,
            &records,
            &scope,
            &types,
            &crate::records::feature::scope::DesignFeatureKind::AsBuilt,
        )
    })
    .unwrap();
    assert_eq!(construction.unwrap().construction.point_record_index, 55);
    assert!(
        crate::test_support::with_decode_context(|ctx| exact_hole_construction_with_ctx(
            ctx,
            &bytes,
            &records,
            &scope,
            &types,
            &crate::records::feature::scope::DesignFeatureKind::Hole
        ))
        .unwrap()
        .is_none()
    );
}

#[test]
fn qualified_inputs_preserve_the_hole_and_as_built_carrier() {
    use crate::records::feature::scope::DesignFeatureKind;

    for version in [1, 2, 4] {
        for keep_local in [false, true] {
            let (mut bytes, scope, _, input_at) = hole_point_stream_version(version);
            let mut inputs = Vec::new();
            inputs.push(1);
            inputs.extend_from_slice(&500u64.to_le_bytes());
            inputs.extend_from_slice(&[0, 1]);
            inputs.extend_from_slice(&7u32.to_le_bytes());
            inputs.push(1);
            inputs.extend_from_slice(&501u64.to_le_bytes());
            inputs.push(1);
            inputs.extend_from_slice(&8u32.to_le_bytes());
            lp_utf16(&mut inputs, "00000000-0000-0000-0000-000000000001");
            inputs.push(1);
            let local_target_offset = u64_from_index(input_at + inputs.len() + 1);
            let count = if keep_local {
                inputs.extend_from_slice(&bytes[input_at..input_at + 11]);
                3u32
            } else {
                2u32
            };
            bytes[input_at - 4..input_at].copy_from_slice(&count.to_le_bytes());
            bytes.splice(input_at..input_at + 11, inputs);
            let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
            let types = crate::design::decode::meta::StreamTypes::from_iter([(
                55_u64,
                (POINT_DIRECTION_TYPE_GUID, version),
            )]);
            for kind in [DesignFeatureKind::Hole, DesignFeatureKind::AsBuilt] {
                let mut scope = scope.clone();
                scope
                    .try_edit(|draft| draft.payload = kind.clone().try_into().unwrap())
                    .unwrap();
                let hole = crate::test_support::with_decode_context(|ctx| {
                    exact_hole_construction_with_ctx(ctx, &bytes, &records, &scope, &types, &kind)
                })
                .unwrap()
                .expect("solved placement");
                let point = hole.construction;
                assert_eq!(point.reference_type, 19);
                assert_f64_array(
                    point.position.map(cadmpeg_ir::scalar::FiniteReal::get),
                    [1.25, -2.5, 3.75],
                );
                assert_f64_array(
                    point.direction.map(cadmpeg_ir::scalar::FiniteReal::get),
                    [0.0, 0.0, 1.0],
                );
                assert_eq!(point.tangent_point_data.is_some(), version != 1);
                if keep_local {
                    let [input] = point.input_records.as_slice() else {
                        panic!("one local input");
                    };
                    assert_eq!((input.value, input.offset), (378, local_target_offset));
                } else {
                    assert!(point.input_records.is_empty());
                }
                assert_eq!(
                    hole.input_loss.unwrap().code,
                    crate::loss::F3dLossCode::FeaturePointDirectionInputsUnrepresented.kind(),
                );
            }
        }
    }
}

fn assert_f64_array<const N: usize>(actual: [f64; N], expected: [f64; N]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < EPS_HOLE_TEST_VALUE);
    }
}

/// The fields that every hole point stream states, in any point record version.
#[track_caller]
fn assert_hole_point_carrier(
    construction: &crate::records::feature::hole::DesignHoleConstruction,
    position_at: usize,
    input_reference_at: usize,
) {
    assert_eq!(construction.point_record_index, 55);
    assert_f64_array(
        construction
            .position
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        [1.25, -2.5, 3.75],
    );
    assert_eq!(construction.position_offset, u64_from_index(position_at));
    assert_f64_array(
        construction
            .direction
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        [0.0, 0.0, 1.0],
    );
    assert_f64_array(
        construction
            .point_parameters
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        [0.125, -0.25],
    );
    assert_eq!(construction.reference_type, 19);
    assert_eq!(
        construction
            .input_records
            .iter()
            .map(|reference| reference.value)
            .collect::<Vec<_>>(),
        [378]
    );
    assert_eq!(
        construction
            .input_records
            .iter()
            .map(|reference| reference.offset)
            .collect::<Vec<_>>(),
        [u64_from_index(input_reference_at + 1)]
    );
}

fn hole_point_stream() -> (Vec<u8>, DesignParameterScope, usize, usize) {
    hole_point_stream_version(4)
}

fn hole_point_stream_version(version: u32) -> (Vec<u8>, DesignParameterScope, usize, usize) {
    hole_point_stream_tail(version, if version == 1 { &[0x55; 13] } else { &[] })
}

fn hole_point_stream_tail(
    version: u32,
    class_tail: &[u8],
) -> (Vec<u8>, DesignParameterScope, usize, usize) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"282");
    bytes.extend_from_slice(&55u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    let position_at = bytes.len();
    for value in [1.25_f64, -2.5, 3.75] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.0_f64, 0.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.125_f64, -0.25] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&19u32.to_le_bytes());
    if version == 4 {
        bytes.push(0x7f);
    }
    if matches!(version, 2 | 4) {
        for value in [-1.0_f64, -1.0, -1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    let input_reference_at = bytes.len();
    bytes.push(1);
    bytes.extend_from_slice(&378u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(class_tail);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"259");
    bytes.extend_from_slice(&55u32.to_le_bytes());

    let mut scope = DesignParameterScope::empty(
        "generated:hole#0",
        crate::records::feature::scope::DesignFeatureKind::Hole,
        12,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = {
                let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
                values.push(55);
                crate::records::identity::ReferenceRun::unlocated(values)
            };
            draft.layout_fixture_frame();
        })
        .unwrap();
    (bytes, scope, position_at, input_reference_at)
}

#[test]
fn hole_construction_reads_the_versioned_point_and_direction_carrier() {
    let (bytes, scope, position_at, input_reference_at) = hole_point_stream();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([(
            55_u64,
            (POINT_DIRECTION_TYPE_GUID, 4),
        )]),
    )
    .expect("hole point carrier");

    assert_eq!(construction.point_record_byte_offset, 0);
    assert_hole_point_carrier(&construction, position_at, input_reference_at);
    assert_eq!(
        construction.direction_offset,
        u64_from_index(position_at + 24)
    );
    assert_eq!(
        construction
            .tangent_point_data
            .as_ref()
            .and_then(|tangent| tangent.prefix),
        Some(0x7f)
    );
    assert_f64_array(
        construction
            .tangent_point_data
            .as_ref()
            .map(|tangent| tangent.data.value.map(cadmpeg_ir::scalar::FiniteReal::get))
            .expect("version-four tangent point data"),
        [-1.0, -1.0, -1.0],
    );
}

#[test]
fn hole_construction_reads_the_legacy_point_and_direction_carrier_without_tangent_data() {
    let (bytes, scope, position_at, input_reference_at) = hole_point_stream_version(1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([(
            55_u64,
            (POINT_DIRECTION_TYPE_GUID, 1),
        )]),
    )
    .expect("legacy hole point carrier");

    assert_hole_point_carrier(&construction, position_at, input_reference_at);
    assert_eq!(
        construction
            .tangent_point_data
            .as_ref()
            .and_then(|tangent| tangent.prefix),
        None
    );
    assert_eq!(construction.tangent_point_data, None);
    assert_eq!(
        construction
            .tangent_point_data
            .as_ref()
            .map(|tangent| tangent.data.offset),
        None
    );
}

/// The bytes that a version-four carrier stores after its counted reference
/// run: two zero bytes and one more counted marked reference.
const VERSION_FOUR_CLASS_TAIL: [u8; 17] = [0, 0, 1, 0, 0, 0, 1, 132, 1, 0, 0, 0, 0, 0, 0, 0, 0];

#[test]
fn hole_construction_reads_a_version_four_class_tail_before_its_paired_header() {
    let (bytes, scope, _, _) = hole_point_stream_tail(4, &VERSION_FOUR_CLASS_TAIL);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([(
            55_u64,
            (POINT_DIRECTION_TYPE_GUID, 4),
        )]),
    )
    .expect("version-four carrier with its class tail");
    assert_eq!(
        construction
            .input_records
            .iter()
            .map(|reference| reference.value)
            .collect::<Vec<_>>(),
        [378]
    );
}

#[test]
fn hole_construction_refuses_another_record_before_its_paired_header() {
    let mut tail = Vec::new();
    indexed_header(&mut tail, *b"300", 90);
    for version in [1, 2, 4] {
        let (bytes, scope, _, _) = hole_point_stream_tail(version, &tail);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        assert!(exact_hole_construction(
            &bytes,
            &records,
            &scope,
            &crate::design::decode::meta::StreamTypes::from_iter([(
                55_u64,
                (POINT_DIRECTION_TYPE_GUID, version)
            )]),
        )
        .is_none());
    }
}

/// One version-three point-data record frame with a single input reference.
fn point_data_frame(
    bytes: &mut Vec<u8>,
    record_index: u32,
    position: [f64; 3],
    reference_type: u32,
) {
    indexed_header(bytes, *b"325", record_index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    bytes.push(0);
    for value in position {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&reference_type.to_le_bytes());
    for _ in 0..3 {
        bytes.extend_from_slice(&(-1.0_f64).to_le_bytes());
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&90u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    indexed_header(bytes, *b"259", record_index);
}

fn with_point_records(
    scope: &mut DesignParameterScope,
    bytes: &mut Vec<u8>,
    frames: &[(u32, [f64; 3], u32)],
) {
    for (record_index, position, reference_type) in frames {
        point_data_frame(bytes, *record_index, *position, *reference_type);
    }
    scope
        .try_edit(|draft| {
            let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
            values.extend(frames.iter().map(|frame| frame.0));
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(values);
            draft.layout_fixture_frame();
        })
        .unwrap();
}

#[test]
fn hole_locations_read_every_point_record_in_reference_order() {
    let (mut bytes, mut scope, _, _) = hole_point_stream();
    with_point_records(
        &mut scope,
        &mut bytes,
        &[(71, [3.0, 1.5, 2.0], 10), (70, [1.0, 1.5, 2.0], 10)],
    );
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
            (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
            (71_u64, (super::POINT_DATA_TYPE_GUID, 3)),
        ]),
    )
    .expect("hole carrier with its point records");
    let read: Vec<_> = construction
        .locations
        .iter()
        .map(|location| {
            (
                location.record_index,
                location.position.map(cadmpeg_ir::scalar::FiniteReal::get),
                location.reference_type,
            )
        })
        .collect();
    assert_eq!(read, [(71, [3.0, 1.5, 2.0], 10), (70, [1.0, 1.5, 2.0], 10)]);
    for location in &construction.locations {
        let at = usize::try_from(location.position_offset).unwrap();
        assert_eq!(
            cadmpeg_core::decode::View::f64_le_at(&bytes, at),
            Some(location.position[0].get())
        );
    }
}

#[test]
fn hole_locations_keep_the_sole_input_of_a_vertex_rule_record() {
    let (mut bytes, mut scope, _, _) = hole_point_stream();
    with_point_records(
        &mut scope,
        &mut bytes,
        &[(70, [1.0, 1.5, 2.0], 10), (71, [3.0, 1.5, 2.0], 17)],
    );
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
            (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
            (71_u64, (super::POINT_DATA_TYPE_GUID, 3)),
        ]),
    )
    .expect("hole carrier with its point records");
    let inputs: Vec<_> = construction
        .locations
        .iter()
        .map(|location| {
            location
                .vertex_input
                .as_ref()
                .map(|input| (input.record_index(), input.carrier().is_none()))
        })
        .collect();
    assert_eq!(inputs, [Some((90, true)), None]);
}

#[test]
fn hole_locations_read_the_edge_of_a_center_and_of_a_point_on_an_edge() {
    let (mut bytes, mut scope, _, _) = hole_point_stream();
    let position = [1.0, 1.5, 2.0];
    with_point_records(
        &mut scope,
        &mut bytes,
        &[(70, position, 5), (71, position, 11), (72, position, 17)],
    );
    let read = |bytes: &[u8]| {
        let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
        exact_hole_construction(
            bytes,
            &records,
            &scope,
            &StreamTypes::from_iter([
                (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
                (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
                (71_u64, (super::POINT_DATA_TYPE_GUID, 3)),
                (72_u64, (super::POINT_DATA_TYPE_GUID, 3)),
            ]),
        )
        .expect("hole carrier with its point records")
        .locations
    };
    // The two f64 parameters end one null reference before the position.
    let fraction_at = usize::try_from(read(&bytes)[1].position_offset).unwrap() - 17;
    bytes[fraction_at..fraction_at + 8].copy_from_slice(&0.5_f64.to_le_bytes());
    let edges: Vec<_> = read(&bytes)
        .into_iter()
        .map(|location| {
            let edge = location.edge?;
            let fraction = edge
                .fraction
                .map(|fraction| (fraction.value.get(), fraction.offset));
            Some((edge.record_index, fraction))
        })
        .collect();
    assert_eq!(
        edges,
        [
            Some((90, None)),
            Some((90, Some((0.5, u64_from_index(fraction_at))))),
            None
        ]
    );
}

/// One reconstructed plane record, which has one indexed header: an empty
/// record name, the extent minima, a zero byte, the origin, the u axis, the v
/// axis, and the extent maxima.
fn reconstructed_plane_frame(bytes: &mut Vec<u8>, record_index: u32, frame: [[f64; 3]; 3]) {
    indexed_header(bytes, *b"385", record_index);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    for value in [-5.0_f64, -5.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0);
    for value in frame.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [5.0_f64, 5.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 9]);
}

const SELECTION_RECORD: u64 = 90;
const PLANE_FRAME: [[f64; 3]; 3] = [[0.5, 0.25, 2.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]];

fn plane_location_types(
    plane_record: u64,
    plane_version: u32,
) -> crate::design::decode::meta::StreamTypes<'static> {
    crate::design::decode::meta::StreamTypes::from_iter([
        (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
        (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
        (SELECTION_RECORD, (HOLE_FACE_SELECTION_TYPE_GUID, 1)),
        (
            plane_record,
            (super::RECONSTRUCTED_PLANE_TYPE_GUID, plane_version),
        ),
    ])
}

fn plane_location(
    types: &crate::design::decode::meta::StreamTypes<'_>,
    plane_records: &[u32],
) -> Option<crate::records::feature::hole::DesignHolePlane> {
    let (mut bytes, mut scope, _, _) = hole_point_stream();
    with_point_records(&mut scope, &mut bytes, &[(70, [0.5, 1.0, 2.0], 17)]);
    for record_index in plane_records {
        reconstructed_plane_frame(&mut bytes, *record_index, PLANE_FRAME);
    }
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(&bytes, &records, &scope, types)
        .expect("hole carrier with its point record");
    let [location] = construction.locations.as_slice() else {
        panic!("one location");
    };
    if let Some(plane) = &location.plane {
        let at = usize::try_from(plane.origin_offset).unwrap();
        assert_eq!(
            cadmpeg_core::decode::View::f64_le_at(&bytes, at),
            Some(plane.origin[0].get())
        );
    }
    location.plane.clone()
}

#[test]
fn hole_location_reads_the_reconstructed_plane_of_its_selection() {
    let plane = plane_location(&plane_location_types(93, 0), &[93]).expect("plane");
    assert_eq!(plane.selection_record_index, 90);
    assert_eq!(plane.record_index, 93);
    assert_eq!(
        plane.origin.map(cadmpeg_ir::scalar::FiniteReal::get),
        PLANE_FRAME[0]
    );
    assert_eq!(
        plane.u_axis.map(cadmpeg_ir::scalar::FiniteReal::get),
        PLANE_FRAME[1]
    );
    assert_eq!(
        plane.v_axis.map(cadmpeg_ir::scalar::FiniteReal::get),
        PLANE_FRAME[2]
    );
}

#[test]
fn hole_location_reads_no_plane_for_another_plane_record_form() {
    // Another type version is another record form.
    assert_eq!(plane_location(&plane_location_types(93, 1), &[93]), None);
    // A plane record beyond the selection chain belongs to no selection.
    assert_eq!(
        plane_location(&plane_location_types(91 + 16, 0), &[91 + 16]),
        None
    );
    // A selection without a plane record in its chain reads no plane.
    assert_eq!(plane_location(&plane_location_types(93, 0), &[]), None);
    // Two plane records in one chain are ambiguous.
    let mut types = plane_location_types(93, 0);
    types.insert(94, (super::RECONSTRUCTED_PLANE_TYPE_GUID, 0));
    assert_eq!(plane_location(&types, &[93, 94]), None);
}

#[test]
fn hole_location_plane_stops_at_the_next_direct_selection() {
    let mut types = plane_location_types(93, 0);
    types.insert(91, (HOLE_FACE_SELECTION_TYPE_GUID, 1));
    assert_eq!(plane_location(&types, &[93]), None);
}

#[test]
fn hole_locations_drop_the_run_when_one_point_record_does_not_read() {
    let (mut bytes, mut scope, _, _) = hole_point_stream();
    with_point_records(&mut scope, &mut bytes, &[(70, [1.0, 1.5, 2.0], 10)]);
    scope
        .try_edit(|draft| {
            let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
            values.push(71);
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(values);
            draft.layout_fixture_frame();
        })
        .unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
            (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
            (71_u64, (super::POINT_DATA_TYPE_GUID, 3)),
        ]),
    )
    .expect("hole carrier");
    assert!(construction.locations.is_empty());
}

/// Append the direct persistent selection envelope at `record`, whose
/// identity record `record + 3` stores `identity`, and the header of
/// `record + 4`. Returns the offsets of the identity record, of the primary
/// identity, and of the next header.
fn push_face_selection(bytes: &mut Vec<u8>, record: u32, identity: u64) -> [usize; 3] {
    indexed_header(bytes, *b"333", record);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&(record + 3).to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(bytes, "53aa8ab4-194a-434b-bd52-8c6d761dc147");
    lp_utf16(bytes, "8e685642-4d68-4909-96d0-0dd4437491b6");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 7]);
    indexed_header(bytes, *b"265", record);
    indexed_header(bytes, *b"301", record + 1);
    indexed_header(bytes, *b"446", record + 2);
    let identity_at = bytes.len();
    indexed_header(bytes, *b"429", record + 3);
    bytes.extend_from_slice(&[0; 10]);
    let primary_identity_at = bytes.len();
    bytes.extend_from_slice(&identity.to_le_bytes());
    let next_at = bytes.len();
    indexed_header(bytes, *b"311", record + 4);
    [identity_at, primary_identity_at, next_at]
}

#[test]
fn hole_face_selection_reads_the_direct_persistent_identity_envelope() {
    let mut bytes = Vec::new();
    let [identity_at, primary_identity_at, next_at] = push_face_selection(&mut bytes, 100, 246);

    let mut scope = DesignParameterScope::empty(
        "generated:hole#0",
        crate::records::feature::scope::DesignFeatureKind::Hole,
        12,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = {
                let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
                values.push(100);
                crate::records::identity::ReferenceRun::unlocated(values)
            };
            draft.layout_fixture_frame();
        })
        .unwrap();
    let selection = exact_hole_face_selection(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([(
            100_u64,
            (HOLE_FACE_SELECTION_TYPE_GUID, 1),
        )]),
        None,
    )
    .expect("direct Hole face selection");

    assert_eq!(selection.record_index, 100);
    assert_eq!(selection.class_tag.as_str(), "333");
    assert_eq!(
        selection.asset_id.as_str(),
        "53aa8ab4-194a-434b-bd52-8c6d761dc147"
    );
    assert_eq!(
        selection.context_id.as_str(),
        "8e685642-4d68-4909-96d0-0dd4437491b6"
    );
    assert_eq!(selection.identity_record_index, 103);
    assert_eq!(
        selection.identity_record_offset,
        u64_from_index(identity_at)
    );
    assert_eq!(selection.primary_identity, 246);
    assert_eq!(
        selection.primary_identity_offset,
        u64_from_index(primary_identity_at)
    );
    assert_eq!(selection.next_record_index, 104);
    assert_eq!(selection.next_byte_offset, u64_from_index(next_at));
    assert!(selection.historical_face_candidates.is_empty());
}

#[test]
fn a_plane_point_carrier_keeps_the_selection_that_its_one_input_names() {
    let read = |reference_type: u32, input: u64, qualified: bool| {
        let (mut bytes, mut scope, position_at, input_reference_at) = hole_point_stream();
        let reference_type_at = position_at + 64;
        bytes[reference_type_at..reference_type_at + 4]
            .copy_from_slice(&reference_type.to_le_bytes());
        bytes[input_reference_at + 1..input_reference_at + 9].copy_from_slice(&input.to_le_bytes());
        if qualified {
            let mut inputs = vec![1];
            inputs.extend_from_slice(&501u64.to_le_bytes());
            inputs.push(1);
            inputs.extend_from_slice(&8u32.to_le_bytes());
            lp_utf16(&mut inputs, "00000000-0000-0000-0000-000000000001");
            inputs.push(1);
            bytes[input_reference_at - 4..input_reference_at].copy_from_slice(&2u32.to_le_bytes());
            bytes.splice(input_reference_at..input_reference_at, inputs);
        }
        push_face_selection(&mut bytes, 100, 246);
        push_face_selection(&mut bytes, 110, 246);
        scope
            .try_edit(|draft| {
                draft.reference_members = {
                    let mut values: Vec<u32> = draft.reference_members.values().copied().collect();
                    values.extend([100, 110]);
                    crate::records::identity::ReferenceRun::unlocated(values)
                };
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let types = crate::design::decode::meta::StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, 4)),
            (100_u64, (HOLE_FACE_SELECTION_TYPE_GUID, 1)),
            (110_u64, (HOLE_FACE_SELECTION_TYPE_GUID, 1)),
        ]);
        let construction =
            exact_hole_construction(&bytes, &records, &scope, &types).expect("hole carrier");
        let mut as_built = scope.clone();
        as_built
            .try_edit(|draft| {
                draft.payload = crate::records::feature::scope::DesignFeatureKind::AsBuilt
                    .try_into()
                    .unwrap();
            })
            .unwrap();
        let as_built = crate::test_support::with_decode_context(|ctx| {
            exact_hole_construction_with_ctx(
                ctx,
                &bytes,
                &records,
                &as_built,
                &types,
                &crate::records::feature::scope::DesignFeatureKind::AsBuilt,
            )
        })
        .unwrap()
        .expect("as-built carrier");
        assert_eq!(as_built.construction.plane_selection, None);
        let record = |selection: Option<crate::records::feature::hole::DesignHoleFaceSelection>| {
            selection.map(|selection| selection.record_index)
        };
        (
            record(construction.face_selection),
            record(construction.plane_selection),
        )
    };
    assert_eq!(read(14, 110, false), (None, Some(110)));
    assert_eq!(read(14, 100, false), (None, Some(100)));
    assert_eq!(read(19, 110, false), (None, None));
    assert_eq!(read(14, 120, false), (None, None));
    assert_eq!(read(14, 110, true), (None, None));
}

const LEGACY: super::ExtentLayout = super::ExtentLayout {
    leading_word: false,
    control: false,
};
const BARE: super::ExtentLayout = super::ExtentLayout {
    leading_word: false,
    control: true,
};
const WORDED: super::ExtentLayout = super::ExtentLayout {
    leading_word: true,
    control: true,
};

/// The block after the extent controls of type versions 5 and 7: u32 `1`,
/// four counted UTF-16 names, and the u32 hole type.
fn standard_block(names: [&str; 4], hole_type: u32) -> Vec<u8> {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    for name in names {
        let units: Vec<u16> = name.encode_utf16().collect();
        bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&hole_type.to_le_bytes());
    bytes
}

const NO_NAMES: [&str; 4] = ["", "", "", ""];
const M3: [&str; 4] = [
    "Ansi Metric M Profile",
    "Normal",
    "M3",
    "Flat Head Machine Screw",
];

fn extent_payload(controls: &[u8], saved: bool) -> Vec<u8> {
    let mut bytes = vec![0, 1];
    bytes.extend_from_slice(&u32::from(saved).to_le_bytes());
    if saved {
        for text in [
            "SavedHoleDepthInNonDistanceExtentsCase",
            "IntrinsicMetaTypedouble",
        ] {
            bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    }
    bytes.extend_from_slice(controls);
    bytes
}

#[test]
fn hole_extent_reads_distance_and_saved_through_all() {
    for control in [0, 1] {
        let bytes = extent_payload(&[0, 0, 0, 0, 1, 1, control, 0], control == 1);
        let extent = super::hole_extent_payload(&bytes, 0, WORDED).unwrap();
        assert_eq!(extent.extent_control, Some(control));
        let word = extent.leading_word.unwrap();
        assert_eq!(word.value, 0);
        assert_eq!(
            cadmpeg_core::decode::View::u32_le_at(&bytes, usize::try_from(word.offset).unwrap()),
            Some(0)
        );
        let saved = extent.saved_non_distance_depth;
        assert_eq!(saved.is_some(), control == 1);
        if let Some(saved) = saved {
            assert!((saved.value.get() - 1.0).abs() < EPS_HOLE_TEST_VALUE);
            assert_eq!(
                cadmpeg_core::decode::View::f64_le_at(
                    &bytes,
                    usize::try_from(saved.offset).unwrap()
                ),
                Some(1.0)
            );
        }
    }
}

#[test]
fn a_hole_reads_its_extent_beside_another_property() {
    for saved in [false, true] {
        let plain = extent_payload(&[0, 0, 0, 0, 1, 1, u8::from(saved), 0], saved);
        let extended = crate::test_support::with_another_property(&plain, 2);
        let [expected, extent] = [plain, extended]
            .map(|payload| super::hole_extent_payload(&payload, 0, WORDED).unwrap());
        assert_eq!(extent.extent_control, expected.extent_control);
        let depth = |extent: &crate::records::feature::hole::DesignHoleExtent| {
            extent
                .saved_non_distance_depth
                .as_ref()
                .map(|depth| depth.value)
        };
        assert_eq!(depth(&extent), depth(&expected));
        assert_eq!(depth(&extent).is_some(), saved);
    }
}

#[test]
fn hole_extent_leading_word_follows_the_type_version() {
    let word = extent_payload(&[2, 0, 0, 0, 1, 1, 0, 0], false);
    let extent = super::hole_extent_payload(&word, 0, WORDED).unwrap();
    assert_eq!(extent.leading_word.map(|word| word.value), Some(2));
    assert!(super::hole_extent_payload(&word, 0, BARE).is_none());

    let bare = extent_payload(&[1, 1, 0, 0], false);
    let extent = super::hole_extent_payload(&bare, 0, BARE).unwrap();
    assert_eq!(extent.extent_control, Some(0));
    assert_eq!(extent.leading_word, None);
    assert!(super::hole_extent_payload(&bare, 0, WORDED).is_none());

    let legacy = extent_payload(&[1, 1, 0, 1], false);
    let extent = super::hole_extent_payload(&legacy, 0, LEGACY).unwrap();
    assert_eq!(extent.extent_control, None);
    assert_eq!(extent.leading_word, None);
    assert!(super::hole_extent_payload(&extent_payload(&[1, 1, 0, 1], true), 0, LEGACY).is_none());
    assert!(super::hole_extent_payload(&extent_payload(&[1, 0, 0, 1], false), 0, LEGACY).is_none());

    assert_eq!(super::extent_layout(3), Some(LEGACY));
    assert_eq!(super::extent_layout(4), Some(BARE));
    assert_eq!(super::extent_layout(5), Some(WORDED));
    assert_eq!(super::extent_layout(7), Some(WORDED));
    for unproven in [1, 2, 6, 8] {
        assert_eq!(super::extent_layout(unproven), None);
    }
}

#[test]
fn hole_extent_refuses_other_control_spellings_and_truncation() {
    for controls in [
        [0, 0, 0, 0, 1, 0, 0, 0],
        [0, 0, 0, 0, 0, 1, 0, 0],
        [0, 0, 0, 0, 1, 1, 2, 0],
        [0, 0, 0, 0, 1, 1, 1, 2],
    ] {
        assert!(super::hole_extent_payload(&extent_payload(&controls, true), 0, WORDED).is_none());
    }
    let bytes = extent_payload(&[0, 0, 0, 0, 1, 1, 1, 0], true);
    for end in 0..bytes.len() {
        assert!(super::hole_extent_payload(&bytes[..end], 0, WORDED).is_none());
    }
}

#[test]
fn hole_direction_control_reads_after_the_controls_of_a_worded_extent() {
    for control in [0, 1] {
        let mut controls = vec![0, 0, 0, 0, 1, 1, 0, 0];
        controls.extend_from_slice(&standard_block(NO_NAMES, 0));
        assert_eq!(controls.len(), 4 + 28);
        controls.push(control);
        let bytes = extent_payload(&controls, false);
        let extent = super::hole_extent_payload(&bytes, 0, WORDED).unwrap();
        let read = extent.direction_control.unwrap();
        assert_eq!(read.value, control);
        assert_eq!(usize::try_from(read.offset).unwrap(), bytes.len() - 1);
    }
}

#[test]
fn hole_direction_control_is_absent_when_it_is_not_stored_or_not_valid() {
    let mut controls = vec![0, 0, 0, 0, 1, 1, 0, 0];
    controls.extend_from_slice(&standard_block(NO_NAMES, 0));
    let short = extent_payload(&controls, false);
    let extent = super::hole_extent_payload(&short, 0, WORDED).unwrap();
    assert_eq!(extent.direction_control, None);

    controls.push(2);
    let invalid = extent_payload(&controls, false);
    let extent = super::hole_extent_payload(&invalid, 0, WORDED).unwrap();
    assert_eq!(extent.direction_control, None);
    assert_eq!(extent.extent_control, Some(0));

    let mut bare = vec![1, 1, 0, 0];
    bare.extend_from_slice(&[0; 24]);
    bare.push(1);
    let extent = super::hole_extent_payload(&extent_payload(&bare, false), 0, BARE).unwrap();
    assert_eq!(extent.direction_control, None);
}

#[test]
fn hole_extent_reads_the_shared_absent_property_prologue() {
    let bytes = [0, 0, 5, 0, 0, 0, 1, 1, 0, 0];
    let extent = super::hole_extent_payload(&bytes, 0, WORDED).unwrap();
    assert_eq!(extent.extent_control, Some(0));
    assert_eq!(extent.leading_word.map(|word| word.value), Some(5));
    assert!(extent.saved_non_distance_depth.is_none());
}

/// Extent controls, saved-depth property, Hole type version, expected control.
type ExtentForm = (&'static [u8], bool, Option<u32>, Option<Option<u8>>);

#[test]
fn hole_extent_uses_the_admitted_scope_frame_without_a_point_carrier() {
    let forms: [ExtentForm; 6] = [
        (&[0, 0, 0, 0, 1, 1, 0, 0], false, Some(7), Some(Some(0))),
        (&[0, 0, 0, 0, 1, 1, 1, 0], true, Some(5), Some(Some(1))),
        (&[1, 1, 0, 0], false, Some(4), Some(Some(0))),
        (&[1, 1, 0, 1], false, Some(3), Some(None)),
        (&[1, 1, 0, 0], false, Some(7), None),
        (&[0, 0, 0, 0, 1, 1, 0, 0], false, None, None),
    ];
    for (controls, saved, version, expected) in forms {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"256", 1);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&extent_payload(controls, saved));
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        lp_utf16(&mut bytes, "Hole");
        let mut tail = [0; 78];
        tail[..4].copy_from_slice(&1u32.to_le_bytes());
        tail[31..35].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(&tail);
        indexed_header(&mut bytes, *b"257", 1);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let scope = crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
            &bytes,
            &records,
            1,
            &"256".to_owned().try_into().unwrap(),
            0,
        )
        .unwrap()
        .unwrap();
        assert!(scope.hole_construction().is_none());
        assert_eq!(
            super::hole_extent(&bytes, &scope, version).map(|extent| extent.extent_control),
            expected
        );
    }
}

#[test]
fn a_standard_hole_reads_its_sizing_names_and_the_direction_after_them() {
    let mut controls = vec![1, 0, 0, 0, 1, 1, 0, 1];
    controls.extend_from_slice(&standard_block(M3, 2));
    controls.push(1);
    let bytes = extent_payload(&controls, false);
    let extent = super::hole_extent_payload(&bytes, 0, WORDED).unwrap();
    assert_eq!(extent.extent_control, Some(0));
    let hole_type = extent.hole_type.as_ref().unwrap();
    assert_eq!(hole_type.value, 2);
    assert_eq!(usize::try_from(hole_type.offset).unwrap(), bytes.len() - 5);
    let read = extent.direction_control.unwrap();
    assert_eq!(
        (read.value, usize::try_from(read.offset).unwrap()),
        (1, bytes.len() - 1)
    );
    let standard = extent.standard.unwrap();
    assert_eq!(
        [
            standard.standard.as_str(),
            standard.fit.as_str(),
            standard.size.as_str(),
            standard.fastener.as_str()
        ],
        M3
    );
    let names_length = 4 * 4 + 2 * M3.iter().map(|name| name.len()).sum::<usize>();
    assert_eq!(
        usize::try_from(standard.offset).unwrap(),
        bytes.len() - 1 - 4 - names_length
    );
}

#[test]
fn hole_type_metadata_roundtrips_and_rejects_an_unknown_type() {
    use crate::records::feature::hole::DesignHoleExtent;
    let legacy: DesignHoleExtent =
        json::from_value(cadmpeg_core::json!({"extent_control":0})).unwrap();
    assert_eq!(legacy.hole_type, None);
    for value in [0, 1, 2] {
        let encoded =
            cadmpeg_core::json!({"extent_control":0,"hole_type":{"value":value,"offset":17}});
        let extent: DesignHoleExtent = json::from_value(encoded.clone()).unwrap();
        assert_eq!(extent.hole_type.as_ref().unwrap().value, value);
        assert_eq!(json::to_value(extent).unwrap(), encoded);
    }
    assert!(json::from_value::<DesignHoleExtent>(
        cadmpeg_core::json!({"hole_type":{"value":3,"offset":17}})
    )
    .is_err());
}

#[test]
fn the_standard_flag_must_agree_with_the_sizing_names() {
    for (flag, names) in [(0, M3), (1, NO_NAMES), (1, ["", "Normal", "M3", "Screw"])] {
        let mut controls = vec![0, 0, 0, 0, 1, 1, 0, flag];
        controls.extend_from_slice(&standard_block(names, 2));
        controls.push(1);
        let extent =
            super::hole_extent_payload(&extent_payload(&controls, false), 0, WORDED).unwrap();
        assert_eq!(extent.extent_control, Some(0), "flag {flag}");
        assert_eq!(extent.direction_control, None, "flag {flag}");
        assert_eq!(extent.standard, None, "flag {flag}");
    }
}

#[test]
fn a_block_without_its_one_word_or_with_another_hole_type_reads_no_direction() {
    for (one, hole_type) in [(0_u32, 0_u32), (2, 0), (1, 3)] {
        let mut block = standard_block(NO_NAMES, hole_type);
        block[..4].copy_from_slice(&one.to_le_bytes());
        let mut controls = vec![0, 0, 0, 0, 1, 1, 0, 0];
        controls.extend_from_slice(&block);
        controls.push(1);
        let extent =
            super::hole_extent_payload(&extent_payload(&controls, false), 0, WORDED).unwrap();
        assert_eq!(
            extent.direction_control, None,
            "one {one}, hole type {hole_type}"
        );
    }
    for hole_type in 0..=2 {
        let mut controls = vec![0, 0, 0, 0, 1, 1, 0, 0];
        controls.extend_from_slice(&standard_block(NO_NAMES, hole_type));
        controls.push(1);
        let extent =
            super::hole_extent_payload(&extent_payload(&controls, false), 0, WORDED).unwrap();
        assert!(extent.direction_control.is_some(), "hole type {hole_type}");
        assert_eq!(extent.hole_type.unwrap().value, hole_type);
    }
}

#[test]
fn a_sizing_name_longer_than_the_bound_reads_no_direction() {
    let long = "M".repeat(super::MAX_HOLE_STANDARD_NAME + 1);
    for (names, read) in [
        (["Ansi", "Normal", &long[1..], "Screw"], true),
        (["Ansi", "Normal", long.as_str(), "Screw"], false),
    ] {
        let mut controls = vec![0, 0, 0, 0, 1, 1, 0, 1];
        controls.extend_from_slice(&standard_block(names, 0));
        controls.push(1);
        let extent =
            super::hole_extent_payload(&extent_payload(&controls, false), 0, WORDED).unwrap();
        assert_eq!(extent.direction_control.is_some(), read);
    }
}

#[test]
fn the_standard_flag_is_refused_without_the_leading_word() {
    let mut controls = vec![1, 1, 0, 1];
    controls.extend_from_slice(&standard_block(M3, 2));
    controls.push(1);
    assert!(super::hole_extent_payload(&extent_payload(&controls, false), 0, BARE).is_none());
}

#[test]
fn hole_construction_reads_version_two_tangent_data_without_a_prefix() {
    let (mut bytes, mut scope, position_at, input_reference_at) =
        hole_point_stream_tail(2, &[0x55; 17]);
    with_point_records(&mut scope, &mut bytes, &[(70, [1.25, -2.5, 3.75], 6)]);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let construction = exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &crate::design::decode::meta::StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, 2)),
            (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
        ]),
    )
    .expect("version-two hole point carrier");
    assert_f64_array(
        construction
            .position
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        [1.25, -2.5, 3.75],
    );
    assert_eq!(construction.position_offset, u64_from_index(position_at));
    assert_f64_array(
        construction
            .direction
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        [0.0, 0.0, 1.0],
    );
    assert_eq!(construction.reference_type, 19);
    let tangent = construction.tangent_point_data.as_ref().unwrap();
    assert_eq!(tangent.prefix, None);
    assert_eq!(tangent.data.offset, 93);
    assert_f64_array(
        tangent.data.value.map(cadmpeg_ir::scalar::FiniteReal::get),
        [-1.0; 3],
    );
    assert_eq!(
        construction
            .input_records
            .iter()
            .map(|input| (input.value, input.offset))
            .collect::<Vec<_>>(),
        [(378, u64_from_index(input_reference_at + 1))]
    );
    assert_eq!(input_reference_at, 121);
    let points = construction.entry_points().unwrap();
    assert_eq!(points.len(), 1);
    assert_f64_array(
        points[0].map(cadmpeg_ir::scalar::FiniteReal::get),
        [1.25, -2.5, 3.75],
    );
    assert_eq!(construction.drilling_direction(0), Some([0.0, 0.0, -1.0]));
    let wire = json::to_string(&construction).unwrap();
    assert_eq!(
        serde_json::from_str::<crate::records::feature::hole::DesignHoleConstruction>(&wire)
            .unwrap(),
        construction
    );
}

const LOCATOR_TYPE: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
const OWNER_LOCATOR: u32 = 140;
const SOURCE_LOCATOR: u32 = 141;

/// A sketch-point Hole whose carrier of type version `version` and version-3
/// point record name the locators `references` after their inputs. The locators
/// have the poses of [`crate::test_support::direction_frame::located_direction`].
fn located_hole(
    version: u32,
    references: [Option<u32>; 2],
) -> crate::records::feature::hole::DesignHoleConstruction {
    use crate::test_support::direction_frame::{push_locator, Locator};
    let mut pair = Vec::new();
    for reference in references {
        match reference {
            Some(record) => {
                crate::test_support::push_reference_u64(&mut pair, u64::from(record));
            }
            None => pair.push(0),
        }
    }
    let (mut bytes, mut scope, position_at, _) = hole_point_stream_tail(version, &pair);
    bytes[position_at..position_at + 24].fill(0);
    bytes[position_at + 64..position_at + 68].copy_from_slice(&13_u32.to_le_bytes());
    with_point_records(&mut scope, &mut bytes, &[(70, [0.3, 0.5, 0.7], 10)]);
    let paired_header = bytes.len() - 11;
    bytes.splice(paired_header..paired_header, pair);
    for (record, rows) in [
        (
            OWNER_LOCATOR,
            [
                [1.0, 0.0, 0.0, 5.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        ),
        (
            SOURCE_LOCATOR,
            [
                [0.0, 0.0, 1.0, 10.0],
                [0.0, 1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        ),
    ] {
        let locator = Locator {
            prefix: Some(3),
            table: Some(20),
            pose: Some(rows),
        };
        push_locator(&mut bytes, record, 12, locator);
    }
    indexed_header(&mut bytes, *b"257", SOURCE_LOCATOR + 1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    exact_hole_construction(
        &bytes,
        &records,
        &scope,
        &StreamTypes::from_iter([
            (55_u64, (POINT_DIRECTION_TYPE_GUID, version)),
            (70_u64, (super::POINT_DATA_TYPE_GUID, 3)),
            (u64::from(OWNER_LOCATOR), (LOCATOR_TYPE, 5)),
            (u64::from(SOURCE_LOCATOR), (LOCATOR_TYPE, 5)),
        ]),
    )
    .expect("a hole with its point record")
}

#[test]
fn a_hole_and_its_point_record_name_the_frames_of_their_numbers() {
    use crate::records::feature::direction_frame::DesignDirectionFrame;
    use crate::test_support::direction_frame::{assumed_direction, located_direction};
    let both = [Some(OWNER_LOCATOR), Some(SOURCE_LOCATOR)];
    for (version, references, frame, point_frame) in [
        (4, both, located_direction(), located_direction()),
        (1, both, assumed_direction(), located_direction()),
        (
            4,
            [None, None],
            DesignDirectionFrame::Owner,
            DesignDirectionFrame::Owner,
        ),
        (
            4,
            [Some(OWNER_LOCATOR), None],
            DesignDirectionFrame::Unread,
            DesignDirectionFrame::Unread,
        ),
    ] {
        let hole = located_hole(version, references);
        assert_eq!(hole.frame, frame);
        let [location] = hole.locations.as_slice() else {
            panic!("one point record")
        };
        assert_eq!(location.frame, point_frame);
        // The native record keeps the stored numbers.
        assert_f64_array(
            location.position.map(cadmpeg_ir::scalar::FiniteReal::get),
            [0.3, 0.5, 0.7],
        );
        let points = hole.entry_points().unwrap();
        let expected = if references == both {
            [5.7, -0.3, -0.5]
        } else {
            [0.3, 0.5, 0.7]
        };
        assert_f64_array(points[0].map(cadmpeg_ir::scalar::FiniteReal::get), expected);
    }
}

#[test]
fn an_older_carrier_without_a_reference_pair_names_no_locators() {
    let (bytes, scope, _, _) = hole_point_stream_version(1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let types = StreamTypes::from_iter([(55_u64, (POINT_DIRECTION_TYPE_GUID, 1))]);
    let hole = exact_hole_construction(&bytes, &records, &scope, &types).unwrap();
    assert_eq!(
        hole.frame,
        crate::records::feature::direction_frame::DesignDirectionFrame::Unstated
    );
}
