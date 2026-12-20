// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::assembly::{
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, TYPED_OCCURRENCE_PATH_TYPE_GUID,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use crate::validate::assembly::valid_assembly_operand_path_link;
use std::collections::HashMap;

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
fn types(typed_paths: u32, wrapper: u32) -> HashMap<u64, (&'static str, u32)> {
    let mut types = HashMap::from([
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
    let link = |path: &DesignAssemblyOperandPath, types: &HashMap<u64, (&str, u32)>| {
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
