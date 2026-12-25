// SPDX-License-Identifier: Apache-2.0

use crate::directory::DirectoryEntry;
use crate::test_support::{directory_target, iges_arena};
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;

use super::analyze_trailing_pointer_groups_for_global_table;
use super::entity_primary_end;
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
mod curve_surface_boundaries;
mod curve_surface_segment_boundaries;
mod envelope_boundaries;
mod envelope_counted_entity_boundaries;
mod implementor_defined;
mod lexical;
mod macros;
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

/// What identifies a failing boundary case: the directory entry, the generic
/// candidate count and the tokens.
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

/// Analyzes `record` under the 5.x entity table, where the candidate count and
/// the valid candidate count must both be `count`.
#[track_caller]
fn analyzed_boundaries(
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
    assert_candidate_counts(&analysis, record, directory, primary_end, count);
    analysis
}

/// Asserts that `analysis` of `record`, whose primary fields end at
/// `primary_end`, has `count` candidates and that all of them are valid.
#[track_caller]
fn assert_candidate_counts(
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
        boundary_case(record, directory)
    );
    assert_eq!(
        analysis.valid_candidate_count(),
        count,
        "{}",
        boundary_case(record, directory)
    );
}

/// Asserts that `record` has no trailing pointer group boundary.
#[track_caller]
fn assert_no_groups(record: &ParameterRecord, directory: &BTreeMap<u32, &DirectoryEntry>) {
    let analysis = analyzed_boundaries(record, directory, 0);
    assert!(
        analysis.groups().is_none(),
        "{}",
        boundary_case(record, directory)
    );
}

/// Asserts that `record` has one boundary, which is valid and at `token_start`,
/// with the pointers that the two groups resolve to.
#[track_caller]
fn assert_sole_groups(
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
    associations: &[u32],
    properties: &[u32],
) -> TrailingPointerGroups {
    let Some(groups) = analyzed_boundaries(record, directory, 1).groups() else {
        panic!("no groups: {}", boundary_case(record, directory));
    };
    assert_eq!(
        groups.token_start,
        token_start,
        "{}",
        boundary_case(record, directory)
    );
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

/// The `association_links` of the native entity `id`.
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

/// Whether the decode reported an ambiguous parameter boundary.
fn reports_ambiguous_boundary(result: &cadmpeg_ir::codec::DecodeResult) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::IgesLossCode::ParameterBoundaryAmbiguous.kind())
}

/// Asserts that the decode reported no ambiguous parameter boundary and that the
/// one association link of the native entity `id` is `association`.
#[track_caller]
fn assert_unambiguous_association(
    result: &cadmpeg_ir::codec::DecodeResult,
    id: &str,
    association: &str,
) {
    assert!(!reports_ambiguous_boundary(result));
    assert_eq!(
        association_links(result, id),
        cadmpeg_core::json!([association]),
        "{id}"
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

/// The directory that the parameter analysis reads: each entry under its sequence.
fn by_sequence<'a>(
    entries: impl IntoIterator<Item = &'a DirectoryEntry>,
) -> BTreeMap<u32, &'a DirectoryEntry> {
    entries
        .into_iter()
        .map(|entry| (entry.sequence, entry))
        .collect()
}
