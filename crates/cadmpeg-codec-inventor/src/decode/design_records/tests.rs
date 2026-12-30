// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_core::CodecError;

use super::inventory;
use crate::assembly::AssemblyDesignRecords;
use crate::design::{ratio_parameter_records, scope, DesignInventory, EXPRESSION_REFERENCE_TYPE};
use crate::rse::SegmentKind;
use crate::test_support::test_fixtures::assert_issue_refused_before_push;
use crate::test_support::test_fixtures::with_first_record;
use crate::test_support::test_fixtures::{primary_envelope_fixture_with, EnvelopeDeclarations};

fn inventory_with_record(
    type_id: [u8; 16],
    payload: &[u8],
    policy: DecodePolicy,
) -> Result<(DesignInventory, AssemblyDesignRecords), CodecError> {
    inventory_with_record_in_segment(
        SegmentKind::PmDc,
        type_id,
        payload,
        policy,
        EnvelopeDeclarations::default(),
    )
}

fn inventory_with_record_in_segment(
    kind: SegmentKind,
    type_id: [u8; 16],
    payload: &[u8],
    policy: DecodePolicy,
    declarations: EnvelopeDeclarations,
) -> Result<(DesignInventory, AssemblyDesignRecords), CodecError> {
    with_first_record(
        &primary_envelope_fixture_with(declarations),
        type_id,
        payload,
        policy,
        |segment| segment.kind = kind,
        inventory,
    )
}

#[test]
fn amdc_segment_reads_its_table_nodes_and_no_model_root() {
    let records = ratio_parameter_records();
    let table = &records[5];
    assert_eq!(table.0, scope::PARAMETER_TABLE_TYPE);
    let root = &records[4];
    assert_eq!(root.0, scope::MODEL_ROOT_TYPE);
    let (amdc, amdc_assembly) = inventory_with_record_in_segment(
        SegmentKind::AmDc,
        table.0,
        &table.1,
        DecodePolicy::service(),
        EnvelopeDeclarations::default(),
    )
    .expect("assembly segment reads its table node");
    assert_eq!(amdc_assembly.tables.len(), 1);
    assert!(amdc.parameter_tables.is_empty());
    assert!(amdc.model_roots.is_empty());
    assert!(amdc.issues.is_empty());
    let (amdc, amdc_assembly) = inventory_with_record_in_segment(
        SegmentKind::AmDc,
        root.0,
        &root.1,
        DecodePolicy::service(),
        EnvelopeDeclarations::default(),
    )
    .expect("assembly segment skips the model-root record");
    assert!(amdc_assembly.tables.is_empty());
    assert!(amdc_assembly.roots.is_empty());
    assert!(amdc.parameter_tables.is_empty());
    assert!(amdc.model_roots.is_empty());
    assert!(amdc.issues.is_empty());
    let (pmdc, pmdc_assembly) = inventory_with_record_in_segment(
        SegmentKind::PmDc,
        table.0,
        &table.1,
        DecodePolicy::service(),
        EnvelopeDeclarations::default(),
    )
    .expect("part segment reads the record");
    assert!(!pmdc.parameter_tables.is_empty());
    assert!(pmdc_assembly.tables.is_empty());
    assert!(pmdc.issues.is_empty());
}

#[test]
fn pmdc_design_issue_refuses_entity_limit_before_push() {
    assert_issue_refused_before_push("admit Inventor PmDc design issue", |policy| {
        inventory_with_record(EXPRESSION_REFERENCE_TYPE, &[], policy)
            .map(|(found, _)| found.issues.len())
    });
}
