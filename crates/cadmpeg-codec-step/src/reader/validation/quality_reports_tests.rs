// SPDX-License-Identifier: Apache-2.0
//! Boundary tests for AP242 Edition 4 quality-report instance-association
//! controls (`#4956`).

use std::collections::BTreeSet;

use super::quality_reports::{
    audit_missing_presentations, check_target_profile, compare_gap_associations,
    export_quality_report_p21, parse_gap_findings, parse_quality_report_bundle, AssociationOutcome,
    CriterionSummary, FindingProvenance, InstanceReportEntry, LogicalJudgement,
    MissingPresentationFinding, QualityReportBundle, ReportDetailMode, TypedReportValue,
};
use crate::dialect::{Part21Dialect, StepSchema};
use crate::parse::parse_inner;
use crate::test_support::with_service_context;

fn parse_p21(source: &str) -> crate::parse::Exchange {
    let (exchange, _) =
        with_service_context(source.as_bytes(), parse_inner).expect("valid Part 21");
    exchange
}

fn gap_fixture(location_face: u64, include_edge_101: bool) -> String {
    let edge_101 = if include_edge_101 {
        "#101=EDGE_CURVE('e1',$,$,$,.T.);\n"
    } else {
        ""
    };
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('gap control'),'2;1');\n\
         FILE_NAME('gap.stp','2026-01-01T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 7 1 4 }}'));\n\
         ENDSEC;\nDATA;\n\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #10=TRIANGULATED_FACE('F',$,$,$,$,$,$);\n\
         #11=TRIANGULATED_FACE('G',$,$,$,$,$,$);\n\
         {edge_101}#102=EDGE_CURVE('e2',$,$,$,.T.);\n\
         #103=EDGE_CURVE('e3',$,$,$,.T.);\n\
         #104=EDGE_CURVE('e4',$,$,$,.T.);\n\
         #20=GAP_IN_TRIANGULATED_FACE('gap_in_triangulated_face');\n\
         #21=(MEASURE_REPRESENTATION_ITEM('offset radius',LENGTH_MEASURE(0.1),#1) \
         TSDQ_POSITIVE_LENGTH_MEASURE_FOR_GAP_IN_TRIANGULATED_FACE(#20,0.1));\n\
         #30=A3M_DATA_QUALITY_INSPECTION_RESULT('gap result',#20,BOOLEAN_VALUE(.T.),#10);\n\
         #40=TSDQ_LOCATION_OF_EXTREME_VALUE(#30,#{location_face},(#101,#102));\n\
         ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

#[test]
fn gap_criterion_keeps_offset_radius_separate_and_detects_swapped_face_or_deleted_edge() {
    let base = parse_gap_findings(&parse_p21(&gap_fixture(10, true)));
    assert_eq!(base.len(), 1);
    let finding = &base[0];
    assert_eq!(finding.inspected_item, Some(10));
    assert_eq!(finding.judgement, Some(LogicalJudgement::True));
    assert_eq!(finding.judgement.unwrap().token(), ".T.");
    let param = finding
        .test_parameter
        .as_ref()
        .expect("offset radius parameter");
    assert!((param.value - 0.1).abs() < 1e-12);
    assert_eq!(param.unit, "mm");
    assert_eq!(finding.edge_set, BTreeSet::from([101, 102]));
    assert!(finding.extreme_locations[0].is_fully_resolved());

    let same = parse_gap_findings(&parse_p21(&gap_fixture(10, true)));
    assert_eq!(
        compare_gap_associations(finding, &same[0]),
        AssociationOutcome::Matched
    );

    // Swap extreme location from face F (#10) to face G (#11) while keeping summaries unchanged.
    let swapped = parse_gap_findings(&parse_p21(&gap_fixture(11, true)));
    assert_eq!(swapped[0].judgement, finding.judgement);
    assert_eq!(swapped[0].test_parameter, finding.test_parameter);
    assert_eq!(swapped[0].edge_set, finding.edge_set);
    match compare_gap_associations(finding, &swapped[0]) {
        AssociationOutcome::Mismatch { reasons } => {
            assert!(
                reasons.iter().any(|r| r.contains("face association")),
                "{reasons:?}"
            );
        }
        other => panic!("expected Mismatch for swapped face association, got {other:?}"),
    }

    // Delete referenced edge #101: Part 21 recovery omits dangling location #40,
    // leaving the finding with no resolved location and failing comparison.
    let deleted = parse_gap_findings(&parse_p21(&gap_fixture(10, false)));
    assert_eq!(deleted.len(), 1);
    assert!(deleted[0].extreme_locations.is_empty());
    assert!(deleted[0].edge_set.is_empty());
    match compare_gap_associations(finding, &deleted[0]) {
        AssociationOutcome::Mismatch { reasons } => {
            assert!(
                reasons.iter().any(|r| r.contains("edge set"))
                    && reasons.iter().any(|r| r.contains("face association")),
                "{reasons:?}"
            );
        }
        other => panic!("expected Mismatch when dangling location #40 is omitted, got {other:?}"),
    }

    // Replace referenced edge #101 with a non-edge record so #40 survives parsing:
    // the affected location stays unresolved and the full decoder emits a warning.
    let non_edge_fixture = gap_fixture(10, true).replace(
        "#101=EDGE_CURVE('e1',$,$,$,.T.);",
        "#101=APPLICATION_CONTEXT('not an edge');",
    );
    let non_edge = parse_gap_findings(&parse_p21(&non_edge_fixture));
    assert!(!non_edge[0].extreme_locations[0].is_fully_resolved());
    assert_eq!(
        compare_gap_associations(finding, &non_edge[0]),
        AssociationOutcome::UnresolvedReference {
            missing_edges: vec![101],
            locations: vec![40],
        }
    );

    // Full decoder path surfaces unresolved extreme-location edge references as warnings.
    let decoded = crate::test_support::exchange::decode_source(non_edge_fixture);
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == crate::loss::StepLossCode::ValidationItemUnsupported.kind()
                && loss.message.contains("unresolved edge")
                && loss.message.contains("101")
        }),
        "{:?}",
        decoded.report().losses
    );

    // Full decoder path also records the omitted dangling location when #101 is deleted.
    let decoded_deleted = crate::test_support::exchange::decode_source(gap_fixture(10, false));
    assert!(
        decoded_deleted
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("101") || loss.message.contains("40")),
        "{:?}",
        decoded_deleted.report().losses
    );
}

#[test]
fn missing_presentation_audit_preserves_provenance_across_graphic_link_move() {
    let sizes = vec![(1_u64, "size_1".to_owned()), (2_u64, "size_2".to_owned())];
    let supplied = vec![MissingPresentationFinding {
        size_name: "size_2".to_owned(),
        size_id: 2,
        provenance: FindingProvenance::AuthorSupplied {
            revision: "rev-A".to_owned(),
        },
    }];

    // Original state: size_1 illustrated, size_2 unillustrated.
    let original = audit_missing_presentations(&sizes, &BTreeSet::from([1]), &supplied);
    assert_eq!(original.retained_supplied, supplied);
    assert_eq!(original.local_recheck.len(), 1);
    assert_eq!(original.local_recheck[0].size_name, "size_2");
    assert_eq!(
        original.local_recheck[0].provenance,
        FindingProvenance::LocalRecheck
    );
    assert!(original.changed_dependencies.is_empty());

    // Move the single graphic link from size_1 to size_2 without changing counts.
    let moved = audit_missing_presentations(&sizes, &BTreeSet::from([2]), &supplied);
    assert_eq!(moved.retained_supplied, supplied);
    assert_eq!(
        moved.retained_supplied[0].provenance,
        FindingProvenance::AuthorSupplied {
            revision: "rev-A".to_owned()
        }
    );
    assert_eq!(moved.local_recheck.len(), 1);
    assert_eq!(moved.local_recheck[0].size_name, "size_1");
    assert_eq!(
        moved.local_recheck[0].provenance,
        FindingProvenance::LocalRecheck
    );
    assert_eq!(moved.changed_dependencies.len(), 2);
}

#[test]
fn summary_and_detailed_reports_round_trip_with_order_invariance_and_profile_scope() {
    let summary_only = QualityReportBundle {
        detail_mode: ReportDetailMode::SummaryOnly,
        criterion_summaries: vec![CriterionSummary {
            criterion_name: "gap_in_triangulated_face".to_owned(),
            detail_mode: ReportDetailMode::SummaryOnly,
            statistical_values: vec![
                ("count".to_owned(), TypedReportValue::Integer(2)),
                ("passed".to_owned(), TypedReportValue::Boolean(false)),
                (
                    "max_gap".to_owned(),
                    TypedReportValue::Measure {
                        value: 0.25,
                        unit: "mm".to_owned(),
                    },
                ),
            ],
        }],
        instance_entries: Vec::new(),
        gap_findings: Vec::new(),
    };
    assert!(!summary_only.establishes_affected_elements());

    let summary_p21 = export_quality_report_p21(&summary_only);
    let summary_back = parse_quality_report_bundle(&parse_p21(&summary_p21));
    assert!(!summary_back.establishes_affected_elements());
    assert_eq!(summary_back.canonical_key(), summary_only.canonical_key());

    let mut detailed_summaries = summary_only.criterion_summaries.clone();
    detailed_summaries[0].detail_mode = ReportDetailMode::Detailed;
    let detailed = QualityReportBundle {
        detail_mode: ReportDetailMode::Detailed,
        criterion_summaries: detailed_summaries,
        instance_entries: vec![InstanceReportEntry {
            item_name: "face_F".to_owned(),
            ordered_values: vec![
                TypedReportValue::Text("first".to_owned()),
                TypedReportValue::Measure {
                    value: 0.1,
                    unit: "mm".to_owned(),
                },
                TypedReportValue::Measure {
                    value: 0.25,
                    unit: "m".to_owned(),
                },
                TypedReportValue::Integer(7),
            ],
        }],
        gap_findings: Vec::new(),
    };
    assert!(detailed.establishes_affected_elements());

    let detailed_p21 = export_quality_report_p21(&detailed);
    let detailed_back = parse_quality_report_bundle(&parse_p21(&detailed_p21));
    assert!(detailed_back.establishes_affected_elements());
    assert_eq!(detailed_back.canonical_key(), detailed.canonical_key());

    // Reverse DATA section record lines and re-read: canonical key stays identical.
    let (head, rest) = detailed_p21.split_once("DATA;\n").expect("DATA section");
    let (data, tail) = rest.split_once("ENDSEC;\n").expect("ENDSEC");
    let mut records: Vec<&str> = data.lines().collect();
    records.reverse();
    let reordered_p21 = format!("{head}DATA;\n{}\nENDSEC;\n{tail}", records.join("\n"));
    let reordered_back = parse_quality_report_bundle(&parse_p21(&reordered_p21));
    assert_eq!(reordered_back.canonical_key(), detailed.canonical_key());

    // Reordering ordered values inside an instance entry changes the canonical key.
    let mut reordered_values = detailed.clone();
    reordered_values.instance_entries[0]
        .ordered_values
        .swap(1, 2);
    assert_ne!(reordered_values.canonical_key(), detailed.canonical_key());

    // Reordering independent criterion summary stats preserves the canonical key.
    let mut reordered_stats = detailed.clone();
    reordered_stats.criterion_summaries[0]
        .statistical_values
        .reverse();
    assert_eq!(reordered_stats.canonical_key(), detailed.canonical_key());

    // Older target profiles report exact unsupported scope while retaining geometry.
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap214,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        let report = check_target_profile(Part21Dialect::Schema(schema), &detailed);
        assert!(report.geometry_retained);
        assert!(
            report
                .unsupported_scope
                .contains(&"data_quality_inspection_criterion_report")
                && report
                    .unsupported_scope
                    .contains(&"data_quality_inspection_instance_report")
                && report
                    .unsupported_scope
                    .contains(&"a3m_detailed_report_request"),
            "{report:?}"
        );
    }
    let e4_report = check_target_profile(Part21Dialect::Ap242Edition4, &detailed);
    assert!(e4_report.geometry_retained);
    assert!(e4_report.unsupported_scope.is_empty(), "{e4_report:?}");
}
