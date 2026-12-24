use super::super::assembly_operand_paths::POSITION_PATH_WRAPPER_TYPE_GUID;
use super::*;
use crate::layout::{captured_position_v4_path_wrapper as wrapper, indexed_design_record_header};
use crate::test_support::position::{append_locator, fixture, reference, Record, OCCURRENCE_KEY};
use cadmpeg_core::serde_erase::json;

fn read(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<DesignCapturedPositions> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    crate::test_support::with_decode_context(|ctx| {
        decode(ctx, bytes, &records, scope, types, None).unwrap()
    })
}

#[test]
fn typed_localized_position_keeps_order_and_omitted_matrix_without_locators() {
    let matrix = [
        [0.0, -1.0, 0.0, 2.0],
        [1.0, 0.0, 0.0, -3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (bytes, scope, types) = fixture(&[Some(matrix), None]);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let admitted = super::super::parameter_scope::parse_parameter_scope_with_type_guid(
        &bytes,
        &records,
        500,
        &"257".to_owned().try_into().unwrap(),
        0,
        Some(TYPE_GUID),
    )
    .unwrap()
    .unwrap();
    assert_eq!(admitted.kind_name(), "Position");
    assert_eq!(admitted.source_kind_name(), "Posición");
    assert_eq!(scope.kind_name(), "Position");
    assert_eq!(scope.source_kind_name(), "Posición");
    let positions = read(&bytes, &scope, &types).unwrap();
    assert_eq!(
        positions
            .rows
            .iter()
            .map(|row| row.target.value)
            .collect::<Vec<_>>(),
        [700, 703]
    );
    assert_eq!(positions.rows[0].target.offset, 35);
    assert_eq!(positions.rows[0].matrix.as_ref().unwrap().offset, 46);
    assert_eq!(
        positions.rows[0]
            .matrix
            .as_ref()
            .unwrap()
            .value
            .map(FiniteReal::get),
        [0.0, -1.0, 0.0, 2.0, 1.0, 0.0, 0.0, -3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0]
    );
    assert!(positions.rows[1].matrix.is_none());
    assert!(positions.rows.iter().all(|row| row.path_index.is_none()));
    assert!(positions.paths.is_empty());
    let (bytes, scope, types) = fixture(&[]);
    assert!(read(&bytes, &scope, &types).unwrap().rows.is_empty());
}

#[test]
fn position_refuses_bad_framing_truncation_counts_and_nonfinite_coefficients() {
    let (bytes, scope, types) = fixture(&[
        Some(cadmpeg_ir::transform::Transform::identity().rows()),
        None,
    ]);
    for offset in [11, 29, 33, 34, 43, 45, 184, 188, 192, 264] {
        let mut changed = bytes.clone();
        changed[offset] ^= 2;
        assert!(read(&changed, &scope, &types).is_none(), "offset {offset}");
    }
    for end in 0..usize::try_from(scope.reference_count_offset()).unwrap() {
        assert!(read(&bytes[..end], &scope, &types).is_none(), "end {end}");
    }
    let mut changed = bytes.clone();
    changed[29..33].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read(&changed, &scope, &types).is_none());
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut changed = bytes.clone();
        changed[46..54].copy_from_slice(&value.to_le_bytes());
        assert!(read(&changed, &scope, &types).is_none());
    }
    let mut changed_types = types.clone();
    changed_types.insert(500, (TYPE_GUID, 7));
    assert!(read(&bytes, &scope, &changed_types).is_none());
}

#[test]
fn version_four_position_preserves_its_single_matrix_row() {
    let matrix = [
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, -3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (modern, modern_scope, mut types) = fixture(&[Some(matrix)]);
    let rows_end = usize::try_from(modern_scope.reference_count_offset()).unwrap() - suffix::LEN;
    let mut bytes = modern[..11].to_vec();
    bytes.resize(95, 0);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&modern[prefix::LEN..rows_end]);
    bytes.extend_from_slice(&modern[rows_end + 4..]);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut scope = super::super::parameter_scope::parse_parameter_scope_with_type_guid(
        &bytes,
        &records,
        500,
        &"257".to_owned().try_into().unwrap(),
        0,
        Some(TYPE_GUID),
    )
    .unwrap()
    .unwrap();
    assert_eq!(scope.reference_count_offset(), 319);
    assert!(read(&bytes, &scope, &types).is_none());
    types.insert(500, (TYPE_GUID, 4));
    let positions = read(&bytes, &scope, &types).unwrap();
    let [position] = positions.rows.as_slice() else {
        panic!("expected one captured row");
    };
    assert_eq!(position.target.value, 700);
    assert_eq!(position.target.offset, 101);
    let saved = position.matrix.as_ref().unwrap();
    assert_eq!(saved.offset, 112);
    assert_eq!(
        saved.value,
        std::array::from_fn(|index| FiniteReal::new(matrix[index / 4][index % 4]).unwrap())
    );
    for offset in [95, 100, 109, 111, 240, 316] {
        let mut malformed = bytes.clone();
        malformed[offset] ^= 1;
        assert!(read(&malformed, &scope, &types).is_none(), "{offset}");
    }
    let locator_start = bytes.len();
    append_locator(&mut bytes, &mut types, 500);
    let locator_end =
        locator_start + crate::layout::assembly_wide_operand_path_identity_locator::LEN;
    let remainder = bytes.split_off(locator_end);
    bytes.truncate(locator_start);
    crate::test_support::indexed_header(&mut bytes, *b"259", 700);
    bytes.extend_from_slice(&[0; 10]);
    crate::test_support::push_marked_reference(&mut bytes, 900);
    bytes.extend_from_slice(&[1, 0]);
    crate::test_support::push_marked_reference(&mut bytes, 500);
    crate::test_support::push_marked_reference(&mut bytes, 702);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&remainder);
    assert!(read(&bytes, &scope, &types).unwrap().paths.is_empty());
    types.insert(
        700,
        (
            super::super::assembly_operand_paths::WIDE_PATH_LOCATOR_TYPE_GUID,
            3,
        ),
    );
    let positions = read(&bytes, &scope, &types).unwrap();
    assert_eq!(positions.rows[0].path_index, Some(0));
    assert_eq!(
        positions.paths[0].occurrence_guids()[0].value.as_str(),
        OCCURRENCE_KEY
    );
    let wrapper_start = bytes.len() - indexed_design_record_header::LEN - wrapper::LEN;
    bytes[wrapper_start + wrapper::MARKER] = wrapper::MARKER_VALUE;
    let unregistered = read(&bytes, &scope, &types).unwrap();
    assert_eq!(unregistered.rows[0].path_index, None);
    assert_eq!(unregistered.rows[0].matrix, positions.rows[0].matrix);

    types.insert(702, (POSITION_PATH_WRAPPER_TYPE_GUID, 2));
    let other_version = read(&bytes, &scope, &types).unwrap();
    assert_eq!(other_version, unregistered);

    types.insert(702, (POSITION_PATH_WRAPPER_TYPE_GUID, 1));
    let legacy = read(&bytes, &scope, &types).unwrap();
    assert_eq!(legacy, positions);
    scope.captured_positions = Some(Box::new(legacy));
    let decoded: DesignParameterScope = json::from_value(json::to_value(&scope).unwrap()).unwrap();
    assert_eq!(decoded.captured_positions, scope.captured_positions);
}

#[test]
fn version_six_position_keeps_matrix_when_wrapper_marker_is_zero() {
    let (mut bytes, scope, mut types) =
        fixture(&[Some(cadmpeg_ir::transform::Transform::identity().rows())]);
    append_locator(&mut bytes, &mut types, 500);
    types.insert(702, (POSITION_PATH_WRAPPER_TYPE_GUID, 1));
    let ordinary = read(&bytes, &scope, &types).unwrap();
    assert_eq!(ordinary.rows[0].path_index, Some(0));

    let wrapper_start = bytes.len() - indexed_design_record_header::LEN - wrapper::LEN;
    bytes[wrapper_start + wrapper::MARKER] = wrapper::MARKER_VALUE;
    let alternate = read(&bytes, &scope, &types).unwrap();
    assert_eq!(alternate.rows[0].path_index, None);
    assert_eq!(alternate.rows[0].target, ordinary.rows[0].target);
    assert_eq!(alternate.rows[0].matrix, ordinary.rows[0].matrix);
}

#[test]
fn position_retains_finite_nonrigid_and_nonaffine_coefficients() {
    let matrix = [
        [-2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 2.0],
    ];
    let (bytes, scope, types) = fixture(&[Some(matrix)]);
    let positions = read(&bytes, &scope, &types).unwrap();
    assert_eq!(
        positions.rows[0].matrix.as_ref().unwrap().value[0].get(),
        -2.0
    );
    assert_eq!(
        positions.rows[0].matrix.as_ref().unwrap().value[15].get(),
        2.0
    );
}

#[test]
fn position_joins_typed_locator_and_keeps_rows_when_the_backlink_is_wrong() {
    for backlink in [500, 501] {
        let (mut bytes, scope, mut types) = fixture(&[None]);
        append_locator(&mut bytes, &mut types, backlink);
        let positions = read(&bytes, &scope, &types).unwrap();
        assert_eq!(positions.rows[0].target.value, 700);
        if backlink == 500 {
            let path = &positions.paths[positions.rows[0].path_index.unwrap()];
            assert_eq!(path.occurrence_guids()[0].value.as_str(), OCCURRENCE_KEY);
            assert_eq!(path.link().locator_reference_offset, 35);
        } else {
            assert!(positions.rows[0].path_index.is_none());
        }
    }
}

#[test]
fn position_retains_repeated_row_targets() {
    let (mut bytes, scope, types) = fixture(&[None, None]);
    bytes[48..56].copy_from_slice(&700_u64.to_le_bytes());
    let positions = read(&bytes, &scope, &types).unwrap();
    assert_eq!(
        positions
            .rows
            .iter()
            .map(|row| row.target.value)
            .collect::<Vec<_>>(),
        [700, 700]
    );
    assert_eq!(positions.rows[1].target.offset, 48);
}

#[test]
fn position_shares_large_repeated_paths_on_wire_and_enforces_aggregate_budget() {
    use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};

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
    let positions = crate::test_support::with_decode_policy(&policy, |ctx| {
        decode(ctx, &bytes, &records, &scope, &types, None)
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
        assert!(decode(ctx, &bytes, &records, &scope, &types, None)
            .unwrap()
            .is_none());
        assert!(ctx.resource_refusal().is_none());
    });
    scope.captured_positions = Some(Box::new(positions));
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(
        wire["captured_positions"]["paths"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        json::from_value::<DesignParameterScope>(wire.clone()).unwrap(),
        scope
    );
    for index in [cadmpeg_core::json!(1), serde_json::Value::Null] {
        let mut invalid = wire.clone();
        invalid["captured_positions"]["rows"][1]["path_index"] = index;
        assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
    }
    let mut rewritten = wire.clone();
    let mut identities = IdentityMap::new(|id: &str| Ok(id.to_owned()));
    DesignParameterScope::rewrite_native_value(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut rewritten,
        &mut identities,
    )
    .unwrap();
    identities.finish().unwrap();
    assert_eq!(rewritten, wire);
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
fn position_with_an_empty_reference_table_reads_joints_and_rows_in_each_version() {
    // A first joint reference that names a record of a different document.
    let mut external = vec![1];
    external.extend_from_slice(&800_u64.to_le_bytes());
    external.push(1);
    external.extend_from_slice(&7_u32.to_le_bytes());
    crate::test_support::lp_utf16(&mut external, "asset");
    external.push(0);
    crate::test_support::lp_ascii(&mut external, OCCURRENCE_KEY);
    crate::test_support::lp_utf16(&mut external, "link");
    external.push(0);
    let rows = [(0, 700, Some(MOVED)), (1, 700, None), (0, 703, Some(MOVED))];
    for (version, typed) in [(4, false), (4, true), (5, false), (6, false), (6, true)] {
        for flag in [false, true] {
            for (joint_count, rows) in [(0, &rows[..]), (2, &rows[..]), (2, &[]), (0, &[])] {
                let context = format!("{version} {typed} {flag} {joint_count} {}", rows.len());
                let local = reference(801, typed);
                let first = if typed { &local } else { &external };
                let freedoms = [(Some(810), 2, 6, 0.5), (None, 3, 7, -1.5)];
                let joints = [
                    (first.as_slice(), 802, 2, &freedoms[..]),
                    (local.as_slice(), 803, 0, &[]),
                ];
                let record = Record {
                    version,
                    flag,
                    typed,
                    joints: &joints[..joint_count],
                    rows,
                };
                let (bytes, _) = record.bytes();
                let mut scope = admit(&bytes).unwrap_or_else(|| panic!("no scope: {context}"));
                assert!(scope.reference_members().is_empty(), "{context}");
                let mut types = StreamTypes::from_iter([(500, (TYPE_GUID, version))]);
                let positions =
                    read(&bytes, &scope, &types).unwrap_or_else(|| panic!("no rows: {context}"));
                let prefix = positions.prefix.as_ref().unwrap();
                assert_eq!(prefix.flag, flag, "{context}");
                let unregistered = assumptions(&bytes, &scope, &types, &positions)
                    .map_or(String::new(), |note| note.message);
                assert_eq!(
                    unregistered.contains("another type than that of its slot"),
                    version != 6 && (joint_count != 0 || !rows.is_empty()),
                    "{context}"
                );
                types.insert(801, (JOINT_TYPE_GUID, 5));
                for locator in [700, 703, 802, 803] {
                    types.insert(locator, (WIDE_PATH_LOCATOR_TYPE_GUID, 5));
                }
                let assumed = assumptions(&bytes, &scope, &types, &positions);
                let assumed = assumed.map_or(String::new(), |note| note.message);
                let row_flag = rows.iter().any(|(flag, ..)| *flag != 0);
                // The type table registers no record of another document.
                let external = !typed && joint_count != 0;
                for (text, named) in [
                    (
                        "another type than that of its slot",
                        version != 6 && external,
                    ),
                    ("adds a zero word", version == 6 && flag && external),
                    ("field order of version 5", version == 6 && joint_count != 0),
                    ("flag byte of a row", row_flag),
                    (
                        "an inline type GUID",
                        version == 6 && typed && !rows.is_empty(),
                    ),
                    ("one zero byte", false),
                ] {
                    assert_eq!(assumed.contains(text), named, "{context}: {text}");
                }
                assert_eq!(
                    positions
                        .rows
                        .iter()
                        .map(|row| (u8::from(row.flag), row.target.value, row.matrix.is_some()))
                        .collect::<Vec<_>>(),
                    rows.iter()
                        .map(|(flag, target, matrix)| (*flag, *target, matrix.is_some()))
                        .collect::<Vec<_>>(),
                    "{context}"
                );
                for matrix in positions.rows.iter().filter_map(|row| row.matrix.as_ref()) {
                    assert_eq!(
                        matrix.value.map(FiniteReal::get).as_slice(),
                        MOVED.as_flattened(),
                        "{context}"
                    );
                }
                assert_eq!(prefix.joints.len(), joint_count, "{context}");
                if let [first, second] = prefix.joints.as_slice() {
                    let target =
                        |reference: &ReferenceFields<_, _>| reference.target.value().copied();
                    assert_eq!(
                        first.references.each_ref().map(target),
                        [Some(if typed { 801 } else { 800 }), Some(802)]
                    );
                    assert_eq!(
                        first.references[0].cross_document.value(),
                        Some(&u8::from(!typed))
                    );
                    assert_eq!(
                        first
                            .freedoms
                            .iter()
                            .map(|freedom| (
                                target(&freedom.reference),
                                freedom.reference_word,
                                freedom.code,
                                freedom.value.get()
                            ))
                            .collect::<Vec<_>>(),
                        freedoms
                            .map(|(at, word, code, value)| (at.map(u64::from), word, code, value))
                            .to_vec()
                    );
                    for freedom in &first.freedoms {
                        assert_eq!(freedom.leading_word, 2);
                        assert_eq!(freedom.leading_value.get(), std::f64::consts::PI);
                        assert_eq!(freedom.trailing_byte, 1);
                    }
                    assert_eq!([first.selector, second.selector], [2, 0]);
                    assert!(second.freedoms.is_empty());
                }
                scope.captured_positions = Some(Box::new(positions));
                let decoded: DesignParameterScope =
                    json::from_value(json::to_value(&scope).unwrap()).unwrap();
                assert_eq!(decoded, scope, "{context}");
            }
        }
    }
}

#[test]
fn position_states_its_frame_when_each_named_record_has_the_type_of_its_slot() {
    let local = reference(801, false);
    let joints = [(local.as_slice(), 802, 2, &[(None, 1, 6, 0.5)][..])];
    let registered = |version| {
        StreamTypes::from_iter([
            (500, (TYPE_GUID, version)),
            (700, (WIDE_PATH_LOCATOR_TYPE_GUID, 5)),
            (801, (JOINT_TYPE_GUID, 5)),
            (802, (WIDE_PATH_LOCATOR_TYPE_GUID, 5)),
        ])
    };
    for (version, joints) in [(4, &joints[..]), (5, &joints[..]), (6, &[])] {
        let record = Record {
            version,
            flag: true,
            typed: false,
            joints,
            rows: &[(0, 700, Some(MOVED))],
        };
        let (bytes, _) = record.bytes();
        let scope = admit(&bytes).unwrap();
        let positions = read(&bytes, &scope, &registered(version)).unwrap();
        assert_eq!(
            assumptions(&bytes, &scope, &registered(version), &positions),
            None,
            "{version}"
        );
        let slots: &[u64] = if joints.is_empty() {
            &[700]
        } else {
            &[700, 801, 802]
        };
        for slot in slots {
            let mut other = registered(version);
            let wrong = if *slot == 801 {
                WIDE_PATH_LOCATOR_TYPE_GUID
            } else {
                JOINT_TYPE_GUID
            };
            other.insert(*slot, (wrong, 5));
            let mut absent = registered(version);
            absent.remove(slot);
            for types in [other, absent] {
                assert!(
                    assumptions(&bytes, &scope, &types, &positions).is_some(),
                    "{version} {slot}"
                );
            }
        }
    }
}

#[test]
fn position_refuses_a_joint_list_that_does_not_end_at_its_rows() {
    let local = reference(801, false);
    let joints = [(local.as_slice(), 802, 2, &[(None, 1, 6, 0.5)][..])];
    for version in [4, 5] {
        let record = Record {
            version,
            flag: true,
            typed: false,
            joints: &joints,
            rows: &[(0, 700, Some(MOVED))],
        };
        let (bytes, joint_count_at) = record.bytes();
        let types = StreamTypes::from_iter([(500, (TYPE_GUID, version))]);
        let scope = admit(&bytes).unwrap();
        assert!(read(&bytes, &scope, &types).is_some());
        // The other version orders the joint fields differently.
        let other = StreamTypes::from_iter([(500, (TYPE_GUID, 9 - version))]);
        assert!(read(&bytes, &scope, &other).is_none());
        for (at, value) in [
            (joint_count_at, 0),
            (joint_count_at, 2),
            (joint_count_at + 3, 0xff),
            (joint_count_at - 1, 1),
            (joint_count_at - 5, 2),
            (joint_count_at - 6, 1),
        ] {
            let mut changed = bytes.clone();
            changed[at] = value;
            assert!(read(&changed, &scope, &types).is_none(), "{version} {at}");
        }
    }
}

#[test]
fn an_empty_reference_table_needs_the_position_suffix() {
    let record = Record {
        version: 5,
        flag: false,
        typed: false,
        joints: &[],
        rows: &[(0, 700, Some(MOVED))],
    };
    let (bytes, _) = record.bytes();
    let scope = admit(&bytes).unwrap();
    let count_at = usize::try_from(scope.reference_count_offset()).unwrap();
    // The GUID length, one GUID unit, and the zero run before the count.
    for at in [count_at - 79, count_at - 75, count_at - 1] {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        assert!(admit(&changed).is_none(), "{at}");
    }
}

#[test]
fn position_suffix_can_end_with_one_zero_byte_for_operation_base_version_one() {
    let record = Record {
        version: 4,
        flag: false,
        typed: true,
        joints: &[],
        rows: &[(0, 700, Some(MOVED))],
    };
    let (long, _) = record.bytes();
    let count_at = usize::try_from(admit(&long).unwrap().reference_count_offset()).unwrap();
    let mut short = long.clone();
    short.drain(count_at - 2..count_at);
    let types = StreamTypes::from_iter([(500, (TYPE_GUID, 4))]);
    for (bytes, base, reads) in [
        (&short, Some(1), true),
        (&short, Some(3), false),
        (&short, None, false),
        (&long, None, true),
        (&long, Some(1), true),
        (&long, Some(3), true),
        (&long, Some(4), true),
    ] {
        let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
        let scope = super::super::parameter_scope::parse_registered_parameter_scope(
            bytes,
            &records,
            500,
            &"257".to_owned().try_into().unwrap(),
            0,
            Some(TYPE_GUID),
            base,
        )
        .unwrap();
        assert_eq!(scope.is_some(), reads, "{base:?}");
        let Some(mut scope) = scope else { continue };
        let positions = crate::test_support::with_decode_context(|ctx| {
            decode(ctx, bytes, &records, &scope, &types, base).unwrap()
        })
        .unwrap();
        assert_eq!(positions.operation_base_version, base);
        assert_eq!(
            assumptions(bytes, &scope, &types, &positions)
                .is_some_and(|note| note.message.contains("one zero byte")),
            bytes == &short
        );
        assert_eq!(positions.rows[0].target.value, 700);
        scope.captured_positions = Some(Box::new(positions));
        let decoded: DesignParameterScope =
            json::from_value(json::to_value(&scope).unwrap()).unwrap();
        assert_eq!(decoded, scope);
        let mut other = scope.captured_positions.clone().unwrap();
        other.operation_base_version = Some(3);
        assert_eq!(other.valid_for_scope(&scope), bytes == &long);
    }
}

#[test]
fn the_operation_base_version_needs_one_type_row() {
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    let row = |version, offset| {
        SegmentType::try_new(
            format!("f3d:FusionAssetName[Active]/Design1/MetaStream.dat:design-type#{offset}"),
            SegmentTypeData {
                byte_offset: offset,
                type_guid: OPERATION_BASE_TYPE_GUID.to_owned().try_into().unwrap(),
                type_guid_offset: offset,
                base_type_guid: BaseTypeGuid::Absent,
                version,
                version_offset: offset,
                module: "Fusion".into(),
                entities: crate::records::identity::ReferenceRun::unlocated(Vec::new()),
            },
        )
        .unwrap()
    };
    let [one, other] = [row(1, 0), row(4, 1)];
    let rows = std::collections::HashMap::from([(256, &one)]);
    assert_eq!(operation_base_version(&rows), Some(1));
    let rows = std::collections::HashMap::from([(256, &one), (257, &other)]);
    assert_eq!(operation_base_version(&rows), None);
    assert_eq!(
        operation_base_version(&std::collections::HashMap::new()),
        None
    );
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
fn position_kind_of_nine_letters_is_not_ambiguous_with_the_null_guid() {
    let record = Record {
        version: 5,
        flag: false,
        typed: false,
        joints: &[],
        rows: &[(0, 700, Some(MOVED))],
    };
    let (bytes, _) = record.bytes();
    let kind_at = usize::try_from(admit(&bytes).unwrap().kind_offset()).unwrap() - 4;
    let mut renamed = bytes[..kind_at].to_vec();
    crate::test_support::lp_utf16(&mut renamed, "Posizione");
    let tail = renamed.len();
    renamed.extend_from_slice(&1_u32.to_le_bytes());
    renamed.resize(tail + 77, 0);
    renamed[tail + 31..tail + 35].copy_from_slice(&u32::MAX.to_le_bytes());
    crate::test_support::indexed_header(&mut renamed, *b"258", 500);
    let scope = admit(&renamed).unwrap();
    assert_eq!(scope.source_kind_name(), "Posizione");
    assert_eq!(scope.kind_name(), "Position");
}

#[test]
fn position_records_without_a_scope_have_one_loss_for_their_stream() {
    let (_, scope, _) = fixture(&[]);
    let scopes = [scope];
    let loss = records_without_scope([502, 500, 501, 502].into_iter(), &scopes, "stream").unwrap();
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::PositionEnvelopeUnparsed.kind()
    );
    assert!(loss.message.contains("2 Position records of stream"));
    assert!(loss.message.contains("record 501"));
    assert!(records_without_scope([500].into_iter(), &scopes, "stream").is_none());
}

#[test]
fn version_four_row_keeps_its_fixed_place_after_a_prefix_that_is_not_a_joint_list() {
    let local = reference(801, false);
    let joints = [(local.as_slice(), 802, 2, &[(Some(810), 2, 6, 0.5)][..])];
    let record = Record {
        version: 4,
        flag: false,
        typed: false,
        joints: &joints,
        rows: &[(0, 700, Some(MOVED))],
    };
    let (bytes, joint_count_at) = record.bytes();
    let types = StreamTypes::from_iter([(500, (TYPE_GUID, 4))]);
    let scope = admit(&bytes).unwrap();
    assert_eq!(scope.reference_count_offset(), 319);
    let stored = read(&bytes, &scope, &types).unwrap();
    assert_eq!(stored.prefix.as_ref().unwrap().joints.len(), 1);

    let mut nonfinite = bytes.clone();
    nonfinite[86..94].copy_from_slice(&f64::NAN.to_le_bytes());
    // A joint count of zero and a row count of one, before bytes that are no row.
    let mut no_row = bytes.clone();
    no_row[joint_count_at..95].fill(0);
    no_row[joint_count_at + 4] = 1;
    let mut row_flag = nonfinite.clone();
    row_flag[99] = 1;
    let positions = read(&row_flag, &scope, &types).unwrap();
    assert!(assumptions(&row_flag, &scope, &types, &positions)
        .is_some_and(|note| note.message.contains("flag byte of a row")));
    for changed in [nonfinite, no_row] {
        let positions = read(&changed, &scope, &types).unwrap();
        assert!(positions.prefix.is_none());
        assert_eq!(positions.rows, stored.rows);
        let assumed = assumptions(&changed, &scope, &types, &positions).unwrap();
        assert!(assumed.message.contains("fixed place"));
        let mut scope = scope.clone();
        scope.captured_positions = Some(Box::new(positions));
        let decoded: DesignParameterScope =
            json::from_value(json::to_value(&scope).unwrap()).unwrap();
        assert_eq!(decoded, scope);
    }
}

#[test]
fn position_keeps_a_row_whose_reference_stores_record_zero() {
    let (mut bytes, scope, types) = fixture(&[Some(MOVED), None]);
    bytes[35..43].fill(0);
    let positions = read(&bytes, &scope, &types).unwrap();
    assert_eq!(positions.rows[0].target.value, 0);
    assert!(positions.rows[0].matrix.is_some());
    assert_eq!(positions.rows.len(), 2);
}

#[test]
fn captured_position_record_refuses_a_prefix_or_rows_of_another_length() {
    let local = reference(801, false);
    let freedoms = [(Some(810), 2, 6, 0.5), (None, 1, 7, -1.5)];
    let joints = [(local.as_slice(), 802, 2, &freedoms[..])];
    let record = Record {
        version: 5,
        flag: false,
        typed: false,
        joints: &joints,
        rows: &[(0, 700, Some(MOVED)), (0, 703, None)],
    };
    let (bytes, _) = record.bytes();
    let types = StreamTypes::from_iter([(500, (TYPE_GUID, 5))]);
    let scope = admit(&bytes).unwrap();
    let stored = read(&bytes, &scope, &types).unwrap();
    assert!(stored.valid_for_scope(&scope));
    let changes: [fn(&mut DesignCapturedPositions); 8] = [
        |positions| positions.prefix = None,
        |positions| positions.class_version = DesignPositionVersion::V4,
        |positions| positions.class_version = DesignPositionVersion::V6,
        |positions| positions.prefix.as_mut().unwrap().flag = true,
        |positions| positions.prefix.as_mut().unwrap().joints.clear(),
        |positions| {
            let joint = &mut positions.prefix.as_mut().unwrap().joints[0];
            joint.freedoms.truncate(1);
        },
        |positions| positions.rows.clear(),
        |positions| {
            positions.rows.remove(0);
        },
    ];
    for (ordinal, change) in changes.into_iter().enumerate() {
        let mut changed = stored.clone();
        change(&mut changed);
        assert!(!changed.valid_for_scope(&scope), "change {ordinal}");
    }
}

#[test]
fn captured_position_record_without_rows_refuses_another_prefix_flag() {
    for version in [4, 5, 6] {
        for flag in [false, true] {
            let record = Record {
                version,
                flag,
                typed: false,
                joints: &[],
                rows: &[],
            };
            let (bytes, _) = record.bytes();
            let types = StreamTypes::from_iter([(500, (TYPE_GUID, version))]);
            let scope = admit(&bytes).unwrap();
            let mut positions = read(&bytes, &scope, &types).unwrap();
            assert_eq!(u32::from(positions.class_version), version);
            let prefix = positions.prefix.as_mut().unwrap();
            assert_eq!(prefix.flag, flag);
            prefix.flag = !flag;
            assert!(!positions.valid_for_scope(&scope), "{version} {flag}");
        }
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
        assert!(decode(ctx, &bytes, &records, &scope, &types, None)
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
            let read = decode(ctx, &bytes, &records, &scope, &types, None).unwrap();
            assert_eq!(read.unwrap().rows.len(), 4096);
            assert!(ctx.retained_bytes_available() < available);
        });
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_retained_bytes = 64 * 1024;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let available = ctx.retained_bytes_available();
            assert!(decode(ctx, &bytes, &records, &scope, &types, None)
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
            let read = decode(ctx, &bytes, &records, &scope, &types, None).unwrap();
            assert!(ctx.resource_refusal().is_none());
            readings.push(read.map(|positions| {
                assert_eq!(positions.rows[0].target.value, 700);
                positions.prefix.is_some()
            }));
        });
    }
    // A larger budget never reads less.
    readings.dedup();
    assert_eq!(readings, [None, Some(false), Some(true)]);
}

#[test]
fn position_with_typed_references_and_no_reference_table_keeps_its_label() {
    use crate::layout::typed_reference_parameter_scope_tail as tail;
    let record = Record {
        version: 4,
        flag: false,
        typed: true,
        joints: &[],
        rows: &[(0, 700, Some(MOVED))],
    };
    let (mut bytes, _) = record.bytes();
    let at = bytes.len() - indexed_design_record_header::LEN - tail::LEN;
    let label = "Captured".encode_utf16().flat_map(u16::to_le_bytes);
    bytes[at + tail::ZERO_COUNT - 4..at + tail::ZERO_COUNT].copy_from_slice(&8_u32.to_le_bytes());
    bytes.splice(at + tail::ZERO_COUNT..at + tail::ZERO_COUNT, label);
    let scope = admit(&bytes).unwrap();
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(wire["label"]["value"], "Captured");
    assert_eq!(
        json::from_value::<DesignParameterScope>(wire).unwrap(),
        scope
    );
}

#[test]
fn version_four_position_reads_the_path_of_a_typed_version_two_locator() {
    use super::super::assembly_operand_paths::WIDE_PATH_LOCATOR_TYPE_GUID;
    use crate::layout::assembly_wide_operand_path_identity_locator as plain;

    let record = |version| Record {
        version,
        flag: false,
        typed: true,
        joints: &[],
        rows: &[(0, 700, None)],
    };
    for (version, locator, reads) in [(4, 2, true), (4, 3, false), (5, 2, false)] {
        let (mut bytes, _) = record(version).bytes();
        let mut types = StreamTypes::from_iter([(500, (TYPE_GUID, version))]);
        let at = bytes.len();
        append_locator(&mut bytes, &mut types, 500);
        let path = bytes.split_off(at + plain::LEN);
        bytes.truncate(at);
        crate::test_support::indexed_header(&mut bytes, *b"259", 700);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend(reference(900, true));
        bytes.push(1);
        bytes.extend(reference(500, true));
        bytes.extend(reference(702, true));
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        // The wrapper ends with its path reference; one header follows it.
        let end = path.len() - indexed_design_record_header::LEN;
        bytes.extend_from_slice(&path[..end - 11]);
        bytes.extend(reference(701, true));
        bytes.extend_from_slice(&path[end..]);
        types.insert(700, (WIDE_PATH_LOCATOR_TYPE_GUID, locator));
        let positions = read(&bytes, &admit(&bytes).unwrap(), &types).unwrap();
        assert_eq!(
            positions.rows[0].path_index,
            reads.then_some(0),
            "{version} {locator}"
        );
        if reads {
            assert_eq!(
                positions.paths[0].occurrence_guids()[0].value.as_str(),
                OCCURRENCE_KEY
            );
        }
    }
}
