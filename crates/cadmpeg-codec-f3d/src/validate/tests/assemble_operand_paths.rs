// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::assembly::{
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, TYPED_OCCURRENCE_PATH_TYPE_GUID,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use crate::validate::assembly::valid_assembly_operand_path_link;
use std::collections::HashMap;

const LOCATOR_TYPE_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
const LOCATOR_MARKER: usize = 362;
const LOCATOR: u32 = 64;
const LOCATOR_AT: u64 = 64_000;
const PATH_RECORD_LENGTH: u64 = 425;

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

/// A path over `records` typed path records after a 190-byte version-3
/// locator, with its wrapper at record index `wrapper` placed after the last
/// path record.
fn path(scope: &DesignParameterScope, records: u64, wrapper: u32) -> DesignAssemblyOperandPath {
    path_of_class(
        scope,
        records,
        wrapper,
        "394",
        Some(TYPED_OCCURRENCE_PATH_TYPE_GUID),
    )
}

fn path_of_class(
    scope: &DesignParameterScope,
    records: u64,
    wrapper: u32,
    class_tag: &str,
    type_guid: Option<&str>,
) -> DesignAssemblyOperandPath {
    let path_at = LOCATOR_AT + 190;
    let wrapper_at = path_at + records * PATH_RECORD_LENGTH;
    let record_starts = (0..records).map(|ordinal| path_at + ordinal * PATH_RECORD_LENGTH);
    DesignAssemblyOperandPath::try_new_typed(
        DesignAssemblyOperandPathLink {
            locator_reference_offset: scope.byte_offset()
                + u64::try_from(LOCATOR_MARKER).unwrap()
                + 1,
            locator_record_index: LOCATOR,
            locator_class_tag: "372".to_owned().try_into().unwrap(),
            locator_byte_offset: LOCATOR_AT,
            locator_scope_reference_offset: LOCATOR_AT + 163,
            wrapper_record_index: wrapper,
            wrapper_reference_offset: LOCATOR_AT + 174,
            wrapper_class_tag: "424".to_owned().try_into().unwrap(),
            wrapper_byte_offset: wrapper_at,
            path_reference_offset: wrapper_at + 27,
        },
        LOCATOR + 1,
        class_tag.to_owned().try_into().unwrap(),
        type_guid.map(|guid| guid.to_owned().try_into().unwrap()),
        path_at,
        record_starts
            .clone()
            .map(|start| located("11111111-1111-1111-1111-111111111111", start + 29))
            .collect(),
        record_starts
            .flat_map(|start| {
                [105, 181, 265, 341]
                    .map(|offset| located("22222222-2222-2222-2222-222222222222", start + offset))
            })
            .collect(),
    )
    .unwrap()
}

fn types(path_records: &[u32]) -> HashMap<u64, (&'static str, u32)> {
    let mut types = HashMap::from([
        (
            3,
            (crate::design::decode::scopes::assembly_v3::TYPE_GUID, 3),
        ),
        (u64::from(LOCATOR), (LOCATOR_TYPE_GUID, 3)),
    ]);
    for record in path_records {
        types.insert(u64::from(*record), (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4));
    }
    types
}

#[test]
fn a_registered_assemble_path_has_its_wrapper_after_its_last_path_record() {
    let scope = registered_scope();
    let types = types(&[65, 66]);
    let link = |path: &DesignAssemblyOperandPath, types: &HashMap<u64, (&str, u32)>| {
        valid_assembly_operand_path_link(&scope, path, LOCATOR_MARKER, types)
    };

    assert!(link(&path(&scope, 1, 66), &types));
    assert!(link(&path(&scope, 2, 67), &types));

    for (records, wrapper) in [(2, 66), (1, 67), (2, 68), (1, 68)] {
        assert!(
            !link(&path(&scope, records, wrapper), &types),
            "{records} path records with the wrapper at {wrapper}"
        );
    }

    let two_records = path(&scope, 2, 67);
    let mut continuation_untyped = types.clone();
    continuation_untyped.remove(&66);
    assert!(!link(&two_records, &continuation_untyped));
    for record in [65, 66] {
        let mut wrong_version = types.clone();
        wrong_version.insert(record, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 3));
        assert!(!link(&two_records, &wrong_version), "record {record}");
    }
    let mut first_unregistered = types.clone();
    first_unregistered.remove(&65);
    assert!(link(&path(&scope, 1, 66), &first_unregistered));
}

#[test]
fn an_untyped_path_under_a_registered_assemble_keeps_its_wrapper_after_one_path_record() {
    let scope = registered_scope();
    let types = types(&[65, 66]);
    let link = |path: &DesignAssemblyOperandPath| {
        valid_assembly_operand_path_link(&scope, path, LOCATOR_MARKER, &types)
    };
    let joined = |wrapper| path_of_class(&scope, 2, wrapper, "330", None);
    assert!(link(&joined(66)));
    assert!(!link(&joined(67)));
}

#[test]
fn an_unregistered_assemble_path_keeps_its_wrapper_after_one_path_record() {
    let scope = registered_scope();
    let mut types = types(&[65, 66]);
    types.remove(&3);
    let link = |path: &DesignAssemblyOperandPath| {
        valid_assembly_operand_path_link(&scope, path, LOCATOR_MARKER, &types)
    };
    assert!(link(&path(&scope, 1, 66)));
    assert!(!link(&path(&scope, 2, 67)));
}
