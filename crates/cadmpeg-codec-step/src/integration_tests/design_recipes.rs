// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `#5801`: keeping an authored AP242 design recipe
//! strictly separate from the evaluated shape it produced, safe inert
//! expression handling, cycle and missing-dependency detection, cross-part and
//! occurrence scoping, edition validation, and lossless export refusal.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;

use crate::design_recipe::{
    StepDesignRecipeRecord, StepEvaluatedShapeRole, StepEvaluatedShapeStatus, StepExpressionKind,
    StepOperationStatus, StepParameterRole, StepPmiAttachmentStatus, StepRecipeOrigin,
};
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, Ap242Edition, RuleOutcome, ValidationRequest,
};
use crate::{DesignRecipeExportPolicy, StepCodec, StepWriteOptions};

const AP242_E1_SCHEMA: &str =
    "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }";
const AP242_E2_SCHEMA: &str =
    "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 3 1 4 }";
const AP242_E3_SCHEMA: &str =
    "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }";
const AP242_E4_SCHEMA: &str =
    "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }";

fn wrap_exchange(schema: &str, data: &str) -> String {
    format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('synthetic design recipe test'),'2;1');\n\
         FILE_NAME('recipe.step','2026-12-30T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('{schema}'));\n\
         ENDSEC;\n\
         DATA;\n\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\n\
         #4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #5=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #6=DIRECTION('',(0.,0.,1.));\n\
         #7=DIRECTION('',(1.,0.,0.));\n\
         #8=AXIS2_PLACEMENT_3D('',#5,#6,#7);\n\
         #9=SHAPE_REPRESENTATION('',(#8),#4);\n\
         {data}\n\
         ENDSEC;\n\
         END-ISO-10303-21;\n"
    )
}

/// Core smallest useful example from `#5801`:
/// - Rectangle L = 24 mm, H = 10 mm
/// - Right-angle `EXPLICIT_CONSTRAINT` (controlled edge vs reference edge)
/// - Driven offset = L / 2 + 1 mm (= 13 mm)
/// - Ordered `PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE` (`extrude_rect` then `cut_bore`)
/// - Evaluated shape paired via `VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP`
/// - PMI tolerance attached to `cut_bore`
fn core_recipe_step(schema: &str, reversed_physical_order: bool) -> String {
    let body = if reversed_physical_order {
        "\
         #60=VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP('eval_r1','r1',#50,#55,#55);\n\
         #56=SHAPE_DEFINITION_REPRESENTATION(#13,#55);\n\
         #55=ADVANCED_BREP_SHAPE_REPRESENTATION('solid_r1',(),#4);\n\
         #51=SHAPE_DEFINITION_REPRESENTATION(#13,#50);\n\
         #50=PROCEDURAL_SHAPE_REPRESENTATION('bracket_recipe',(#20,#21,#22,#23,#24,#25,#26,#27,#28,#29,#30,#31,#32,#33,#34,#35,#36,#37,#38,#39,#40),#4);\n\
         #41=SHAPE_ASPECT('cut_bore_wall','bore_cyl',#13,.T.);\n\
         #40=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.pmi','key=bore_cyl|name=bore_cyl|kind=CYLINDRICITY_TOLERANCE|val=0.05|unit=mm|op=cut_bore|target=cut_bore_wall|status=attached');\n\
         #39=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.shape','key=eval_r1|rep=solid_r1|entity=ADVANCED_BREP_SHAPE_REPRESENTATION|rev=r1|pairing=VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP|role=current|status=current|baked=true');\n\
         #38=PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE('main_seq',(#32,#30),(),'extrude then cut');\n\
         #37=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.seq','key=main_seq|name=main_seq|rationale=extrude then cut|ops=extrude_rect,cut_bore');\n\
         #36=EXPLICIT_CONSTRAINT('right_angle','rect corner perpendicular',(#34),(#35));\n\
         #35=REPRESENTATION_ITEM('edge_bottom');\n\
         #34=REPRESENTATION_ITEM('edge_side');\n\
         #33=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.constraint','key=right_angle|type=RIGHT_ANGLE_CONSTRAINT|name=right_angle|desc=rect corner perpendicular');\n\
         #32=REPRESENTATION_ITEM('extrude_rect');\n\
         #31=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.op','key=extrude_rect|idx=0|kind=EXTRUDE|name=extrude_rect|feat=rect_profile|supp=false|status=present|params=L:width,H:height|targets=');\n\
         #30=REPRESENTATION_ITEM('cut_bore');\n\
         #29=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.op','key=cut_bore|idx=1|kind=CUT|name=cut_bore|feat=bore_def|supp=false|status=present|params=offset:position|targets=cut_bore_wall');\n\
         #28=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=expr_offset|target=offset|unit=mm|elems=|refs=L|src=L / 2 + 1 mm');\n\
         #27=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(13.),#1) REPRESENTATION_ITEM('offset') );\n\
         #26=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=offset|name=offset|role=driven|unit=mm|val=13.');\n\
         #25=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(10.),#1) REPRESENTATION_ITEM('H') );\n\
         #24=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=H|name=H|role=driving|unit=mm|val=10.');\n\
         #23=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(24.),#1) REPRESENTATION_ITEM('L') );\n\
         #22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=L|name=L|role=driving|unit=mm|val=24.');\n\
         #21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=bracket|occ=|key=bracket_recipe|name=bracket_recipe|rev=r1|origin=authored|lu=mm|au=deg');\n\
         #20=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.note','separate');\n\
         #13=PRODUCT_DEFINITION_SHAPE('bracket_recipe','',#12);\n\
         #12=PRODUCT_DEFINITION('bracket_recipe','',#11,#10);\n\
         #11=PRODUCT_DEFINITION_FORMATION('r1','',#14);\n\
         #14=PRODUCT('bracket','bracket','',(#15));\n\
         #15=PRODUCT_CONTEXT('',#16,'mechanical');\n\
         #10=PRODUCT_DEFINITION_CONTEXT('part definition',#16,'design');\n\
         #16=APPLICATION_CONTEXT('managed model based 3d engineering');"
    } else {
        "\
         #16=APPLICATION_CONTEXT('managed model based 3d engineering');\n\
         #10=PRODUCT_DEFINITION_CONTEXT('part definition',#16,'design');\n\
         #15=PRODUCT_CONTEXT('',#16,'mechanical');\n\
         #14=PRODUCT('bracket','bracket','',(#15));\n\
         #11=PRODUCT_DEFINITION_FORMATION('r1','',#14);\n\
         #12=PRODUCT_DEFINITION('bracket_recipe','',#11,#10);\n\
         #13=PRODUCT_DEFINITION_SHAPE('bracket_recipe','',#12);\n\
         #20=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.note','separate');\n\
         #21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=bracket|occ=|key=bracket_recipe|name=bracket_recipe|rev=r1|origin=authored|lu=mm|au=deg');\n\
         #22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=L|name=L|role=driving|unit=mm|val=24.');\n\
         #23=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(24.),#1) REPRESENTATION_ITEM('L') );\n\
         #24=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=H|name=H|role=driving|unit=mm|val=10.');\n\
         #25=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(10.),#1) REPRESENTATION_ITEM('H') );\n\
         #26=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=offset|name=offset|role=driven|unit=mm|val=13.');\n\
         #27=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(13.),#1) REPRESENTATION_ITEM('offset') );\n\
         #28=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=expr_offset|target=offset|unit=mm|elems=|refs=L|src=L / 2 + 1 mm');\n\
         #29=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.op','key=cut_bore|idx=1|kind=CUT|name=cut_bore|feat=bore_def|supp=false|status=present|params=offset:position|targets=cut_bore_wall');\n\
         #30=REPRESENTATION_ITEM('cut_bore');\n\
         #31=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.op','key=extrude_rect|idx=0|kind=EXTRUDE|name=extrude_rect|feat=rect_profile|supp=false|status=present|params=L:width,H:height|targets=');\n\
         #32=REPRESENTATION_ITEM('extrude_rect');\n\
         #33=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.constraint','key=right_angle|type=RIGHT_ANGLE_CONSTRAINT|name=right_angle|desc=rect corner perpendicular');\n\
         #34=REPRESENTATION_ITEM('edge_side');\n\
         #35=REPRESENTATION_ITEM('edge_bottom');\n\
         #36=EXPLICIT_CONSTRAINT('right_angle','rect corner perpendicular',(#34),(#35));\n\
         #37=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.seq','key=main_seq|name=main_seq|rationale=extrude then cut|ops=extrude_rect,cut_bore');\n\
         #38=PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE('main_seq',(#32,#30),(),'extrude then cut');\n\
         #39=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.shape','key=eval_r1|rep=solid_r1|entity=ADVANCED_BREP_SHAPE_REPRESENTATION|rev=r1|pairing=VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP|role=current|status=current|baked=true');\n\
         #40=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.pmi','key=bore_cyl|name=bore_cyl|kind=CYLINDRICITY_TOLERANCE|val=0.05|unit=mm|op=cut_bore|target=cut_bore_wall|status=attached');\n\
         #41=SHAPE_ASPECT('cut_bore_wall','bore_cyl',#13,.T.);\n\
         #50=PROCEDURAL_SHAPE_REPRESENTATION('bracket_recipe',(#20,#21,#22,#23,#24,#25,#26,#27,#28,#29,#30,#31,#32,#33,#34,#35,#36,#37,#38,#39,#40),#4);\n\
         #51=SHAPE_DEFINITION_REPRESENTATION(#13,#50);\n\
         #55=ADVANCED_BREP_SHAPE_REPRESENTATION('solid_r1',(),#4);\n\
         #56=SHAPE_DEFINITION_REPRESENTATION(#13,#55);\n\
         #60=VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP('eval_r1','r1',#50,#55,#55);"
    };
    wrap_exchange(schema, body)
}

fn decode_recipes(bytes: &[u8]) -> (EditableDecodeResult, Vec<StepDesignRecipeRecord>) {
    let codec = StepCodec::default();
    let decoded = EditableDecodeResult::from(
        codec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode STEP with design recipes"),
    );
    let arena = decoded
        .ir()
        .native
        .namespace_any("step")
        .and_then(|ns| ns.arenas().get(crate::native::DESIGN_RECIPES_ARENA));
    let recipes = arena
        .map(|a| {
            a.iter()
                .map(|rec| {
                    let v = cadmpeg_core::serde_erase::json::to_value(rec).expect("to json");
                    cadmpeg_core::serde_erase::json::from_value::<StepDesignRecipeRecord>(v)
                        .expect("deserialize StepDesignRecipeRecord")
                })
                .collect()
        })
        .unwrap_or_default();
    (decoded, recipes)
}

fn write_with_recipes(
    decoded: &EditableDecodeResult,
    recipes: &[StepDesignRecipeRecord],
    schema: StepSchema,
    policy: DesignRecipeExportPolicy,
) -> Result<(Vec<u8>, Vec<cadmpeg_ir::report::loss::LossNote>), cadmpeg_ir::codec::write::EncodeError>
{
    let mut edited = decoded.ir().clone();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let pol = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &pol)
        .expect("decode context");
    edited
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("step"))
        .set_arena(&ctx, crate::native::DESIGN_RECIPES_ARENA, recipes)
        .expect("store edited design_recipes arena");

    let codec = StepCodec {
        options: StepWriteOptions {
            design_recipe_policy: policy,
            ..StepWriteOptions::default()
        },
    };
    let descriptor = schema.descriptor();
    let req = TargetRequest::Explicit(descriptor.id.as_str());
    let plan = codec.plan(EncodeInput::new(&edited, None).with_target(req))?;
    let mut out = Vec::new();
    let report = plan.write_to(&mut out)?;
    Ok((out, report.losses.clone()))
}

fn has_loss(losses: &[cadmpeg_ir::report::loss::LossNote], code: StepLossCode) -> bool {
    let expected = code.kind();
    losses.iter().any(|note| note.code == expected)
}

#[test]
fn core_recipe_example_and_physical_reorder_preserve_logical_order() {
    let forward = core_recipe_step(AP242_E3_SCHEMA, false);
    let reordered = core_recipe_step(AP242_E3_SCHEMA, true);

    let (_, r1) = decode_recipes(forward.as_bytes());
    let (_, r2) = decode_recipes(reordered.as_bytes());
    assert_eq!(r1.len(), 1);
    assert_eq!(r2.len(), 1);

    let a = &r1[0];
    let b = &r2[0];
    assert_eq!(a.origin, StepRecipeOrigin::Authored);
    assert_eq!(a.part_scope, "bracket");
    assert_eq!(a.revision, "r1");
    assert!(a.diagnostics.is_empty(), "diagnostics: {:?}", a.diagnostics);

    // Parameters & units
    let param_l = a.parameters.iter().find(|p| p.key == "L").expect("L");
    assert_eq!(param_l.value, 24.0);
    assert_eq!(param_l.unit, "mm");
    assert_eq!(param_l.role, StepParameterRole::Driving);

    let param_off = a
        .parameters
        .iter()
        .find(|p| p.key == "offset")
        .expect("offset");
    assert_eq!(param_off.value, 13.0);
    assert_eq!(param_off.unit, "mm");
    assert_eq!(param_off.role, StepParameterRole::Driven);

    // Expression dependencies
    let expr = &a.expressions[0];
    assert_eq!(expr.referenced_parameters, vec!["L".to_owned()]);
    assert!(matches!(expr.kind, StepExpressionKind::Structured { .. }));
    let eval = a.evaluate_expressions();
    assert!((eval.values["offset"].value - 13.0).abs() < 1e-9);

    // Controlled vs reference constraint elements kept strictly separate
    let right_angle = &a.constraints[0];
    assert_eq!(right_angle.constrained_elements, vec!["edge_side"]);
    assert_eq!(right_angle.reference_elements, vec!["edge_bottom"]);

    // Sequence order preserved independently of Part 21 physical record order
    assert_eq!(
        a.sequences[0].ordered_operation_keys,
        vec!["extrude_rect", "cut_bore"]
    );
    assert_eq!(
        b.sequences[0].ordered_operation_keys,
        vec!["extrude_rect", "cut_bore"]
    );

    // Evaluated shape kept separate as baked geometry
    assert_eq!(a.evaluated_shapes.len(), 1);
    assert!(a.evaluated_shapes[0].is_baked_geometry);
    assert_eq!(a.evaluated_shapes[0].paired_recipe_revision, "r1");
    assert_eq!(a.evaluated_shapes[0].role, StepEvaluatedShapeRole::Current);
    assert_eq!(
        a.evaluated_shapes[0].status,
        StepEvaluatedShapeStatus::Current
    );

    // PMI target attached to cut bore
    assert_eq!(a.pmi_attachments.len(), 1);
    assert_eq!(
        a.pmi_attachments[0].target_operation_key.as_deref(),
        Some("cut_bore")
    );
    assert_eq!(
        a.pmi_attachments[0].attachment_status,
        StepPmiAttachmentStatus::Attached
    );
}

#[test]
fn edit_l_exposes_stale_shape_and_pairs_replacement_shape_across_reopen() {
    let step = core_recipe_step(AP242_E3_SCHEMA, false);
    let (decoded, mut recipes) = decode_recipes(step.as_bytes());
    let recipe = &mut recipes[0];

    // Edit L from 24 mm to 30 mm without supplying a replacement evaluated shape.
    let outcome = recipe
        .set_parameter_value("L", 30.0, "r2")
        .expect("edit L=30");
    assert_eq!(outcome.new_revision, "r2");
    assert!((outcome.evaluation.values["offset"].value - 16.0).abs() < 1e-9);
    assert_eq!(outcome.invalidated_shapes, vec!["eval_r1"]);
    assert!(recipe
        .diagnostics
        .iter()
        .any(|d| d.code == "recipe.stale-evaluated-shape"));

    // RefuseLossy refuses stale evaluated shape.
    assert!(write_with_recipes(
        &decoded,
        &recipes,
        StepSchema::Ap242Edition3,
        DesignRecipeExportPolicy::RefuseLossy
    )
    .is_err());

    // BestEffort exports with explicit stale loss and reopens without source sidecar.
    let (stale_bytes, stale_losses) = write_with_recipes(
        &decoded,
        &recipes,
        StepSchema::Ap242Edition3,
        DesignRecipeExportPolicy::BestEffort,
    )
    .expect("best effort stale write");
    assert!(has_loss(
        &stale_losses,
        StepLossCode::DesignRecipeStaleEvaluatedShape
    ));
    let (_, reopened_stale) = decode_recipes(&stale_bytes);
    assert_eq!(reopened_stale[0].revision, "r2");
    assert!(matches!(
        reopened_stale[0].evaluated_shapes[0].status,
        StepEvaluatedShapeStatus::Stale { .. }
    ));

    // Now supply a caller-provided replacement evaluated shape matching r2.
    recipes[0].supply_replacement_evaluated_shape(
        "eval_r2",
        "solid_r2",
        "ADVANCED_BREP_SHAPE_REPRESENTATION",
        "r2",
        StepEvaluatedShapeRole::Current,
        "caller",
    );
    assert!(
        recipes[0].diagnostics.is_empty(),
        "expected clean diagnostics after matching replacement, got {:?}",
        recipes[0].diagnostics
    );

    let (paired_bytes, paired_losses) = write_with_recipes(
        &decoded,
        &recipes,
        StepSchema::Ap242Edition3,
        DesignRecipeExportPolicy::RefuseLossy,
    )
    .expect("clean replacement exports losslessly");
    let recipe_loss_kinds = [
        StepLossCode::DesignRecipeExpressionCycle.kind(),
        StepLossCode::DesignRecipeMissingDependency.kind(),
        StepLossCode::DesignRecipeUnsupportedExpressionInert.kind(),
        StepLossCode::DesignRecipeStaleEvaluatedShape.kind(),
        StepLossCode::DesignRecipeMissingOperationRef.kind(),
        StepLossCode::DesignRecipeBrokenPmiAttachment.kind(),
        StepLossCode::DesignRecipeOpaqueRecovery.kind(),
        StepLossCode::DesignRecipeSchemaUnavailable.kind(),
        StepLossCode::DesignRecipeSchemaMismatch.kind(),
    ];
    let recipe_losses: Vec<_> = paired_losses
        .iter()
        .filter(|l| recipe_loss_kinds.contains(&l.code))
        .collect();
    assert!(
        recipe_losses.is_empty(),
        "unexpected design-recipe losses: {recipe_losses:?}"
    );

    let (_, reopened_paired) = decode_recipes(&paired_bytes);
    let r = &reopened_paired[0];
    assert_eq!(r.revision, "r2");
    let current = r
        .evaluated_shapes
        .iter()
        .find(|s| s.role == StepEvaluatedShapeRole::Current)
        .expect("current r2 shape");
    assert_eq!(current.shape_key, "eval_r2");
    assert_eq!(current.paired_recipe_revision, "r2");
    assert_eq!(current.status, StepEvaluatedShapeStatus::Current);
    let alternate = r
        .evaluated_shapes
        .iter()
        .find(|s| s.role == StepEvaluatedShapeRole::Alternate)
        .expect("superseded r1 alternate shape");
    assert_eq!(alternate.shape_key, "eval_r1");
    assert_eq!(alternate.paired_recipe_revision, "r1");
    assert!(matches!(
        alternate.status,
        StepEvaluatedShapeStatus::Stale { .. }
    ));
}

#[test]
fn reversed_sequence_and_removed_cut_ref_never_fabricate_survival() {
    let step = core_recipe_step(AP242_E3_SCHEMA, false);
    let (decoded, base_recipes) = decode_recipes(step.as_bytes());

    // Reverse only the operation sequence.
    let mut reversed = base_recipes.clone();
    assert!(reversed[0].reverse_sequence("main_seq"));
    let (rev_bytes, _) = write_with_recipes(
        &decoded,
        &reversed,
        StepSchema::Ap242Edition3,
        DesignRecipeExportPolicy::RefuseLossy,
    )
    .expect("export reversed sequence");
    let (_, reopened_rev) = decode_recipes(&rev_bytes);
    assert_eq!(
        reopened_rev[0].sequences[0].ordered_operation_keys,
        vec!["cut_bore", "extrude_rect"]
    );

    // Remove the cut reference from a separate copy while keeping the evaluated shape intact.
    let mut broken = base_recipes;
    assert!(broken[0].remove_operation_reference("main_seq", "cut_bore"));
    assert_eq!(broken[0].evaluated_shapes.len(), 1);
    assert!(broken[0].operations.iter().any(|op| op.key == "cut_bore"
        && matches!(op.status, StepOperationStatus::MissingReference { .. })));
    assert!(broken[0].pmi_attachments.iter().any(|p| p.key == "bore_cyl"
        && matches!(
            p.attachment_status,
            StepPmiAttachmentStatus::BrokenTarget { .. }
        )));
    assert!(broken[0]
        .diagnostics
        .iter()
        .any(|d| d.code == "recipe.missing-operation-reference"));
    assert!(broken[0]
        .diagnostics
        .iter()
        .any(|d| d.code == "recipe.broken-pmi-attachment"));

    let (broken_bytes, broken_losses) = write_with_recipes(
        &decoded,
        &broken,
        StepSchema::Ap242Edition3,
        DesignRecipeExportPolicy::BestEffort,
    )
    .expect("best effort broken export");
    assert!(has_loss(
        &broken_losses,
        StepLossCode::DesignRecipeMissingOperationRef
    ));
    assert!(has_loss(
        &broken_losses,
        StepLossCode::DesignRecipeBrokenPmiAttachment
    ));

    let (_, reopened_broken) = decode_recipes(&broken_bytes);
    assert!(reopened_broken[0]
        .diagnostics
        .iter()
        .any(|d| d.code == "recipe.missing-operation-reference"));
    assert!(reopened_broken[0]
        .diagnostics
        .iter()
        .any(|d| d.code == "recipe.broken-pmi-attachment"));
}

#[test]
fn inert_expressions_cycles_missing_deps_and_unit_conversion() {
    let data = "\
        #21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=expr_part|occ=|key=expr_recipe|name=expr_recipe|rev=r1|origin=authored|lu=mm|au=deg');\n\
        #22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=L|name=L|role=driving|unit=mm|val=24.');\n\
        #23=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=off|name=off|role=driven|unit=mm|val=0.');\n\
        #24=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=A|name=A|role=driven|unit=mm|val=0.');\n\
        #25=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=B|name=B|role=driven|unit=mm|val=0.');\n\
        #26=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=M|name=M|role=driven|unit=mm|val=0.');\n\
        #27=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=V|name=V|role=driven|unit=mm|val=0.');\n\
        #28=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e_unit|target=off|unit=mm|elems=|refs=L|src=L / 2 + 0.1 cm');\n\
        #29=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e_cyc_a|target=A|unit=mm|elems=|refs=B|src=B + 1 mm');\n\
        #30=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e_cyc_b|target=B|unit=mm|elems=|refs=A|src=A + 1 mm');\n\
        #31=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e_miss|target=M|unit=mm|elems=ghost_face|refs=NO_SUCH_PARAM|src=NO_SUCH_PARAM + 2 mm');\n\
        #32=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e_inert|target=V|unit=mm|elems=|refs=|src=vendor_macro(L, 42)');\n\
        #50=PROCEDURAL_SHAPE_REPRESENTATION('expr_recipe',(#21,#22,#23,#24,#25,#26,#27,#28,#29,#30,#31,#32),#4);";
    let step = wrap_exchange(AP242_E3_SCHEMA, data);
    let (decoded, recipes) = decode_recipes(step.as_bytes());
    assert_eq!(recipes.len(), 1);
    let r = &recipes[0];
    let eval = r.evaluate_expressions();
    assert!((eval.values["off"].value - 13.0).abs() < 1e-9);
    assert!(!eval.cycles.is_empty());
    assert!(eval
        .missing_parameters
        .iter()
        .any(|(e, p)| e == "e_miss" && p == "NO_SUCH_PARAM"));
    assert!(eval
        .missing_elements
        .iter()
        .any(|(e, el)| e == "e_miss" && el == "ghost_face"));
    assert!(eval.inert_expressions.contains(&"e_inert".to_owned()));
    let inert = r.expressions.iter().find(|e| e.key == "e_inert").unwrap();
    assert_eq!(inert.source_text, "vendor_macro(L, 42)");
    assert!(matches!(
        inert.kind,
        StepExpressionKind::InertUnsupported { .. }
    ));

    let losses = &decoded.report().losses;
    assert!(has_loss(losses, StepLossCode::DesignRecipeExpressionCycle));
    assert!(has_loss(
        losses,
        StepLossCode::DesignRecipeMissingDependency
    ));
    assert!(has_loss(
        losses,
        StepLossCode::DesignRecipeUnsupportedExpressionInert
    ));
}

#[test]
fn a_chain_listed_in_reverse_order_evaluates_from_its_driver() {
    let data = "\
        #21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=chain_part|occ=|key=chain|name=chain|rev=r1|origin=authored|lu=mm|au=deg');\n\
        #22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=L|name=L|role=driving|unit=mm|val=24.');\n\
        #23=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=A|name=A|role=driven|unit=mm|val=0.');\n\
        #24=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=B|name=B|role=driven|unit=mm|val=0.');\n\
        #25=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=C|name=C|role=driven|unit=mm|val=0.');\n\
        #26=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e1|target=C|unit=mm|elems=|refs=B|src=B + 1 mm');\n\
        #27=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e2|target=B|unit=mm|elems=|refs=A|src=A + 1 mm');\n\
        #28=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.expr','key=e3|target=A|unit=mm|elems=|refs=L|src=L + 1 mm');\n\
        #50=PROCEDURAL_SHAPE_REPRESENTATION('chain',(#21,#22,#23,#24,#25,#26,#27,#28),#4);";
    let step = wrap_exchange(AP242_E3_SCHEMA, data);
    let (_, recipes) = decode_recipes(step.as_bytes());

    let eval = recipes[0].evaluate_expressions();
    for (key, value) in [("A", 25.0), ("B", 26.0), ("C", 27.0)] {
        assert!((eval.values[key].value - value).abs() < 1e-9, "{key}");
    }
    assert!(eval.cycles.is_empty());
    assert!(eval.evaluation_errors.is_empty());
}

#[test]
fn edition_matrix_cross_part_occurrence_suppression_and_opaque_recovery() {
    // Shared-part occurrence pairing (#5571), cross-part isolation (#5800),
    // linked feature definition, suppression state, and retained opaque record.
    let data = "\
        #21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=shared_plate|occ=occ_left|key=plate_recipe|name=plate_recipe|rev=r1|origin=authored|lu=mm|au=');\n\
        #22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.op','key=hole|idx=0|kind=HOLE|name=hole|feat=std_m6_bore|supp=true|status=present|params=|targets=');\n\
        #23=REPRESENTATION_ITEM('hole');\n\
        #24=PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE('seq',(#23),(#23),'suppressed hole');\n\
        #25=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.opaque','entity=VENDOR_X_NODE|src_id=#999|raw=VENDOR_X_NODE(1,2,3)');\n\
        #50=PROCEDURAL_SHAPE_REPRESENTATION('plate_recipe_left',(#21,#22,#23,#24,#25),#4);\n\
        #31=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=shared_plate|occ=occ_right|key=plate_recipe|name=plate_recipe|rev=r1|origin=authored|lu=mm|au=');\n\
        #32=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.op','key=hole|idx=0|kind=HOLE|name=hole|feat=std_m6_bore|supp=false|status=present|params=|targets=');\n\
        #33=REPRESENTATION_ITEM('hole');\n\
        #34=PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE('seq',(#33),(),'active hole');\n\
        #60=PROCEDURAL_SHAPE_REPRESENTATION('plate_recipe_right',(#31,#32,#33,#34),#4);";
    let step = wrap_exchange(AP242_E3_SCHEMA, data);
    let (decoded, recipes) = decode_recipes(step.as_bytes());
    assert_eq!(recipes.len(), 2);
    assert_eq!(recipes[0].occurrence_scope.as_deref(), Some("occ_left"));
    assert_eq!(recipes[1].occurrence_scope.as_deref(), Some("occ_right"));
    assert_eq!(recipes[0].operations[0].suppressed, Some(true));
    assert_eq!(recipes[1].operations[0].suppressed, Some(false));
    assert_eq!(
        recipes[0].operations[0]
            .linked_feature_definition
            .as_deref(),
        Some("std_m6_bore")
    );
    assert_eq!(recipes[0].opaque_records.len(), 1);
    assert!(recipes[0]
        .diagnostics
        .iter()
        .any(|d| d.code == "recipe.opaque-recovery"));

    // Targets without equivalent (AP203 E1, AP203 E2, AP214): name loss & refuse lossless.
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
        assert!(write_with_recipes(
            &decoded,
            &recipes,
            schema,
            DesignRecipeExportPolicy::RefuseLossy
        )
        .is_err());
        let (out, losses) = write_with_recipes(
            &decoded,
            &recipes,
            schema,
            DesignRecipeExportPolicy::BestEffort,
        )
        .expect("best effort fallback");
        assert!(has_loss(
            &losses,
            StepLossCode::DesignRecipeSchemaUnavailable
        ));
        assert!(has_loss(&losses, StepLossCode::DesignRecipeOpaqueRecovery));
        let text = String::from_utf8_lossy(&out);
        assert!(
            !text.contains("PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE"),
            "illegal AP242 entity emitted in {schema:?}"
        );
    }

    // Standalone edition validation across AP242 E1, E2, E3, E4 without source sidecar.
    for (schema_str, expected_edition) in [
        (AP242_E1_SCHEMA, Ap242Edition::E1),
        (AP242_E2_SCHEMA, Ap242Edition::E2),
        (AP242_E3_SCHEMA, Ap242Edition::E3),
        (AP242_E4_SCHEMA, Ap242Edition::E4),
    ] {
        let valid_step = core_recipe_step(schema_str, false);
        let req = ValidationRequest::new("recipe_edition_test", Some(expected_edition.label()));
        let report = validate_part21_bytes(valid_step.as_bytes(), &req);
        assert_eq!(report.selected_edition, Some(expected_edition));
        assert_eq!(
            report.outcomes_for(&format!(
                "{}::design_recipe_separation",
                expected_edition.label()
            )),
            vec![RuleOutcome::Pass]
        );
    }
}

#[test]
fn pure_ap242_without_metadata_and_dangling_sequence_ref_and_cross_part_isolation() {
    // 1. Standard AP242 entities with ZERO cadmpeg.recipe.* tags.
    let pure_data = "\
        #20=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(24.),#1) REPRESENTATION_ITEM('L') );\n\
        #21=REPRESENTATION_ITEM('cut_bore');\n\
        #22=REPRESENTATION_ITEM('extrude_rect');\n\
        #23=REPRESENTATION_ITEM('edge_side');\n\
        #24=REPRESENTATION_ITEM('edge_bottom');\n\
        #25=EXPLICIT_CONSTRAINT('right_angle','perpendicular',(#23),(#24));\n\
        #26=PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE('seq',(#22,#21),(),'order independent of #id');\n\
        #27=PROCEDURAL_SHAPE_REPRESENTATION('raw_recipe',(#20,#21,#22,#23,#24,#25,#26),#4);\n\
        #28=ADVANCED_BREP_SHAPE_REPRESENTATION('raw_solid',(),#4);\n\
        #29=VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP('raw_pair','r1',#27,#28,#28);";
    let pure_step = wrap_exchange(AP242_E3_SCHEMA, pure_data);
    let (_, pure_recipes) = decode_recipes(pure_step.as_bytes());
    assert_eq!(pure_recipes.len(), 1);
    let pr = &pure_recipes[0];
    assert_eq!(
        pr.sequences[0].ordered_operation_keys,
        vec!["extrude_rect", "cut_bore"]
    );
    assert_eq!(pr.constraints[0].constrained_elements, vec!["edge_side"]);
    assert_eq!(pr.constraints[0].reference_elements, vec!["edge_bottom"]);
    assert_eq!(pr.parameters[0].value, 24.0);
    assert_eq!(pr.parameters[0].unit, "mm");
    assert_eq!(pr.evaluated_shapes.len(), 1);
    assert!(pr.evaluated_shapes[0].is_baked_geometry);

    // 2. Dangling operation reference (#999 deleted) inside raw Part 21 sequence.
    let dangling_data = "\
        #22=REPRESENTATION_ITEM('extrude_rect');\n\
        #26=PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE('seq',(#22,#999),(),'cut deleted');\n\
        #27=PROCEDURAL_SHAPE_REPRESENTATION('dangling_recipe',(#22,#26),#4);\n\
        #28=ADVANCED_BREP_SHAPE_REPRESENTATION('retained_solid',(),#4);\n\
        #29=VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP('pair','r1',#27,#28,#28);";
    let dangling_step = wrap_exchange(AP242_E3_SCHEMA, dangling_data);
    let (decoded_dangling, dangling_recipes) = decode_recipes(dangling_step.as_bytes());
    assert!(has_loss(
        &decoded_dangling.report().losses,
        StepLossCode::DesignRecipeMissingOperationRef
    ));
    assert!(dangling_recipes[0]
        .diagnostics
        .iter()
        .any(|d| d.code == "recipe.missing-operation-reference"));
    let req = ValidationRequest::new("dangling_test", Some(Ap242Edition::E3.label()));
    let report = validate_part21_bytes(dangling_step.as_bytes(), &req);
    assert!(report.has_failure("AP242-E3::design_recipe_separation"));

    // 3. Cross-part isolation: identical recipe/param/op names in two distinct parts.
    let cross_data = "\
        #21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=part_alpha|occ=|key=shared_name|name=shared_name|rev=r1|origin=authored|lu=mm|au=');\n\
        #22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=L|name=L|role=driving|unit=mm|val=24.');\n\
        #50=PROCEDURAL_SHAPE_REPRESENTATION('alpha_rep',(#21,#22),#4);\n\
        #31=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.meta','part=part_beta|occ=|key=shared_name|name=shared_name|rev=r1|origin=authored|lu=mm|au=');\n\
        #32=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg.recipe.param','key=L|name=L|role=driving|unit=mm|val=50.');\n\
        #60=PROCEDURAL_SHAPE_REPRESENTATION('beta_rep',(#31,#32),#4);";
    let cross_step = wrap_exchange(AP242_E3_SCHEMA, cross_data);
    let (decoded_cross, cross_recipes) = decode_recipes(cross_step.as_bytes());
    assert_eq!(cross_recipes.len(), 2);
    assert_eq!(cross_recipes[0].part_scope, "part_alpha");
    assert_eq!(cross_recipes[0].parameters[0].value, 24.0);
    assert_eq!(cross_recipes[1].part_scope, "part_beta");
    assert_eq!(cross_recipes[1].parameters[0].value, 50.0);
    let (out, _) = write_with_recipes(
        &decoded_cross,
        &cross_recipes,
        StepSchema::Ap242Edition3,
        DesignRecipeExportPolicy::RefuseLossy,
    )
    .expect("cross-part export");
    let (_, reopened) = decode_recipes(&out);
    assert_eq!(reopened.len(), 2);
    assert_eq!(reopened[0].part_scope, "part_alpha");
    assert_eq!(reopened[0].parameters[0].value, 24.0);
    assert_eq!(reopened[1].part_scope, "part_beta");
    assert_eq!(reopened[1].parameters[0].value, 50.0);
}
