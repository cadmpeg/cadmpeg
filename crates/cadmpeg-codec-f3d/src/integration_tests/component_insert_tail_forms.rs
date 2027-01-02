// SPDX-License-Identifier: Apache-2.0
//! `Component Insert` frames outside the generation map: the decoder's
//! reading of each and the native validator's check of that reading.

use cadmpeg_core::decode::u64_from_index;

use crate::test_support::component_insert_frames::{
    compact_carrier, compact_carrier_matrix_at, exact, fixture, generic_carrier, push_scope,
    shifted_matrix_carrier, tail_form, typed_fixture, typed_reference, typed_relation, Form, Head,
    COMPONENT_INSERT_TYPE_GUID, IDENTITY, ROLE, SHIFTED_MATRIX, TRANSFORM,
};
use cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;

fn paired_frame_rejected(
    mut scope: DesignParameterScope,
    construction: cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertConstruction,
    relation_at: u64,
) -> bool {
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::ComponentInsert(
        slot,
    ) = scope.payload_mut()
    {
        slot.construction = Some(construction);
    }
    scope_frame_rejected(scope, relation_at)
}

fn scope_frame_rejected(scope: DesignParameterScope, relation_at: u64) -> bool {
    use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
    let stream = "f3d:Design/BulkStream.dat";
    let scope_id = scope.id.clone();
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    {
        let mut native = crate::test_support::native_fixture::f3d_native_mut(&mut ir);
        native.design_record_headers.extend([
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#20"),
                record_index: 20,
                class_tag: "304".to_owned().try_into().unwrap(),
                byte_offset: relation_at,
            },
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#30"),
                record_index: 30,
                class_tag: scope.class_tag.clone(),
                byte_offset: scope.byte_offset(),
            },
        ]);
        native.design_parameter_scopes.push(scope);
    }
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).unwrap()
    });
    findings.iter().any(|finding| {
        finding.entity.as_deref() == Some(scope_id.as_str())
            && finding
                .message
                .starts_with("Fusion Design parameter scope has an invalid paired frame")
    })
}

#[test]
fn each_tail_form_decodes_and_validates_as_its_frame() {
    let shifted_transform = crate::layout::component_insert_matrix_scope_404_prefix::TRANSFORM;
    let ten_zero_transform = crate::layout::component_insert_scope_283_262_385::TRANSFORM;
    for (carrier, relation_length, form, frame_length, read_as, transform_at) in [
        (
            compact_carrier(2, TRANSFORM),
            57,
            SHIFTED_MATRIX,
            403,
            393,
            Some(shifted_transform),
        ),
        (
            shifted_matrix_carrier(),
            58,
            Form {
                tail: 78,
                ..SHIFTED_MATRIX
            },
            394,
            404,
            Some(shifted_transform),
        ),
        (
            generic_carrier(),
            57,
            Form {
                head: Head::TenZero,
                tail: 76,
                ..SHIFTED_MATRIX
            },
            384,
            395,
            Some(ten_zero_transform),
        ),
        (
            crate::test_support::component_insert_fixture::identity_insert_carrier(ROLE, 10),
            58,
            Form {
                matrix: false,
                tail: 78,
                ..SHIFTED_MATRIX
            },
            266,
            276,
            None,
        ),
    ] {
        let relation_at = u64_from_index(carrier.len());
        let (bytes, scope, scope_at) = fixture(&carrier, relation_length, form);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(exact(&bytes, &scope).is_none());
        let (construction, entry) = tail_form(&bytes, &scope).expect("tail form");
        assert_eq!((entry.frame_length, entry.read_as), (frame_length, read_as));
        assert_eq!(construction.relation_record_index, 20);
        assert_eq!(construction.carrier_record_index, 10);
        assert_eq!(construction.occurrence_identity, Some(IDENTITY));
        assert_eq!(construction.neutron_role, ROLE);
        assert_eq!(
            construction.transform_offset(),
            transform_at.map(|at| u64_from_index(scope_at + at))
        );
        if frame_length == 403 {
            assert_eq!(
                construction.carrier_transform_offset(),
                Some(u64_from_index(compact_carrier_matrix_at(&carrier)))
            );
        }
        assert!(!paired_frame_rejected(scope, construction, relation_at));
    }
    for (marked, matrix, carrier_matrix, frame_length) in [
        (true, true, Some(TRANSFORM), 588),
        (false, false, None, 456),
        (true, false, None, 460),
    ] {
        let (bytes, scope) = typed_fixture(marked, matrix, carrier_matrix, 30);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(exact(&bytes, &scope).is_none());
        let (construction, entry) = tail_form(&bytes, &scope).expect("typed tail form");
        assert_eq!(
            (entry.frame_length, entry.read_as),
            (
                frame_length,
                cadmpeg_f3d_native::records::feature::assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH
            )
        );
        assert_eq!(construction.neutron_role, ROLE);
        assert_eq!(construction.occurrence_identity, Some(IDENTITY));
        assert_eq!(construction.transform_offset().is_some(), matrix);
        let relation_at = usize::try_from(scope.byte_offset()).unwrap() - 177 - 11;
        assert!(!paired_frame_rejected(
            scope,
            construction,
            u64_from_index(relation_at)
        ));
    }
}

/// The partial reading of the insert `scope`, as the decoder joins it to its
/// relation.
fn partial(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertPlacement {
    use crate::design::decode::scopes::component_constructions as constructions;
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    let mut placement =
        constructions::unresolved_component_insert_placement(bytes, scope).expect("prologue");
    let (carrier, key) = constructions::unresolved_component_insert_carrier(bytes, &records, scope)
        .unwrap()
        .expect("relation");
    placement.carrier_record_index = Some(carrier);
    placement.occurrence_key = key;
    placement
}

#[test]
fn each_prologue_gives_the_placement_and_the_carrier_record_of_its_insert() {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    let mut moved = TRANSFORM;
    moved[0][3] += 1.0;
    let carrier = compact_carrier(2, moved);
    let untyped = [
        (Head::TenZero, 46, [(76, 384), (87, 395)]),
        (Head::FourteenZero, 50, [(76, 388), (87, 399)]),
        (Head::Marked, 50, [(76, 388), (87, 399)]),
        (Head::MarkedShifted, 54, [(76, 392), (87, 403)]),
    ]
    .into_iter()
    .flat_map(|(head, transform_at, tails)| {
        tails
            .into_iter()
            .flat_map(move |(tail, frame_length)| {
                [
                    (head, tail, frame_length, Some(transform_at)),
                    (head, tail, frame_length - 128, None),
                ]
            })
            .collect::<Vec<_>>()
    });
    for (head, tail, frame_length, transform_at) in untyped {
        let form = Form {
            head,
            tail,
            matrix: transform_at.is_some(),
            ..SHIFTED_MATRIX
        };
        let (bytes, mut scope, scope_at) = fixture(&carrier, 57, form);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        let placement = partial(&bytes, &scope);
        assert_eq!(placement.occurrence_identity, IDENTITY);
        assert_eq!(placement.carrier_record_index, Some(10));
        assert_eq!(
            placement.matrix.as_ref().map(|matrix| matrix.offset),
            transform_at.map(|at| u64_from_index(scope_at + at))
        );
        let relation_at = u64_from_index(carrier.len());
        let mut displaced = scope.clone();
        if let DesignScopePayloadMut::ComponentInsert(slot) = displaced.payload_mut() {
            let mut placement = placement.clone();
            placement.matrix = match placement.matrix {
                Some(_) => None,
                None => Some(cadmpeg_f3d_native::records::identity::Located {
                    value: TRANSFORM.try_into().unwrap(),
                    offset: u64_from_index(scope_at + 50),
                }),
            };
            slot.unresolved_placement = Some(placement);
        }
        assert!(scope_frame_rejected(displaced, relation_at));
        if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
            slot.unresolved_placement = Some(placement);
        }
        assert!(!scope_frame_rejected(scope, relation_at));
    }
}

#[test]
fn an_identity_insert_whose_occurrence_moved_names_its_carrier_record() {
    for (marked, frame_length) in [(false, 456), (true, 460)] {
        let (bytes, scope) = typed_fixture(marked, false, Some(TRANSFORM), 30);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(tail_form(&bytes, &scope).is_none());
        let placement = partial(&bytes, &scope);
        assert_eq!(placement.occurrence_identity, IDENTITY);
        assert!(placement.matrix.is_none());
        assert_eq!(placement.carrier_record_index, Some(10));
    }
}

#[test]
fn repeated_relations_give_the_carrier_that_each_of_them_names() {
    let carrier = compact_carrier(2, TRANSFORM);
    let (bytes, _, scope_at) = fixture(&carrier, 57, SHIFTED_MATRIX);
    let (mut repeated, scope, _) = fixture(&bytes[..scope_at], 57, SHIFTED_MATRIX);
    assert!(tail_form(&repeated, &scope).is_none());
    assert_eq!(partial(&repeated, &scope).carrier_record_index, Some(10));

    let named_at = carrier.len() + 22;
    assert_eq!(repeated[named_at..named_at + 4], 10_u32.to_le_bytes());
    repeated[named_at..named_at + 4].copy_from_slice(&12_u32.to_le_bytes());
    let records = crate::design::test_support::indexed_record_offsets_for_test(&repeated);
    assert!(
        crate::design::decode::scopes::component_constructions::unresolved_component_insert_carrier(
            &repeated, &records, &scope
        )
        .unwrap()
        .is_none()
    );
}

/// The carrier record that the partial reading of the insert `scope` names.
fn named_carrier(bytes: &[u8], scope: &DesignParameterScope) -> Option<u32> {
    use crate::design::decode::scopes::component_constructions as constructions;
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    constructions::unresolved_component_insert_carrier(bytes, &records, scope)
        .unwrap()
        .map(|(carrier, _)| carrier)
}

/// The bytes between the indexed header of `scope` and the three zero bytes
/// before its reference table, and the one reference of that table.
fn prologue_and_reference(bytes: &[u8], scope: &DesignParameterScope) -> (Vec<u8>, Vec<u8>) {
    let at = |offset: u64| usize::try_from(offset).unwrap();
    let table = at(scope.reference_count_offset());
    (
        bytes[at(scope.byte_offset()) + 11..table - 3].to_vec(),
        bytes[table + 4..at(scope.kind_offset()) - 8].to_vec(),
    )
}

#[test]
fn a_plain_insert_names_the_relation_that_its_tail_selects() {
    let carrier = compact_carrier(2, TRANSFORM);
    for (tail, selected, other) in [
        (76, 57, 58),
        (77, 57, 58),
        (87, 57, 58),
        (78, 58, 57),
        (88, 58, 57),
    ] {
        for head in [
            Head::TenZero,
            Head::FourteenZero,
            Head::Marked,
            Head::MarkedShifted,
        ] {
            let form = Form {
                head,
                tail,
                ..SHIFTED_MATRIX
            };
            let (bytes, scope, _) = fixture(&carrier, selected, form);
            assert_eq!(named_carrier(&bytes, &scope), Some(10), "tail {tail}");
            let (bytes, scope, _) = fixture(&carrier, other, form);
            assert_eq!(named_carrier(&bytes, &scope), None, "tail {tail}");
        }
    }
    let labeled = Form {
        tail: 78 + 2 * 2,
        ..SHIFTED_MATRIX
    };
    let (bytes, mut scope, _) = fixture(&carrier, 58, labeled);
    assert_eq!(named_carrier(&bytes, &scope), None);
    scope.label = Some(Located {
        value: "L2".to_owned(),
        offset: scope.feature_ordinal_offset() + 12,
    });
    assert_eq!(named_carrier(&bytes, &scope), Some(10));
}

#[test]
fn a_plain_insert_names_no_relation_with_typed_references() {
    let carrier = compact_carrier(2, TRANSFORM);
    let form = Form {
        head: Head::TenZero,
        tail: 77,
        ..SHIFTED_MATRIX
    };
    let (plain, scope, scope_at) = fixture(&carrier, 57, form);
    let (prologue, reference) = prologue_and_reference(&plain, &scope);

    let carrier_reference = carrier.len() + 21;
    let mut first_typed = plain[..scope_at].to_vec();
    let mut typed = Vec::new();
    typed_reference(&mut typed, 10, OCCURRENCE_PLACEMENT_TYPE_GUID);
    first_typed.splice(carrier_reference..carrier_reference + 11, typed);

    let mut all_typed = carrier;
    all_typed.extend(typed_relation(
        OCCURRENCE_PLACEMENT_TYPE_GUID,
        COMPONENT_INSERT_TYPE_GUID,
        30,
    ));
    for mut bytes in [first_typed, all_typed] {
        let (scope, _) = push_scope(&mut bytes, form.class_tag, &prologue, &reference, form.tail);
        assert_eq!(scope.canonical_name_frame_length(), Some(385));
        assert_eq!(named_carrier(&bytes, &scope), None);
    }
}

#[test]
fn a_typed_insert_names_its_typed_relation_beside_a_plain_one() {
    let carrier = compact_carrier(2, TRANSFORM);
    let (plain, _, scope_at) = fixture(&carrier, 57, SHIFTED_MATRIX);
    let (typed, typed_scope) = typed_fixture(false, true, Some(TRANSFORM), 30);
    let (prologue, reference) = prologue_and_reference(&typed, &typed_scope);

    let mut alone = plain[..scope_at].to_vec();
    let mut both = alone.clone();
    both.extend(typed_relation(
        OCCURRENCE_PLACEMENT_TYPE_GUID,
        COMPONENT_INSERT_TYPE_GUID,
        30,
    ));
    let (scope, _) = push_scope(&mut alone, *b"289", &prologue, &reference, 196);
    assert_eq!(scope.canonical_name_frame_length(), Some(584));
    assert_eq!(named_carrier(&alone, &scope), None);

    let (scope, _) = push_scope(&mut both, *b"289", &prologue, &reference, 196);
    assert_eq!(named_carrier(&both, &scope), Some(10));
    let plain_carrier = carrier.len() + 22;
    both[plain_carrier..plain_carrier + 4].copy_from_slice(&12_u32.to_le_bytes());
    assert_eq!(named_carrier(&both, &scope), Some(10));
}

#[test]
fn a_prologue_that_ends_at_another_offset_than_the_reference_table_is_not_read() {
    let carrier = compact_carrier(2, TRANSFORM);
    let (mut bytes, scope, scope_at) = fixture(&carrier, 57, SHIFTED_MATRIX);
    let guid_end = usize::try_from(scope.reference_count_offset()).unwrap() - 3;
    bytes[guid_end] = 1;
    assert!(
        crate::design::decode::scopes::component_constructions::unresolved_component_insert_placement(
            &bytes, &scope
        )
        .is_none()
    );
    bytes[guid_end] = 0;
    bytes[scope_at + 52] = 0;
    assert!(
        crate::design::decode::scopes::component_constructions::unresolved_component_insert_placement(
            &bytes, &scope
        )
        .is_none()
    );
}

#[test]
fn each_tail_form_refuses_another_head_and_another_placement() {
    let untyped = [
        (compact_carrier(2, TRANSFORM), 57, SHIFTED_MATRIX),
        (
            shifted_matrix_carrier(),
            58,
            Form {
                tail: 78,
                ..SHIFTED_MATRIX
            },
        ),
        (
            generic_carrier(),
            57,
            Form {
                head: Head::TenZero,
                tail: 76,
                ..SHIFTED_MATRIX
            },
        ),
        (
            crate::test_support::component_insert_fixture::identity_insert_carrier(ROLE, 10),
            58,
            Form {
                matrix: false,
                tail: 78,
                ..SHIFTED_MATRIX
            },
        ),
    ];
    for (carrier, relation_length, form) in untyped {
        let relation_at = u64_from_index(carrier.len());
        let (bytes, scope, scope_at) = fixture(&carrier, relation_length, form);
        let mut other_head = bytes.clone();
        other_head[scope_at + 20] ^= 1;
        assert!(tail_form(&other_head, &scope).is_none());
        let (mut construction, _) = tail_form(&bytes, &scope).unwrap();
        match construction.placement.as_mut() {
            Some(placement) => placement.scope.offset += 1,
            None => {
                construction.placement = Some(
                    cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertMatrix {
                        scope: cadmpeg_f3d_native::records::identity::Located {
                            value: TRANSFORM.try_into().unwrap(),
                            offset: scope.byte_offset() + 50,
                        },
                        carrier_offset: None,
                    },
                );
            }
        }
        assert!(paired_frame_rejected(scope, construction, relation_at));
    }
    for (marked, matrix, carrier_matrix) in [
        (true, true, Some(TRANSFORM)),
        (false, false, None),
        (true, false, None),
    ] {
        let (bytes, scope) = typed_fixture(marked, matrix, carrier_matrix, 30);
        let relation_at = u64_from_index(usize::try_from(scope.byte_offset()).unwrap() - 177 - 11);
        let (mut construction, _) = tail_form(&bytes, &scope).unwrap();
        if matrix {
            construction.placement = None;
        } else {
            construction.placement = Some(
                cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertMatrix {
                    scope: cadmpeg_f3d_native::records::identity::Located {
                        value: TRANSFORM.try_into().unwrap(),
                        offset: scope.byte_offset() + 90,
                    },
                    carrier_offset: None,
                },
            );
        }
        assert!(paired_frame_rejected(scope, construction, relation_at));
    }
}

#[test]
fn each_carrier_with_an_occurrence_key_gives_the_key_and_its_offset() {
    use crate::loss::F3dLossCode;
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    const PLACED: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";
    const REPEATED: &str = "bbbbbbbb-cccc-dddd-eeee-ffffffffffff";
    let (compact, compact_scope, _) = fixture(&compact_carrier(2, TRANSFORM), 57, SHIFTED_MATRIX);
    let (identity, identity_scope, _) = fixture(
        &crate::test_support::component_insert_fixture::identity_insert_carrier(ROLE, 10),
        58,
        Form {
            matrix: false,
            tail: 78,
            ..SHIFTED_MATRIX
        },
    );
    let (generic, generic_scope, _) = fixture(
        &generic_carrier(),
        57,
        Form {
            head: Head::TenZero,
            tail: 76,
            ..SHIFTED_MATRIX
        },
    );
    let (typed, typed_scope) = typed_fixture(true, true, Some(TRANSFORM), 30);
    let (unposed, unposed_scope) = typed_fixture(true, true, None, 30);
    let mut elsewhere = TRANSFORM;
    elsewhere[0][3] += 1.0;
    let (differing, differing_scope) = typed_fixture(true, true, Some(elsewhere), 30);
    for (bytes, mut scope, expected, assumed) in [
        (compact, Box::new(compact_scope), Some(PLACED), false),
        (identity, Box::new(identity_scope), Some(PLACED), true),
        (generic, Box::new(generic_scope), None, false),
        (typed, Box::new(typed_scope), Some(REPEATED), false),
        (unposed, Box::new(unposed_scope), Some(REPEATED), false),
        (differing, Box::new(differing_scope), Some(REPEATED), false),
    ] {
        let (construction, _) = tail_form(&bytes, &scope).unwrap();
        assert!(!construction.carrier_moved);
        assert_eq!(construction.key_yields, expected.is_some());
        assert_eq!(
            construction
                .occurrence_key
                .as_ref()
                .map(|key| key.value.as_str()),
            expected
        );
        if let Some(key) = &construction.occurrence_key {
            let at = usize::try_from(key.offset).unwrap();
            let text = key
                .value
                .as_str()
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            assert_eq!(&bytes[at..at + text.len()], text);
        }
        if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
            slot.construction = Some(construction);
        }
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let loss = crate::design::decode::scopes::component_constructions::assumed_occurrence_key(
            &bytes, &records, &scope,
        )
        .unwrap();
        assert_eq!(
            loss.map(|loss| loss.code),
            assumed.then(|| F3dLossCode::FeatureComponentInsertKeyAssumed.kind())
        );
    }
}

#[test]
fn a_typed_reading_needs_no_carrier_matrix_or_one_after_the_role() {
    let (bytes, scope) = typed_fixture(true, true, Some(TRANSFORM), 30);
    let relation_at = u64_from_index(usize::try_from(scope.byte_offset()).unwrap() - 177 - 11);
    let (mut construction, form) = tail_form(&bytes, &scope).unwrap();
    assert!(!paired_frame_rejected(
        scope.clone(),
        construction.clone(),
        relation_at
    ));
    let role = construction.neutron_role_offset;
    let matrix = construction.placement.as_mut().unwrap();
    matrix.carrier_offset = Some(role - 1);
    assert!(!form.admits(&scope, &construction));
    assert!(paired_frame_rejected(scope, construction, relation_at));
}

#[test]
fn a_component_insert_names_one_relation_with_its_own_paired_header() {
    let carrier = compact_carrier(2, TRANSFORM);
    let (bytes, scope, scope_at) = fixture(&carrier, 57, SHIFTED_MATRIX);
    assert!(tail_form(&bytes, &scope).is_some());

    let (repeated, repeated_scope, _) = fixture(&bytes[..scope_at], 57, SHIFTED_MATRIX);
    assert!(tail_form(&repeated, &repeated_scope).is_none());

    let mut other_pair = bytes;
    other_pair[scope_at - 4..scope_at].copy_from_slice(&99_u32.to_le_bytes());
    assert!(tail_form(&other_pair, &scope).is_none());
}

#[test]
fn a_carrier_matrix_one_unit_in_the_last_place_away_states_the_scope_placement() {
    let mut nudged = TRANSFORM;
    nudged[0][3] = f64::from_bits(nudged[0][3].to_bits() + 1);
    let (untyped, untyped_scope, _) = fixture(&compact_carrier(2, nudged), 57, SHIFTED_MATRIX);
    let (typed, typed_scope) = typed_fixture(true, true, Some(nudged), 30);
    for (bytes, scope) in [(untyped, untyped_scope), (typed, typed_scope)] {
        let (construction, _) = tail_form(&bytes, &scope).expect("tail form");
        assert!(construction
            .placement
            .is_some_and(|matrix| matrix.carrier_offset.is_some()));
    }
}
