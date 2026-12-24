// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::assembly::{
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, TYPED_OCCURRENCE_PATH_TYPE_GUID,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use crate::validate::assembly::valid_assembly_operand_path_link;

const LOCATOR_TYPE_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
const WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
const LOCATOR_MARKER: usize = 362;
const LOCATOR: u32 = 64;
const LOCATOR_AT: u64 = 64_000;
/// The ordinary version-3 locator: scope backlink marker at 162, wrapper
/// reference marker at 173.
const LOCATOR_LEN: u64 = 190;
const LOCATOR_SCOPE_REFERENCE: u64 = 163;
const LOCATOR_WRAPPER_REFERENCE: u64 = 174;
/// One path record with class tag `394`: the occurrence key at 25, four
/// identity GUIDs at 101, 177, 261 and 337, the u32 value 2 and its pair word
/// at 253 and 413, each GUID an LP-UTF16 string of 36 code units.
const PATH_RECORD_LEN: u64 = 425;
const PATH_OCCURRENCE: u64 = 29;
const PATH_IDENTITIES: [u64; 4] = [105, 181, 265, 341];
const PATH_PAIR_WORDS: [u64; 2] = [257, 417];
/// The marker of the wrapper's first path reference.
const WRAPPER_PATH_REFERENCE: u64 = 27;

fn registered_scope() -> DesignParameterScope {
    DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#3",
        DesignFeatureKind::Assemble,
        3,
    )
}

fn located<T>(text: &str, offset: u64) -> Located<T>
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    Located {
        value: text.to_owned().try_into().unwrap(),
        offset,
    }
}

/// A path over `records` typed path records after the locator, whose locator
/// names the wrapper at record index `wrapper`. The wrapper record follows the
/// last path record.
fn path(scope: &DesignParameterScope, records: u64, wrapper: u32) -> DesignAssemblyOperandPath {
    path_of_class(scope, records, wrapper, "394", true)
}

fn path_of_class(
    scope: &DesignParameterScope,
    records: u64,
    wrapper: u32,
    class_tag: &str,
    typed: bool,
) -> DesignAssemblyOperandPath {
    let path_at = LOCATOR_AT + LOCATOR_LEN;
    let wrapper_at = path_at + records * PATH_RECORD_LEN;
    let record_starts = (0..records).map(|ordinal| path_at + ordinal * PATH_RECORD_LEN);
    let path = DesignAssemblyOperandPath::try_new_typed(
        DesignAssemblyOperandPathLink {
            locator_reference_offset: scope.byte_offset()
                + u64::try_from(LOCATOR_MARKER).unwrap()
                + 1,
            locator_record_index: LOCATOR,
            locator_class_tag: "372".to_owned().try_into().unwrap(),
            locator_byte_offset: LOCATOR_AT,
            locator_scope_reference_offset: LOCATOR_AT + LOCATOR_SCOPE_REFERENCE,
            wrapper_record_index: wrapper,
            wrapper_reference_offset: LOCATOR_AT + LOCATOR_WRAPPER_REFERENCE,
            wrapper_class_tag: "424".to_owned().try_into().unwrap(),
            wrapper_byte_offset: wrapper_at,
            path_reference_offset: wrapper_at + WRAPPER_PATH_REFERENCE,
        },
        LOCATOR + 1,
        class_tag.to_owned().try_into().unwrap(),
        typed.then(|| {
            TYPED_OCCURRENCE_PATH_TYPE_GUID
                .to_owned()
                .try_into()
                .unwrap()
        }),
        path_at,
        record_starts
            .clone()
            .map(|start| {
                located(
                    "11111111-1111-1111-1111-111111111111",
                    start + PATH_OCCURRENCE,
                )
            })
            .collect(),
        record_starts
            .clone()
            .flat_map(|start| {
                PATH_IDENTITIES
                    .map(|offset| located("22222222-2222-2222-2222-222222222222", start + offset))
            })
            .collect(),
    )
    .unwrap();
    if !typed {
        return path;
    }
    path.with_identity_pair_words(
        record_starts
            .flat_map(|start| {
                PATH_PAIR_WORDS.map(|offset| Located {
                    value: 0,
                    offset: start + offset,
                })
            })
            .collect(),
    )
    .unwrap()
}

/// The registered scope, its locator, `typed_paths` typed path records after
/// the locator, and the wrapper at record index `wrapper`.
fn types(typed_paths: u32, wrapper: u32) -> crate::design::decode::meta::StreamTypes<'static> {
    let mut types = crate::design::decode::meta::StreamTypes::from_iter([
        (
            3,
            (crate::design::decode::scopes::assembly_v3::TYPE_GUID, 3),
        ),
        (u64::from(LOCATOR), (LOCATOR_TYPE_GUID, 3)),
        (u64::from(wrapper), (WRAPPER_TYPE_GUID, 1)),
    ]);
    for record in LOCATOR + 1..=LOCATOR + typed_paths {
        types.insert(u64::from(record), (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4));
    }
    types
}

#[test]
fn a_registered_assemble_path_has_its_wrapper_after_its_last_path_record() {
    let scope = registered_scope();
    let link = |path: &DesignAssemblyOperandPath,
                types: &crate::design::decode::meta::StreamTypes<'_>| {
        valid_assembly_operand_path_link(&scope, path, LOCATOR_MARKER, types)
    };

    assert!(link(&path(&scope, 1, 66), &types(1, 66)));
    assert!(link(&path(&scope, 2, 67), &types(2, 67)));

    for (records, wrapper) in [(2, 66), (1, 67), (2, 68), (1, 68)] {
        assert!(
            !link(
                &path(&scope, records, wrapper),
                &types(u32::try_from(records).unwrap(), wrapper)
            ),
            "{records} path records with the wrapper at {wrapper}"
        );
    }

    let two_records = path(&scope, 2, 67);
    let mut continuation_untyped = types(2, 67);
    continuation_untyped.remove(&66);
    assert!(!link(&two_records, &continuation_untyped));
    for record in [65, 66] {
        let mut wrong_version = types(2, 67);
        wrong_version.insert(record, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 3));
        assert!(!link(&two_records, &wrong_version), "record {record}");
    }
    let mut first_unregistered = types(1, 66);
    first_unregistered.remove(&65);
    assert!(link(&path(&scope, 1, 66), &first_unregistered));
}

#[test]
fn an_untyped_path_under_a_registered_assemble_joins_no_further_path_record() {
    let scope = registered_scope();
    let link = |path: &DesignAssemblyOperandPath, wrapper: u32| {
        valid_assembly_operand_path_link(&scope, path, LOCATOR_MARKER, &types(0, wrapper))
    };
    assert!(link(&path_of_class(&scope, 1, 66, "330", false), 66));
    assert!(!link(&path_of_class(&scope, 1, 67, "330", false), 67));
    assert!(!link(&path_of_class(&scope, 2, 67, "330", false), 67));
}

#[test]
fn an_unregistered_assemble_path_keeps_its_wrapper_after_one_path_record() {
    let scope = registered_scope();
    let link = |path: &DesignAssemblyOperandPath, records: u32, wrapper: u32| {
        let mut types = types(records, wrapper);
        types.remove(&3);
        valid_assembly_operand_path_link(&scope, path, LOCATOR_MARKER, &types)
    };
    assert!(link(&path(&scope, 1, 66), 1, 66));
    assert!(!link(&path(&scope, 2, 67), 2, 67));
}

/// One typed path record at [`LOCATOR`] + 1 with `keys` occurrence keys, and
/// the wrapper at record index `wrapper`.
fn one_record_path(
    scope: &DesignParameterScope,
    keys: u64,
    wrapper: u32,
) -> DesignAssemblyOperandPath {
    const KEY_LEN: u64 = 76;
    let path_at = LOCATOR_AT + LOCATOR_LEN;
    let further = (keys - 1) * KEY_LEN;
    let wrapper_at = path_at + PATH_RECORD_LEN + further;
    let mut link = path(scope, 1, wrapper).link().clone();
    link.wrapper_byte_offset = wrapper_at;
    link.path_reference_offset = wrapper_at + WRAPPER_PATH_REFERENCE;
    DesignAssemblyOperandPath::try_new_typed(
        link,
        LOCATOR + 1,
        "394".to_owned().try_into().unwrap(),
        Some(
            TYPED_OCCURRENCE_PATH_TYPE_GUID
                .to_owned()
                .try_into()
                .unwrap(),
        ),
        path_at,
        (0..keys)
            .map(|key| {
                located(
                    "11111111-1111-1111-1111-111111111111",
                    path_at + PATH_OCCURRENCE + key * KEY_LEN,
                )
            })
            .collect(),
        PATH_IDENTITIES
            .map(|offset| {
                located(
                    "22222222-2222-2222-2222-222222222222",
                    path_at + further + offset,
                )
            })
            .to_vec(),
    )
    .unwrap()
}

#[test]
fn a_registered_assemble_wrapper_can_skip_an_index_after_one_path_record() {
    let mut scope = registered_scope();
    // The class pair 283/264 has the wrapper rule of the registered type too.
    for (class, paired) in [("499", "498"), ("283", "264")] {
        scope.class_tag = class.to_owned().try_into().unwrap();
        scope.paired_class_tag = paired.to_owned().try_into().unwrap();
        let link = |path: &DesignAssemblyOperandPath,
                    types: &crate::design::decode::meta::StreamTypes<'_>| {
            valid_assembly_operand_path_link(&scope, path, LOCATOR_MARKER, types)
        };
        for keys in [2, 3, 4] {
            assert!(link(&one_record_path(&scope, keys, 67), &types(1, 67)));
            assert!(link(&one_record_path(&scope, keys, 66), &types(1, 66)));
        }
        assert!(!link(&one_record_path(&scope, 1, 67), &types(1, 67)));
        assert!(!link(&one_record_path(&scope, 2, 68), &types(1, 68)));
        assert!(!link(&path(&scope, 2, 67), &types(1, 67)), "two records");
        let two_keys = one_record_path(&scope, 2, 67);
        assert!(!link(&two_keys, &types(2, 67)), "a registered record");
        for version in [4, 5] {
            let mut later = types(1, 67);
            later.get_mut(&3).unwrap().1 = version;
            assert!(!link(&two_keys, &later), "scope version {version}");
        }
        let mut other_wrapper = types(1, 67);
        other_wrapper.remove(&67);
        assert!(!link(&two_keys, &other_wrapper));
    }
}

/// A class-283/264 scope of registered version 3 whose first path has two keys
/// in one record and a wrapper two indexes after it. The second locator starts
/// at the end of the first wrapper, which has one path reference.
fn scope_with_adjacent_envelopes() -> crate::native::F3dNative {
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::feature::assembly::{
        DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
        DesignAssemblyOperandQualifier,
    };
    use crate::records::feature::scope::DesignScopePayloadMut;
    use crate::records::identity::ReferenceRun;
    use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

    const KEY_LEN: u64 = 76;
    const WRAPPER_LEN: u64 = 37;
    const FIRST_OWNER: u32 = 100;

    let mut scope = registered_scope();
    scope.class_tag = "283".to_owned().try_into().unwrap();
    scope.paired_class_tag = "264".to_owned().try_into().unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 637;
            draft.paired_byte_offset = 637;
            draft.reference_members =
                ReferenceRun::unlocated((FIRST_OWNER..FIRST_OWNER + 12).collect());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();

    let operand_path = |marker: u64, locator: u32, wrapper: u32, locator_at: u64, keys: u64| {
        let path_at = locator_at + LOCATOR_LEN;
        let further = (keys - 1) * KEY_LEN;
        let wrapper_at = path_at + PATH_RECORD_LEN + further;
        let path = DesignAssemblyOperandPath::try_new_typed(
            DesignAssemblyOperandPathLink {
                locator_reference_offset: marker + 1,
                locator_record_index: locator,
                locator_class_tag: "372".to_owned().try_into().unwrap(),
                locator_byte_offset: locator_at,
                locator_scope_reference_offset: locator_at + LOCATOR_SCOPE_REFERENCE,
                wrapper_record_index: wrapper,
                wrapper_reference_offset: locator_at + LOCATOR_WRAPPER_REFERENCE,
                wrapper_class_tag: "424".to_owned().try_into().unwrap(),
                wrapper_byte_offset: wrapper_at,
                path_reference_offset: wrapper_at + WRAPPER_PATH_REFERENCE,
            },
            locator + 1,
            "394".to_owned().try_into().unwrap(),
            Some(
                TYPED_OCCURRENCE_PATH_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .unwrap(),
            ),
            path_at,
            (0..keys)
                .map(|key| {
                    located(
                        "11111111-1111-1111-1111-111111111111",
                        path_at + PATH_OCCURRENCE + key * KEY_LEN,
                    )
                })
                .collect(),
            PATH_IDENTITIES
                .map(|offset| {
                    located(
                        "22222222-2222-2222-2222-222222222222",
                        path_at + further + offset,
                    )
                })
                .to_vec(),
        )
        .unwrap();
        (path, wrapper_at + WRAPPER_LEN)
    };
    let (first, first_end) = operand_path(366, LOCATOR, LOCATOR + 3, LOCATOR_AT, 2);
    let (second, _) = operand_path(377, LOCATOR + 4, LOCATOR + 6, first_end, 1);
    let frames = [(10, 29, 40), (20, 169, 180)].map(|(record, reference, transform)| {
        DesignAssemblyOperandFrame {
            reference_record_index: record,
            reference_offset: reference,
            transform: cadmpeg_ir::transform::Transform::identity()
                .rows()
                .try_into()
                .unwrap(),
            transform_offset: transform,
        }
    });
    let owners = (0_u32..12)
        .map(|ordinal| {
            let record_index = FIRST_OWNER + ordinal;
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{record_index}"),
                byte_offset: u64::from(960 + ordinal),
                frame_length: 103,
                class_tag: "289".to_owned().try_into().unwrap(),
                record_index,
                scope_record_index: 3,
                local_ordinal: ordinal,
                evaluated_value: f64::from(ordinal),
                evaluated_value_offset: u64::from(1_000 + ordinal),
                parameter_record_index: record_index + 1,
                owned_ordinal: ordinal,
                variant: None,
                companion_record_index: record_index + 2,
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    let alignment = DesignAssemblyAlignment::try_new(
        8.0,
        [9.0, 10.0, 11.0],
        owners[8..]
            .iter()
            .map(|owner| Located {
                value: owner.record_index(),
                offset: owner.evaluated_value_offset(),
            })
            .collect(),
        Some(DesignAssemblyAlignmentForm::qualified(
            frames,
            [first, second].map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path }),
        )),
    )
    .unwrap();
    let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() else {
        panic!("an Assemble scope");
    };
    *slot = Some(alignment);

    let design_types = [
        (
            crate::design::decode::scopes::assembly_v3::TYPE_GUID,
            3,
            vec![3],
        ),
        (LOCATOR_TYPE_GUID, 3, vec![64, 68]),
        (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4, vec![65, 69]),
        (WRAPPER_TYPE_GUID, 1, vec![67, 70]),
    ]
    .into_iter()
    .zip((0_u64..).step_by(100))
    .map(|((guid, version, entities), byte_offset)| {
        SegmentType::try_new(
            format!("f3d:Design/MetaStream.dat:design-type#{byte_offset}"),
            SegmentTypeData {
                byte_offset,
                type_guid: guid.to_owned().try_into().unwrap(),
                type_guid_offset: byte_offset + 4,
                base_type_guid: BaseTypeGuid::Absent,
                version,
                version_offset: byte_offset + 44,
                module: "Fusion".into(),
                entities: ReferenceRun::unlocated(entities),
            },
        )
        .unwrap()
    })
    .collect();
    let design_record_headers = [3, 10, 20]
        .into_iter()
        .chain(FIRST_OWNER..FIRST_OWNER + 12)
        .map(|record_index| crate::records::decal::DesignRecordHeader {
            id: format!("f3d:Design/BulkStream.dat:design-record-header#{record_index}"),
            record_index,
            class_tag: scope.class_tag.clone(),
            byte_offset: if record_index == 3 {
                scope.byte_offset()
            } else {
                10_000 + u64::from(record_index)
            },
        })
        .collect();
    crate::native::F3dNative {
        design_record_headers,
        design_types,
        design_parameter_owners: owners,
        design_parameter_scopes: vec![scope],
        ..Default::default()
    }
}

/// The wrapper of a path that skips an index has one path reference, so its
/// envelope ends where the next locator starts. A record registered at the
/// skipped index refuses the path.
#[test]
fn a_wrapper_that_skips_an_index_ends_before_the_adjacent_locator() {
    use crate::records::identity::ReferenceRun;

    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let findings = |native: &crate::native::F3dNative| {
            let ctx = crate::validate::Ctx::new(
                &ir,
                native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            crate::validate::parameter_scopes::validate_parameter_scopes(&ctx, &mut findings)
                .unwrap();
            findings
        };
        let mut native = scope_with_adjacent_envelopes();
        let accepted = findings(&native);
        assert!(accepted.is_empty(), "{accepted:?}");

        // Only an alignment with a facing states what places its occurrences.
        let mut placing = scope_with_adjacent_envelopes();
        placing.design_parameter_scopes[0]
            .assembly_alignment_mut()
            .unwrap()
            .paths_place_occurrences = true;
        assert_eq!(findings(&placing).len(), 1);

        native.design_types[2].set_entities(ReferenceRun::unlocated(vec![65, 66, 69]));
        let rejected = findings(&native);
        assert_eq!(rejected.len(), 1, "{rejected:?}");
        assert_eq!(
            rejected[0].message,
            "Fusion Design parameter scope has an invalid paired frame"
        );
    });
}
