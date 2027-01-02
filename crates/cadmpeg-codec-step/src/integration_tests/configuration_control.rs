// SPDX-License-Identifier: Apache-2.0
//! Integration tests for AP242 configuration control, revisions,
//! serial-number effectivity, access scope, delivery integrity, interface
//! connector versions, person qualifications, approval scopes, and risk
//! consequences (`#5567`).

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossKind;

use crate::configuration_control::{
    canonicalize_record, derive_risk_disposition, drop_risk_owner, edit_occurrence_transform,
    exchange_qualification_links, redirect_interface_endpoint, remove_person,
    resolve_configuration_for_serial, sha256_hex, validate_configuration_control,
    verify_delivery_members, StepApprovalTargetKind, StepClassificationScope,
    StepConfigurationControlRecord, StepConnectorLinkKind, StepConnectorVersionKind,
    StepIdentityTuple, StepMemberIntegrityStatus, StepRiskDisposition, StepRiskScopeKind,
    StepSerialResolution, StepSignatureVerdict,
};
use crate::loss::StepLossCode;
use crate::native::CONFIGURATION_CONTROL_ARENA;
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, RuleOutcome, ValidationRequest,
};
use crate::test_support::DETACHED_CMS;
use crate::{ConfigurationControlExportPolicy, StepCodec, StepSchema, StepWriteOptions};

fn wrap_step(schema: &str, data_lines: &[&str]) -> Vec<u8> {
    let mut out = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('AP242 configuration control'),'2;1');\nFILE_NAME('fixture.stp','1970-01-01T00:00:00',(''),(''),'cadmpeg','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n"
    );
    for line in data_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    out.into_bytes()
}

fn wrap_signed_step(schema: &str, data_lines: &[&str], signature_count: usize) -> Vec<u8> {
    let mut out = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('signed AP242'),'4;3');\nFILE_NAME('fixture.stp','1970-01-01T00:00:00',(''),(''),'cadmpeg','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n"
    );
    for line in data_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    for _ in 0..signature_count {
        out.push_str("SIGNATURE;\n");
        out.push_str(DETACHED_CMS);
        out.push_str("\nENDSEC;\n");
    }
    out.into_bytes()
}

fn decode_config(bytes: &[u8]) -> (StepConfigurationControlRecord, Vec<LossKind>) {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode STEP configuration fixture");
    let losses: Vec<LossKind> = decoded
        .report()
        .losses
        .iter()
        .map(|l| l.code.clone())
        .collect();
    let arena = decoded
        .ir()
        .native
        .namespace_any("step")
        .and_then(|ns| ns.arenas().get(CONFIGURATION_CONTROL_ARENA))
        .expect("configuration_control arena present");
    assert_eq!(arena.len(), 1, "expected exactly one config record");
    let val = cadmpeg_core::serde_erase::json::to_value(&arena[0]).expect("serialize record");
    let rec: StepConfigurationControlRecord =
        cadmpeg_core::serde_erase::json::from_value(val).expect("deserialize record");
    (rec, losses)
}

fn round_trip_config(bytes: &[u8], schema: StepSchema) -> StepConfigurationControlRecord {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("initial decode");
    let descriptor = schema.descriptor();
    let req = TargetRequest::Explicit(descriptor.id.as_str());
    let plan = codec
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(req))
        .expect("plan export");
    let mut out = Vec::new();
    plan.write_to(&mut out).expect("write STEP");
    let (reopened, _) = decode_config(&out);
    reopened
}

fn minimal_revisions_lines() -> Vec<&'static str> {
    vec![
        "#1=APPLICATION_CONTEXT('managed model based 3d engineering');",
        "#2=PRODUCT_CONTEXT('',#1,'mechanical');",
        "#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');",
        "#10=PRODUCT('ASM-1','Parent Assembly','',(#2));",
        "#11=PRODUCT_DEFINITION_FORMATION('1','release_status=released',#10);",
        "#12=PRODUCT_DEFINITION('ASM-1-V','assembly view',#11,#3);",
        "#20=PRODUCT('PN-100','Bracket Part','',(#2));",
        "#21=PRODUCT_DEFINITION_FORMATION('A','release_status=released',#20);",
        "#22=PRODUCT_DEFINITION_FORMATION('B','release_status=preliminary',#20);",
        "#23=PRODUCT_DEFINITION_FORMATION_RELATIONSHIP('rel-ab','derived','',#21,#22);",
        "#24=PRODUCT_DEFINITION('PN-100-A-V','rev A view',#21,#3);",
        "#25=PRODUCT_DEFINITION('PN-100-B-V','rev B view',#22,#3);",
        "#30=CONFIGURATION_ITEM('CI-100','Bracket Config','',#20,'serial_control');",
        "#31=CONFIGURATION_DESIGN(#30,#21);",
        "#32=CONFIGURATION_DESIGN(#30,#22);",
        "#33=EFFECTIVITY_CONTEXT_ROLE('serial applicability','');",
        "#34=SERIAL_NUMBERED_EFFECTIVITY('EFF-A','1','99');",
        "#35=SERIAL_NUMBERED_EFFECTIVITY('EFF-B','100','*');",
        "#36=APPLIED_EFFECTIVITY_ASSIGNMENT(#34,#33,(#21));",
        "#37=APPLIED_EFFECTIVITY_ASSIGNMENT(#35,#33,(#22));",
        "#40=CARTESIAN_POINT('o0',(0.0,0.0,0.0));",
        "#41=DIRECTION('z0',(0.0,0.0,1.0));",
        "#42=DIRECTION('x0',(1.0,0.0,0.0));",
        "#43=AXIS2_PLACEMENT_3D('origin',#40,#41,#42);",
        "#44=CARTESIAN_POINT('o1',(10.0,0.0,0.0));",
        "#45=AXIS2_PLACEMENT_3D('p1',#44,#41,#42);",
        "#46=CARTESIAN_POINT('o2',(50.0,20.0,0.0));",
        "#47=AXIS2_PLACEMENT_3D('p2',#46,#41,#42);",
        "#50=NEXT_ASSEMBLY_USAGE_OCCURRENCE('OCC-1','slot-1','physical_item=SN-001',#12,#24,'U1');",
        "#51=NEXT_ASSEMBLY_USAGE_OCCURRENCE('OCC-2','slot-2','physical_item=SN-002',#12,#24,'U2');",
        "#52=ITEM_DEFINED_TRANSFORMATION('OCC-1','',#43,#45);",
        "#53=PRODUCT_DEFINITION_SHAPE('OCC-1','',#50);",
        "#54=REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION('OCC-1','',#12,#24,#52);",
        "#55=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#54,#53);",
        "#56=ITEM_DEFINED_TRANSFORMATION('OCC-2','',#43,#47);",
        "#57=PRODUCT_DEFINITION_SHAPE('OCC-2','',#51);",
        "#58=REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION('OCC-2','',#12,#24,#56);",
        "#59=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#58,#57);",
        "#60=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));",
        "#61=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.20),#60);",
        "#62=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.10),#60);",
        "#63=POSITION_TOLERANCE('TOL-A','feature=bore_main;formation=PN-100@A;rev=A',#61,#21);",
        "#64=POSITION_TOLERANCE('TOL-B','feature=bore_main;formation=PN-100@B;rev=B',#62,#22);",
        "#70=DOCUMENT_TYPE('drawing');",
        "#71=DOCUMENT('DWG-A','Released Drawing Rev A','status=released;rev=A',#70);",
        "#72=OBJECT_ROLE('mandatory','');",
        "#73=APPLIED_DOCUMENT_REFERENCE(#71,#72,(#21));",
        "#80=ACTION_METHOD('M-BORE-INSP','bore position check','','');",
        "#81=EXECUTED_ACTION('INSP-A','result=pass_0.14mm',#80);",
        "#82=ACTION_ROLE('inspection','');",
        "#83=APPLIED_ACTION_ASSIGNMENT(#81,#82,(#21));",
    ]
}

#[test]
fn minimal_revisions_serial_resolution_and_occurrence_edit() {
    let lines = minimal_revisions_lines();
    let bytes = wrap_step(StepSchema::Ap242Edition3.file_schema(), &lines);
    let (mut rec, losses) = decode_config(&bytes);

    assert!(
        !losses.contains(&StepLossCode::ConfigurationEffectivityAmbiguous.kind()),
        "disjoint serial intervals must not be ambiguous: {losses:?}"
    );
    assert_eq!(
        rec.versions
            .iter()
            .filter(|v| v.product_id == "PN-100")
            .count(),
        2
    );
    assert_eq!(rec.occurrences.len(), 2);
    assert_eq!(rec.documents.len(), 1);
    assert_eq!(rec.documents[0].bound_formation_keys, vec!["PN-100@A"]);
    assert_eq!(rec.inspections.len(), 1);
    assert_eq!(
        rec.inspections[0].formation_key.as_deref(),
        Some("PN-100@A")
    );

    // Distinct 6-way identity tuple check.
    let tuple = StepIdentityTuple {
        product: "PN-100".to_owned(),
        version: "PN-100@A".to_owned(),
        view: "PN-100@A:PN-100-A-V".to_owned(),
        configuration: Some("CI-100".to_owned()),
        occurrence: Some("OCC-1".to_owned()),
        physical_item: Some("SN-001".to_owned()),
    };
    assert!(tuple.all_distinct());

    // Release status carried verbatim without fabricating approval.
    let rev_a = rec
        .versions
        .iter()
        .find(|v| v.formation_key == "PN-100@A")
        .expect("rev A");
    assert_eq!(rev_a.release_status.as_deref(), Some("released"));
    assert!(!rev_a.has_explicit_approval);

    // Bore position tolerance 0.20 mm in A, 0.10 mm in B.
    let tol_a = rec
        .bore_tolerances
        .iter()
        .find(|t| t.revision_id == "A")
        .unwrap();
    let tol_b = rec
        .bore_tolerances
        .iter()
        .find(|t| t.revision_id == "B")
        .unwrap();
    assert!((tol_a.value_mm - 0.20).abs() < 1e-9);
    assert!((tol_b.value_mm - 0.10).abs() < 1e-9);

    // Unfiltered keeps both definitions available.
    match resolve_configuration_for_serial(&rec, None) {
        StepSerialResolution::Unfiltered {
            available_formations,
        } => {
            assert!(available_formations.contains(&"PN-100:A".to_owned()));
            assert!(available_formations.contains(&"PN-100:B".to_owned()));
        }
        other => panic!("expected Unfiltered, got {other:?}"),
    }
    // Serial 99 picks A; serial 100 picks B.
    assert_eq!(
        resolve_configuration_for_serial(&rec, Some(99)),
        StepSerialResolution::Unique {
            formation_key: "PN-100@A".to_owned(),
            revision_id: "A".to_owned(),
            effectivity_id: "EFF-A".to_owned(),
        }
    );
    assert_eq!(
        resolve_configuration_for_serial(&rec, Some(100)),
        StepSerialResolution::Unique {
            formation_key: "PN-100@B".to_owned(),
            revision_id: "B".to_owned(),
            effectivity_id: "EFF-B".to_owned(),
        }
    );

    // Edit second placement ONLY: first stays unchanged, A's inspection stays on A.
    let occ1_before = rec
        .occurrences
        .iter()
        .find(|o| o.occurrence_id == "OCC-1")
        .unwrap()
        .transform;
    let new_t = [
        1.0, 0.0, 0.0, 99.0, //
        0.0, 1.0, 0.0, 44.0, //
        0.0, 0.0, 1.0, 12.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    edit_occurrence_transform(&mut rec, "OCC-2", new_t).expect("edit OCC-2");
    assert_eq!(
        rec.occurrences
            .iter()
            .find(|o| o.occurrence_id == "OCC-1")
            .unwrap()
            .transform,
        occ1_before
    );
    assert_eq!(
        rec.occurrences
            .iter()
            .find(|o| o.occurrence_id == "OCC-2")
            .unwrap()
            .transform,
        Some(new_t)
    );
    assert_eq!(
        rec.inspections[0].formation_key.as_deref(),
        Some("PN-100@A")
    );

    // Round-trip through AP242-E3 export preserves both revisions, intervals,
    // occurrences, bore tolerances, drawing binding, and inspection result.
    let reopened = round_trip_config(&bytes, StepSchema::Ap242Edition3);
    assert!(reopened
        .versions
        .iter()
        .any(|v| v.formation_key == "PN-100@A" && v.release_status.as_deref() == Some("released")));
    assert!(reopened
        .versions
        .iter()
        .any(|v| v.formation_key == "PN-100@B"));
    assert_eq!(
        resolve_configuration_for_serial(&reopened, Some(99)),
        StepSerialResolution::Unique {
            formation_key: "PN-100@A".to_owned(),
            revision_id: "A".to_owned(),
            effectivity_id: "EFF-A".to_owned(),
        }
    );
    assert_eq!(
        resolve_configuration_for_serial(&reopened, Some(100)),
        StepSerialResolution::Unique {
            formation_key: "PN-100@B".to_owned(),
            revision_id: "B".to_owned(),
            effectivity_id: "EFF-B".to_owned(),
        }
    );
    assert!(reopened
        .occurrences
        .iter()
        .any(|o| o.occurrence_id == "OCC-1"));
    assert!(reopened
        .occurrences
        .iter()
        .any(|o| o.occurrence_id == "OCC-2"));
    assert_eq!(reopened.bore_tolerances.len(), 2);
    assert_eq!(reopened.documents[0].bound_formation_keys, vec!["PN-100@A"]);
    assert_eq!(
        reopened.inspections[0].formation_key.as_deref(),
        Some("PN-100@A")
    );

    // Physical record permutation invariance (against the unmodified source).
    let mut reversed = lines.clone();
    reversed.reverse();
    let rev_bytes = wrap_step(StepSchema::Ap242Edition3.file_schema(), &reversed);
    let (mut rev_rec, _) = decode_config(&rev_bytes);
    let (mut orig_rec, _) = decode_config(&bytes);
    canonicalize_record(&mut orig_rec);
    canonicalize_record(&mut rev_rec);
    assert_eq!(rev_rec.versions, orig_rec.versions);
    assert_eq!(rev_rec.effectivities, orig_rec.effectivities);
    assert_eq!(rev_rec.occurrences, orig_rec.occurrences);
    assert_eq!(rev_rec.bore_tolerances, orig_rec.bore_tolerances);
}

#[test]
fn overlapping_intervals_and_missing_effectivity_never_pick_latest() {
    // 1. Overlapping intervals (1..120 and 100..*).
    let mut lines = minimal_revisions_lines();
    lines[16] = "#34=SERIAL_NUMBERED_EFFECTIVITY('EFF-A','1','120');";
    let bytes = wrap_step(StepSchema::Ap242Edition3.file_schema(), &lines);
    let (rec, losses) = decode_config(&bytes);
    assert!(losses.contains(&StepLossCode::ConfigurationEffectivityAmbiguous.kind()));
    match resolve_configuration_for_serial(&rec, Some(105)) {
        StepSerialResolution::Ambiguous {
            serial: 105,
            candidates,
        } => {
            assert_eq!(candidates.len(), 2);
        }
        other => panic!("expected Ambiguous, got {other:?}"),
    }

    // 2. Removed effectivity reference (#36 omitted).
    let mut removed_lines = minimal_revisions_lines();
    removed_lines.retain(|l| !l.starts_with("#36="));
    let removed_bytes = wrap_step(StepSchema::Ap242Edition3.file_schema(), &removed_lines);
    let (removed_rec, removed_losses) = decode_config(&removed_bytes);
    assert!(removed_losses.contains(&StepLossCode::ConfigurationMissingTarget.kind()));
    assert_eq!(
        resolve_configuration_for_serial(&removed_rec, Some(50)),
        StepSerialResolution::Missing { serial: 50 }
    );

    // 3. Broken effectivity target pointing at nonexistent revision ID.
    let mut bad_lines = minimal_revisions_lines();
    bad_lines[18] = "#36=APPLIED_EFFECTIVITY_ASSIGNMENT(#34,#33,(#999));";
    let bad_bytes = wrap_step(StepSchema::Ap242Edition3.file_schema(), &bad_lines);
    let (bad_rec, bad_losses) = decode_config(&bad_bytes);
    assert!(bad_losses.contains(&StepLossCode::ConfigurationMissingTarget.kind()));
    assert_eq!(
        resolve_configuration_for_serial(&bad_rec, Some(50)),
        StepSerialResolution::Missing { serial: 50 }
    );
}

#[test]
fn access_scope_and_delivery_signature_integrity() {
    let mut lines = minimal_revisions_lines();
    lines.extend([
        "#90=SECURITY_CLASSIFICATION_LEVEL('restricted');",
        "#91=SECURITY_CLASSIFICATION_LEVEL('internal');",
        "#92=SECURITY_CLASSIFICATION('CLS-OCC1','use-specific',#90);",
        "#93=SECURITY_CLASSIFICATION('CLS-PROD','product-wide',#91);",
        "#94=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#92,(#50));",
        "#95=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#93,(#20));",
    ]);
    let bytes = wrap_signed_step(StepSchema::Ap242Edition3.file_schema(), &lines, 2);
    let (rec, losses) = decode_config(&bytes);

    let occ_cls = rec
        .security_classifications
        .iter()
        .find(|c| c.classification_id == "CLS-OCC1")
        .expect("occurrence restriction");
    let prod_cls = rec
        .security_classifications
        .iter()
        .find(|c| c.classification_id == "CLS-PROD")
        .expect("product-wide classification");
    assert_eq!(occ_cls.scope_kind, StepClassificationScope::Occurrence);
    assert_eq!(occ_cls.target_ids, vec!["OCC-1"]);
    assert_eq!(prod_cls.scope_kind, StepClassificationScope::Product);
    assert_eq!(prod_cls.target_ids, vec!["PN-100"]);
    // Omitted responsible role must stay explicitly visible.
    assert!(occ_cls.responsible_role.is_none());
    assert!(losses.contains(&StepLossCode::ConfigurationMissingResponsibleRole.kind()));

    // Signature sections & byte ranges preserved with caller-owned Indeterminate verdict.
    assert_eq!(rec.delivery_packages.len(), 1);
    let pkg = &rec.delivery_packages[0];
    assert_eq!(pkg.signatures.len(), 2);
    assert!(pkg.signatures.iter().all(|s| s.byte_end > s.byte_start));
    assert!(pkg
        .signatures
        .iter()
        .all(|s| s.caller_verdict == StepSignatureVerdict::Indeterminate));

    // Delivery verification with replaced file, missing original, and multi-signature check.
    let orig_a = b"original-rev-a-payload";
    let tampered_a = b"replaced-rev-a-payload";
    let manifest = crate::configuration_control::StepDeliveryManifest {
        package_id: "PKG-A".to_owned(),
        revision_id: "A".to_owned(),
        origin_package_id: None,
        members: vec![crate::configuration_control::StepPackageMember {
            name: "part_a.stp".to_owned(),
            expected_sha256: sha256_hex(orig_a),
            actual_sha256: None,
            size_bytes: u64::try_from(orig_a.len()).unwrap_or(0),
            is_original_reference: true,
            status: StepMemberIntegrityStatus::Unverified,
        }],
        signatures: pkg.signatures.clone(),
    };
    let ok_check = verify_delivery_members(&manifest, &[("part_a.stp", orig_a)]);
    assert!(ok_check.changed_members.is_empty());
    assert!(!ok_check.missing_original);
    assert_eq!(ok_check.signature_count, 2);
    // Unverified caller signature means derivative_unverified stays true.
    assert!(ok_check.derivative_unverified);

    let changed_check = verify_delivery_members(&manifest, &[("part_a.stp", tampered_a)]);
    assert_eq!(changed_check.changed_members, vec!["part_a.stp"]);
    assert_eq!(changed_check.members[0].expected_sha256, sha256_hex(orig_a));
    assert_eq!(
        changed_check.members[0].status,
        StepMemberIntegrityStatus::Changed
    );

    let missing_check = verify_delivery_members(&manifest, &[]);
    assert!(missing_check.missing_original);
    assert_eq!(missing_check.missing_members, vec!["part_a.stp"]);

    // Derived B package remains distinct and keeps original A reference intact.
    let derived_manifest = crate::configuration_control::StepDeliveryManifest {
        package_id: "PKG-B".to_owned(),
        revision_id: "B".to_owned(),
        origin_package_id: Some("PKG-A".to_owned()),
        members: vec![crate::configuration_control::StepPackageMember {
            name: "part_b.stp".to_owned(),
            expected_sha256: sha256_hex(b"derived-rev-b"),
            actual_sha256: None,
            size_bytes: 13,
            is_original_reference: false,
            status: StepMemberIntegrityStatus::Unverified,
        }],
        signatures: vec![],
    };
    assert_eq!(derived_manifest.origin_package_id.as_deref(), Some("PKG-A"));
    assert_ne!(manifest.package_id, derived_manifest.package_id);
}

#[test]
fn e4_interfaces_qualifications_approvals_and_risk_scopes() {
    const E4: &str = "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }";
    let mut lines = minimal_revisions_lines();
    lines.extend([
        "#100=PRODUCT('P-OTHER','Second Product','',(#2));",
        "#101=INTERFACE_CONNECTOR_DESIGN('C-P-DES','PORT-A','version=design;product=PN-100;pos=1,2,3',#20);",
        "#102=INTERFACE_CONNECTOR_DESIGN('C-P-PLN','PORT-A','version=planned;product=PN-100;pos=1,2,3',#20);",
        "#103=INTERFACE_CONNECTOR_DESIGN('C-P-RLZ','PORT-A','version=realized;product=PN-100;pos=1,2,3',#20);",
        "#104=INTERFACE_CONNECTOR_DESIGN('C-O-RLZ','PORT-A','version=realized;product=P-OTHER;pos=1,2,3',#100);",
        "#105=INTERFACE_CONNECTOR_DESIGN_TO_PLANNED('L-DP','design_to_planned','',#101,#102);",
        "#106=INTERFACE_CONNECTOR_DESIGN_TO_REALIZED('L-DR','design_to_realized','',#101,#103);",
        "#107=PRODUCT_DEFINITION_FORMATION_RELATIONSHIP('L-PR','planned_to_realized','',#102,#103);",
        "#110=PERSON('PER-1','Shared','Label',$,$,$);",
        "#111=PERSON('PER-2','Shared','Label',$,$,$);",
        "#112=QUALIFICATION_TYPE('weld-inspector');",
        "#113=QUALIFICATION_TYPE('ndt-reviewer');",
        "#114=QUALIFICATION_TYPE_ROLE('primary','');",
        "#115=APPLIED_QUALIFICATION_TYPE_ASSIGNMENT(#112,#114,(#110));",
        "#116=APPLIED_QUALIFICATION_TYPE_ASSIGNMENT(#113,#114,(#111));",
        "#120=EXECUTED_ACTION('INSP-A2','result=pass_0.16mm',#80);",
        "#121=APPROVAL_STATUS('approved');",
        "#122=APPROVAL(#121,'accepted');",
        "#123=APPROVAL_ROLE('quality_authority');",
        "#124=ORGANIZATION('ORG-1','QA','');",
        "#125=PERSON_AND_ORGANIZATION(#110,#124);",
        "#126=APPROVAL_PERSON_ORGANIZATION(#125,#122,#123);",
        "#127=CALENDAR_DATE(2026,15,6);",
        "#128=APPROVAL_DATE_TIME(#127,#122);",
        "#129=APPLIED_APPROVAL_ASSIGNMENT(#122,(#81));",
        "#130=RISK_CONSEQUENCE('RC-HIGH','id=RISK-1;level=high;evidence=ev-1;scope=formation;target=PN-100@A;disposition=accepted;owner=PER-1',$);",
        "#131=RISK_CONSEQUENCE('RC-HIGH','id=RISK-2;level=high;evidence=ev-1;scope=product;target=PN-100;disposition=accepted;owner=PER-1',$);",
    ]);
    let bytes = wrap_step(E4, &lines);
    let (mut rec, losses) = decode_config(&bytes);
    assert!(
        !losses.contains(&StepLossCode::ConfigurationSchemaMismatch.kind()),
        "E4 schema should accept E4 governance entities: {losses:?}"
    );

    // 1. Interface connectors: 3 directed links pass same-product check.
    assert_eq!(rec.interface_links.len(), 3);
    assert_eq!(
        rec.interface_links
            .iter()
            .filter(
                |l| l.relation_kind == StepConnectorLinkKind::DesignToPlanned
                    || l.relation_kind == StepConnectorLinkKind::DesignToRealized
                    || l.relation_kind == StepConnectorLinkKind::PlannedToRealized
            )
            .count(),
        3
    );
    assert!(rec
        .interface_connectors
        .iter()
        .any(|c| c.version_kind == StepConnectorVersionKind::Realized && c.product_id == "PN-100"));

    // Move only P's second occurrence: both memberships and all 3 directed links remain intact.
    edit_occurrence_transform(
        &mut rec,
        "OCC-2",
        [
            1.0, 0.0, 0.0, 75.0, //
            0.0, 1.0, 0.0, 10.0, //
            0.0, 0.0, 1.0, 5.0, //
            0.0, 0.0, 0.0, 1.0,
        ],
    )
    .expect("move OCC-2");
    assert_eq!(rec.interface_links.len(), 3);
    assert_eq!(
        rec.interface_connectors
            .iter()
            .filter(|c| c.product_id == "PN-100")
            .count(),
        3
    );

    // Redirect realized endpoint to P-OTHER (same label & position!) -> mismatch detected.
    redirect_interface_endpoint(&mut rec, "L-DR", "C-O-RLZ").expect("redirect");
    assert!(validate_configuration_control(&rec)
        .iter()
        .any(|d| d.code == "configuration.interface-product-mismatch"));

    // 2. Qualifications: distinct IDs with shared display label; exchange then remove.
    let q_ids: Vec<String> = rec
        .qualification_assignments
        .iter()
        .map(|q| q.assignment_id.clone())
        .collect();
    assert_eq!(q_ids.len(), 2);
    exchange_qualification_links(&mut rec, &q_ids[0], &q_ids[1]).expect("exchange quals");
    assert!(rec
        .diagnostics
        .iter()
        .any(|d| d.code == "configuration.qualification-changed"));
    remove_person(&mut rec, "PER-2").expect("remove PER-2");
    assert!(rec
        .diagnostics
        .iter()
        .any(|d| d.code == "configuration.missing-target"));

    // 3. Approval scope: only INSP-A approved; INSP-A2 and revision A stay unapproved.
    assert_eq!(rec.approvals.len(), 1);
    let appr = &rec.approvals[0];
    assert_eq!(appr.target_kind, StepApprovalTargetKind::ExecutedAction);
    assert_eq!(appr.target_id, "INSP-A");
    assert_eq!(appr.role, "quality_authority");
    assert_eq!(appr.decision, "accepted");
    assert_eq!(appr.actor_id.as_deref(), Some("PER-1"));
    assert_eq!(appr.date.as_deref(), Some("2026-06-15"));
    assert!(
        !rec.versions
            .iter()
            .find(|v| v.formation_key == "PN-100@A")
            .unwrap()
            .has_explicit_approval
    );

    // Wrong-type control: substituting ACTION_METHOD for EXECUTED_ACTION flags error.
    let mut wrong_lines = lines.clone();
    wrong_lines.retain(|l| !l.starts_with("#129="));
    wrong_lines.push("#129=APPLIED_APPROVAL_ASSIGNMENT(#122,(#80));");
    let wrong_bytes = wrap_step(E4, &wrong_lines);
    let (_, wrong_losses) = decode_config(&wrong_bytes);
    assert!(wrong_losses.contains(&StepLossCode::ConfigurationApprovalWrongTargetType.kind()));

    // 4. Risk consequences: formation vs product remain distinct; derived stays Pending;
    //    dropping owner cannot widen scope.
    let r1 = rec
        .risk_assessments
        .iter()
        .find(|r| r.risk_id == "RISK-1")
        .unwrap();
    let r2 = rec
        .risk_assessments
        .iter()
        .find(|r| r.risk_id == "RISK-2")
        .unwrap();
    assert_ne!(r1.scope_kind, r2.scope_kind);
    assert_eq!(r1.scope_kind, StepRiskScopeKind::Formation);
    assert_eq!(r2.scope_kind, StepRiskScopeKind::Product);

    derive_risk_disposition(
        &mut rec,
        "RISK-1",
        "RISK-1B",
        "PN-100@B",
        StepRiskScopeKind::Formation,
    )
    .expect("derive risk");
    let r1b = rec
        .risk_assessments
        .iter()
        .find(|r| r.risk_id == "RISK-1B")
        .unwrap();
    assert_eq!(r1b.disposition, StepRiskDisposition::Pending);
    assert_eq!(r1b.scope_kind, StepRiskScopeKind::Formation);

    drop_risk_owner(&mut rec, "RISK-1B").expect("drop owner");
    let r1b_after = rec
        .risk_assessments
        .iter()
        .find(|r| r.risk_id == "RISK-1B")
        .unwrap();
    assert!(r1b_after.owner_id.is_none());
    assert_eq!(r1b_after.scope_kind, StepRiskScopeKind::Formation);
    assert!(rec
        .diagnostics
        .iter()
        .any(|d| d.code == "configuration.missing-responsible-role"));

    // Standalone validation on E4 vs E3 (without source sidecar).
    let e4_report = validate_part21_bytes(
        &bytes,
        &ValidationRequest::new("fixture-e4", Some("AP242-E4")),
    );
    assert!(!e4_report.has_failure("AP242-E4::configuration_control_and_effectivity"));

    let e3_bytes = wrap_step(StepSchema::Ap242Edition3.file_schema(), &lines);
    let e3_report = validate_part21_bytes(
        &e3_bytes,
        &ValidationRequest::new("fixture-e3", Some("AP242-E3")),
    );
    assert!(e3_report
        .findings_for("AP242-E3::configuration_control_and_effectivity")
        .iter()
        .any(|f| f.result == RuleOutcome::Fail));

    // Lossless export policy refuses E4 governance export to earlier target.
    let mut codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode E4");
    codec.options = StepWriteOptions {
        configuration_control_policy: ConfigurationControlExportPolicy::RefuseLossy,
        ..StepWriteOptions::default()
    };
    for earlier in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap214,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        let descriptor = earlier.descriptor();
        let req = TargetRequest::Explicit(descriptor.id.as_str());
        assert!(
            codec
                .plan(
                    EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity()))
                        .with_target(req)
                )
                .is_err(),
            "RefuseLossy must refuse exporting E4 governance links to {earlier:?}"
        );
    }
}

/// The assembly of `external_part` under configuration control, with its
/// component origin at x = 3 in the component and `replacements` applied.
fn controlled_assembly(replacements: &[(&str, &str)]) -> Vec<u8> {
    let mut records = crate::test_support::external_part::assembly(
        "#100=CONFIGURATION_ITEM('CI','item','',#30,'serial_control');
#101=CONFIGURATION_DESIGN(#100,#31);
",
    );
    for (from, to) in [("'',(0.,0.,0.)", "'',(3.,0.,0.)")]
        .iter()
        .chain(replacements)
    {
        assert!(records.contains(from), "{from}");
        records = records.replace(from, to);
    }
    wrap_step(
        StepSchema::Ap242Edition3.file_schema(),
        &records.lines().collect::<Vec<_>>(),
    )
}

/// The translation of each managed occurrence with `name`.
fn translations(record: &StepConfigurationControlRecord, name: &str) -> Vec<Option<[f64; 3]>> {
    record
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.name == name)
        .map(|occurrence| {
            occurrence
                .transform
                .map(|rows| [rows[3], rows[7], rows[11]])
        })
        .collect()
}

/// The placements of the managed copies of a usage. A managed copy keeps the
/// identifier that the usage has in the source, and the usage that the writer
/// adds for a neutral occurrence has the occurrence identity.
fn placements_of_source_usage(
    record: &StepConfigurationControlRecord,
    id: &str,
) -> Vec<Option<[f64; 16]>> {
    record
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.occurrence_id == id)
        .map(|occurrence| occurrence.transform)
        .collect()
}

/// The component lists its origin at (3, 0, 0), and the assembly lists the
/// targets (10, 0, 0) and (0, 20, 0). The second relation runs from the
/// assembly to the component.
#[test]
fn a_managed_occurrence_has_the_placement_of_its_usage() {
    let bytes = controlled_assembly(&[
        (
            "#52=ITEM_DEFINED_TRANSFORMATION('','',#25,#24)",
            "#52=ITEM_DEFINED_TRANSFORMATION('','',#24,#25)",
        ),
        (
            "#53=(REPRESENTATION_RELATIONSHIP('','',#35,#15)",
            "#53=(REPRESENTATION_RELATIONSHIP('','',#15,#35)",
        ),
    ]);
    let (record, _) = decode_config(&bytes);
    assert_eq!(translations(&record, "first"), [Some([7.0, 0.0, 0.0])]);
    assert_eq!(translations(&record, "second"), [Some([-3.0, 20.0, 0.0])]);

    let reopened = round_trip_config(&bytes, StepSchema::Ap242Edition3);
    for (name, expected) in [("first", [7.0, 0.0, 0.0]), ("second", [-3.0, 20.0, 0.0])] {
        let written = translations(&reopened, name);
        assert!(!written.is_empty());
        assert!(
            written.iter().all(|placement| *placement == Some(expected)),
            "{name}: {written:?}"
        );
    }
}

/// For usage "first", the assembly #15 lists #22 at (10, 0, 0) and the
/// component #35 lists #25 at the origin (0, 0, 0). Swapping the endpoints
/// crosses the items of `ITEM_DEFINED_TRANSFORMATION(#25, #22)`. Both the
/// document and the configuration-control record take #22 as the pose.
#[test]
fn a_managed_occurrence_with_crossed_items_and_one_identity_takes_the_pose() {
    let bytes = controlled_assembly(&[
        ("'',(3.,0.,0.)", "'',(0.,0.,0.)"),
        (
            "#43=(REPRESENTATION_RELATIONSHIP('','',#35,#15)",
            "#43=(REPRESENTATION_RELATIONSHIP('','',#15,#35)",
        ),
    ]);
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode controlled assembly");
    let doc_translation = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("first"))
        .and_then(|occurrence| occurrence.transform)
        .map(|transform| {
            let rows = transform.rows();
            [rows[0][3], rows[1][3], rows[2][3]]
        });
    assert_eq!(doc_translation, Some([10.0, 0.0, 0.0]));
    let (record, losses) = decode_config(&bytes);
    assert!(losses.contains(&StepLossCode::OccurrencePlacementInferred.kind()));
    assert_eq!(translations(&record, "first"), [Some([10.0, 0.0, 0.0])]);
    assert_eq!(translations(&record, "second"), [Some([0.0, 20.0, 0.0])]);

    let reopened = round_trip_config(&bytes, StepSchema::Ap242Edition3);
    let written = translations(&reopened, "first");
    assert!(!written.is_empty());
    assert!(
        written
            .iter()
            .all(|placement| *placement == Some([10.0, 0.0, 0.0])),
        "{written:?}"
    );
}

#[test]
fn a_managed_occurrence_without_a_placement_states_none() {
    let bytes =
        controlled_assembly(&[("#44=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#43,#41);\n", "")]);
    let (record, _) = decode_config(&bytes);
    assert_eq!(translations(&record, "first"), [None]);
    assert_eq!(translations(&record, "second"), [Some([-3.0, 20.0, 0.0])]);

    let reopened = round_trip_config(&bytes, StepSchema::Ap242Edition3);
    assert_eq!(placements_of_source_usage(&reopened, "1"), [None]);
}

/// The usage "first" makes the component a part of itself, in which the
/// component stands at (10, 0, 0) - (3, 0, 0). No root definition reaches the
/// usage, and the document has no occurrence of it.
#[test]
fn a_managed_occurrence_of_a_product_in_itself_keeps_its_placement() {
    let bytes = controlled_assembly(&[
        ("'1','first','',#12,#32,$", "'1','first','',#32,#32,$"),
        (
            "REPRESENTATION_RELATIONSHIP('','',#35,#15) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#42)",
            "REPRESENTATION_RELATIONSHIP('','',#35,#35) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#42)",
        ),
    ]);
    let expected = Some([7.0, 0.0, 0.0]);
    let (record, losses) = decode_config(&bytes);
    assert_eq!(translations(&record, "first"), [expected]);
    assert!(losses.contains(&StepLossCode::OccurrencePlacementInferred.kind()));

    let reopened = round_trip_config(&bytes, StepSchema::Ap242Edition3);
    assert_eq!(translations(&reopened, "first"), [expected]);
}

/// Two products that use each other have no root definition, so the document
/// has no occurrence of them.
#[test]
fn a_managed_occurrence_that_no_root_reaches_keeps_its_placement() {
    let bytes = controlled_assembly(&[
        ("'2','second','',#12,#32,$", "'2','second','',#32,#12,$"),
        (
            "REPRESENTATION_RELATIONSHIP('','',#35,#15) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#52)",
            "REPRESENTATION_RELATIONSHIP('','',#15,#35) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#52)",
        ),
    ]);
    let (record, _) = decode_config(&bytes);
    let reopened = round_trip_config(&bytes, StepSchema::Ap242Edition3);
    for record in [record, reopened] {
        assert_eq!(translations(&record, "first"), [Some([7.0, 0.0, 0.0])]);
        assert_eq!(translations(&record, "second"), [Some([-3.0, 20.0, 0.0])]);
    }
}

/// Two relations of the usage compete, so neither is its placement.
#[test]
fn a_managed_occurrence_with_competing_placements_states_none() {
    let bytes = controlled_assembly(&[(
        "#44=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#43,#41);",
        "#44=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#43,#41);
#45=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#43,#41);",
    )]);
    let (record, _) = decode_config(&bytes);
    assert_eq!(translations(&record, "first"), [None]);
    assert_eq!(translations(&record, "second"), [Some([-3.0, 20.0, 0.0])]);
}

/// `AXIS2_PLACEMENT_3D` states no scale.
#[test]
fn a_scaled_managed_occurrence_is_reported_by_the_writer() {
    let bytes = controlled_assembly(&[(
        "#42=ITEM_DEFINED_TRANSFORMATION('','',#25,#22)",
        "#42=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',$,$,#21,2.,$)",
    )]);
    let (record, _) = decode_config(&bytes);
    assert_eq!(translations(&record, "first"), [Some([10.0, 0.0, 0.0])]);
    let losses = crate::export::configuration_control::plan_losses(
        &[record],
        StepSchema::Ap242Edition3,
        false,
    )
    .expect("a lossy plan");
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [StepLossCode::OccurrencePlacementNotRigid.kind()]
    );

    let reopened = round_trip_config(&bytes, StepSchema::Ap242Edition3);
    assert_eq!(placements_of_source_usage(&reopened, "1"), [None]);
}
