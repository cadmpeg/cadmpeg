// SPDX-License-Identifier: Apache-2.0
//! Conformance suite for the offline AP242 edition-aware Part 21 relationship
//! and population validator (`#5800`).
//!
//! All negative fixtures live strictly inside this self-contained unit test
//! module, completely separate from valid decode/encode fixtures under
//! `corpus/` and `tests/golden/`.

use cadmpeg_ir::examples::unit_cube;

use crate::test_support::exchange::written_step;
use crate::StepSchema;

use super::ap242_rules::{
    catalog_info_for, validate_part21_bytes, Ap242Edition, GeometricLinkCell,
    GeometricLinkClassification, RuleOutcome, TraversalBudget, ValidationRequest, EQUIVALENCE_NOTE,
    RULE_CATALOG, VALIDATOR_NAME,
};

fn p21_doc(edition: Ap242Edition, data_lines: &str) -> String {
    format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('AP242 validator conformance'),'2;1');\n\
         FILE_NAME('conformance','2026-12-28T00:00:00',('cadmpeg'),('cadmpeg'),'','','');\n\
         FILE_SCHEMA(('{}'));\n\
         ENDSEC;\n\
         DATA;\n\
         {data_lines}\n\
         ENDSEC;\n\
         END-ISO-10303-21;\n",
        edition.file_schema_identifier()
    )
}

fn run_validate(
    source: &str,
    edition: Ap242Edition,
    requested: Option<&str>,
) -> super::ap242_rules::ValidationReport {
    let request = ValidationRequest::new(format!("test-{}", edition.label()), requested);
    validate_part21_bytes(source.as_bytes(), &request)
}

fn rule_key(edition: Ap242Edition, rule: &str) -> String {
    format!("{}::{rule}", edition.label())
}

#[test]
fn catalog_tracks_global_rule_counts_and_pending_e4_writer() {
    assert_eq!(Ap242Edition::E1.global_rule_count(), 57);
    assert_eq!(Ap242Edition::E2.global_rule_count(), 55);
    assert_eq!(Ap242Edition::E3.global_rule_count(), 56);
    assert_eq!(Ap242Edition::E4.global_rule_count(), 58);

    for edition in Ap242Edition::ALL {
        let info = catalog_info_for(edition);
        assert_eq!(info.edition, edition);
        assert_eq!(info.global_rule_count, edition.global_rule_count());
        assert_eq!(Ap242Edition::from_oid(&edition.oid_arcs()), Some(edition));
        assert!(info.local_constraints_tracked > 0);
        assert!(info.global_rules_tracked > 0);
        assert!(info.dependency_edges_tracked > 0);
        assert_eq!(info.equivalence_note, EQUIVALENCE_NOTE);
    }

    assert!(Ap242Edition::E1.writer_supported());
    assert!(Ap242Edition::E2.writer_supported());
    assert!(Ap242Edition::E3.writer_supported());
    assert!(!Ap242Edition::E4.writer_supported());
    assert!(Ap242Edition::E4.writer_status_note().contains("4954"));
    assert!(RULE_CATALOG
        .iter()
        .any(|rule| rule.id == "e4_non_uniform_zone_definition_form"
            && rule.editions == [Ap242Edition::E4]));
}

#[test]
fn edition_selection_uses_declared_file_schema_only_and_records_provenance() {
    let editionless = "\
ISO-10303-21;\n\
HEADER;\n\
FILE_DESCRIPTION(('no oid'),'2;1');\n\
FILE_NAME('no-oid','2026-12-28T00:00:00',('cadmpeg'),('cadmpeg'),'','','');\n\
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\n\
ENDSEC;\n\
DATA;\n\
ENDSEC;\n\
END-ISO-10303-21;\n";
    let request = ValidationRequest::new("inline", Some("step:ap242-e3"));
    let report = validate_part21_bytes(editionless.as_bytes(), &request);
    assert_eq!(report.selected_edition, None);
    assert_eq!(report.validator, VALIDATOR_NAME);
    assert_eq!(report.requested_target.as_deref(), Some("step:ap242-e3"));
    assert_eq!(
        report.declared_target.as_deref(),
        Some("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF")
    );
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].result, RuleOutcome::Unsupported);

    let e2_doc = p21_doc(Ap242Edition::E2, "");
    let e2_report = run_validate(&e2_doc, Ap242Edition::E2, Some("step:ap242-e3"));
    assert_eq!(e2_report.selected_edition, Some(Ap242Edition::E2));
    assert_eq!(
        e2_report.schema_revision,
        Ap242Edition::E2.schema_revision()
    );
    for finding in &e2_report.findings {
        assert_eq!(finding.source, "test-AP242-E2");
        assert_eq!(finding.requested_target.as_deref(), Some("step:ap242-e3"));
        assert!(finding.declared_target.is_some());
        assert_eq!(finding.validator, VALIDATOR_NAME);
        assert_eq!(finding.schema_revision, Ap242Edition::E2.schema_revision());
        assert!(!finding.applicable_rule.is_empty());
        assert!(!finding.affected_instance_path.is_empty());
    }
}

#[test]
fn writer_emitted_e1_e2_e3_mutate_and_restore_without_source_sidecar() {
    let cube = unit_cube().expect("unit cube");
    let targets = [
        (StepSchema::Ap242Edition1, Ap242Edition::E1),
        (StepSchema::Ap242Edition2, Ap242Edition::E2),
        (StepSchema::Ap242Edition3, Ap242Edition::E3),
    ];

    for (schema, edition) in targets {
        let (emitted, _report) = written_step(&cube, schema);
        let clean = run_validate(&emitted, edition, Some(schema.file_schema()));
        assert_eq!(clean.selected_edition, Some(edition));
        assert!(
            clean.failures().is_empty(),
            "unexpected failures on clean writer output for {}: {:?}",
            edition.label(),
            clean.failures()
        );

        // Mutate the emitted uncertainty record name by duplicating a second
        // entry with the same name directly in the raw Part 21 bytes.
        let uncert_line = emitted
            .lines()
            .find(|line| line.contains("UNCERTAINTY_MEASURE_WITH_UNIT("))
            .expect("writer emits UNCERTAINTY_MEASURE_WITH_UNIT");
        let uncert_id = uncert_line
            .split_once('=')
            .expect("instance assignment")
            .0
            .trim();
        let dup_line = uncert_line
            .replacen(uncert_id, "#99001", 1)
            .replace("0.000001", "0.000002");
        let mutated = emitted
            .replace(
                &format!("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({uncert_id}))"),
                &format!("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({uncert_id},#99001))"),
            )
            .replace(
                "ENDSEC;\nEND-ISO-10303-21;",
                &format!("{dup_line}\nENDSEC;\nEND-ISO-10303-21;"),
            );

        let bad = run_validate(&mutated, edition, Some(schema.file_schema()));
        assert!(
            bad.has_failure(&rule_key(edition, "consistent_uncertainty")),
            "mutation should fail consistent_uncertainty for {}",
            edition.label()
        );

        // Restoring original emitted bytes clears the failure.
        let restored = run_validate(&emitted, edition, Some(schema.file_schema()));
        assert!(!restored.has_failure(&rule_key(edition, "consistent_uncertainty")));
    }
}

#[test]
fn consistent_uncertainty_localizes_duplicate_within_single_context_and_survives_renumbering() {
    let valid = "\
#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.01),#1,'distance','ctx1-a');
#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.02),#1,'angular','ctx1-b');
#4=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#2,#3));
#5=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.05),#1,'distance','ctx2-a');
#6=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.06),#1,'angular','ctx2-b');
#7=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5,#6));";
    let report = run_validate(&p21_doc(Ap242Edition::E3, valid), Ap242Edition::E3, None);
    assert!(!report.has_failure(&rule_key(Ap242Edition::E3, "consistent_uncertainty")));

    // Duplicate name inside context #4 only; context #7 keeps identical names and stays Pass.
    let invalid = valid.replace("'angular','ctx1-b'", "'distance','ctx1-b'");
    let bad = run_validate(&p21_doc(Ap242Edition::E3, &invalid), Ap242Edition::E3, None);
    let fails = bad.failures_for(&rule_key(Ap242Edition::E3, "consistent_uncertainty"));
    assert_eq!(fails.len(), 1);
    assert_eq!(
        fails[0].affected_instance_path,
        "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT#4"
    );

    // Reorder & renumber records: violation must still be localized to the mutated context.
    let reordered = "\
#70=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#50,#60));
#60=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.06),#10,'angular','ctx2-b');
#50=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.05),#10,'distance','ctx2-a');
#40=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#20,#30));
#30=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.02),#10,'distance','ctx1-b');
#20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.01),#10,'distance','ctx1-a');
#10=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));";
    let reordered_report = run_validate(
        &p21_doc(Ap242Edition::E2, reordered),
        Ap242Edition::E2,
        None,
    );
    let reordered_fails =
        reordered_report.failures_for(&rule_key(Ap242Edition::E2, "consistent_uncertainty"));
    assert_eq!(reordered_fails.len(), 1);
    assert_eq!(
        reordered_fails[0].affected_instance_path,
        "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT#40"
    );
}

#[test]
fn unique_gdt_element_id_distinguishes_all_present_all_absent_and_mixed() {
    let base = "\
#99=PRODUCT_DEFINITION('pd','',#98,#97);
#98=PRODUCT_DEFINITION_FORMATION('v','',#96);
#97=PRODUCT_DEFINITION_CONTEXT('part definition',#95,'design');
#96=PRODUCT('P','part','',());
#95=APPLICATION_CONTEXT('mechanical design');
#1=PRODUCT_DEFINITION_SHAPE('','',#99);
#2=SHAPE_ASPECT('a','',#1,.T.);
#3=SHAPE_ASPECT('b','',#1,.T.);";
    let all_absent = run_validate(&p21_doc(Ap242Edition::E3, base), Ap242Edition::E3, None);
    assert!(!all_absent.has_failure(&rule_key(
        Ap242Edition::E3,
        "unique_gdt_element_id_constraint"
    )));
    assert_eq!(
        all_absent.outcomes_for(&rule_key(
            Ap242Edition::E3,
            "unique_gdt_element_id_constraint"
        )),
        vec![RuleOutcome::Pass]
    );

    let all_present = format!(
        "{base}\n#4=APPLIED_IDENTIFICATION_ASSIGNMENT('ID-1',$,(#2));\n#5=APPLIED_IDENTIFICATION_ASSIGNMENT('ID-2',$,(#3));"
    );
    let pass = run_validate(
        &p21_doc(Ap242Edition::E3, &all_present),
        Ap242Edition::E3,
        None,
    );
    assert!(!pass.has_failure(&rule_key(
        Ap242Edition::E3,
        "unique_gdt_element_id_constraint"
    )));

    let mixed = format!("{base}\n#4=APPLIED_IDENTIFICATION_ASSIGNMENT('ID-1',$,(#2));");
    let fail = run_validate(&p21_doc(Ap242Edition::E3, &mixed), Ap242Edition::E3, None);
    let fails = fail.failures_for(&rule_key(
        Ap242Edition::E3,
        "unique_gdt_element_id_constraint",
    ));
    assert_eq!(fails.len(), 1);
    assert!(fails[0].detail.contains("mixed ID assignment"));
}

#[test]
fn geometric_link_matrix_covers_all_16_edition_pairs_and_absent_vs_broken() {
    let plain_edge_doc = p21_doc(Ap242Edition::E1, "#1=EDGE('e');");
    let edge_curve_doc = p21_doc(
        Ap242Edition::E1,
        "#2=VERTEX_POINT('',#5);\n#3=VERTEX_POINT('',#6);\n#4=LINE('',#7,#8);\n#5=CARTESIAN_POINT('',(0.,0.,0.));\n#6=CARTESIAN_POINT('',(1.,0.,0.));\n#7=CARTESIAN_POINT('',(0.,0.,0.));\n#8=VECTOR('',#9,1.);\n#9=DIRECTION('',(1.,0.,0.));\n#1=EDGE_CURVE('ec',#2,#3,#4,.T.);",
    );
    let curve_doc = p21_doc(
        Ap242Edition::E1,
        "#2=CARTESIAN_POINT('',(0.,0.,0.));\n#3=VECTOR('',#4,1.);\n#4=DIRECTION('',(1.,0.,0.));\n#1=LINE('l',#2,#3);",
    );
    let plain_face_doc = p21_doc(Ap242Edition::E1, "#1=FACE('f');");
    let face_surface_doc = p21_doc(
        Ap242Edition::E1,
        "#2=FACE_OUTER_BOUND('',#4,.T.);\n#3=PLANE('',#5);\n#4=EDGE_LOOP('',());\n#5=AXIS2_PLACEMENT_3D('',#6,#7,#8);\n#6=CARTESIAN_POINT('',(0.,0.,0.));\n#7=DIRECTION('',(0.,0.,1.));\n#8=DIRECTION('',(1.,0.,0.));\n#1=FACE_SURFACE('fs',(#2),#3,.T.);",
    );
    let surface_doc = p21_doc(
        Ap242Edition::E1,
        "#2=AXIS2_PLACEMENT_3D('',#3,#4,#5);\n#3=CARTESIAN_POINT('',(0.,0.,0.));\n#4=DIRECTION('',(0.,0.,1.));\n#5=DIRECTION('',(1.,0.,0.));\n#1=PLANE('p',#2);",
    );

    let parse_rec = |src: &str| {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(src.as_bytes(), &arena, &policy)
                .unwrap();
        let (ex, _) = crate::parse::parse(src.as_bytes(), &ctx).unwrap();
        ex.records().get(1).cloned().unwrap()
    };

    let pe = parse_rec(&plain_edge_doc);
    let ec = parse_rec(&edge_curve_doc);
    let cv = parse_rec(&curve_doc);
    let pf = parse_rec(&plain_face_doc);
    let fs = parse_rec(&face_surface_doc);
    let sf = parse_rec(&surface_doc);

    for src in Ap242Edition::ALL {
        for dst in Ap242Edition::ALL {
            let expected_plain = if src.narrower_geometric_link_selects() {
                GeometricLinkClassification::InvalidTargetType
            } else if dst.narrower_geometric_link_selects() {
                GeometricLinkClassification::NarrowerRequiresSubtype
            } else {
                GeometricLinkClassification::Fits
            };
            assert_eq!(
                GeometricLinkCell::classify_topology_link(src, dst, Some(&pe), true).classification,
                expected_plain,
                "plain EDGE ({src:?} -> {dst:?})"
            );
            assert_eq!(
                GeometricLinkCell::classify_topology_link(src, dst, Some(&pf), false)
                    .classification,
                expected_plain,
                "plain FACE ({src:?} -> {dst:?})"
            );
            assert_eq!(
                GeometricLinkCell::classify_topology_link(src, dst, Some(&ec), true).classification,
                GeometricLinkClassification::Fits
            );
            assert_eq!(
                GeometricLinkCell::classify_topology_link(src, dst, Some(&cv), true).classification,
                GeometricLinkClassification::Fits
            );
            assert_eq!(
                GeometricLinkCell::classify_topology_link(src, dst, Some(&fs), false)
                    .classification,
                GeometricLinkClassification::Fits
            );
            assert_eq!(
                GeometricLinkCell::classify_topology_link(src, dst, Some(&sf), false)
                    .classification,
                GeometricLinkClassification::Fits
            );
            assert_eq!(
                GeometricLinkCell::classify_topology_link(src, dst, None, true).classification,
                GeometricLinkClassification::BrokenDanglingReference
            );
        }
    }

    // Absent optional link passes; dangling link fails with distinct integrity finding.
    let links = "\
#1=COORDINATES_LIST('c',2,((0.,0.,0.),(1.,0.,0.)));
#10=TESSELLATED_EDGE('absent',#1,$,(1,2));
#11=TESSELLATED_EDGE('broken',#1,#9999,(1,2));
#12=TESSELLATED_EDGE('plain_target',#1,#20,(1,2));
#20=EDGE('plain');";
    let r_e2 = run_validate(&p21_doc(Ap242Edition::E2, links), Ap242Edition::E2, None);
    assert!(r_e2.has_failure(&rule_key(Ap242Edition::E2, "part21_record_integrity")));
    assert_eq!(
        r_e2.failures_for(&rule_key(
            Ap242Edition::E2,
            "tessellated_geometric_link_select"
        ))
        .len(),
        0
    );
    let r_e3 = run_validate(&p21_doc(Ap242Edition::E3, links), Ap242Edition::E3, None);
    assert!(r_e3.has_failure(&rule_key(Ap242Edition::E3, "part21_record_integrity")));
    assert_eq!(
        r_e3.failures_for(&rule_key(
            Ap242Edition::E3,
            "tessellated_geometric_link_select"
        ))
        .len(),
        1
    );
}

#[test]
fn datum_modifier_shared_measure_wr1_rechecks_both_and_split_branches() {
    let shared_ok = "\
#99=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#1=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(0.25),#99);
#2=DATUM_REFERENCE_MODIFIER_WITH_VALUE(.DISTANCE.,#1);
#3=DATUM_REFERENCE_MODIFIER_WITH_VALUE(.DISTANCE.,#1);
#4=DATUM_REFERENCE_COMPARTMENT(#2,#3);
#5=GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE('t',#4);";
    let ok = run_validate(
        &p21_doc(Ap242Edition::E3, shared_ok),
        Ap242Edition::E3,
        None,
    );
    assert!(!ok.has_failure(&rule_key(
        Ap242Edition::E3,
        "datum_reference_modifier_positive_length_wr1"
    )));

    // Zero fails both modifiers and resolves dependent tolerance #5.
    let zero = shared_ok.replace("0.25", "0.0");
    let zero_rep = run_validate(&p21_doc(Ap242Edition::E3, &zero), Ap242Edition::E3, None);
    let zero_fails = zero_rep.failures_for(&rule_key(
        Ap242Edition::E3,
        "datum_reference_modifier_positive_length_wr1",
    ));
    assert_eq!(zero_fails.len(), 2);
    assert!(zero_fails.iter().all(|f| f.detail.contains("#5")));

    // Negative fails both.
    let neg = shared_ok.replace("0.25", "-0.5");
    let neg_rep = run_validate(&p21_doc(Ap242Edition::E3, &neg), Ap242Edition::E3, None);
    assert_eq!(
        neg_rep
            .failures_for(&rule_key(
                Ap242Edition::E3,
                "datum_reference_modifier_positive_length_wr1"
            ))
            .len(),
        2
    );

    // Split references and restore #2 only; only #3 should fail.
    let split = "\
#99=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#1=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(0.25),#99);
#10=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(0.0),#99);
#2=DATUM_REFERENCE_MODIFIER_WITH_VALUE(.DISTANCE.,#1);
#3=DATUM_REFERENCE_MODIFIER_WITH_VALUE(.DISTANCE.,#10);
#4=DATUM_REFERENCE_COMPARTMENT(#2,#3);
#5=GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE('t',#4);";
    let split_rep = run_validate(&p21_doc(Ap242Edition::E3, split), Ap242Edition::E3, None);
    let split_fails = split_rep.failures_for(&rule_key(
        Ap242Edition::E3,
        "datum_reference_modifier_positive_length_wr1",
    ));
    assert_eq!(split_fails.len(), 1);
    assert!(split_fails[0].affected_instance_path.contains("#3"));
}

#[test]
fn seven_grouped_relationship_checks_detect_each_single_mutation() {
    // 1. ID uniqueness & dated applicability
    let ids_mut = "\
#98=DATE_AND_TIME(#97,#96);
#97=CALENDAR_DATE(2026,12,28);
#96=LOCAL_TIME(0,0,0.,#95);
#95=COORDINATED_UNIVERSAL_TIME_OFFSET(0,0,.EXACT.);
#99=DOCUMENT_TYPE('spec');
#20=PRODUCT_DEFINITION_CONTEXT('part definition',#21,'design');
#21=APPLICATION_CONTEXT('mechanical design');
#1=PRODUCT('P1','part a','',());
#2=PRODUCT('P1','part b','',());
#3=DOCUMENT('D1','doc a','',#99);
#4=DOCUMENT('D1','doc b','',#99);
#5=REQUIREMENT('R1','req a');
#6=REQUIREMENT('R1','req b');
#10=PRODUCT_DEFINITION_FORMATION('V1','',#1);
#11=PRODUCT_DEFINITION_FORMATION('V1','',#1);
#12=PRODUCT_DEFINITION('DEF1','',#10,#20);
#13=PRODUCT_DEFINITION('DEF1','',#10,#20);
#30=CONFIGURATION_EFFECTIVITY('CE1',#12,#98);
#31=(CONFIGURATION_EFFECTIVITY('CE2',#12,#98) DATED_EFFECTIVITY(#98,$));";
    let r1 = run_validate(&p21_doc(Ap242Edition::E3, ids_mut), Ap242Edition::E3, None);
    assert!(r1.has_failure(&rule_key(Ap242Edition::E3, "app_id_uniqueness_product")));
    assert!(r1.has_failure(&rule_key(Ap242Edition::E3, "app_id_uniqueness_document")));
    assert!(r1.has_failure(&rule_key(Ap242Edition::E3, "app_id_uniqueness_requirement")));
    assert!(r1.has_failure(&rule_key(
        Ap242Edition::E3,
        "app_id_uniqueness_version_scoped"
    )));
    assert!(r1.has_failure(&rule_key(Ap242Edition::E3, "app_id_uniqueness_view_scoped")));
    assert_eq!(
        r1.failures_for(&rule_key(
            Ap242Edition::E3,
            "app_effectivity_dated_applicability"
        ))
        .len(),
        1
    );

    // 2. Specialized link preservation (generic object & incompatible substance)
    let spec_mut = "\
#99=DOCUMENT_TYPE('spec');
#1=GENERIC_OBJECT('gen');
#2=PRODUCT('P1','water','',());
#3=DOCUMENT('D1','spec','',#99);
#4=DOCUMENT_PRODUCT_EQUIVALENCE('eq','',#1,#2);
#5=PRODUCT_RELATED_PRODUCT_CATEGORY('substance','sub',(#3));";
    let r2 = run_validate(&p21_doc(Ap242Edition::E3, spec_mut), Ap242Edition::E3, None);
    assert!(r2.has_failure(&rule_key(Ap242Edition::E3, "app_specialized_link_document")));
    assert!(r2.has_failure(&rule_key(Ap242Edition::E3, "app_specialized_link_category")));

    // 3. Rule & software chains
    let chain_mut = "\
#20=APPLICATION_CONTEXT('mechanical design');
#1=GENERIC_OBJECT('not-a-rule-product');
#2=RULE_VERSION('rv','',#1);
#3=RULE_DEFINITION('rd','',#1,#20);
#4=SOFTWARE_VERSION('sv','',#1);
#5=SOFTWARE_DEFINITION('sd','',#1,#20);
#6=PRODUCT_DEFINITION_RELATIONSHIP('rel','associated software','',#3,#1);";
    let r3 = run_validate(
        &p21_doc(Ap242Edition::E3, chain_mut),
        Ap242Edition::E3,
        None,
    );
    assert!(r3.has_failure(&rule_key(Ap242Edition::E3, "app_rule_version_chain")));
    assert!(r3.has_failure(&rule_key(Ap242Edition::E3, "app_rule_definition_chain")));
    assert!(r3.has_failure(&rule_key(Ap242Edition::E3, "app_software_version_chain")));
    assert!(r3.has_failure(&rule_key(Ap242Edition::E3, "app_software_definition_chain")));
    assert!(r3.has_failure(&rule_key(Ap242Edition::E3, "app_rule_software_association")));

    // 4. Lifecycle stage & domain contexts (isolated changes)
    let stage_mut = "\
#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_DEFINITION_CONTEXT('semantic',#1,'design');
#3=PRODUCT_DEFINITION_CONTEXT('presentation',#1,'analysis');";
    let r4s = run_validate(
        &p21_doc(Ap242Edition::E3, stage_mut),
        Ap242Edition::E3,
        None,
    );
    assert!(r4s.has_failure(&rule_key(Ap242Edition::E3, "app_lifecycle_stage_context")));
    assert!(!r4s.has_failure(&rule_key(Ap242Edition::E3, "app_domain_context")));

    let domain_mut = "\
#1=APPLICATION_CONTEXT('mechanical design');
#2=APPLICATION_CONTEXT('electrical design');
#3=PRODUCT_DEFINITION_CONTEXT('semantic',#1,'design');
#4=PRODUCT_DEFINITION_CONTEXT('presentation',#2,'design');";
    let r4d = run_validate(
        &p21_doc(Ap242Edition::E3, domain_mut),
        Ap242Edition::E3,
        None,
    );
    assert!(!r4d.has_failure(&rule_key(Ap242Edition::E3, "app_lifecycle_stage_context")));
    assert!(r4d.has_failure(&rule_key(Ap242Edition::E3, "app_domain_context")));

    // 5. Occurrence orphan, incompatible defining end, incompatible occurrence end
    let occ_mut = "\
#90=PRODUCT_DEFINITION_FORMATION('v','',#92);
#91=PRODUCT_DEFINITION_CONTEXT('part definition',#93,'design');
#92=PRODUCT('P','p','',());
#93=APPLICATION_CONTEXT('mechanical design');
#1=PRODUCT_DEFINITION('d','',#90,#91);
#2=PRODUCT_DEFINITION_OCCURRENCE('occ1');
#3=PRODUCT_DEFINITION_OCCURRENCE('occ2');
#4=GENERIC_OBJECT('bad');
#5=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u1','u','',#1,#2,$);
#6=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u2','u','',#4,#4,$);";
    let r5 = run_validate(&p21_doc(Ap242Edition::E3, occ_mut), Ap242Edition::E3, None);
    assert!(r5.has_failure(&rule_key(Ap242Edition::E3, "app_occurrence_orphan")));
    assert!(r5.has_failure(&rule_key(Ap242Edition::E3, "app_occurrence_defining_end")));
    assert!(r5.has_failure(&rule_key(Ap242Edition::E3, "app_occurrence_occurrence_end")));

    // 6. Unused address, unassigned person, extra entity prefix, and cyclic feature graph
    let graph_mut = "\
#90=PRODUCT_DEFINITION_SHAPE('','',#91);
#91=PRODUCT_DEFINITION('d','',#92,#93);
#92=PRODUCT_DEFINITION_FORMATION('v','',#94);
#93=PRODUCT_DEFINITION_CONTEXT('part definition',#95,'design');
#94=PRODUCT('P','p','',());
#95=APPLICATION_CONTEXT('mechanical design');
#1=ADDRESS('1 Main');
#2=PERSON('p1','Doe','Jane',$,$,$);
#3=ID_ATTRIBUTE('PRE1',#10);
#4=ID_ATTRIBUTE('PRE2',#10);
#10=SHAPE_ASPECT('f1','',#90,.T.);
#11=SHAPE_ASPECT('f2','',#90,.T.);
#12=SHAPE_ASPECT_RELATIONSHIP('e1','',#10,#11);
#13=SHAPE_ASPECT_RELATIONSHIP('e2','',#11,#10);";
    let r6 = run_validate(
        &p21_doc(Ap242Edition::E3, graph_mut),
        Ap242Edition::E3,
        None,
    );
    assert!(r6.has_failure(&rule_key(Ap242Edition::E3, "app_unused_address")));
    assert!(r6.has_failure(&rule_key(Ap242Edition::E3, "app_unassigned_person")));
    assert!(r6.has_failure(&rule_key(Ap242Edition::E3, "app_entity_prefix_uniqueness")));
    assert!(r6.has_failure(&rule_key(Ap242Edition::E3, "app_acyclic_feature_graph")));

    // 7. Styled element appearance & coloured tessellation exception
    let style_mut = "\
#20=CARTESIAN_POINT('p',(0.,0.,0.));
#21=COLOUR_RGB_LIST('c',((1.,0.,0.)));
#1=STYLED_ITEM('no_app',(),#20);
#2=INDEXED_COLOUR_MAP('cmap',#21,(1,2,3));";
    let r7 = run_validate(
        &p21_doc(Ap242Edition::E3, style_mut),
        Ap242Edition::E3,
        None,
    );
    assert!(r7.has_failure(&rule_key(Ap242Edition::E3, "app_styled_element_appearance")));
    assert_eq!(
        r7.outcomes_for(&rule_key(
            Ap242Edition::E3,
            "app_coloured_tessellation_exception"
        )),
        vec![RuleOutcome::Pass]
    );
}

#[test]
fn careful_conditions_and_direct_mim_controls_work_independently() {
    // 1. mandatory_part_occurrence_definition_relationship: EmptyPopulation when absent
    let empty_occ = run_validate(&p21_doc(Ap242Edition::E3, ""), Ap242Edition::E3, None);
    assert_eq!(
        empty_occ.outcomes_for(&rule_key(
            Ap242Edition::E3,
            "mandatory_part_occurrence_definition_relationship"
        )),
        vec![RuleOutcome::EmptyPopulation]
    );

    // 2. total_over_assembly_component_relationship_constraint WR1-WR4
    let wr_mut = "\
#90=PRODUCT_DEFINITION_FORMATION('v','',#92);
#91=PRODUCT_DEFINITION_CONTEXT('part definition',#93,'design');
#92=PRODUCT('P','p','',());
#93=APPLICATION_CONTEXT('mechanical design');
#1=PRODUCT_DEFINITION('p1','',#90,#91);
#2=PRODUCT_DEFINITION('p2','',#90,#91);
#3=NEXT_ASSEMBLY_USAGE_OCCURRENCE('d_bad','d','',#1,#1,$);
#4=NEXT_ASSEMBLY_USAGE_OCCURRENCE('d_ok','d','',#1,#2,$);
#5=SPECIFIED_HIGHER_USAGE_OCCURRENCE('sh','s','',#1,#2,$,#1,#4);
#6=MULTI_LEVEL_REFERENCE_DESIGNATOR('ml','m','',#1,#2,$,());
#7=PROMISSORY_USAGE_OCCURRENCE('pu','p','',#1,#1);";
    let r_wr = run_validate(&p21_doc(Ap242Edition::E3, wr_mut), Ap242Edition::E3, None);
    assert!(r_wr.has_failure(&rule_key(
        Ap242Edition::E3,
        "total_over_assembly_component_relationship_constraint::WR1_upper_usage"
    )));
    assert!(r_wr.has_failure(&rule_key(
        Ap242Edition::E3,
        "total_over_assembly_component_relationship_constraint::WR2_multilevel_designator"
    )));
    assert!(r_wr.has_failure(&rule_key(
        Ap242Edition::E3,
        "total_over_assembly_component_relationship_constraint::WR3_direct_usage"
    )));
    assert!(r_wr.has_failure(&rule_key(
        Ap242Edition::E3,
        "total_over_assembly_component_relationship_constraint::WR4_promissory_usage"
    )));

    // 3. Direct MIM control: known-source property name scope (0, 1, 2 scopes + sibling)
    let scopes = "\
#90=PRODUCT_DEFINITION_SHAPE('','',#91);
#91=PRODUCT_DEFINITION('d','',#92,#93);
#92=PRODUCT_DEFINITION_FORMATION('v','',#94);
#93=PRODUCT_DEFINITION_CONTEXT('part definition',#95,'design');
#94=PRODUCT('P','p','',());
#95=APPLICATION_CONTEXT('mechanical design');
#1=PROPERTY_DEFINITION('mass','m',#90);
#2=PROPERTY_DEFINITION('mass','m',#90);
#3=PROPERTY_DEFINITION('mass','m',#90);
#11=GENERAL_PROPERTY('gp1','mass','');
#12=GENERAL_PROPERTY('gp2','mass','');
#13=GENERAL_PROPERTY('gp3','mass','');
#21=GENERAL_PROPERTY_ASSOCIATION('a1','',#11,#1);
#22=GENERAL_PROPERTY_ASSOCIATION('a2','',#12,#2);
#23=GENERAL_PROPERTY_ASSOCIATION('a3','',#13,#3);
#31=NAME_SCOPE('s1');
#32=NAME_SCOPE('s2');
#41=GENERAL_PROPERTY_RELATIONSHIP('r1','',#11,#31);
#42=GENERAL_PROPERTY_RELATIONSHIP('r2','',#13,#31);
#43=GENERAL_PROPERTY_RELATIONSHIP('r3','',#13,#32);";
    let r_scope = run_validate(&p21_doc(Ap242Edition::E3, scopes), Ap242Edition::E3, None);
    let scope_fails = r_scope.failures_for(&rule_key(
        Ap242Edition::E3,
        "mim_known_source_property_name_scope",
    ));
    assert_eq!(scope_fails.len(), 2); // #2 (0 scopes) and #3 (2 scopes); sibling #1 stays valid.
    assert!(scope_fails
        .iter()
        .any(|f| f.affected_instance_path.contains("#2")));
    assert!(scope_fails
        .iter()
        .any(|f| f.affected_instance_path.contains("#3")));
    assert!(scope_fails
        .iter()
        .all(|f| !f.affected_instance_path.contains("#1/")));

    // 4. Direct MIM control: duplicate language assignment with different item control
    let lang = "\
#1=PRODUCT('P1','part','',());
#2=PRODUCT('P2','other','',());
#3=LANGUAGE('en','English');
#4=ATTRIBUTE_LANGUAGE_ASSIGNMENT('name',#3,(#1));
#5=MULTI_LANGUAGE_ATTRIBUTE_ASSIGNMENT('name',#3,(#1,#2));";
    let r_lang = run_validate(&p21_doc(Ap242Edition::E3, lang), Ap242Edition::E3, None);
    let lang_fails = r_lang.failures_for(&rule_key(
        Ap242Edition::E3,
        "mim_duplicate_language_assignment",
    ));
    assert_eq!(lang_fails.len(), 1);
    assert!(lang_fails[0].affected_instance_path.contains("#1."));

    // 5. Direct MIM control: centre-of-mass representation with second CARTESIAN_POINT
    let com = "\
#90=PRODUCT_DEFINITION_SHAPE('','',#92);
#91=(GEOMETRIC_REPRESENTATION_CONTEXT(3) REPRESENTATION_CONTEXT('c','3D'));
#92=PRODUCT_DEFINITION('d','',#93,#94);
#93=PRODUCT_DEFINITION_FORMATION('v','',#95);
#94=PRODUCT_DEFINITION_CONTEXT('part definition',#96,'design');
#95=PRODUCT('P','p','',());
#96=APPLICATION_CONTEXT('mechanical design');
#1=PROPERTY_DEFINITION('centre of mass','centre point',#90);
#2=CARTESIAN_POINT('cp1',(1.,2.,3.));
#3=CARTESIAN_POINT('cp2',(4.,5.,6.));
#4=REPRESENTATION('com',(#2,#3),#91);
#5=PROPERTY_DEFINITION_REPRESENTATION(#1,#4);";
    let r_com = run_validate(&p21_doc(Ap242Edition::E3, com), Ap242Edition::E3, None);
    assert_eq!(
        r_com
            .failures_for(&rule_key(
                Ap242Edition::E3,
                "mim_centre_of_mass_representation"
            ))
            .len(),
        1
    );
}

#[test]
fn e4_non_uniform_zone_definition_check_and_bounded_cycle_handling() {
    let e4_ok = "\
#90=PRODUCT_DEFINITION_SHAPE('','',#91);
#91=PRODUCT_DEFINITION('d','',#92,#93);
#92=PRODUCT_DEFINITION_FORMATION('v','',#94);
#93=PRODUCT_DEFINITION_CONTEXT('part definition',#95,'design');
#94=PRODUCT('P','p','',());
#95=APPLICATION_CONTEXT('mechanical design');
#1=TOLERANCE_ZONE_FORM('non_uniform');
#2=TOLERANCE_ZONE('z','',#90,$,#1);
#3=NON_UNIFORM_ZONE_DEFINITION(#2,());";
    let r_e4_ok = run_validate(&p21_doc(Ap242Edition::E4, e4_ok), Ap242Edition::E4, None);
    assert_eq!(r_e4_ok.selected_edition, Some(Ap242Edition::E4));
    assert!(!r_e4_ok.has_failure(&rule_key(
        Ap242Edition::E4,
        "e4_non_uniform_zone_definition_form"
    )));

    let e4_bad = e4_ok.replace("non_uniform", "cylindrical");
    let r_e4_bad = run_validate(&p21_doc(Ap242Edition::E4, &e4_bad), Ap242Edition::E4, None);
    assert!(r_e4_bad.has_failure(&rule_key(
        Ap242Edition::E4,
        "e4_non_uniform_zone_definition_form"
    )));

    // On E3 this check is explicitly Unsupported (not silently passed).
    let r_e3 = run_validate(&p21_doc(Ap242Edition::E3, e4_ok), Ap242Edition::E3, None);
    assert_eq!(
        r_e3.outcomes_for(&rule_key(
            Ap242Edition::E3,
            "e4_non_uniform_zone_definition_form"
        )),
        vec![RuleOutcome::Unsupported]
    );

    // Tight traversal budget safely reports Unevaluated instead of overflowing.
    let mut request = ValidationRequest::new("tiny-budget", None);
    request.budget = TraversalBudget {
        max_depth: 1,
        max_visits: 1,
    };
    let chain = p21_doc(
        Ap242Edition::E3,
        "#90=PRODUCT_DEFINITION_SHAPE('','',#91);\n\
#91=PRODUCT_DEFINITION('d','',#92,#93);\n\
#92=PRODUCT_DEFINITION_FORMATION('v','',#94);\n\
#93=PRODUCT_DEFINITION_CONTEXT('part definition',#95,'design');\n\
#94=PRODUCT('P','p','',());\n\
#95=APPLICATION_CONTEXT('mechanical design');\n\
#10=SHAPE_ASPECT('a','',#90,.T.);\n\
#11=SHAPE_ASPECT('b','',#90,.T.);\n\
#12=SHAPE_ASPECT('c','',#90,.T.);\n\
#13=SHAPE_ASPECT('d','',#90,.T.);\n\
#1=SHAPE_ASPECT_RELATIONSHIP('a','',#10,#11);\n\
#2=SHAPE_ASPECT_RELATIONSHIP('b','',#11,#12);\n\
#3=SHAPE_ASPECT_RELATIONSHIP('c','',#12,#13);",
    );
    let r_budget = validate_part21_bytes(chain.as_bytes(), &request);
    assert_eq!(
        r_budget.outcomes_for(&rule_key(Ap242Edition::E3, "app_acyclic_feature_graph")),
        vec![RuleOutcome::Unevaluated]
    );
}

#[test]
fn existing_valid_fixtures_do_not_suffer_blanket_rejections() {
    let e3_solid = include_str!("../../../tests/fixtures/ap242_e3_solid.p21");
    let r_solid = run_validate(e3_solid, Ap242Edition::E3, None);
    assert_eq!(r_solid.selected_edition, Some(Ap242Edition::E3));
    assert!(
        r_solid.failures().is_empty(),
        "unexpected failure on valid AP242 E3 solid fixture: {:?}",
        r_solid.failures()
    );

    // Verify nominal_3d_model_shape_constraint::WR2 passes on ADVANCED_BREP_SHAPE_REPRESENTATION.
    assert!(r_solid
        .outcomes_for(&rule_key(
            Ap242Edition::E3,
            "nominal_3d_model_shape_constraint::WR2"
        ))
        .contains(&RuleOutcome::Pass));

    // Valid assembly fixture with explicit E3 OID must not suffer blanket rejections.
    let assembly_e3 = include_str!("../../../tests/fixtures/ap242_assembly.p21").replace(
        "FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));",
        &format!(
            "FILE_SCHEMA(('{}'));",
            Ap242Edition::E3.file_schema_identifier()
        ),
    );
    let r_asm = run_validate(&assembly_e3, Ap242Edition::E3, None);
    assert_eq!(r_asm.selected_edition, Some(Ap242Edition::E3));
    assert!(
        r_asm.failures().is_empty(),
        "unexpected failure on valid AP242 assembly fixture: {:?}",
        r_asm.failures()
    );
    assert!(r_asm
        .outcomes_for(&rule_key(
            Ap242Edition::E3,
            "nominal_3d_model_shape_constraint::WR2"
        ))
        .contains(&RuleOutcome::Unevaluated));
}
