// SPDX-License-Identifier: Apache-2.0

use crate::directory::DirectoryEntry;
use crate::test_support::{directory_target, iges_arena};
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;

use super::analyze_trailing_pointer_groups_for_global_table;
use super::entity_primary_end;
use super::groups_for_candidate;
use super::structural_pointer_group_candidates;
use super::ParameterRecord;
use super::Token;
use super::TokenValue;
use super::TrailingPointerAnalysis;
use super::TrailingPointerGroups;
use crate::card::scan;
use crate::card::Section;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

mod advanced_entity_boundaries;
mod advanced_geometry_boundaries;
mod curve_surface_boundaries;
mod curve_surface_segment_boundaries;
mod drawing_associativity;
mod entity_table_boundaries;
mod entity_table_forms;
mod envelope_boundaries;
mod envelope_counted_entity_boundaries;
mod envelope_fixed_field_boundaries;
mod fixed_entity_boundaries;
mod fixed_entity_boundaries_surfaces;
mod later_drawing_boundaries;
mod later_entity_boundaries;
mod legacy_entities;
mod legacy_type402;
mod lexical;
mod macros;
mod presentation_forms;
mod solid_entity_boundaries;
mod type_fem;

#[test]
fn parameter_integer_number_refuses_inexact_f64() {
    let record = integer_parameter_record(1, &[(1_i64 << 53) + 1]);
    assert_eq!(record.number(0), None);
    assert_eq!(record.number_or(0, 0.0), None);
}

fn parameter_owner(field: [u8; 8]) -> Option<u32> {
    let mut bytes = owned_test_file(&[OwnedTestEntity::new(
        116,
        0,
        "POINT",
        "00010000",
        "116,1,2,3,0;",
    )]);
    let marker = bytes
        .windows(8)
        .position(|window| window == b"P      1")
        .expect("Parameter Data card");
    let card_start = marker - 72;
    bytes[card_start + 64..card_start + 72].copy_from_slice(&field);
    let scan = scan(&bytes).unwrap();
    let line = scan
        .section(Section::Parameter)
        .map(|(_, line)| line)
        .next()
        .expect("Parameter Data line");
    super::back_pointer(line)
}

impl From<i64> for TokenValue {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<f64> for TokenValue {
    fn from(value: f64) -> Self {
        Self::real(value)
    }
}

#[test]
fn finite_real_token_keeps_native_json_shape() {
    assert_eq!(
        json::to_string(&TokenValue::real(1.5)).expect("token JSON"),
        r#"{"kind":"real","value":1.5}"#
    );
}

#[test]
fn parameter_owner_field_uses_blank_column_65_and_right_aligned_seven_digits() {
    for (field, expected) in [
        (*b"       1", Some(1)),
        (*b" 0000001", Some(1)),
        (*b" 9999999", Some(9_999_999)),
        (*b"1       ", None),
        (*b" 123456 ", None),
        (*b"        ", None),
        (*b" 0000000", None),
        (*b"  123456", Some(123_456)),
    ] {
        assert_eq!(parameter_owner(field), expected, "{field:?}");
    }
}

pub(super) fn integer_parameter_record(sequence: u32, values: &[i64]) -> ParameterRecord {
    ParameterRecord {
        directory_sequence: sequence,
        line_range: 1..2,
        bytes: Vec::new(),
        tokens: values
            .iter()
            .copied()
            .map(|value| Token {
                value: TokenValue::Integer(value),
                span: 0..0,
            })
            .collect(),
        parameter_end: values.len(),
        comment: Vec::new(),
    }
}

#[test]
fn counted_list_with_start_past_end_has_no_items() {
    let record = integer_parameter_record(1, &[0]);
    assert_eq!(record.count_with_stride_at(0, 2, 1, 1), None);
}

#[test]
fn default_tail_with_start_past_end_has_no_items() {
    let record = integer_parameter_record(1, &[0]);
    assert_eq!(record.items_before_default_tail_at(2, 1, 1), None);
}

fn token_parameter_record(sequence: u32, values: Vec<TokenValue>) -> ParameterRecord {
    let parameter_end = values.len();
    ParameterRecord {
        directory_sequence: sequence,
        line_range: 1..2,
        bytes: Vec::new(),
        tokens: values
            .into_iter()
            .map(|value| Token { value, span: 0..0 })
            .collect(),
        parameter_end,
        comment: Vec::new(),
    }
}

/// Parses a comma-separated parameter token list: empty slot between commas -> `Omitted`,
/// `'...'` -> `String` (strings may not contain `,` or `'`), `i64::MAX` -> `Integer(i64::MAX)`,
/// `FRAC_PI_2` -> `real(FRAC_PI_2)`, decimal -> `real`, otherwise -> `Integer`.
/// Panics on an empty string, a leading or trailing comma, or an unbalanced quote.
pub(super) fn parse_tokens(spec: &str) -> Vec<TokenValue> {
    let trimmed = spec.trim();
    assert!(!trimmed.is_empty(), "empty token fixture");
    assert!(
        !trimmed.starts_with(',') && !trimmed.ends_with(','),
        "leading or trailing comma in token fixture: {spec:?}"
    );
    trimmed
        .split(',')
        .map(|raw| {
            let item = raw.trim();
            if item.is_empty() {
                TokenValue::Omitted
            } else if item.starts_with('\'') || item.ends_with('\'') {
                let text = item
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
                    .unwrap_or_else(|| panic!("unbalanced quote in token fixture: {item:?}"));
                assert!(
                    !text.contains('\''),
                    "unbalanced quote in token fixture: {item:?}"
                );
                TokenValue::String(text.as_bytes().to_vec().into())
            } else if item == "i64::MAX" {
                TokenValue::Integer(i64::MAX)
            } else if item == "FRAC_PI_2" {
                TokenValue::real(std::f64::consts::FRAC_PI_2)
            } else if item.contains('.') {
                TokenValue::real(item.parse::<f64>().expect("real token fixture"))
            } else {
                TokenValue::Integer(item.parse::<i64>().expect("integer token fixture"))
            }
        })
        .collect()
}

#[test]
fn parse_tokens_rejects_empty_trailing_comma_and_unbalanced_quotes() {
    for bad in [
        "",
        "   ",
        "1, 2,",
        ",1, 2",
        "'unclosed",
        "unopened'",
        "'a'b'",
    ] {
        assert!(
            std::panic::catch_unwind(|| parse_tokens(bad)).is_err(),
            "expected panic for {bad:?}"
        );
    }
}

pub(super) fn parsed_record(sequence: u32, spec: &str) -> ParameterRecord {
    token_parameter_record(sequence, parse_tokens(spec))
}

pub(super) fn dir_entries(specs: &[(u32, i64, i64)]) -> Vec<DirectoryEntry> {
    specs
        .iter()
        .map(|&(sequence, entity_type, form)| {
            directory_target_with_form(sequence, entity_type, form)
        })
        .collect()
}

/// Case-tagged wrapper over [`assert_sole_boundary`] for table-driven boundary tests.
#[track_caller]
pub(super) fn assert_case_sole_boundary(
    case: &str,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
) -> TrailingPointerGroups {
    assert_sole_boundary_for(Some(case), record, directory, token_start)
}

/// Case-tagged wrapper over [`assert_sole_groups`] for table-driven boundary tests.
#[track_caller]
pub(super) fn assert_case_sole_groups(
    case: &str,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
    associations: &[u32],
    properties: &[u32],
) {
    let groups = assert_case_sole_boundary(case, record, directory, token_start);
    assert_eq!(
        groups.associations().copied().collect::<Vec<_>>(),
        associations,
        "{case}: {}",
        boundary_case(record, directory)
    );
    assert_eq!(
        groups.properties().copied().collect::<Vec<_>>(),
        properties,
        "{case}: {}",
        boundary_case(record, directory)
    );
}

/// Case-tagged wrapper over [`assert_no_groups`] for table-driven boundary tests.
#[track_caller]
pub(super) fn assert_case_no_groups(
    case: &str,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
) {
    let analysis = analyzed_boundaries_for(Some(case), record, directory, 0);
    assert!(
        analysis.groups().is_none(),
        "{case}: {}",
        boundary_case(record, directory)
    );
}

/// Case-tagged wrapper over [`assert_case_sole_boundary`] and [`assert_case_no_groups`]
/// for string-encoded wrong-field and truncated records.
#[track_caller]
pub(super) fn assert_case_wrong_and_truncated(
    case: &str,
    sequence: u32,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
    wrong_records: &[&str],
    truncated_records: &[&str],
) {
    for &spec in wrong_records {
        assert_case_sole_boundary(case, &parsed_record(sequence, spec), directory, token_start);
    }
    for &spec in truncated_records {
        assert_case_no_groups(case, &parsed_record(sequence, spec), directory);
    }
}

fn boundary_case(record: &ParameterRecord, directory: &BTreeMap<u32, &DirectoryEntry>) -> String {
    let entry = directory.get(&record.directory_sequence);
    format!(
        "type and form {:?}, {} generic candidates, tokens {:?}",
        entry.map(|entry| (entry.entity_type, entry.form)),
        structural_pointer_group_candidates(record).len(),
        record
            .tokens
            .iter()
            .map(|token| &token.value)
            .collect::<Vec<_>>()
    )
}

fn boundary_case_for(
    case: Option<&str>,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
) -> String {
    match case {
        Some(case) => format!("{case}: {}", boundary_case(record, directory)),
        None => boundary_case(record, directory),
    }
}

#[track_caller]
fn analyzed_boundaries(
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    count: usize,
) -> TrailingPointerAnalysis {
    analyzed_boundaries_for(None, record, directory, count)
}

#[track_caller]
fn analyzed_boundaries_for(
    case: Option<&str>,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    count: usize,
) -> TrailingPointerAnalysis {
    let analysis = analyze_trailing_pointer_groups_for_global_table(
        record,
        directory,
        crate::global::GlobalTable::V5Later,
    );
    let primary_end = entity_primary_end(record, directory);
    assert_candidate_counts_for(case, &analysis, record, directory, primary_end, count);
    analysis
}

#[track_caller]
fn assert_candidate_counts(
    analysis: &TrailingPointerAnalysis,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    primary_end: Option<usize>,
    count: usize,
) {
    assert_candidate_counts_for(None, analysis, record, directory, primary_end, count);
}

#[track_caller]
fn assert_candidate_counts_for(
    case: Option<&str>,
    analysis: &TrailingPointerAnalysis,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    primary_end: Option<usize>,
    count: usize,
) {
    assert_eq!(
        analysis.candidate_count(record, primary_end),
        count,
        "{}",
        boundary_case_for(case, record, directory)
    );
    assert_eq!(
        analysis.valid_candidate_count(),
        count,
        "{}",
        boundary_case_for(case, record, directory)
    );
}

#[track_caller]
fn assert_no_groups(record: &ParameterRecord, directory: &BTreeMap<u32, &DirectoryEntry>) {
    let analysis = analyzed_boundaries(record, directory, 0);
    assert!(
        analysis.groups().is_none(),
        "{}",
        boundary_case(record, directory)
    );
}

#[track_caller]
fn assert_sole_boundary_for(
    case: Option<&str>,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
) -> TrailingPointerGroups {
    let Some(groups) = analyzed_boundaries_for(case, record, directory, 1).groups() else {
        panic!("no groups: {}", boundary_case_for(case, record, directory));
    };
    assert_eq!(
        groups.token_start,
        token_start,
        "{}",
        boundary_case_for(case, record, directory)
    );
    groups
}

#[track_caller]
fn assert_sole_boundary(
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
) -> TrailingPointerGroups {
    assert_sole_boundary_for(None, record, directory, token_start)
}

#[track_caller]
fn assert_sole_groups(
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
    associations: &[u32],
    properties: &[u32],
) -> TrailingPointerGroups {
    let groups = assert_sole_boundary(record, directory, token_start);
    assert_eq!(
        groups.associations().copied().collect::<Vec<_>>(),
        associations,
        "{}",
        boundary_case(record, directory)
    );
    assert_eq!(
        groups.properties().copied().collect::<Vec<_>>(),
        properties,
        "{}",
        boundary_case(record, directory)
    );
    groups
}

#[track_caller]
fn association_links(result: &cadmpeg_ir::codec::DecodeResult, id: &str) -> serde_json::Value {
    iges_arena(result, "entities")
        .iter()
        .find(|record| record.id() == id)
        .unwrap()
        .fields()
        .unwrap()["association_links"]
        .clone()
}

fn reports_ambiguous_boundary(result: &cadmpeg_ir::codec::DecodeResult) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::IgesLossCode::ParameterBoundaryAmbiguous.kind())
}

#[track_caller]
fn assert_unambiguous_association(
    case: &str,
    result: &cadmpeg_ir::codec::DecodeResult,
    id: &str,
    association: &str,
) {
    assert!(!reports_ambiguous_boundary(result), "{case}: {id}");
    assert_eq!(
        association_links(result, id),
        cadmpeg_core::json!([association]),
        "{case}: {id}"
    );
}

pub(super) fn directory_target_with_form(
    sequence: u32,
    entity_type: i64,
    form: i64,
) -> DirectoryEntry {
    DirectoryEntry {
        form,
        ..directory_target(sequence, entity_type)
    }
}

fn by_sequence<'a>(
    entries: impl IntoIterator<Item = &'a DirectoryEntry>,
) -> BTreeMap<u32, &'a DirectoryEntry> {
    entries
        .into_iter()
        .map(|entry| (entry.sequence, entry))
        .collect()
}

fn property_table_entries(form: i64) -> [DirectoryEntry; 2] {
    [
        directory_target_with_form(1, 406, form),
        directory_target(3, 212),
    ]
}

fn boundary_entries(
    association: u32,
    property: u32,
    source: DirectoryEntry,
) -> [DirectoryEntry; 3] {
    [
        directory_target(association, 212),
        directory_target(property, 406),
        source,
    ]
}

fn generic_starts(record: &ParameterRecord) -> Vec<usize> {
    structural_pointer_group_candidates(record)
        .into_iter()
        .map(|candidate| candidate.token_start)
        .collect()
}

fn valid_generic_starts(
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
) -> Vec<usize> {
    structural_pointer_group_candidates(record)
        .into_iter()
        .filter(|candidate| {
            groups_for_candidate(record, directory, *candidate)
                .expect("generic candidate groups")
                .fully_valid()
                .is_some()
        })
        .map(|candidate| candidate.token_start)
        .collect()
}

#[test]
fn parameter_summary_counts_an_empty_record_set() {
    assert_eq!(
        super::summary_notes(&[]),
        [
            "parameter_records=0",
            "parameter_tokens=0",
            "external_references=0"
        ]
    );
}
