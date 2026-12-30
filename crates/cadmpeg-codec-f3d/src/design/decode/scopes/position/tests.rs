use super::*;
use crate::loss::F3dLossCode;
use crate::test_support::position::{fixture, reference, Record, OCCURRENCE_KEY};
use cadmpeg_core::serde_erase::json;

fn decode_joined(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Result<Option<(DesignCapturedPositions, bool)>, CodecError> {
    let read = decode(ctx, bytes, records, scope, types, None)?;
    Ok(read.map(|(mut positions, open)| {
        let set_aside = join_paths(ctx, bytes, scope, types, &mut positions, open);
        (positions, set_aside)
    }))
}

fn read(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<DesignCapturedPositions> {
    read_marked(bytes, scope, types).map(|(positions, _)| positions)
}

fn read_marked(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<(DesignCapturedPositions, bool)> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    crate::test_support::with_decode_context(|ctx| {
        decode_joined(ctx, bytes, &records, scope, types).unwrap()
    })
}

#[test]
fn identity_position_locators_read_the_typed_path_through_a_zero_marker_wrapper() {
    for version in [4, 5, 6] {
        let record = Record {
            version,
            flag: false,
            typed: false,
            joints: &[],
            rows: &[(0, 700, Some(MOVED))],
        };
        let (mut bytes, _) = record.bytes();
        let scope = admit(&bytes).unwrap();
        let mut types = StreamTypes::from_iter([(500, (TYPE_GUID, version))]);
        crate::test_support::position::append_identity_locator_path(
            &mut bytes,
            &mut types,
            version,
            &[OCCURRENCE_KEY],
        );
        let positions = read(&bytes, &scope, &types).unwrap();
        assert_eq!(positions.rows[0].target.value, 700);
        assert_eq!(positions.rows[0].path_index, Some(0));
        assert_eq!(
            positions.paths[0].occurrence_guids()[0].value.as_str(),
            OCCURRENCE_KEY
        );
        assert_eq!(
            positions.rows[0]
                .matrix
                .as_ref()
                .unwrap()
                .value
                .map(cadmpeg_ir::scalar::FiniteReal::get)
                .as_slice(),
            MOVED.concat().as_slice()
        );
        assert!(positions.valid_for_scope(&scope));
    }
}

#[test]
fn a_zero_marker_wrapper_joins_the_keys_of_each_path_record_that_it_names() {
    const KEYS: [&str; 4] = [
        OCCURRENCE_KEY,
        "22222222-2222-4333-8444-555555555555",
        "33333333-2222-4333-8444-555555555555",
        "44444444-2222-4333-8444-555555555555",
    ];
    let split: [&[&[&str]]; 3] = [
        &[&KEYS[..1], &KEYS[1..]],
        &[&KEYS[..2], &KEYS[2..]],
        &[&KEYS[..1], &KEYS[1..3], &KEYS[3..]],
    ];
    for version in [4, 5, 6] {
        for paths in split {
            let (mut bytes, _) = Record {
                version,
                flag: false,
                typed: false,
                joints: &[],
                rows: &[(0, 700, Some(MOVED))],
            }
            .bytes();
            let scope = admit(&bytes).unwrap();
            let mut types = StreamTypes::from_iter([(500, (TYPE_GUID, version))]);
            crate::test_support::position::append_identity_locator_paths(
                &mut bytes, &mut types, version, paths,
            );
            let positions = read(&bytes, &scope, &types).unwrap();
            assert_eq!(positions.rows[0].path_index, Some(0));
            assert_eq!(
                positions.paths[0]
                    .occurrence_guids()
                    .iter()
                    .map(|key| key.value.as_str())
                    .collect::<Vec<_>>(),
                KEYS
            );
            assert!(positions.valid_for_scope(&scope));
            assert!(joins_path_records(&bytes, &positions.paths[0]));
            let assumed = assumptions(&bytes, &scope, &types, &positions, false);
            assert_eq!(
                assumed.unwrap().code,
                F3dLossCode::PositionFrameAssumed.kind()
            );
            let mut last_of_stream = bytes.clone();
            last_of_stream.truncate(bytes.len() - 11);
            assert_eq!(read(&last_of_stream, &scope, &types), Some(positions));
            types.insert(702, ("00000000-0000-4000-8000-000000000002", 4));
            let positions = read(&bytes, &scope, &types).unwrap();
            assert!(positions.rows[0].path_index.is_none());
        }
    }
}

#[test]
fn a_wrapper_that_ends_the_stream_yields_to_one_with_a_record_after_it() {
    let (scope_bytes, scope, mut types) = fixture(&[Some(MOVED)]);
    let mut bytes = scope_bytes.clone();
    crate::test_support::position::append_identity_locator_paths(
        &mut bytes,
        &mut types,
        6,
        &[&[OCCURRENCE_KEY]],
    );
    let closing = bytes.split_off(bytes.len() - 11);
    let (single, set_aside) =
        read_marked(&[bytes.as_slice(), &closing].concat(), &scope, &types).unwrap();
    assert!(!set_aside);
    assert_eq!(single.rows[0].path_index, Some(0));
    assert!(assumptions(&bytes, &scope, &types, &single, false).is_none());
    let envelope = bytes[scope_bytes.len()..].to_vec();
    bytes.extend(envelope);
    let (positions, set_aside) = read_marked(&bytes, &scope, &types).unwrap();
    assert_eq!(positions, single);
    assert!(set_aside);
    let assumed = assumptions(&bytes, &scope, &types, &positions, set_aside);
    assert_eq!(
        assumed.unwrap().code,
        F3dLossCode::PositionFrameAssumed.kind()
    );
    bytes.extend(closing);
    let repeated = read(&bytes, &scope, &types).unwrap();
    assert!(repeated.rows[0].path_index.is_none());
}

#[test]
fn a_budget_that_refuses_joined_path_records_leaves_the_decode_running() {
    let keys = [OCCURRENCE_KEY; 64];
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED)]);
    crate::test_support::position::append_identity_locator_paths(
        &mut bytes,
        &mut types,
        6,
        &[&keys, &keys],
    );
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    for (limit, path) in [(8 * 1024 * 1024, Some(0)), (64 * 1024, None)] {
        policy.limits.max_retained_bytes = limit;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let read = decode_joined(ctx, &bytes, &records, &scope, &types).unwrap();
            let (positions, _) = read.unwrap();
            assert_eq!(positions.rows[0].path_index, path);
            assert!(positions.rows[0].matrix.is_some());
            assert!(ctx.resource_refusal().is_none());
        });
    }
}

#[test]
fn a_position_target_of_an_unknown_type_keeps_its_number_and_matrix() {
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED)]);
    crate::test_support::position::append_identity_locator_path(
        &mut bytes,
        &mut types,
        6,
        &[OCCURRENCE_KEY],
    );
    types.insert(700, ("00000000-0000-4000-8000-000000000002", 5));
    let positions = read(&bytes, &scope, &types).unwrap();
    assert_eq!(positions.rows[0].target.value, 700);
    assert!(positions.rows[0].path_index.is_none());
    assert!(positions.rows[0].occurrence.is_none());
    assert!(positions.paths.is_empty());
    assert_eq!(
        positions.rows[0]
            .matrix
            .as_ref()
            .unwrap()
            .value
            .map(cadmpeg_ir::scalar::FiniteReal::get)
            .as_slice(),
        MOVED.concat().as_slice()
    );
}
#[test]
fn position_shares_large_repeated_paths_on_wire_and_enforces_aggregate_budget() {
    let (mut bytes, mut scope, mut types) = fixture(&vec![None; 1024]);
    for ordinal in 0..1024 {
        let at = 33 + ordinal * 13 + 2;
        bytes[at..at + 8].copy_from_slice(&700_u64.to_le_bytes());
    }
    let keys = [OCCURRENCE_KEY; 64];
    crate::test_support::position::append_locator_path(
        &mut bytes,
        &mut types,
        500,
        &keys,
        &[keys.as_slice(); 64],
    );
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = 8 * 1024 * 1024;
    let (positions, _) = crate::test_support::with_decode_policy(&policy, |ctx| {
        decode_joined(ctx, &bytes, &records, &scope, &types)
            .unwrap()
            .unwrap()
    });
    assert_eq!(positions.paths.len(), 1);
    assert_eq!(positions.paths[0].occurrence_guids().len(), 64);
    assert_eq!(positions.paths[0].occurrence_lists().len(), 64);
    assert_eq!(positions.paths[0].occurrence_lists()[63].len(), 64);
    assert_eq!(positions.paths[0].link().locator_reference_offset, 35);
    for (ordinal, row) in positions.rows.iter().enumerate() {
        assert_eq!(row.path_index, Some(0));
        assert_eq!(row.target.offset, u64::try_from(35 + ordinal * 13).unwrap());
    }
    policy.limits.max_retained_bytes = 512 * 1024;
    crate::test_support::with_decode_policy(&policy, |ctx| {
        assert!(decode_joined(ctx, &bytes, &records, &scope, &types)
            .unwrap()
            .is_none());
        assert!(ctx.resource_refusal().is_none());
    });
    scope.captured_positions = Some(Box::new(positions));
    let wire = cadmpeg_f3d_native::native::parameter_scope_to_json_value(&scope).unwrap();
    assert_eq!(
        wire["captured_positions"]["paths"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        cadmpeg_f3d_native::native::parameter_scope_from_json_value(wire.clone()).unwrap(),
        scope
    );
    for index in [cadmpeg_core::json!(1), serde_json::Value::Null] {
        let mut invalid = wire.clone();
        invalid["captured_positions"]["rows"][1]["path_index"] = index;
        assert!(cadmpeg_f3d_native::native::parameter_scope_from_json_value(invalid).is_err());
    }
}
const MOVED: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 2.0],
    [1.0, 0.0, 0.0, -3.0],
    [0.0, 0.0, 1.0, 4.0],
    [0.0, 0.0, 0.0, 1.0],
];
fn admit(bytes: &[u8]) -> Option<DesignParameterScope> {
    super::super::parameter_scope::parse_parameter_scope_with_type_guid(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        500,
        &"257".to_owned().try_into().unwrap(),
        0,
        Some(TYPE_GUID),
    )
    .unwrap()
}
#[test]
fn captured_position_wire_refuses_null_fields_and_another_class_version() {
    let record = Record {
        version: 6,
        flag: false,
        typed: false,
        joints: &[],
        rows: &[(0, 700, None)],
    };
    let (bytes, _) = record.bytes();
    let types = StreamTypes::from_iter([(500, (TYPE_GUID, 6))]);
    let scope = admit(&bytes).unwrap();
    let wire = json::to_value(read(&bytes, &scope, &types).unwrap()).unwrap();
    assert!(json::from_value::<DesignCapturedPositions>(wire.clone()).is_ok());
    for (key, value) in [
        ("prefix", serde_json::Value::Null),
        ("operation_base_version", serde_json::Value::Null),
        ("class_version", serde_json::Value::Null),
        ("class_version", 7.into()),
    ] {
        let mut wire = wire.clone();
        wire[key] = value;
        assert!(
            json::from_value::<DesignCapturedPositions>(wire).is_err(),
            "{key}"
        );
    }
}
#[test]
fn a_budget_that_refuses_the_joints_leaves_the_position_unread_and_the_decode_running() {
    let local = reference(801, false);
    let freedoms = vec![(None, 1, 6, 0.5); 4096];
    let joints = [(local.as_slice(), 802, 2, freedoms.as_slice())];
    let record = Record {
        version: 5,
        flag: false,
        typed: false,
        joints: &joints,
        rows: &[(0, 700, None)],
    };
    let (bytes, _) = record.bytes();
    let types = StreamTypes::from_iter([(500, (TYPE_GUID, 5))]);
    let scope = admit(&bytes).unwrap();
    assert!(read(&bytes, &scope, &types).is_some());
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = 256 * 1024;
    crate::test_support::with_decode_policy(&policy, |ctx| {
        assert!(decode_joined(ctx, &bytes, &records, &scope, &types)
            .unwrap()
            .is_none());
        assert!(ctx.resource_refusal().is_none());
    });
}
#[test]
fn a_budget_that_refuses_the_rows_leaves_the_position_unread_and_the_decode_running() {
    let rows = vec![(0, 700, None); 4096];
    for version in [4, 5, 6] {
        let record = Record {
            version,
            flag: false,
            typed: false,
            joints: &[],
            rows: &rows,
        };
        let (bytes, _) = record.bytes();
        let types = StreamTypes::from_iter([(500, (TYPE_GUID, version))]);
        let scope = admit(&bytes).unwrap();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        crate::test_support::with_decode_context(|ctx| {
            let available = ctx.retained_bytes_available();
            let read = decode_joined(ctx, &bytes, &records, &scope, &types).unwrap();
            assert_eq!(read.unwrap().0.rows.len(), 4096);
            assert!(ctx.retained_bytes_available() < available);
        });
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_retained_bytes = 64 * 1024;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let available = ctx.retained_bytes_available();
            assert!(decode_joined(ctx, &bytes, &records, &scope, &types)
                .unwrap()
                .is_none());
            assert!(ctx.resource_refusal().is_none());
            assert_eq!(ctx.retained_bytes_available(), available);
        });
    }
}
#[test]
fn a_version_four_position_keeps_its_fixed_row_when_a_budget_refuses_its_joint_list() {
    let local = reference(801, false);
    let freedoms = [(Some(810), 2, 6, 0.5)];
    let joints = [(local.as_slice(), 802, 2, &freedoms[..])];
    let record = Record {
        version: 4,
        flag: false,
        typed: false,
        joints: &joints,
        rows: &[(0, 700, Some(MOVED))],
    };
    let (bytes, _) = record.bytes();
    let types = StreamTypes::from_iter([(500, (TYPE_GUID, 4))]);
    let scope = admit(&bytes).unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut readings = Vec::new();
    for limit in (0..8192).step_by(8) {
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_retained_bytes = limit;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let read = decode_joined(ctx, &bytes, &records, &scope, &types).unwrap();
            assert!(ctx.resource_refusal().is_none());
            readings.push(read.map(|(positions, _)| {
                assert_eq!(positions.rows[0].target.value, 700);
                positions.prefix.is_some()
            }));
        });
    }
    readings.dedup();
    assert_eq!(readings, [None, Some(false), Some(true)]);
}

#[test]
fn a_path_of_one_record_has_priority_over_a_path_of_several_records() {
    const OTHER: &str = "22222222-2222-4333-8444-555555555555";
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED)]);
    let start = bytes.len();
    let append = |bytes: &mut Vec<u8>, types: &mut StreamTypes<'static>, paths: &[&[&str]]| {
        crate::test_support::position::append_identity_locator_paths(bytes, types, 6, paths);
    };
    append(&mut bytes, &mut types, &[&[OCCURRENCE_KEY]]);
    let wrapper = (start..bytes.len())
        .rev()
        .find(|at| {
            crate::metastream::next_indexed_record_offset(&bytes, *at)
                .is_some_and(|next| next == *at && next + 11 < bytes.len())
        })
        .unwrap();
    bytes[wrapper + crate::layout::assembly_operand_path_wrapper::CONSTANT_ONE_BYTE] = 1;
    let (single, set_aside) = read_marked(&bytes, &scope, &types).unwrap();
    assert_eq!(single.paths[0].occurrence_guids().len(), 1);
    assert!(!set_aside);
    append(&mut bytes, &mut types, &[&[OTHER], &[OTHER]]);
    let (positions, set_aside) = read_marked(&bytes, &scope, &types).unwrap();
    assert_eq!(positions, single);
    assert!(set_aside);
}

#[test]
fn an_untyped_path_record_before_the_end_of_the_stream_keeps_the_row() {
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED)]);
    crate::test_support::position::append_identity_locator_path(
        &mut bytes,
        &mut types,
        6,
        &[OCCURRENCE_KEY],
    );
    bytes.truncate(bytes.len() - 11);
    assert_eq!(
        read(&bytes, &scope, &types).unwrap().rows[0].path_index,
        Some(0)
    );
    types.insert(701, ("00000000-0000-4000-8000-000000000002", 4));
    let positions = read(&bytes, &scope, &types).unwrap();
    assert!(positions.rows[0].path_index.is_none());
    assert!(positions.rows[0].matrix.is_some());
}

#[test]
fn the_paths_that_each_scope_can_have_take_the_budget_before_the_other_paths() {
    let keys = [OCCURRENCE_KEY; 64];
    let several: &[&[&str]] = &[&keys, &keys];
    let append = |bytes: &mut Vec<u8>, types: &mut StreamTypes<'static>, row, paths: &[&[&str]]| {
        crate::test_support::position::append_identity_locator_paths_at(
            bytes, types, 6, row, paths,
        );
    };
    let readings = |bytes: &[u8], scope: &DesignParameterScope, types: &StreamTypes<'_>| {
        let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
        let mut readings = Vec::new();
        for limit in (0..512 * 1024).step_by(1024) {
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_retained_bytes = limit;
            crate::test_support::with_decode_policy(&policy, |ctx| {
                let read = decode_joined(ctx, bytes, &records, scope, types).unwrap();
                readings.push(read.map(|(positions, set_aside)| {
                    let rows = positions.rows.iter();
                    (
                        rows.map(|row| row.path_index).collect::<Vec<_>>(),
                        set_aside,
                    )
                }));
            });
        }
        readings.dedup();
        readings
    };
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED), Some(MOVED)]);
    append(&mut bytes, &mut types, 703, &[&keys]);
    append(&mut bytes, &mut types, 700, &[&keys]);
    bytes.truncate(bytes.len() - 11);
    assert_eq!(
        readings(&bytes, &scope, &types),
        [
            None,
            Some((vec![None, Some(0)], false)),
            Some((vec![Some(0), Some(1)], false))
        ]
    );
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED)]);
    append(&mut bytes, &mut types, 700, several);
    append(&mut bytes, &mut types, 700, &[&keys]);
    let wrapper = u64::from(702_u32);
    types.insert(wrapper, ("FF415D89-A1DB-44AC-B824-E9A772B86ED4", 1));
    let read = readings(&bytes, &scope, &types);
    assert_eq!(read[..2], [None, Some((vec![Some(0)], false))]);
}

#[test]
fn a_third_path_of_a_row_takes_no_budget() {
    let least = |count: usize| {
        let (mut bytes, scope, mut types) = fixture(&[Some(MOVED)]);
        for _ in 0..count {
            crate::test_support::position::append_identity_locator_path(
                &mut bytes,
                &mut types,
                6,
                &[OCCURRENCE_KEY; 64],
            );
        }
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        (0..512 * 1024).step_by(1024).find(|limit| {
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_retained_bytes = *limit;
            crate::test_support::with_decode_policy(&policy, |ctx| {
                decode_joined(ctx, &bytes, &records, &scope, &types)
                    .unwrap()
                    .is_some_and(|(positions, _)| positions.rows[0].path_index.is_none())
            })
        })
    };
    assert!(least(2).is_some());
    assert_eq!(least(3), least(2));
}

type Budgeted = Option<Vec<Option<usize>>>;

/// The path indices of the rows at each budget, and the least budget of each.
fn budgeted(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Vec<(u64, Budgeted)> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    let mut readings = Vec::new();
    for limit in (0..256 * 1024).step_by(64) {
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_retained_bytes = limit;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let read = decode_joined(ctx, bytes, &records, scope, types).unwrap();
            assert!(ctx.resource_refusal().is_none());
            readings.push((
                limit,
                read.map(|(positions, _)| {
                    assert!(positions.valid_for_scope(scope));
                    positions.rows.iter().map(|row| row.path_index).collect()
                }),
            ));
        });
    }
    readings.dedup_by(|(_, next), (_, kept)| next == kept);
    readings
}

/// The locator of the row target `first` with a path that each scope can have.
fn append_common(bytes: &mut Vec<u8>, types: &mut StreamTypes<'static>, first: u32) {
    crate::test_support::position::append_identity_locator_paths_at(
        bytes,
        types,
        6,
        first,
        &[&[OCCURRENCE_KEY; 32]],
    );
}

fn append_joined(bytes: &mut Vec<u8>, types: &mut StreamTypes<'static>, first: u32) {
    crate::test_support::position::append_identity_locator_paths_at(
        bytes,
        types,
        6,
        first,
        &[&[OCCURRENCE_KEY; 32], &[OCCURRENCE_KEY; 32]],
    );
}

#[test]
fn a_budget_that_fits_the_common_path_of_one_target_only_refuses_the_position() {
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED), Some(MOVED)]);
    append_common(&mut bytes, &mut types, 700);
    let one = budgeted(&bytes, &scope, &types);
    let readings = one.iter().map(|(_, read)| read.clone()).collect::<Vec<_>>();
    assert_eq!(readings, [None, Some(vec![Some(0), None])]);
    append_common(&mut bytes, &mut types, 703);
    let two = budgeted(&bytes, &scope, &types);
    let readings = two.iter().map(|(_, read)| read.clone()).collect::<Vec<_>>();
    assert_eq!(readings, [None, Some(vec![Some(0), Some(1)])]);
    assert!(one[1].0 < two[1].0);
}

#[test]
fn a_joined_path_changes_no_budget_that_admits_the_position_without_it() {
    let (mut bytes, scope, mut types) = fixture(&[Some(MOVED); 3]);
    append_common(&mut bytes, &mut types, 706);
    let without = budgeted(&bytes, &scope, &types);
    append_joined(&mut bytes, &mut types, 700);
    let with = budgeted(&bytes, &scope, &types);
    assert_eq!(with[..2], without);
    let last = with.last().unwrap();
    assert_eq!(
        (with.len(), &last.1),
        (3, &Some(vec![Some(0), None, Some(1)]))
    );
    bytes.truncate(bytes.len() - 11);
    assert_eq!(budgeted(&bytes, &scope, &types), with);
}
