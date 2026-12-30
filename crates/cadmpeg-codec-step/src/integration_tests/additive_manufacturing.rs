// SPDX-License-Identifier: Apache-2.0
//! Integration tests for AP242 additive manufacturing build layout exchange
//! (`#5574`): design vs build separation, process-resource typing, downstream
//! BOM exclusion, placement edits, missing/ambiguous target diagnostics,
//! exact vs tessellated shape-role separation, record-order invariance,
//! schema-edition legality across `AP203`/`AP214`/`AP242-E1..E4`, opt-in
//! `RefuseLossy` policy, and standalone AP242 validation.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::report::loss::LossKind;

use crate::additive_manufacturing::{
    additive_identity, canonicalize_record, count_build_inventory, downstream_bom, mat4_identity,
    mat4_translate_rot_z, move_build_placement, remove_placement_target, set_support_target,
    validate_additive_build, StepAdditiveBuildPlacement, StepAdditiveBuildPlatform,
    StepAdditiveManufacturingRecord, StepAdditiveProcessMetadata, StepAdditiveProductDefinition,
    StepAdditiveResourceRole, StepAdditiveShapeRef, StepAdditiveShapeRole,
    StepAdditiveSupportRelationship, StepAdditiveSupportRole,
};
use crate::export::additive_manufacturing::{emit_records, plan_losses};
use crate::loss::StepLossCode;
use crate::native::ADDITIVE_MANUFACTURING_ARENA;
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, RuleOutcome, ValidationRequest,
};
use crate::writer::Emitter;
use crate::{AdditiveManufacturingExportPolicy, StepCodec, StepSchema, StepWriteOptions};

fn wrap_step(schema: &str, data_lines: &[&str]) -> Vec<u8> {
    let mut out = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('AP242 additive manufacturing'),'2;1');\nFILE_NAME('build.stp','1970-01-01T00:00:00',(''),(''),'cadmpeg','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n"
    );
    for line in data_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    out.into_bytes()
}

/// Canonical `#5574` additive build fixture:
/// - One `20 × 10 × 5 mm` product definition (`PART_20X10X5`, rev `R1`) with
///   distinct exact B-rep and tessellated shape carriers and an explicit design link.
/// - One `100 × 100 mm` build platform (`PLATE_100X100`) typed as `ProcessResource`.
/// - Two placements:
///   - `A` at `(10, 10, 2) mm`, `0°` about build `+Z`.
///   - `B` at `(60, 10, 2) mm`, `90°` about build `+Z`.
/// - One support structure `S1` (`ProcessResource`) attached to placement `B`.
/// - Process metadata (`LPBF`, `0.03 mm` layer, `Ti-6Al-4V`) kept separate from
///   the design link and shape representations.
fn fixture_5574() -> StepAdditiveManufacturingRecord {
    let mut rec = StepAdditiveManufacturingRecord {
        id: additive_identity("build_5574"),
        scope: "build_5574".to_owned(),
        setup_id: "AM_SETUP_1".to_owned(),
        product_definitions: vec![StepAdditiveProductDefinition {
            product_id: "PART_20X10X5".to_owned(),
            name: "Bracket 20x10x5".to_owned(),
            source_revision: "R1".to_owned(),
            nominal_dimensions_mm: [20.0, 10.0, 5.0],
            design_link: "design://parts/PART_20X10X5@R1".to_owned(),
            exact_shape_ref: Some(StepAdditiveShapeRef {
                shape_id: "SHAPE_EXACT_1".to_owned(),
                role: StepAdditiveShapeRole::ExactBrep,
                representation_ref: "rep:exact:PART_20X10X5".to_owned(),
                format_note: Some("ADVANCED_BREP_SHAPE_REPRESENTATION".to_owned()),
            }),
            tessellated_shape_ref: Some(StepAdditiveShapeRef {
                shape_id: "SHAPE_TESS_1".to_owned(),
                role: StepAdditiveShapeRole::Tessellated,
                representation_ref: "rep:tess:PART_20X10X5".to_owned(),
                format_note: Some("TESSELLATED_SHAPE_REPRESENTATION".to_owned()),
            }),
        }],
        build_platforms: vec![StepAdditiveBuildPlatform {
            platform_id: "PLATE_100X100".to_owned(),
            name: "Build Plate 100x100".to_owned(),
            resource_role: StepAdditiveResourceRole::ProcessResource,
            dimensions_mm: [100.0, 100.0],
            placement: mat4_identity(),
            material_spec: Some("Steel 316L".to_owned()),
            surface_finish: Some("ground".to_owned()),
        }],
        build_placements: vec![
            StepAdditiveBuildPlacement {
                placement_id: "A".to_owned(),
                product_id: "PART_20X10X5".to_owned(),
                platform_id: Some("PLATE_100X100".to_owned()),
                transform: mat4_translate_rot_z(10.0, 10.0, 2.0, 0.0),
                build_orientation_deg: [0.0, 0.0, 0.0],
                source_revision: "R1".to_owned(),
            },
            StepAdditiveBuildPlacement {
                placement_id: "B".to_owned(),
                product_id: "PART_20X10X5".to_owned(),
                platform_id: Some("PLATE_100X100".to_owned()),
                transform: mat4_translate_rot_z(60.0, 10.0, 2.0, 90.0),
                build_orientation_deg: [0.0, 0.0, 90.0],
                source_revision: "R1".to_owned(),
            },
        ],
        support_relationships: vec![StepAdditiveSupportRelationship {
            support_id: "S1".to_owned(),
            resource_role: StepAdditiveResourceRole::ProcessResource,
            geometry_ref: "geom:support:S1".to_owned(),
            target_placement_id: "B".to_owned(),
            support_role: StepAdditiveSupportRole::Anchor,
            notes: Some("base anchor under rotated B".to_owned()),
        }],
        process_metadata: Some(StepAdditiveProcessMetadata {
            process_type: "LPBF".to_owned(),
            layer_thickness_mm: Some(0.03),
            material_spec: Some("Ti-6Al-4V powder".to_owned()),
            notes: Some("inert argon atmosphere".to_owned()),
        }),
        diagnostics: Vec::new(),
    };
    canonicalize_record(&mut rec);
    rec
}

fn emit_part21(
    record: &StepAdditiveManufacturingRecord,
    schema: StepSchema,
    policy: AdditiveManufacturingExportPolicy,
) -> Result<(Vec<u8>, Vec<LossKind>), String> {
    let losses = plan_losses(std::slice::from_ref(record), schema, policy.refuse_lossy())
        .map_err(|e| format!("{e}"))?
        .into_iter()
        .map(|n| n.code)
        .collect();
    let mut emitter = Emitter::for_schema(schema);
    emitter.write_for(None);
    emit_records(&mut emitter, std::slice::from_ref(record), schema);
    let mut data_bytes = Vec::new();
    emitter
        .write_data(&mut data_bytes)
        .map_err(|e| format!("{e}"))?;
    let data_text = String::from_utf8(data_bytes).map_err(|e| format!("{e}"))?;
    let line_refs: Vec<&str> = data_text.lines().collect();
    let bytes = wrap_step(schema.file_schema(), &line_refs);
    Ok((bytes, losses))
}

fn decode_additive_records(bytes: &[u8]) -> (Vec<StepAdditiveManufacturingRecord>, Vec<LossKind>) {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("STEP decode succeeds");
    let kinds = decoded
        .report()
        .losses
        .iter()
        .map(|l| l.code.clone())
        .collect();
    let arena = decoded
        .ir()
        .native
        .namespace_any("step")
        .and_then(|ns| ns.arenas().get(ADDITIVE_MANUFACTURING_ARENA));
    let records = arena
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    cadmpeg_core::serde_erase::json::to_value(r)
                        .ok()
                        .and_then(|v| {
                            cadmpeg_core::serde_erase::json::from_value::<
                                StepAdditiveManufacturingRecord,
                            >(v)
                            .ok()
                        })
                })
                .collect()
        })
        .unwrap_or_default();
    (records, kinds)
}

fn encode_roundtrip_via_codec(
    source_bytes: &[u8],
    schema: StepSchema,
    policy: AdditiveManufacturingExportPolicy,
) -> Result<(Vec<u8>, Vec<LossKind>), String> {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(source_bytes), &DecodeOptions::default())
        .expect("decode source");
    let writer_codec = StepCodec {
        options: StepWriteOptions {
            product_name: "additive_test".to_owned(),
            additive_manufacturing_policy: policy,
            ..StepWriteOptions::default()
        },
    };
    let descriptor = schema.descriptor();
    let req = TargetRequest::Explicit(descriptor.id.as_str());
    let plan = writer_codec
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(req))
        .map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    let report = plan.write_to(&mut out).map_err(|e| format!("{e}"))?;
    let losses = report.losses.into_iter().map(|l| l.code).collect();
    Ok((out, losses))
}

fn assert_no_additive_losses(losses: &[LossKind], context: &str) {
    let additive: Vec<&LossKind> = losses
        .iter()
        .filter(|l| l.namespace() == "step" && l.local_code().starts_with("additive."))
        .collect();
    assert!(
        additive.is_empty(),
        "unexpected additive losses during {context}: {additive:?}"
    );
}

#[test]
fn round_trip_5574_preserves_counts_bom_and_separate_concerns() {
    let fixture = fixture_5574();
    let (bytes, losses) = emit_part21(
        &fixture,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .expect("AP242-E3 export of valid additive build succeeds under RefuseLossy");
    assert_no_additive_losses(&losses, "emit");

    let text = std::str::from_utf8(&bytes).expect("utf-8 STEP");
    assert!(text.contains("ADDITIVE_MANUFACTURING_SETUP("));
    assert!(text.contains("ADDITIVE_MANUFACTURING_BUILD_PLATE_RELATIONSHIP("));
    assert!(text.contains("ADDITIVE_MANUFACTURING_SETUP_WORKPIECE_RELATIONSHIP("));
    assert!(text.contains("ADDITIVE_MANUFACTURING_SETUP_RELATIONSHIP("));
    assert!(text.contains("ADDITIVE_MANUFACTURING_SUPPORT_STRUCTURE_GEOMETRY_RELATIONSHIP("));
    assert!(text.contains("ADDITIVE_MANUFACTURING_FEATURE("));

    let (records, decode_losses) = decode_additive_records(&bytes);
    assert_no_additive_losses(&decode_losses, "initial decode");
    assert_eq!(records.len(), 1);
    let rec = &records[0];
    assert!(rec.diagnostics.is_empty());

    let inv = count_build_inventory(rec).expect("inventory counts");
    assert_eq!(inv.product_definitions, 1);
    assert_eq!(inv.product_instances, 2);
    assert_eq!(inv.platforms, 1);
    assert_eq!(inv.supports, 1);
    assert_eq!(inv.process_resources, 2);

    let bom = downstream_bom(rec);
    assert_eq!(bom.len(), 1);
    assert_eq!(bom[0].product_id, "PART_20X10X5");
    assert_eq!(bom[0].source_revision, "R1");
    assert_eq!(bom[0].quantity, 2);
    assert_eq!(bom[0].placement_ids, vec!["A".to_owned(), "B".to_owned()]);
    assert!(!bom
        .iter()
        .any(|e| e.product_id.contains("PLATE") || e.product_id.contains("S1")));

    // Check design link, process metadata, exact shape, and tessellated shape stay distinct.
    let prod = &rec.product_definitions[0];
    assert_eq!(prod.nominal_dimensions_mm, [20.0, 10.0, 5.0]);
    assert_eq!(prod.design_link, "design://parts/PART_20X10X5@R1");
    let exact = prod.exact_shape_ref.as_ref().expect("exact shape carrier");
    let tess = prod
        .tessellated_shape_ref
        .as_ref()
        .expect("tessellated shape carrier");
    assert_eq!(exact.role, StepAdditiveShapeRole::ExactBrep);
    assert_eq!(tess.role, StepAdditiveShapeRole::Tessellated);
    assert_ne!(exact.shape_id, tess.shape_id);
    assert_ne!(exact.representation_ref, tess.representation_ref);

    let proc = rec.process_metadata.as_ref().expect("process metadata");
    assert_eq!(proc.process_type, "LPBF");
    assert_eq!(proc.layer_thickness_mm, Some(0.03));
    assert_eq!(proc.material_spec.as_deref(), Some("Ti-6Al-4V powder"));
    assert_ne!(proc.process_type, prod.design_link);

    // Check build placements A and B preserve position, orientation, and source revision.
    let a = rec
        .build_placements
        .iter()
        .find(|p| p.placement_id == "A")
        .unwrap();
    let b = rec
        .build_placements
        .iter()
        .find(|p| p.placement_id == "B")
        .unwrap();
    assert!((a.transform[3] - 10.0).abs() < 1e-9);
    assert!((a.transform[7] - 10.0).abs() < 1e-9);
    assert!((a.transform[11] - 2.0).abs() < 1e-9);
    assert_eq!(a.build_orientation_deg, [0.0, 0.0, 0.0]);
    assert!((b.transform[3] - 60.0).abs() < 1e-9);
    assert!((b.transform[7] - 10.0).abs() < 1e-9);
    assert!((b.transform[11] - 2.0).abs() < 1e-9);
    assert_eq!(b.build_orientation_deg, [0.0, 0.0, 90.0]);
    assert!((b.transform[0] - 0.0).abs() < 1e-9);
    assert!((b.transform[4] - 1.0).abs() < 1e-9);
    assert_eq!(b.source_revision, "R1");

    // Full StepCodec round-trip is deterministic and lossless under RefuseLossy.
    let (rt1, rt1_losses) = encode_roundtrip_via_codec(
        &bytes,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .expect("codec round-trip 1");
    let (rt2, rt2_losses) = encode_roundtrip_via_codec(
        &bytes,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .expect("codec round-trip 2");
    assert_no_additive_losses(&rt1_losses, "codec round-trip 1");
    assert_no_additive_losses(&rt2_losses, "codec round-trip 2");
    assert_eq!(rt1, rt2);
}

#[test]
fn move_placement_b_preserves_orientation_support_a_and_definition() {
    let mut rec = fixture_5574();
    let orig_def = rec.product_definitions[0].clone();
    let orig_a = rec
        .build_placements
        .iter()
        .find(|p| p.placement_id == "A")
        .unwrap()
        .clone();

    move_build_placement(&mut rec, "B", [5.0, 0.0, 0.0]).expect("move B by +5 mm X");
    let (bytes, losses) = emit_part21(
        &rec,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .expect("export updated build");
    assert_no_additive_losses(&losses, "move B export");

    let (decoded, _) = decode_additive_records(&bytes);
    let out = &decoded[0];
    let b = out
        .build_placements
        .iter()
        .find(|p| p.placement_id == "B")
        .unwrap();
    let a = out
        .build_placements
        .iter()
        .find(|p| p.placement_id == "A")
        .unwrap();
    let s1 = out
        .support_relationships
        .iter()
        .find(|s| s.support_id == "S1")
        .unwrap();

    assert!((b.transform[3] - 65.0).abs() < 1e-9);
    assert!((b.transform[7] - 10.0).abs() < 1e-9);
    assert!((b.transform[11] - 2.0).abs() < 1e-9);
    assert_eq!(b.build_orientation_deg, [0.0, 0.0, 90.0]);
    assert!((b.transform[0] - 0.0).abs() < 1e-9);
    assert!((b.transform[4] - 1.0).abs() < 1e-9);
    assert_eq!(s1.target_placement_id, "B");
    assert_eq!(*a, orig_a);
    assert_eq!(out.product_definitions[0], orig_def);
}

#[test]
fn missing_placement_target_and_ambiguous_support_keep_bom_clean() {
    // Case 1: Remove placement B's target product definition link.
    let mut missing = fixture_5574();
    let prev = remove_placement_target(&mut missing, "B").expect("remove target of B");
    assert_eq!(prev, "PART_20X10X5");
    let diags = validate_additive_build(&missing);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "additive.missing-placement-target"
                && d.affected_object == "placement:B"),
        "expected placement:B missing-target diagnostic, got {diags:?}"
    );
    let bom = downstream_bom(&missing);
    assert_eq!(bom.len(), 1);
    assert_eq!(bom[0].product_id, "PART_20X10X5");
    assert_eq!(bom[0].quantity, 1);
    assert_eq!(bom[0].placement_ids, vec!["A".to_owned()]);
    assert!(!bom
        .iter()
        .any(|e| e.product_id.contains("S1") || e.product_id.contains("PLATE")));

    // Case 2: Introduce duplicate placement ID "DUP" and point support S1 to it.
    let mut ambig = fixture_5574();
    let mut dup = ambig.build_placements[1].clone();
    dup.placement_id = "DUP".to_owned();
    let mut dup2 = dup.clone();
    dup2.transform[3] = 75.0;
    ambig.build_placements.push(dup);
    ambig.build_placements.push(dup2);
    set_support_target(&mut ambig, "S1", "DUP").expect("point S1 at ambiguous DUP");

    let (bytes, best_effort_losses) = emit_part21(
        &ambig,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::BestEffort,
    )
    .expect("BestEffort export still succeeds with diagnostic");
    assert!(best_effort_losses.contains(&StepLossCode::AdditiveAmbiguousSupportTarget.kind()));

    let (decoded, decode_losses) = decode_additive_records(&bytes);
    assert!(decode_losses.contains(&StepLossCode::AdditiveAmbiguousSupportTarget.kind()));
    let out = &decoded[0];
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.code == "additive.ambiguous-support-target"
                && d.affected_object == "support:S1"),
        "expected support:S1 ambiguity diagnostic after round-trip, got {:?}",
        out.diagnostics
    );
    let ambig_bom = downstream_bom(out);
    assert!(ambig_bom.iter().all(|e| e.product_id == "PART_20X10X5"));
    assert!(!ambig_bom
        .iter()
        .any(|e| e.product_id.contains("S1") || e.product_id.contains("PLATE")));

    // RefuseLossy rejects ambiguous support target.
    let err = emit_part21(
        &ambig,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .expect_err("RefuseLossy must reject ambiguous support target");
    assert!(err.contains("S1"));
}

#[test]
fn shape_role_conflation_is_diagnosed_and_refused() {
    let mut rec = fixture_5574();
    let shared_ref = "rep:shared:CONFLATED".to_owned();
    rec.product_definitions[0]
        .exact_shape_ref
        .as_mut()
        .unwrap()
        .representation_ref = shared_ref.clone();
    rec.product_definitions[0]
        .tessellated_shape_ref
        .as_mut()
        .unwrap()
        .representation_ref = shared_ref;
    let diags = validate_additive_build(&rec);
    assert!(diags
        .iter()
        .any(|d| d.code == "additive.shape-role-conflated"
            && d.affected_object == "product:PART_20X10X5"));
    assert!(emit_part21(
        &rec,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .is_err());
}

#[test]
fn record_order_invariance_matches_canonical_decode() {
    let mut forward = fixture_5574();
    let mut reversed = fixture_5574();
    reversed.build_placements.reverse();
    reversed.support_relationships.reverse();
    canonicalize_record(&mut forward);
    canonicalize_record(&mut reversed);
    assert_eq!(forward, reversed);

    let (b1, _) = emit_part21(
        &forward,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .unwrap();
    let (b2, _) = emit_part21(
        &reversed,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .unwrap();
    assert_eq!(b1, b2);
}

#[test]
fn earlier_schemas_report_reduction_or_refuse_lossy() {
    let fixture = fixture_5574();
    let (src_bytes, _) = emit_part21(
        &fixture,
        StepSchema::Ap242Edition3,
        AdditiveManufacturingExportPolicy::RefuseLossy,
    )
    .expect("seed AP242-E3 fixture");

    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
    ] {
        let (_bytes, losses) = encode_roundtrip_via_codec(
            &src_bytes,
            schema,
            AdditiveManufacturingExportPolicy::BestEffort,
        )
        .expect("BestEffort succeeds on earlier schema");
        assert!(
            losses.contains(&StepLossCode::AdditiveSchemaUnavailable.kind()),
            "missing additive.schema-unavailable for {}",
            schema.id()
        );
        assert!(
            losses.contains(&StepLossCode::AdditiveSetupReduced.kind()),
            "missing additive.setup-reduced for {}",
            schema.id()
        );

        let err = encode_roundtrip_via_codec(
            &src_bytes,
            schema,
            AdditiveManufacturingExportPolicy::RefuseLossy,
        )
        .expect_err("RefuseLossy must refuse earlier schema");
        assert!(
            err.contains("AM_SETUP_1"),
            "error should name setup for {}: {err}",
            schema.id()
        );
    }
}

#[test]
fn standalone_ap242_validation_flags_e1_e2_and_passes_e3_e4() {
    let entities = [
        "#10=ADDITIVE_MANUFACTURING_SETUP('AM_SETUP_1','build setup');",
        "#11=CARTESIAN_POINT('o',(0.0,0.0,0.0));",
        "#12=DIRECTION('z',(0.0,0.0,1.0));",
        "#13=DIRECTION('x',(1.0,0.0,0.0));",
        "#14=AXIS2_PLACEMENT_3D('PLATE_1',#11,#12,#13);",
        "#15=ADDITIVE_MANUFACTURING_BUILD_PLATE_RELATIONSHIP('PLATE_1','process_resource',#10,#14);",
        "#16=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_additive','cadmpeg.additive.v1:scope:scope=s1;setup=AM_SETUP_1');",
        "#17=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_additive','cadmpeg.additive.v1:prod:id=P1;name=P1;rev=R1;dim=20,10,5;link=design://P1;exact_id=E1;exact_role=exact_brep;exact_ref=rep:exact:P1;tess_id=T1;tess_role=tessellated;tess_ref=rep:tess:P1');",
        "#18=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_additive','cadmpeg.additive.v1:plate:id=PLATE_1;name=Plate;role=process_resource;dim=100,100;m=1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1');",
        "#19=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_additive','cadmpeg.additive.v1:place:id=B;prod=P1;plate=PLATE_1;m=0,-1,0,60,1,0,0,10,0,0,1,2,0,0,0,1;orient=0,0,90;rev=R1');",
        "#20=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_additive','cadmpeg.additive.v1:support:id=S1;role=anchor;geom=g1;target=B;resource=process_resource');",
    ];

    // E1 and E2 fail standalone validation and decode with additive.schema-mismatch.
    for (label, schema) in [
        ("AP242-E1", StepSchema::Ap242Edition1.file_schema()),
        ("AP242-E2", StepSchema::Ap242Edition2.file_schema()),
    ] {
        let bytes = wrap_step(schema, &entities);
        let (_records, losses) = decode_additive_records(&bytes);
        assert!(
            losses.contains(&StepLossCode::AdditiveSchemaMismatch.kind()),
            "expected schema mismatch for {schema}"
        );
        let report = validate_part21_bytes(&bytes, &ValidationRequest::new("am_test.stp", None));
        let key = format!("{label}::additive_manufacturing_build_setup");
        assert!(
            report.has_failure(&key),
            "expected standalone {label} schema-mismatch failure, got {:?}",
            report.findings_for(&key)
        );
        assert!(
            report
                .failures_for(&key)
                .iter()
                .any(|f| f.detail.contains("AM_SETUP_1")),
            "expected failure naming AM_SETUP_1, got {:?}",
            report.failures_for(&key)
        );
    }

    // E3 and E4 pass standalone validation.
    for (label, schema) in [
        ("AP242-E3", StepSchema::Ap242Edition3.file_schema()),
        (
            "AP242-E4",
            "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }",
        ),
    ] {
        let bytes = wrap_step(schema, &entities);
        let report = validate_part21_bytes(&bytes, &ValidationRequest::new("am_test.stp", None));
        let key = format!("{label}::additive_manufacturing_build_setup");
        assert_eq!(
            report.outcomes_for(&key),
            vec![RuleOutcome::Pass],
            "expected standalone Pass for {label}, got {:?}",
            report.findings_for(&key)
        );
    }

    // Non-additive exchange reports EmptyPopulation.
    let ir = unit_cube().expect("unit cube");
    let mut cube_bytes = Vec::new();
    crate::export::write_step(
        &ir,
        &mut cube_bytes,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write cube");
    let cube_report =
        validate_part21_bytes(&cube_bytes, &ValidationRequest::new("unit_cube.stp", None));
    assert_eq!(
        cube_report.outcomes_for("AP242-E3::additive_manufacturing_build_setup"),
        vec![RuleOutcome::EmptyPopulation]
    );
}

#[test]
fn ordinary_assembly_does_not_populate_additive_arena() {
    let bytes = wrap_step(
        StepSchema::Ap242Edition3.file_schema(),
        &[
            "#10=PRODUCT('BOLT','Bolt','',(#11));",
            "#11=PRODUCT_CONTEXT('',#12,'mechanical');",
            "#12=APPLICATION_CONTEXT('managed model based 3d engineering');",
        ],
    );
    let (records, losses) = decode_additive_records(&bytes);
    assert!(records.is_empty());
    assert_no_additive_losses(&losses, "ordinary assembly");
}
