// SPDX-License-Identifier: Apache-2.0
//! Integration tests for AP242 locally refined splines (`LOCAL_B_SPLINE`,
//! `LOCALLY_REFINED_SPLINE_{CURVE,SURFACE,VOLUME}`, and their rational
//! subtypes) covering independent evaluation oracles, edit/renumber
//! round-trips, invalid-item isolation, edition validation, and E1 loss
//! boundaries.

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};

use crate::export::locally_refined::load_records;
use crate::locally_refined::{LocallyRefinedKind, StepLocallyRefinedSplineRecord};
use crate::native::LOCALLY_REFINED_SPLINES_ARENA;
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, Ap242Edition, RuleOutcome, ValidationRequest,
};
use crate::test_support::exchange::decode_source;
use crate::{StepCodec, StepSchema, StepWriteOptions};

fn wrap_step(schema: &str, data: &str) -> Vec<u8> {
    format!(
        "ISO-10303-21;\n\
HEADER;\n\
FILE_DESCRIPTION(('local spline test'),'2;1');\n\
FILE_NAME('test.stp','1970-01-01T00:00:00',(''),(''),'cadmpeg','','');\n\
FILE_SCHEMA(('{schema}'));\n\
ENDSEC;\n\
DATA;\n\
#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
#3=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n\
#4=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#1,'distance_accuracy_value','confusion accuracy');\n\
#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#4))GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('Context #1','3D Context with UNIT and UNCERTAINTY'));\n\
{data}\n\
ENDSEC;\n\
END-ISO-10303-21;\n"
    )
    .into_bytes()
}

fn e3_schema() -> &'static str {
    StepSchema::Ap242Edition3.file_schema()
}

fn e2_schema() -> &'static str {
    StepSchema::Ap242Edition2.file_schema()
}

fn e1_schema() -> &'static str {
    StepSchema::Ap242Edition1.file_schema()
}

fn e4_schema() -> &'static str {
    Ap242Edition::E4.file_schema_identifier()
}

fn extract_local_splines(ir: &cadmpeg_ir::CadIr) -> Vec<StepLocallyRefinedSplineRecord> {
    load_records(ir.native.namespace_any("step"))
}

fn export_with_schema(
    ir: &cadmpeg_ir::CadIr,
    schema: StepSchema,
    options: StepWriteOptions,
) -> Result<(Vec<u8>, Vec<cadmpeg_ir::report::loss::LossNote>), EncodeError> {
    let codec = StepCodec { options };
    let target = schema.id();
    let plan = codec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(target.as_str())))?;
    let mut bytes = Vec::new();
    let export = plan.write_to(&mut bytes)?;
    Ok((bytes, export.losses.clone()))
}

fn unit_square_surface_data(z11: f64, w11: f64, weight_scale: f64) -> String {
    let w0 = 1.0 * weight_scale;
    let w1 = 1.0 * weight_scale;
    let w2 = 1.0 * weight_scale;
    let w3 = w11 * weight_scale;
    format!(
        "#10=CARTESIAN_POINT('p00',(0.,0.,0.));\n\
#11=CARTESIAN_POINT('p10',(10.,0.,0.));\n\
#12=CARTESIAN_POINT('p01',(0.,8.,0.));\n\
#13=CARTESIAN_POINT('p11',(10.,8.,{z11}.));\n\
#20=LOCAL_B_SPLINE('u0',1,(1,2),(2,1));\n\
#21=LOCAL_B_SPLINE('u1',1,(1,2),(1,2));\n\
#22=LOCAL_B_SPLINE('v0',1,(1,2),(2,1));\n\
#23=LOCAL_B_SPLINE('v1',1,(1,2),(1,2));\n\
#30=(BOUNDED_SURFACE() GEOMETRIC_REPRESENTATION_ITEM() LOCALLY_REFINED_SPLINE_SURFACE((#20,#21,#20,#21),(#22,#22,#23,#23),(0.,1.),(0.,1.),(#10,#11,#12,#13),(1.,1.,1.,1.),.INDEPENDENT.,.LR_B_SPLINE.,.F.,.F.,.F.,((0.,1.),(0.,1.))) RATIONAL_LOCALLY_REFINED_SPLINE_SURFACE(({w0}.,{w1}.,{w2}.,{w3}.)) REPRESENTATION_ITEM('patch') SURFACE());\n\
#40=GEOMETRIC_SET('gs',(#30));\n\
#50=SHAPE_REPRESENTATION('sr',(#40),#5);"
    )
}

fn assert_pt_close(actual: [f64; 3], expected: [f64; 3], tol: f64, label: &str) {
    for i in 0..3 {
        assert!(
            (actual[i] - expected[i]).abs() <= tol,
            "{label} axis {i}: expected {}, got {}",
            expected[i],
            actual[i]
        );
    }
}

#[test]
fn surface_oracles_pole_edit_weight_edit_and_uniform_weight_invariance() {
    // 1. Flat unit square S(u,v) = (10u, 8v, 0).
    let flat_bytes = wrap_step(e3_schema(), &unit_square_surface_data(0.0, 1.0, 1.0));
    let flat_decoded = decode_source(flat_bytes);
    let flat_splines = extract_local_splines(flat_decoded.ir());
    assert_eq!(flat_splines.len(), 1);
    let flat = &flat_splines[0];
    assert_eq!(flat.kind, LocallyRefinedKind::Surface);
    assert!(flat.validate().is_empty());
    assert_pt_close(
        flat.eval_surface(0.5, 0.5).unwrap(),
        [5.0, 4.0, 0.0],
        1.0e-12,
        "flat centre",
    );

    // Move only pole (1,1) to z = 4 mm => z = 4uv.
    let bent_bytes = wrap_step(e3_schema(), &unit_square_surface_data(4.0, 1.0, 1.0));
    let bent_decoded = decode_source(bent_bytes);
    let bent = &extract_local_splines(bent_decoded.ir())[0];
    assert_pt_close(
        bent.eval_surface(0.5, 0.5).unwrap(),
        [5.0, 4.0, 1.0],
        1.0e-12,
        "bent centre",
    );
    assert_pt_close(
        bent.eval_surface(0.25, 0.5).unwrap(),
        [2.5, 4.0, 0.5],
        1.0e-12,
        "bent (0.25, 0.5)",
    );

    // 2. Double only (1,1) weight => z = 8uv / (1 + uv), 1.6 mm at centre.
    let weighted_bytes = wrap_step(e3_schema(), &unit_square_surface_data(4.0, 2.0, 1.0));
    let weighted_decoded = decode_source(weighted_bytes);
    let weighted = &extract_local_splines(weighted_decoded.ir())[0];
    let c = weighted.eval_surface(0.5, 0.5).unwrap();
    assert!(
        (c[2] - 1.6).abs() <= 1.0e-12,
        "expected z=1.6, got {}",
        c[2]
    );

    // Scaling ALL weights by 3 leaves every point unchanged.
    let scaled_bytes = wrap_step(e3_schema(), &unit_square_surface_data(4.0, 2.0, 3.0));
    let scaled_decoded = decode_source(scaled_bytes);
    let scaled = &extract_local_splines(scaled_decoded.ir())[0];
    for &(u, v) in &[
        (0.0, 0.0),
        (0.25, 0.5),
        (0.5, 0.5),
        (0.75, 0.25),
        (1.0, 1.0),
    ] {
        assert_pt_close(
            scaled.eval_surface(u, v).unwrap(),
            weighted.eval_surface(u, v).unwrap(),
            1.0e-12,
            "uniform weight scaling invariance",
        );
    }

    // Export (renumbering entities) to E3 and re-read independently.
    let (exported, losses) = export_with_schema(
        weighted_decoded.ir(),
        StepSchema::Ap242Edition3,
        StepWriteOptions::default(),
    )
    .expect("export to E3");
    assert!(
        !losses
            .iter()
            .any(|l| l.code.to_string().contains("locally-refined-spline")),
        "unexpected local spline loss on E3 export: {losses:?}"
    );
    let exported_text = String::from_utf8_lossy(&exported);
    assert!(exported_text.contains("LOCALLY_REFINED_SPLINE_SURFACE"));
    assert!(exported_text.contains("RATIONAL_LOCALLY_REFINED_SPLINE_SURFACE"));
    assert!(exported_text.contains("LOCAL_B_SPLINE"));

    let reread = decode_source(exported);
    let reread_spline = &extract_local_splines(reread.ir())[0];
    assert_eq!(reread_spline.axes, weighted.axes);
    assert_eq!(reread_spline.scaling_factors, weighted.scaling_factors);
    assert_eq!(reread_spline.weights, weighted.weights);
    assert_eq!(reread_spline.spline_type, weighted.spline_type);
    assert_eq!(
        reread_spline.linearly_independent,
        weighted.linearly_independent
    );
    assert_pt_close(
        reread_spline.eval_surface(0.5, 0.5).unwrap(),
        c,
        1.0e-12,
        "re-read weighted centre",
    );
}

#[test]
fn interior_local_support_pole_edit_preserves_exterior_and_trim_association() {
    // 5-point interior-refined patch: 4 corner clamped bases + 1 interior basis
    // supported strictly on [0.25, 0.75] x [0.25, 0.75].
    let data = "\
#10=CARTESIAN_POINT('p00',(0.,0.,0.));\n\
#11=CARTESIAN_POINT('p10',(10.,0.,0.));\n\
#12=CARTESIAN_POINT('p01',(0.,8.,0.));\n\
#13=CARTESIAN_POINT('p11',(10.,8.,0.));\n\
#14=CARTESIAN_POINT('pint',(5.,4.,0.));\n\
#20=LOCAL_B_SPLINE('u0',1,(1,5),(2,1));\n\
#21=LOCAL_B_SPLINE('u1',1,(1,5),(1,2));\n\
#22=LOCAL_B_SPLINE('ui',1,(2,3,4),(1,1,1));\n\
#23=LOCAL_B_SPLINE('v0',1,(1,5),(2,1));\n\
#24=LOCAL_B_SPLINE('v1',1,(1,5),(1,2));\n\
#25=LOCAL_B_SPLINE('vi',1,(2,3,4),(1,1,1));\n\
#30=LOCALLY_REFINED_SPLINE_SURFACE('refined',(#20,#21,#20,#21,#22),(#23,#23,#24,#24,#25),(0.,0.25,0.5,0.75,1.),(0.,0.25,0.5,0.75,1.),(#10,#11,#12,#13,#14),(1.,1.,1.,1.,0.5),.NOT_TESTED.,.HIERARCHICAL_B_SPLINE.,.F.,.F.,.F.,((0.,1.),(0.,1.)));\n\
#60=VERTEX_POINT('v0',#10);\n\
#61=VERTEX_POINT('v1',#11);\n\
#62=VERTEX_POINT('v2',#13);\n\
#63=VERTEX_POINT('v3',#12);\n\
#70=LINE('l0',#10,#71);\n\
#71=VECTOR('vx',#72,1.);\n\
#72=DIRECTION('dx',(1.,0.,0.));\n\
#80=EDGE_CURVE('e0',#60,#61,#70,.T.);\n\
#81=LINE('l1',#11,#82);\n\
#82=VECTOR('vy',#83,1.);\n\
#83=DIRECTION('dy',(0.,1.,0.));\n\
#84=EDGE_CURVE('e1',#61,#62,#81,.T.);\n\
#85=LINE('l2',#12,#71);\n\
#86=EDGE_CURVE('e2',#63,#62,#85,.T.);\n\
#87=LINE('l3',#10,#82);\n\
#88=EDGE_CURVE('e3',#60,#63,#87,.T.);\n\
#90=ORIENTED_EDGE('',*,*,#80,.T.);\n\
#91=ORIENTED_EDGE('',*,*,#84,.T.);\n\
#92=ORIENTED_EDGE('',*,*,#86,.F.);\n\
#93=ORIENTED_EDGE('',*,*,#88,.F.);\n\
#94=EDGE_LOOP('loop',(#90,#91,#92,#93));\n\
#95=FACE_OUTER_BOUND('ob',#94,.T.);\n\
#96=ADVANCED_FACE('lr_face',(#95),#30,.T.);\n\
#97=OPEN_SHELL('sh',(#96));\n\
#98=SHELL_BASED_SURFACE_MODEL('sbsm',(#97));\n\
#99=SHAPE_REPRESENTATION('sr',(#98),#5);";
    let bytes = wrap_step(e3_schema(), data);
    let decoded = decode_source(bytes);
    let ir = decoded.ir();
    let splines = extract_local_splines(ir);
    assert_eq!(splines.len(), 1);
    let spline = &splines[0];
    assert!(spline.validate().is_empty());
    // Must NOT be lowered to tensor-product NURBS because it has an interior local basis.
    assert!(spline.to_exact_nurbs_surface().is_none());
    assert_eq!(spline.associated_faces.len(), 1);

    let support = spline.basis_support(4).expect("interior basis support");
    assert_eq!(support, vec![[0.25, 0.75], [0.25, 0.75]]);
    assert!(spline.is_in_support(4, &[0.5, 0.5]));
    assert!(!spline.is_in_support(4, &[0.1, 0.5]));
    assert!(!spline.is_in_support(4, &[0.75, 0.5])); // right boundary excluded

    // Record samples before moving the interior pole.
    let outside_samples = [(0.1, 0.1), (0.1, 0.5), (0.9, 0.9), (0.75, 0.5), (0.5, 0.8)];
    let before_outside: Vec<[f64; 3]> = outside_samples
        .iter()
        .map(|&(u, v)| spline.eval_surface(u, v).unwrap())
        .collect();
    let before_centre = spline.eval_surface(0.5, 0.5).unwrap();

    // Move only the interior pole z = 0 -> z = 6 mm and export to E2.
    let mut edited_spline = spline.clone();
    edited_spline.control_points[4][2] = 6.0;
    let after_centre = edited_spline.eval_surface(0.5, 0.5).unwrap();
    assert!(after_centre[2] > before_centre[2] + 1.0);
    for (&(u, v), &expected) in outside_samples.iter().zip(&before_outside) {
        assert_pt_close(
            edited_spline.eval_surface(u, v).unwrap(),
            expected,
            1.0e-12,
            "outside local support unchanged",
        );
    }

    // Simulate an external CADIR edit on the native locally refined spline arena.
    let mut edited_ir = ir.clone();
    let mut native_json =
        cadmpeg_core::serde_erase::json::to_value(&edited_ir.native).expect("serialize native");
    let edited_json =
        cadmpeg_core::serde_erase::json::to_value(&edited_spline).expect("serialize edited spline");
    native_json
        .get_mut("step")
        .and_then(|step| step.get_mut(LOCALLY_REFINED_SPLINES_ARENA))
        .and_then(|arr| arr.as_array_mut())
        .expect("step locally_refined_splines array")[0] = edited_json;
    edited_ir.native =
        cadmpeg_core::serde_erase::json::from_value(native_json).expect("deserialize native");

    let (exported, _) = export_with_schema(
        &edited_ir,
        StepSchema::Ap242Edition2,
        StepWriteOptions::default(),
    )
    .expect("export to E2");
    let reread = decode_source(exported);
    let reread_spline = &extract_local_splines(reread.ir())[0];
    assert_eq!(
        reread_spline.basis_support(4),
        Some(vec![[0.25, 0.75], [0.25, 0.75]])
    );
    assert_eq!(reread_spline.scaling_factors[4], 0.5);
    assert_pt_close(
        reread_spline.eval_surface(0.5, 0.5).unwrap(),
        after_centre,
        1.0e-12,
        "re-read edited interior centre",
    );
    assert_eq!(reread_spline.associated_faces.len(), 1);

    // Edit one trim vertex coordinate without changing the local basis support;
    // verify the edited trim and separate PMI target independently.
    let pmi_data = format!(
        "{data}\n\
#200=PRODUCT('lr_part','lr_part','',(#201));\n\
#201=PRODUCT_CONTEXT('',#202,'mechanical');\n\
#202=APPLICATION_CONTEXT('managed model based 3d engineering');\n\
#203=PRODUCT_DEFINITION_FORMATION('1','',#200);\n\
#204=PRODUCT_DEFINITION_CONTEXT('part definition',#202,'design');\n\
#205=PRODUCT_DEFINITION('design','',#203,#204);\n\
#206=PRODUCT_DEFINITION_SHAPE('','',#205);\n\
#207=SHAPE_DEFINITION_REPRESENTATION(#206,#99);\n\
#208=SHAPE_ASPECT('lr_face_aspect','',#206,.T.);\n\
#209=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#208,#99,#96);\n\
#210=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.25),#1);\n\
#211=FLATNESS_TOLERANCE('lr_flat','',#210,#208);"
    );
    let pmi_decoded = decode_source(wrap_step(e3_schema(), &pmi_data));
    let pmi_spline = &extract_local_splines(pmi_decoded.ir())[0];
    assert_eq!(
        pmi_spline.basis_support(4),
        Some(vec![[0.25, 0.75], [0.25, 0.75]])
    );
    assert_eq!(pmi_spline.associated_faces.len(), 1);
    assert_eq!(
        pmi_spline.associated_pmi.len(),
        1,
        "PMI flatness tolerance targeting face must link to locally refined surface"
    );

    // Shift vertex #11 (one trim corner) from (10, 0, 0) to (10, 0.5, 0) without
    // modifying any local basis support entry.
    let trimmed_data = pmi_data.replace(
        "#61=VERTEX_POINT('v1',#11);",
        "#64=CARTESIAN_POINT('v1_trim',(10.,0.5,0.));\n#61=VERTEX_POINT('v1',#64);",
    );
    let trimmed_decoded = decode_source(wrap_step(e3_schema(), &trimmed_data));
    let trimmed_spline = &extract_local_splines(trimmed_decoded.ir())[0];
    assert_eq!(
        trimmed_spline.basis_support(4),
        pmi_spline.basis_support(4),
        "editing a trim must not change local basis support"
    );
    assert_eq!(
        trimmed_spline.associated_pmi.len(),
        1,
        "PMI target must remain linked independently after trim edit"
    );
    let moved_vertex_y = trimmed_decoded
        .ir()
        .geometry
        .points
        .iter()
        .find(|p| {
            (p.position().get().x - 10.0).abs() < 1.0e-9
                && p.position().get().y > 0.25
                && p.position().get().y < 1.0
        })
        .map(|p| p.position().get().y);
    assert_eq!(moved_vertex_y, Some(0.5));
}

#[test]
fn linear_curve_and_trilinear_volume_oracles_and_short_names() {
    // Linear curve 0..10 mm with weights 1 and 3 => midpoint parameter at 7.5 mm.
    // Trilinear volume (u,v,w) -> (10u, 8v, 3w) mm => centre (5, 4, 1.5) mm.
    // Use Part 21 short names LCBSP, RLRSC, LRSV to verify short-name decoding.
    let data = "\
#10=CARTESIAN_POINT('c0',(0.,0.,0.));\n\
#11=CARTESIAN_POINT('c1',(10.,0.,0.));\n\
#20=LCBSP('b0',1,(1,2),(2,1));\n\
#21=LCBSP('b1',1,(1,2),(1,2));\n\
#30=(BOUNDED_CURVE() CURVE() GEOMETRIC_REPRESENTATION_ITEM() LRSC((#20,#21),(0.,1.),(#10,#11),(1.,1.),.F.,.LR_B_SPLINE.,.F.,(0.,1.)) RLRSC((1.,3.)) REPRESENTATION_ITEM('lin_curve'));\n\
#100=CARTESIAN_POINT('v000',(0.,0.,0.));\n\
#101=CARTESIAN_POINT('v100',(10.,0.,0.));\n\
#102=CARTESIAN_POINT('v010',(0.,8.,0.));\n\
#103=CARTESIAN_POINT('v110',(10.,8.,0.));\n\
#104=CARTESIAN_POINT('v001',(0.,0.,3.));\n\
#105=CARTESIAN_POINT('v101',(10.,0.,3.));\n\
#106=CARTESIAN_POINT('v011',(0.,8.,3.));\n\
#107=CARTESIAN_POINT('v111',(10.,8.,3.));\n\
#120=LRSV('trilin_vol',(#20,#21,#20,#21,#20,#21,#20,#21),(#20,#20,#21,#21,#20,#20,#21,#21),(#20,#20,#20,#20,#21,#21,#21,#21),(0.,1.),(0.,1.),(0.,1.),(#100,#101,#102,#103,#104,#105,#106,#107),(1.,1.,1.,1.,1.,1.,1.,1.),.INDEPENDENT.,.LR_B_SPLINE.,((0.,1.),(0.,1.),(0.,1.)));\n\
#130=GEOMETRIC_SET('gs',(#30,#120));\n\
#140=SHAPE_REPRESENTATION('sr',(#130),#5);";
    let bytes = wrap_step(e3_schema(), data);
    let decoded = decode_source(bytes);
    let splines = extract_local_splines(decoded.ir());
    assert_eq!(splines.len(), 2);

    let curve = splines
        .iter()
        .find(|s| s.kind == LocallyRefinedKind::Curve)
        .expect("curve present");
    assert_pt_close(
        curve.eval_curve(0.5).unwrap(),
        [7.5, 0.0, 0.0],
        1.0e-12,
        "rational linear curve midpoint",
    );

    let volume = splines
        .iter()
        .find(|s| s.kind == LocallyRefinedKind::Volume)
        .expect("volume present");
    assert_eq!(volume.axes.len(), 3);
    assert_pt_close(
        volume.eval_volume(0.5, 0.5, 0.5).unwrap(),
        [5.0, 4.0, 1.5],
        1.0e-12,
        "trilinear volume centre",
    );
    assert_pt_close(
        volume.eval_volume(0.25, 0.5, 0.75).unwrap(),
        [2.5, 4.0, 2.25],
        1.0e-12,
        "trilinear volume interior",
    );

    // Export to E3 and re-read: all 3 axes and interior mapping survive.
    let (exported, _) = export_with_schema(
        decoded.ir(),
        StepSchema::Ap242Edition3,
        StepWriteOptions::default(),
    )
    .expect("export to E3");
    let reread = decode_source(exported);
    let reread_splines = extract_local_splines(reread.ir());
    let reread_curve = reread_splines
        .iter()
        .find(|s| s.kind == LocallyRefinedKind::Curve)
        .expect("re-read curve");
    let reread_vol = reread_splines
        .iter()
        .find(|s| s.kind == LocallyRefinedKind::Volume)
        .expect("re-read volume");
    assert_pt_close(
        reread_curve.eval_curve(0.5).unwrap(),
        [7.5, 0.0, 0.0],
        1.0e-12,
        "re-read curve midpoint",
    );
    assert_eq!(reread_vol.axes.len(), 3);
    assert_pt_close(
        reread_vol.eval_volume(0.5, 0.5, 0.5).unwrap(),
        [5.0, 4.0, 1.5],
        1.0e-12,
        "re-read volume centre",
    );
}

#[test]
fn invalid_items_are_isolated_with_position_while_valid_sibling_survives() {
    let valid_sibling = "\
#10=CARTESIAN_POINT('p0',(0.,0.,0.));\n\
#11=CARTESIAN_POINT('p1',(10.,0.,0.));\n\
#20=LOCAL_B_SPLINE('b0',1,(1,2),(2,1));\n\
#21=LOCAL_B_SPLINE('b1',1,(1,2),(1,2));\n\
#30=LOCALLY_REFINED_SPLINE_CURVE('valid_sib',(#20,#21),(0.,1.),(#10,#11),(1.,1.),.F.,.LR_B_SPLINE.,.F.,(0.,1.));\n";

    let cases = [
        (
            "missing basis scale",
            "#40=LOCALLY_REFINED_SPLINE_CURVE('bad_missing_scale',(#20,#21),(0.,1.),(#10,#11),(1.),.F.,.LR_B_SPLINE.,.F.,(0.,1.));\n",
            "scaling_factors",
        ),
        (
            "scale 1.1 out of range",
            "#40=LOCALLY_REFINED_SPLINE_CURVE('bad_scale',(#20,#21),(0.,1.),(#10,#11),(1.,1.1),.F.,.LR_B_SPLINE.,.F.,(0.,1.));\n",
            "scaling_factors[1]",
        ),
        (
            "weight 0.0 not positive",
            "#40=(BOUNDED_CURVE() CURVE() GEOMETRIC_REPRESENTATION_ITEM() LOCALLY_REFINED_SPLINE_CURVE((#20,#21),(0.,1.),(#10,#11),(1.,1.),.F.,.LR_B_SPLINE.,.F.,(0.,1.)) RATIONAL_LOCALLY_REFINED_SPLINE_CURVE((1.,0.)) REPRESENTATION_ITEM('bad_weight'));\n",
            "weights_data[1]",
        ),
        (
            "broken knot index",
            "#22=LOCAL_B_SPLINE('b_bad',1,(1,9),(1,2));\n\
#40=LOCALLY_REFINED_SPLINE_CURVE('bad_knot',(#20,#22),(0.,1.),(#10,#11),(1.,1.),.F.,.LR_B_SPLINE.,.F.,(0.,1.));\n",
            "u_b_splines[1].knots[1]",
        ),
    ];

    for (label, invalid_entity, expected_position) in cases {
        let data = format!(
            "{valid_sibling}{invalid_entity}#50=GEOMETRIC_SET('gs',(#30,#40));\n#60=SHAPE_REPRESENTATION('sr',(#50),#5);"
        );
        let bytes = wrap_step(e3_schema(), &data);
        let decoded = decode_source(bytes.clone());
        let splines = extract_local_splines(decoded.ir());
        assert_eq!(splines.len(), 1, "{label}: valid sibling must survive");
        assert_eq!(splines[0].name, "valid_sib", "{label}");
        assert!(
            decoded.report().losses.iter().any(|l| l
                .code
                .to_string()
                .contains("locally-refined-spline-invalid")
                && l.message.contains("#40")
                && l.message.contains(expected_position)),
            "{label}: expected invalid diagnostic mentioning #40 and {expected_position}, got {:?}",
            decoded.report().losses
        );

        // Standalone validator also catches exact position without source sidecar.
        let report = validate_part21_bytes(&bytes, &ValidationRequest::new("test", None));
        let lr_failures: Vec<_> =
            report.failures_for("AP242-E3::locally_refined_spline_constraints");
        assert!(
            lr_failures
                .iter()
                .any(|f| f.affected_instance_path.contains(expected_position)),
            "{label}: standalone validator missed {expected_position}: {lr_failures:?}"
        );
        assert!(
            report
                .findings_for("AP242-E3::locally_refined_spline_constraints")
                .iter()
                .any(|f| f.result == RuleOutcome::Pass && f.affected_instance_path.contains("#30")),
            "{label}: valid sibling should pass standalone validation"
        );
    }
}

#[test]
fn edition_profiles_e1_e2_e3_e4_and_e1_loss_boundary() {
    let data = unit_square_surface_data(4.0, 2.0, 1.0);
    // Standalone validation on E1 rejects local spline entities.
    let e1_bytes = wrap_step(e1_schema(), &data);
    let e1_report = validate_part21_bytes(&e1_bytes, &ValidationRequest::new("e1", None));
    assert!(
        e1_report.has_failure("AP242-E1::locally_refined_spline_constraints"),
        "AP242-E1 must reject local spline entities"
    );

    // E2, E3, and E4 independently validate the valid fixture as Pass.
    for (edition, schema) in [
        (Ap242Edition::E2, e2_schema()),
        (Ap242Edition::E3, e3_schema()),
        (Ap242Edition::E4, e4_schema()),
    ] {
        let bytes = wrap_step(schema, &data);
        let rule_key = format!("{}::locally_refined_spline_constraints", edition.label());
        let report = validate_part21_bytes(&bytes, &ValidationRequest::new(edition.label(), None));
        assert!(
            !report.has_failure(&rule_key),
            "{} failed valid fixture: {:?}",
            edition.label(),
            report.failures_for(&rule_key)
        );
        assert!(report
            .findings_for(&rule_key)
            .iter()
            .any(|f| f.result == RuleOutcome::Pass));
    }

    // Export surface + volume to E1: distinguishes editability loss from shape deviation.
    let combined = format!(
        "{data}\n\
#100=CARTESIAN_POINT('v000',(0.,0.,0.));\n\
#101=CARTESIAN_POINT('v100',(10.,0.,0.));\n\
#102=CARTESIAN_POINT('v010',(0.,8.,0.));\n\
#103=CARTESIAN_POINT('v110',(10.,8.,0.));\n\
#104=CARTESIAN_POINT('v001',(0.,0.,3.));\n\
#105=CARTESIAN_POINT('v101',(10.,0.,3.));\n\
#106=CARTESIAN_POINT('v011',(0.,8.,3.));\n\
#107=CARTESIAN_POINT('v111',(10.,8.,3.));\n\
#120=LOCALLY_REFINED_SPLINE_VOLUME('vol',(#20,#21,#20,#21,#20,#21,#20,#21),(#20,#20,#21,#21,#20,#20,#21,#21),(#20,#20,#20,#20,#21,#21,#21,#21),(0.,1.),(0.,1.),(0.,1.),(#100,#101,#102,#103,#104,#105,#106,#107),(1.,1.,1.,1.,1.,1.,1.,1.),.INDEPENDENT.,.LR_B_SPLINE.,((0.,1.),(0.,1.),(0.,1.)));\n\
#140=GEOMETRIC_SET('gs2',(#120));"
    );
    let decoded = decode_source(wrap_step(e3_schema(), &combined));

    let (e1_out, e1_losses) = export_with_schema(
        decoded.ir(),
        StepSchema::Ap242Edition1,
        StepWriteOptions::default(),
    )
    .expect("lossy E1 export allowed by default");
    let e1_text = String::from_utf8_lossy(&e1_out);
    assert!(!e1_text.contains("LOCALLY_REFINED_SPLINE_"));
    assert!(!e1_text.contains("LOCAL_B_SPLINE"));
    assert!(e1_losses.iter().any(|l| l
        .code
        .to_string()
        .contains("locally-refined-spline-editability-lost")));
    assert!(e1_losses.iter().any(|l| l
        .code
        .to_string()
        .contains("locally-refined-spline-shape-deviation")));
    assert!(e1_losses.iter().any(|l| l
        .code
        .to_string()
        .contains("locally-refined-spline-volume-omitted")
        && l.message.contains("u, v, w")));

    // Requesting lossless transfer to E1 refuses the export explicitly.
    let refusal = export_with_schema(
        decoded.ir(),
        StepSchema::Ap242Edition1,
        StepWriteOptions {
            refuse_lossy_local_splines: true,
            ..StepWriteOptions::default()
        },
    );
    assert!(refusal.is_err(), "lossless request to E1 must be refused");
}
