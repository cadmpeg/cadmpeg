// SPDX-License-Identifier: Apache-2.0
//! Integration tests for AP242 composite laminate stacks, validation
//! properties, and AP242 Edition 4 point/line/area composite instructions
//! (`#5564`).

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;

use crate::export::laminate::{emit_records, plan_losses};
use crate::laminate::{
    canonicalize_record, compare_instructions, compute_nominal_thickness_mm,
    compute_validation_properties, compute_zone_thickness_mm, delete_ply, laminate_identity,
    mat4_identity, mat4_translate_rot_z, signed_orientation_sequence, swap_sequence_positions,
    transform_instruction_to_assembly, validate_laminate, StepLaminateCore,
    StepLaminateInstruction, StepLaminateInstructionGeometry, StepLaminateInstructionKind,
    StepLaminateInstructionScope, StepLaminateLocalFrame, StepLaminateOccurrence, StepLaminatePly,
    StepLaminatePlyPiece, StepLaminateRecord, StepLaminateSequence,
    StepLaminateValidationProperties, StepLaminateZone, TransformedInstructionExtent,
};
use crate::native::LAMINATE_ARENA;
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, Ap242Edition, RuleOutcome, ValidationRequest,
};
use crate::writer::Emitter;
use crate::{LaminateExportPolicy, StepCodec, StepSchema, StepWriteOptions};

fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.0e-6
}

fn approx_vec3(a: [f64; 3], b: [f64; 3]) -> bool {
    approx_eq(a[0], b[0]) && approx_eq(a[1], b[1]) && approx_eq(a[2], b[2])
}

fn wrap_step(schema: &str, data_lines: &[&str]) -> Vec<u8> {
    let mut out = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('AP242 laminate'),'2;1');\nFILE_NAME('laminate.stp','2026-12-30T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n"
    );
    for line in data_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    out.into_bytes()
}

fn emit_part21(
    record: &StepLaminateRecord,
    schema: StepSchema,
    policy: LaminateExportPolicy,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let losses = plan_losses(std::slice::from_ref(record), schema, policy.refuse_lossy())
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|l| format!("{}: {}", l.code.local_code(), l.message))
        .collect::<Vec<_>>();
    let mut emitter = Emitter::for_schema(schema);
    emitter.write_for(None);
    emit_records(&mut emitter, std::slice::from_ref(record), schema);
    let mut data_bytes = Vec::new();
    emitter
        .write_data(&mut data_bytes)
        .map_err(|e| e.to_string())?;
    let data_text = String::from_utf8(data_bytes).map_err(|e| e.to_string())?;
    let line_refs: Vec<&str> = data_text.lines().collect();
    let bytes = wrap_step(schema.file_schema(), &line_refs);
    Ok((bytes, losses))
}

fn decode_step(bytes: &[u8]) -> (CadIr, Vec<String>) {
    let codec = StepCodec::default();
    let result = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode STEP bytes");
    let losses = result
        .report()
        .losses
        .iter()
        .map(|l| format!("{}: {}", l.code.local_code(), l.message))
        .collect::<Vec<_>>();
    (result.ir().clone(), losses)
}

fn load_laminates(ir: &CadIr) -> Vec<StepLaminateRecord> {
    let Some(arena) = ir
        .native
        .namespace_any("step")
        .and_then(|ns| ns.arenas().get(LAMINATE_ARENA))
    else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|v| {
                    cadmpeg_core::serde_erase::json::from_value::<StepLaminateRecord>(v).ok()
                })
        })
        .collect()
}

fn build_acceptance_record() -> StepLaminateRecord {
    let frame = StepLaminateLocalFrame {
        frame_id: "MAT_FRAME_0".to_owned(),
        origin_mm: [0.0, 0.0, 0.0],
        ref_axis: [1.0, 0.0, 0.0],
        stack_direction: [0.0, 0.0, 1.0],
    };
    let make_ply = |id: &str, angle: f64| StepLaminatePly {
        ply_id: id.to_owned(),
        name: id.to_owned(),
        orientation_deg: angle,
        thickness_mm: 0.125,
        material_ref: Some("CF_PREPREG_125".to_owned()),
        orientation_frame_id: Some("MAT_FRAME_0".to_owned()),
        stock_ref: Some("ROLL_CF_125".to_owned()),
        boundary_ref: Some("PANEL_BOUND".to_owned()),
        support_surface_ref: Some("MOLD_SURF_1".to_owned()),
        applied_area_mm2: Some(100.0),
        material_usage_kg: Some(0.02),
    };
    let plies = vec![
        make_ply("PLY_1", 0.0),
        make_ply("PLY_2", 45.0),
        make_ply("PLY_3", -45.0),
        make_ply("PLY_4", 90.0),
    ];
    let sequences = vec![
        StepLaminateSequence {
            sequence_id: "SEQ_1".to_owned(),
            order_index: 0,
            constituent_ids: vec!["PLY_1".to_owned()],
        },
        StepLaminateSequence {
            sequence_id: "SEQ_2".to_owned(),
            order_index: 1,
            constituent_ids: vec!["PLY_2".to_owned()],
        },
        StepLaminateSequence {
            sequence_id: "SEQ_3".to_owned(),
            order_index: 2,
            constituent_ids: vec!["PLY_3".to_owned()],
        },
        StepLaminateSequence {
            sequence_id: "SEQ_4".to_owned(),
            order_index: 3,
            constituent_ids: vec!["PLY_4".to_owned()],
        },
    ];
    let occurrences = vec![
        StepLaminateOccurrence {
            occurrence_id: "PANEL_OCC_1".to_owned(),
            panel_id: "PANEL_DEF".to_owned(),
            transform: mat4_identity(),
        },
        StepLaminateOccurrence {
            occurrence_id: "PANEL_OCC_2".to_owned(),
            panel_id: "PANEL_DEF".to_owned(),
            transform: mat4_translate_rot_z(0.0, 0.0, 0.0, 90.0),
        },
    ];
    let mut rec = StepLaminateRecord {
        id: laminate_identity("panel_acceptance"),
        scope: "panel_acceptance".to_owned(),
        panel_id: "PANEL_DEF".to_owned(),
        panel_name: "PANEL".to_owned(),
        source_revision: Some("rev_A".to_owned()),
        local_frame: Some(frame),
        sequences,
        plies,
        cores: Vec::new(),
        ply_pieces: Vec::new(),
        zones: Vec::new(),
        occurrences,
        instructions: Vec::new(),
        validation_properties: Some(StepLaminateValidationProperties {
            total_thickness_mm: Some(0.5),
            ply_count: Some(4),
            core_count: Some(0),
            ply_piece_count: Some(0),
            applied_area_mm2: Some(400.0),
            material_usage_kg: Some(0.08),
            declared_edition: Some("AP242-E4".to_owned()),
        }),
        diagnostics: Vec::new(),
    };
    canonicalize_record(&mut rec);
    rec
}

fn acceptance_assembly_part21(reverse_data: bool) -> Vec<u8> {
    let mut data_lines = vec![
        "#1=APPLICATION_CONTEXT('mechanical design');",
        "#2=PRODUCT_CONTEXT('',#1,'mechanical');",
        "#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');",
        "#4=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));",
        "#5=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));",
        "#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#4,#5)) REPRESENTATION_CONTEXT('model','3D'));",
        "#7=CARTESIAN_POINT('',(0.,0.,0.));",
        "#8=DIRECTION('',(0.,0.,1.));",
        "#9=DIRECTION('',(1.,0.,0.));",
        "#10=AXIS2_PLACEMENT_3D('',#7,#8,#9);",
        "#11=DIRECTION('',(0.,1.,0.));",
        "#12=AXIS2_PLACEMENT_3D('',#7,#8,#11);",
        "#20=PRODUCT('ASM','ASM','',(#2));",
        "#21=PRODUCT_DEFINITION_FORMATION('','',#20);",
        "#22=PRODUCT_DEFINITION('','',#21,#3);",
        "#30=PRODUCT('PANEL','PANEL','',(#2));",
        "#31=PRODUCT_DEFINITION_FORMATION('','',#30);",
        "#32=PRODUCT_DEFINITION('','',#31,#3);",
        "#33=PRODUCT_RELATED_PRODUCT_CATEGORY('ply_laminate','',(#30));",
        "#34=PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#30,#40));",
        "#40=PRODUCT('ply','ply','',(#2));",
        "#41=PRODUCT_DEFINITION_FORMATION('','',#40);",
        "#42=PRODUCT_DEFINITION('','',#41,#3);",
        "#50=PRODUCT('PLY_1','PLY_1','',(#2));",
        "#51=PRODUCT_DEFINITION_FORMATION('','',#50);",
        "#52=PRODUCT_DEFINITION('','',#51,#3);",
        "#53=PRODUCT('PLY_2','PLY_2','',(#2));",
        "#54=PRODUCT_DEFINITION_FORMATION('','',#53);",
        "#55=PRODUCT_DEFINITION('','',#54,#3);",
        "#56=PRODUCT('PLY_3','PLY_3','',(#2));",
        "#57=PRODUCT_DEFINITION_FORMATION('','',#56);",
        "#58=PRODUCT_DEFINITION('','',#57,#3);",
        "#59=PRODUCT('PLY_4','PLY_4','',(#2));",
        "#60=PRODUCT_DEFINITION_FORMATION('','',#59);",
        "#61=PRODUCT_DEFINITION('','',#60,#3);",
        "#62=PRODUCT_RELATED_PRODUCT_CATEGORY('ply','',(#50,#53,#56,#59));",
        "#63=PRODUCT('ROLL_CF_125','ROLL_CF_125','',(#2));",
        "#64=PRODUCT_DEFINITION_FORMATION('','',#63);",
        "#65=PRODUCT_DEFINITION('','',#64,#3);",
        "#66=MAKE_FROM_USAGE_OPTION('','','',#52,#65,1,'',$);",
        "#70=PLY_LAMINATE_TABLE('LAM_TABLE','',#31,#3);",
        "#71=PLY_LAMINATE_SEQUENCE_DEFINITION('SEQ_1','',#31,#3);",
        "#72=PLY_LAMINATE_SEQUENCE_DEFINITION('SEQ_2','',#31,#3);",
        "#73=PLY_LAMINATE_SEQUENCE_DEFINITION('SEQ_3','',#31,#3);",
        "#74=PLY_LAMINATE_SEQUENCE_DEFINITION('SEQ_4','',#31,#3);",
        "#80=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_t_s1','','',#70,#71,$);",
        "#81=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_s1_s2','','',#71,#72,$);",
        "#82=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_s2_s3','','',#72,#73,$);",
        "#83=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_s3_s4','','',#73,#74,$);",
        "#84=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_s1_p1','','',#71,#52,$);",
        "#85=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_s2_p2','','',#72,#55,$);",
        "#86=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_s3_p3','','',#73,#58,$);",
        "#87=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u_s4_p4','','',#74,#61,$);",
        "#90=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ_panel_1','','',#22,#32,$);",
        "#91=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ_panel_2','','',#22,#32,$);",
        "#92=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ_fastener','','',#22,#42,$);",
        "#100=SHAPE_REPRESENTATION('panel_rep',(#10),#6);",
        "#101=PRODUCT_DEFINITION_SHAPE('','',#32);",
        "#102=SHAPE_DEFINITION_REPRESENTATION(#101,#100);",
        "#103=REPRESENTATION_MAP(#10,#100);",
        "#104=MAPPED_ITEM('m1',#103,#10);",
        "#105=SHAPE_REPRESENTATION('p1',(#104),#6);",
        "#106=PRODUCT_DEFINITION_SHAPE('','',#90);",
        "#107=SHAPE_DEFINITION_REPRESENTATION(#106,#105);",
        "#108=MAPPED_ITEM('m2',#103,#12);",
        "#109=SHAPE_REPRESENTATION('p2',(#108),#6);",
        "#110=PRODUCT_DEFINITION_SHAPE('','',#91);",
        "#111=SHAPE_DEFINITION_REPRESENTATION(#110,#109);",
    ];
    if reverse_data {
        data_lines.reverse();
    }
    wrap_step(StepSchema::Ap242Edition3.file_schema(), &data_lines)
}

fn part_numbers(ir: &CadIr) -> Vec<&str> {
    let mut names = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| definition.part_number.as_deref())
        .collect::<Vec<_>>();
    names.sort_unstable();
    names
}

#[test]
fn acceptance_model_separates_layup_from_assembly_and_keeps_fastener_named_ply() {
    let bytes = acceptance_assembly_part21(false);
    let (ir, _losses) = decode_step(&bytes);
    crate::test_support::assert_valid(&ir);

    // One panel definition, assembly root, and the real fastener named "ply".
    // Plies PLY_1..PLY_4 and stock ROLL_CF_125 do NOT inflate assembly products!
    assert_eq!(part_numbers(&ir), vec!["ASM", "PANEL", "ply"]);
    let asm = ir
        .model
        .product_definitions
        .iter()
        .find(|p| p.part_number.as_deref() == Some("ASM"))
        .expect("ASM product");
    assert_eq!(asm.occurrences.len(), 3);

    let laminates = load_laminates(&ir);
    assert_eq!(laminates.len(), 1);
    let lam = &laminates[0];
    assert_eq!(lam.plies.len(), 4);
    assert_eq!(
        lam.sequences
            .iter()
            .map(|s| s.sequence_id.as_str())
            .collect::<Vec<_>>(),
        vec!["SEQ_1", "SEQ_2", "SEQ_3", "SEQ_4"]
    );
}

#[test]
fn reordering_source_records_has_no_effect_on_canonical_laminate_stack() {
    let (fwd, _) = decode_step(&acceptance_assembly_part21(false));
    let (rev, _) = decode_step(&acceptance_assembly_part21(true));
    assert_eq!(load_laminates(&fwd), load_laminates(&rev));
}

#[test]
fn swap_middle_plies_export_without_source_and_reread_preserves_thickness_and_frame() {
    let mut rec = build_acceptance_record();
    assert_eq!(
        signed_orientation_sequence(&rec),
        vec![0.0, 45.0, -45.0, 90.0]
    );
    assert!(approx_eq(compute_nominal_thickness_mm(&rec), 0.5));

    swap_sequence_positions(&mut rec, 1, 2).expect("swap middle plies");
    assert_eq!(
        signed_orientation_sequence(&rec),
        vec![0.0, -45.0, 45.0, 90.0]
    );
    assert!(approx_eq(compute_nominal_thickness_mm(&rec), 0.5));
    assert!(validate_laminate(&rec).is_empty());

    // Export without original STEP source to AP242-E3 and re-read.
    let (exported, export_losses) = emit_part21(
        &rec,
        StepSchema::Ap242Edition3,
        LaminateExportPolicy::BestEffort,
    )
    .expect("export edited laminate without source");
    assert!(export_losses.is_empty(), "{export_losses:?}");

    let (redecoded, _) = decode_step(&exported);
    crate::test_support::assert_valid(&redecoded);

    let re_lams = load_laminates(&redecoded);
    assert_eq!(re_lams.len(), 1);
    let re = &re_lams[0];
    assert_eq!(
        signed_orientation_sequence(re),
        vec![0.0, -45.0, 45.0, 90.0]
    );
    assert!(approx_eq(compute_nominal_thickness_mm(re), 0.5));
    let frame = re.local_frame.as_ref().expect("local frame preserved");
    assert_eq!(frame.frame_id, "MAT_FRAME_0");
    assert!(approx_vec3(frame.ref_axis, [1.0, 0.0, 0.0]));
    assert!(approx_vec3(frame.stack_direction, [0.0, 0.0, 1.0]));

    // Also exercise full StepCodec plan -> write_to -> decode round-trip without source fidelity!
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(&exported), &DecodeOptions::default())
        .expect("decode for codec round-trip");
    let writer = StepCodec {
        options: StepWriteOptions {
            product_name: "laminate_test".to_owned(),
            laminate_policy: LaminateExportPolicy::BestEffort,
            ..StepWriteOptions::default()
        },
    };
    let descriptor = StepSchema::Ap242Edition3.descriptor();
    let req = TargetRequest::Explicit(descriptor.id.as_str());
    let plan = writer
        .plan(EncodeInput::new(decoded.ir(), None).with_target(req))
        .expect("plan AP242-E3 round-trip without source");
    let mut codec_bytes = Vec::new();
    plan.write_to(&mut codec_bytes).expect("write codec STEP");
    let (codec_re, _) = decode_step(&codec_bytes);
    assert_eq!(
        signed_orientation_sequence(&load_laminates(&codec_re)[0]),
        vec![0.0, -45.0, 45.0, 90.0]
    );
}

#[test]
fn drop_off_zone_and_missing_material_or_frame_identify_affected_layer() {
    let mut rec = build_acceptance_record();
    let zone = StepLaminateZone {
        zone_id: "ZONE_DROP_1".to_owned(),
        name: "DROP_ONE_PLY".to_owned(),
        active_ply_ids: vec![
            "PLY_1".to_owned(),
            "PLY_2".to_owned(),
            "PLY_3".to_owned(),
            "PLY_4".to_owned(),
        ],
        dropped_ply_ids: vec!["PLY_4".to_owned()],
        stack_direction: [0.0, 0.0, 1.0],
        boundary_ref: Some("DROP_BOUND_1".to_owned()),
        material_ref: Some("CF_PREPREG_125".to_owned()),
        support_surface_ref: Some("MOLD_SURF_1".to_owned()),
        nominal_thickness_mm: Some(0.375),
    };
    assert!(approx_eq(compute_zone_thickness_mm(&rec, &zone), 0.375));
    rec.zones.push(zone);
    assert!(validate_laminate(&rec).is_empty());

    // Round-trip the drop-off zone and confirm boundary, stack direction,
    // material, support surface link, and nominal thickness survive.
    let (zone_bytes, zone_losses) = emit_part21(
        &rec,
        StepSchema::Ap242Edition3,
        LaminateExportPolicy::BestEffort,
    )
    .expect("export drop-off zone");
    assert!(zone_losses.is_empty(), "{zone_losses:?}");
    let (zone_ir, _) = decode_step(&zone_bytes);
    let zone_re = &load_laminates(&zone_ir)[0];
    assert_eq!(zone_re.zones.len(), 1);
    let zr = &zone_re.zones[0];
    assert_eq!(zr.boundary_ref.as_deref(), Some("DROP_BOUND_1"));
    assert!(approx_vec3(zr.stack_direction, [0.0, 0.0, 1.0]));
    assert_eq!(zr.material_ref.as_deref(), Some("CF_PREPREG_125"));
    assert_eq!(zr.support_surface_ref.as_deref(), Some("MOLD_SURF_1"));
    assert!(approx_eq(compute_zone_thickness_mm(zone_re, zr), 0.375));
    assert_eq!(zr.dropped_ply_ids, vec!["PLY_4"]);

    // Remove material from PLY_2 and frame from PLY_3.
    rec.plies
        .iter_mut()
        .find(|p| p.ply_id == "PLY_2")
        .unwrap()
        .material_ref = None;
    rec.plies
        .iter_mut()
        .find(|p| p.ply_id == "PLY_3")
        .unwrap()
        .orientation_frame_id = None;

    let diags = validate_laminate(&rec);
    assert!(diags
        .iter()
        .any(|d| d.code == "laminate.missing-material" && d.affected_object == "ply:PLY_2"));
    assert!(diags
        .iter()
        .any(|d| d.code == "laminate.missing-frame" && d.affected_object == "ply:PLY_3"));
}

#[test]
fn core_ply_pieces_validation_properties_and_earlier_edition_reductions() {
    let mut rec = build_acceptance_record();
    rec.cores.push(StepLaminateCore {
        core_id: "CORE_1".to_owned(),
        name: "HONEYCOMB_CORE".to_owned(),
        thickness_mm: 5.0,
        material_ref: Some("NOMEX_HEX".to_owned()),
        density_kg_m3: Some(48.0),
        cell_size_mm: Some(3.2),
        applied_area_mm2: Some(100.0),
        material_usage_kg: Some(0.024),
    });
    rec.sequences.push(StepLaminateSequence {
        sequence_id: "SEQ_CORE".to_owned(),
        order_index: 4,
        constituent_ids: vec!["CORE_1".to_owned()],
    });
    rec.ply_pieces.push(StepLaminatePlyPiece {
        piece_id: "PIECE_1A".to_owned(),
        parent_ply_id: "PLY_1".to_owned(),
        boundary_ref: Some("BOUND_1A".to_owned()),
        applied_area_mm2: Some(50.0),
        material_usage_kg: Some(0.01),
    });
    let computed = compute_validation_properties(&rec);
    assert!(approx_eq(computed.total_thickness_mm.unwrap(), 5.5));
    assert_eq!(computed.ply_count, Some(4));
    assert_eq!(computed.core_count, Some(1));
    assert_eq!(computed.ply_piece_count, Some(1));
    assert!(approx_eq(computed.applied_area_mm2.unwrap(), 500.0));
    assert!(approx_eq(computed.material_usage_kg.unwrap(), 0.104));

    // Stale declared validation properties (0.5 mm) must trigger mismatch detection.
    let mismatch_diags = validate_laminate(&rec);
    assert!(mismatch_diags
        .iter()
        .any(|d| d.code == "laminate.validation-mismatch"));

    // Update declared validation properties to match and export to AP214.
    rec.validation_properties = Some(computed);
    let (_, losses) = emit_part21(&rec, StepSchema::Ap214, LaminateExportPolicy::BestEffort)
        .expect("AP214 best-effort export");
    assert!(losses
        .iter()
        .any(|l| l.contains("laminate.schema-unavailable")
            && l.contains("core:CORE_1")
            && l.contains("piece:PIECE_1A")));
    assert!(losses
        .iter()
        .any(|l| l.contains("laminate.property-reduced")));

    let refuse_err = emit_part21(&rec, StepSchema::Ap214, LaminateExportPolicy::RefuseLossy)
        .expect_err("AP214 RefuseLossy must reject lossy laminate export");
    assert!(
        refuse_err.contains("refusing lossy export") && refuse_err.contains("CORE_1"),
        "unexpected refuse error: {refuse_err}"
    );
}

#[test]
fn e4_point_line_area_instructions_transform_edit_delete_q_and_edition_losses() {
    let mut rec = build_acceptance_record();
    // Add overlapping plies P and Q.
    for id in ["P", "Q"] {
        rec.plies.push(StepLaminatePly {
            ply_id: id.to_owned(),
            name: id.to_owned(),
            orientation_deg: 0.0,
            thickness_mm: 0.125,
            material_ref: Some("CF_PREPREG_125".to_owned()),
            orientation_frame_id: Some("MAT_FRAME_0".to_owned()),
            stock_ref: None,
            boundary_ref: Some("OVERLAP_BOUND".to_owned()),
            support_surface_ref: Some("MOLD_SURF_1".to_owned()),
            applied_area_mm2: Some(100.0),
            material_usage_kg: Some(0.02),
        });
    }
    rec.validation_properties = None;

    let pt_inst = StepLaminateInstruction {
        instruction_id: "INST_PT_CORE".to_owned(),
        kind: StepLaminateInstructionKind::Point,
        step_entity: "POINT_ZONE_GIVEN_BY_POINT".to_owned(),
        scope: StepLaminateInstructionScope::Ply,
        target_ply_id: Some("Q".to_owned()),
        target_zone_id: None,
        occurrence_id: Some("PANEL_OCC_2".to_owned()),
        revision: "rev_1".to_owned(),
        geometry: StepLaminateInstructionGeometry::Point {
            coords_mm: [1.0, 1.0, 0.0],
        },
        parameters: BTreeMap::from([("spec_kind".to_owned(), "core_sample".to_owned())]),
        from_native_e4_entity: false,
    };
    let line_inst = StepLaminateInstruction {
        instruction_id: "INST_LINE_GUIDE".to_owned(),
        kind: StepLaminateInstructionKind::Line,
        step_entity: "GUIDE_CURVE".to_owned(),
        scope: StepLaminateInstructionScope::Ply,
        target_ply_id: Some("Q".to_owned()),
        target_zone_id: None,
        occurrence_id: Some("PANEL_OCC_2".to_owned()),
        revision: "rev_1".to_owned(),
        geometry: StepLaminateInstructionGeometry::Line {
            start_mm: [0.0, 0.0, 0.0],
            end_mm: [4.0, 0.0, 0.0],
        },
        parameters: BTreeMap::new(),
        from_native_e4_entity: false,
    };
    let area_inst = StepLaminateInstruction {
        instruction_id: "INST_AREA_TOL".to_owned(),
        kind: StepLaminateInstructionKind::Area,
        step_entity: "FIBRE_ORIENTATION_TOLERANCE_REGION".to_owned(),
        scope: StepLaminateInstructionScope::Ply,
        target_ply_id: Some("Q".to_owned()),
        target_zone_id: None,
        occurrence_id: Some("PANEL_OCC_2".to_owned()),
        revision: "rev_1".to_owned(),
        geometry: StepLaminateInstructionGeometry::Area {
            origin_mm: [0.0, 0.0, 0.0],
            width_mm: 4.0,
            height_mm: 3.0,
            area_mm2: 12.0,
        },
        parameters: BTreeMap::from([("tol_deg".to_owned(), "2.0".to_owned())]),
        from_native_e4_entity: false,
    };

    // Rotate +90° about local origin: (1,1)->(-1,1), (0,0)->(4,0) becomes (0,0)->(0,4), area=12 mm².
    let rot90 = mat4_translate_rot_z(0.0, 0.0, 0.0, 90.0);
    match transform_instruction_to_assembly(&pt_inst, &rot90) {
        TransformedInstructionExtent::Point { assembly_mm } => {
            assert!(approx_vec3(assembly_mm, [-1.0, 1.0, 0.0]));
        }
        other => panic!("expected point, got {other:?}"),
    }
    match transform_instruction_to_assembly(&line_inst, &rot90) {
        TransformedInstructionExtent::Line {
            start_mm,
            end_mm,
            length_mm,
        } => {
            assert!(approx_vec3(start_mm, [0.0, 0.0, 0.0]));
            assert!(approx_vec3(end_mm, [0.0, 4.0, 0.0]));
            assert!(approx_eq(length_mm, 4.0));
        }
        other => panic!("expected line, got {other:?}"),
    }
    match transform_instruction_to_assembly(&area_inst, &rot90) {
        TransformedInstructionExtent::Area { area_mm2, .. } => {
            assert!(approx_eq(area_mm2, 12.0));
        }
        other => panic!("expected area, got {other:?}"),
    }

    // Edit ONLY the regional specification (revision + tol_deg), export without source, re-read.
    let mut edited_area = area_inst.clone();
    edited_area.revision = "rev_2".to_owned();
    edited_area
        .parameters
        .insert("tol_deg".to_owned(), "1.5".to_owned());
    rec.instructions = vec![pt_inst, line_inst, edited_area.clone()];
    canonicalize_record(&mut rec);
    assert!(validate_laminate(&rec).is_empty());

    let (exported, export_losses) = emit_part21(
        &rec,
        StepSchema::Ap242Edition3,
        LaminateExportPolicy::BestEffort,
    )
    .expect("export to E3 with named instruction reductions");
    // Must name every E4 instruction reduced before any widening.
    for id in ["INST_PT_CORE", "INST_LINE_GUIDE", "INST_AREA_TOL"] {
        assert!(export_losses
            .iter()
            .any(|l| l.contains("laminate.instruction-reduced") && l.contains(id)));
    }
    let exported_text = String::from_utf8_lossy(&exported);
    assert!(!exported_text.contains("POINT_ZONE_GIVEN_BY_POINT("));
    assert!(!exported_text.contains("GUIDE_CURVE("));
    assert!(!exported_text.contains("FIBRE_ORIENTATION_TOLERANCE_REGION("));

    // RefuseLossy rejects exporting E4 instructions to AP242-E3.
    let e3_refuse_err = emit_part21(
        &rec,
        StepSchema::Ap242Edition3,
        LaminateExportPolicy::RefuseLossy,
    )
    .expect_err("AP242-E3 RefuseLossy must reject lossy E4 instruction export");
    assert!(
        e3_refuse_err.contains("refusing lossy export") && e3_refuse_err.contains("INST_AREA_TOL"),
        "unexpected refuse error: {e3_refuse_err}"
    );

    // Re-read and compare shape, assignment, scope, revision, measured extent independently.
    let (redecoded, _) = decode_step(&exported);
    let re = &load_laminates(&redecoded)[0];
    let re_area = re
        .instructions
        .iter()
        .find(|i| i.instruction_id == "INST_AREA_TOL")
        .expect("round-tripped area instruction");
    let cmp_orig = compare_instructions(&area_inst, re_area);
    assert!(cmp_orig.shape.is_equal());
    assert!(cmp_orig.assignment.is_equal());
    assert!(cmp_orig.scope.is_equal());
    assert!(!cmp_orig.revision.is_equal());
    assert!(cmp_orig.measured_extent.is_equal());

    let cmp_edited = compare_instructions(&edited_area, re_area);
    assert!(cmp_edited.shape.is_equal());
    assert!(cmp_edited.assignment.is_equal());
    assert!(cmp_edited.scope.is_equal());
    assert!(cmp_edited.revision.is_equal());
    assert!(cmp_edited.measured_extent.is_equal());
    assert_eq!(
        re_area.parameters.get("tol_deg").map(String::as_str),
        Some("1.5")
    );

    // Delete Q with overlapping P still present -> unresolved instruction on Q!
    let mut deleted = rec.clone();
    delete_ply(&mut deleted, "Q").expect("delete ply Q");
    assert!(deleted.plies.iter().any(|p| p.ply_id == "P"));
    let del_diags = validate_laminate(&deleted);
    for id in ["INST_PT_CORE", "INST_LINE_GUIDE", "INST_AREA_TOL"] {
        assert!(del_diags.iter().any(|d| {
            d.code == "laminate.unresolved-instruction"
                && d.affected_object == format!("instruction:{id}")
                && d.message.contains("missing ply 'Q'")
        }));
    }

    // Unsupported placement reports laminate.unsupported-placement without widening.
    let mut bad_occ = rec;
    bad_occ.instructions[0].occurrence_id = Some("NON_EXISTENT_OCC".to_owned());
    let occ_diags = validate_laminate(&bad_occ);
    assert!(occ_diags
        .iter()
        .any(|d| d.code == "laminate.unsupported-placement"));
}

#[test]
fn standalone_ap242_validation_enforces_e4_only_composite_instructions() {
    let make_e4_file = |oid: &str| {
        let schema = format!("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ {oid} }}");
        wrap_step(
            &schema,
            &[
                "#1=CARTESIAN_POINT('pt',(1.,1.,0.));",
                "#2=POINT_ZONE_GIVEN_BY_POINT('INST_PT','Q',#1);",
                "#3=CARTESIAN_POINT('p0',(0.,0.,0.));",
                "#4=CARTESIAN_POINT('p1',(4.,0.,0.));",
                "#5=GUIDE_CURVE('INST_LINE','Q',#3,#4);",
                "#6=FIBRE_ORIENTATION_TOLERANCE_REGION('INST_AREA','Q',#3,4.,3.);",
            ],
        )
    };

    for (edition, oid, expect_schema_mismatch) in [
        (Ap242Edition::E1, "1 0 10303 442 1 1 4", true),
        (Ap242Edition::E2, "1 0 10303 442 3 1 4", true),
        (Ap242Edition::E3, "1 0 10303 442 4 1 4", true),
        (Ap242Edition::E4, "1 0 10303 442 7 1 4", false),
    ] {
        let bytes = make_e4_file(oid);
        let report =
            validate_part21_bytes(&bytes, &ValidationRequest::new("e4_laminate.stp", None));
        assert_eq!(report.selected_edition, Some(edition));
        let expected_rule = format!("{}::laminate_stack_and_instructions", edition.label());
        let rule_findings = report
            .findings
            .iter()
            .filter(|f| f.applicable_rule == expected_rule)
            .collect::<Vec<_>>();
        let has_mismatch = rule_findings.iter().any(|f| {
            f.result == RuleOutcome::Fail
                && f.affected_instance_path
                    .contains("laminate.schema-mismatch")
        });
        assert_eq!(
            has_mismatch,
            expect_schema_mismatch,
            "unexpected schema-mismatch result for {}",
            edition.label()
        );
    }

    // Non-composite assembly reports EmptyPopulation and no native laminate arena.
    let plain = wrap_step(
        StepSchema::Ap242Edition3.file_schema(),
        &[
            "#1=APPLICATION_CONTEXT('mechanical design');",
            "#2=PRODUCT_CONTEXT('',#1,'mechanical');",
            "#3=PRODUCT('BOLT','BOLT','',(#2));",
        ],
    );
    let (plain_ir, _) = decode_step(&plain);
    assert!(load_laminates(&plain_ir).is_empty());
    let plain_report = validate_part21_bytes(&plain, &ValidationRequest::new("plain.stp", None));
    assert!(plain_report.findings.iter().any(|f| {
        f.applicable_rule == "AP242-E3::laminate_stack_and_instructions"
            && f.result == RuleOutcome::EmptyPopulation
    }));
}
