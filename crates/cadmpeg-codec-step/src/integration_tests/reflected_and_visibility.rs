// SPDX-License-Identifier: Apache-2.0
//! Round-trip coverage for reflected/similarity placements and occurrence INVISIBILITY.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::parse::{parse as parse_step, Value};
use crate::{StepCodec, StepSchema, StepWriteOptions};

fn unnamed_definition(id: &str, bodies: Vec<cadmpeg_ir::ids::BodyId>) -> ProductDefinition {
    let mut definition = ProductDefinition::new(
        ProductDefinitionId::mint(id).expect("identity grammar"),
        Storage::Embedded,
    );
    definition.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    definition.bodies = bodies;
    definition
}

fn root_definition(id: &str, occurrences: &[&str]) -> ProductDefinition {
    let mut definition = ProductDefinition::root(
        ProductDefinitionId::mint(id).expect("identity grammar"),
        ExternalDocument::default(),
    );
    definition.occurrences = occurrences
        .iter()
        .map(|occurrence| OccurrenceId::mint(*occurrence).expect("identity grammar"))
        .collect();
    definition
}

fn named_occurrence(id: &str, definition: &str, name: &str) -> Occurrence {
    let mut occurrence = Occurrence::new(
        OccurrenceId::mint(id).expect("identity grammar"),
        ProductDefinitionId::mint(definition).expect("identity grammar"),
        Some(Transform::identity()),
    );
    occurrence.name = Some(name.into());
    occurrence
}

fn mirror_x_with_translation(tx: f64, ty: f64, tz: f64) -> Transform {
    Transform::affine([
        [-1.0, 0.0, 0.0, tx],
        [0.0, 1.0, 0.0, ty],
        [0.0, 0.0, 1.0, tz],
    ])
    .expect("finite mirror")
}

fn uniform_scale_with_translation(scale: f64, tx: f64, ty: f64, tz: f64) -> Transform {
    Transform::affine([
        [scale, 0.0, 0.0, tx],
        [0.0, scale, 0.0, ty],
        [0.0, 0.0, scale, tz],
    ])
    .expect("finite uniform scale")
}

fn translation(tx: f64, ty: f64, tz: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, tx],
        [0.0, 1.0, 0.0, ty],
        [0.0, 0.0, 1.0, tz],
    ])
    .expect("finite translation")
}

fn losses(report: &cadmpeg_ir::report::export::ExportReport, code: StepLossCode) -> usize {
    report
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

#[test]
fn writer_emits_and_roundtrips_reflected_assembly_occurrence() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.product_definitions = vec![
        root_definition(
            "test:model:product-definition#assembly",
            &[
                "test:model:occurrence#right-hand",
                "test:model:occurrence#left-hand-mirrored",
            ],
        ),
        unnamed_definition("test:model:product-definition#part-0", vec![body]),
    ];
    let right_hand = named_occurrence(
        "test:model:occurrence#right-hand",
        "test:model:product-definition#part-0",
        "RightHand",
    );
    let mut mirrored = named_occurrence(
        "test:model:occurrence#left-hand-mirrored",
        "test:model:product-definition#part-0",
        "LeftHandMirrored",
    );
    mirrored.transform = Some(mirror_x_with_translation(40.0, 5.0, 0.0));
    ir.model.occurrences = vec![right_hand, mirrored];

    let mut output = Vec::new();
    let report = write_step(
        &ir,
        &mut output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write mirrored occurrence");
    let text = String::from_utf8(output.clone()).expect("STEP text");
    assert_eq!(
        losses(&report, StepLossCode::OccurrencePlacementNotRigid),
        0,
        "{:#?}",
        report.losses
    );
    assert!(
        text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "{text}"
    );

    // Every emitted CARTESIAN_TRANSFORMATION_OPERATOR_3D must belong to a SHAPE_REPRESENTATION's items.
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (exchange, _) = parse_step(&output, &ctx).expect("valid STEP exchange");
    let (cto_id, _) = exchange
        .entities("CARTESIAN_TRANSFORMATION_OPERATOR_3D")
        .next()
        .expect("CTO3D entity");
    let attached_to_rep = exchange.entities("SHAPE_REPRESENTATION").any(|(_, rec)| {
        rec.partials
            .iter()
            .find(|p| p.name == "SHAPE_REPRESENTATION")
            .and_then(|p| p.parameters.get(1))
            .is_some_and(|items| match items {
                Value::List(list) => list
                    .iter()
                    .any(|v| matches!(v, Value::Reference(r) if *r == cto_id)),
                _ => false,
            })
    });
    assert!(
        attached_to_rep,
        "CTO3D #{cto_id} must be in parent SHAPE_REPRESENTATION.items"
    );

    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode mirrored occurrence");
    let decoded_mirror = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("LeftHandMirrored"))
        .expect("mirrored occurrence round-trips");
    let rows = decoded_mirror.transform.expect("transform").rows();
    assert!((rows[0][0] + 1.0).abs() <= 1.0e-9);
    assert!((rows[1][1] - 1.0).abs() <= 1.0e-9);
    assert!((rows[2][2] - 1.0).abs() <= 1.0e-9);
    assert!((rows[0][3] - 40.0).abs() <= 1.0e-9);
    assert!((rows[1][3] - 5.0).abs() <= 1.0e-9);
}

#[test]
fn writer_emits_and_roundtrips_reflected_body_placement() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].transform = Some(mirror_x_with_translation(12.0, 0.0, 0.0));

    let mut output = Vec::new();
    let report = write_step(
        &ir,
        &mut output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write reflected body placement");
    let text = String::from_utf8(output.clone()).expect("STEP text");
    assert_eq!(
        losses(&report, StepLossCode::BodyNonRigidTransform),
        0,
        "{:#?}",
        report.losses
    );
    assert!(text.contains("MAPPED_ITEM"), "{text}");
    assert!(
        text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "{text}"
    );

    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode reflected body");
    let rows = decoded.ir().geometry.bodies[0]
        .transform
        .expect("reflected body transform")
        .rows();
    assert!((rows[0][0] + 1.0).abs() <= 1.0e-9);
    assert!((rows[0][3] - 12.0).abs() <= 1.0e-9);
}

#[test]
fn writer_emits_and_roundtrips_uniform_scaled_similarity_occurrence_and_body() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].transform = Some(uniform_scale_with_translation(2.5, 3.0, 0.0, 0.0));
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.product_definitions = vec![
        root_definition(
            "test:model:product-definition#assembly",
            &["test:model:occurrence#scaled"],
        ),
        unnamed_definition("test:model:product-definition#part-0", vec![body]),
    ];
    let mut scaled_occ = named_occurrence(
        "test:model:occurrence#scaled",
        "test:model:product-definition#part-0",
        "ScaledPart",
    );
    scaled_occ.transform = Some(uniform_scale_with_translation(2.0, 10.0, 0.0, 0.0));
    ir.model.occurrences = vec![scaled_occ];

    let mut output = Vec::new();
    let report = write_step(
        &ir,
        &mut output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write uniform scaled similarity");
    assert_eq!(
        losses(&report, StepLossCode::OccurrencePlacementNotRigid),
        0,
        "{:#?}",
        report.losses
    );
    assert_eq!(
        losses(&report, StepLossCode::BodyNonRigidTransform),
        0,
        "{:#?}",
        report.losses
    );

    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode uniform scaled similarity");
    let occ_rows = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("ScaledPart"))
        .expect("scaled occurrence")
        .transform
        .expect("scaled occurrence transform")
        .rows();
    assert!((occ_rows[0][0] - 2.0).abs() <= 1.0e-9);
    assert!((occ_rows[0][3] - 10.0).abs() <= 1.0e-9);
    let body_rows = decoded.ir().geometry.bodies[0]
        .transform
        .expect("scaled body transform")
        .rows();
    assert!((body_rows[0][0] - 2.5).abs() <= 1.0e-9);
    assert!((body_rows[0][3] - 3.0).abs() <= 1.0e-9);
}

#[test]
fn writer_rejects_reflected_occurrence_and_body_on_ap203_edition_1() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].transform = Some(mirror_x_with_translation(12.0, 0.0, 0.0));
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.product_definitions = vec![
        root_definition(
            "test:model:product-definition#assembly",
            &["test:model:occurrence#mirrored"],
        ),
        unnamed_definition("test:model:product-definition#part-0", vec![body]),
    ];
    let mut mirrored = named_occurrence(
        "test:model:occurrence#mirrored",
        "test:model:product-definition#part-0",
        "MirroredPart",
    );
    mirrored.transform = Some(mirror_x_with_translation(40.0, 0.0, 0.0));
    ir.model.occurrences = vec![mirrored];

    let mut output = Vec::new();
    let report = write_step(
        &ir,
        &mut output,
        StepSchema::Ap203Edition1,
        &StepWriteOptions::default(),
    )
    .expect("write ap203e1");
    let text = String::from_utf8(output).expect("STEP text");
    assert!(
        !text.contains("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        "AP203e1 must not emit CTO3D: {text}"
    );
    assert_eq!(
        losses(&report, StepLossCode::OccurrencePlacementNotRigid),
        1
    );
    assert_eq!(losses(&report, StepLossCode::BodyNonRigidTransform), 1);
}

#[test]
fn writer_emits_invisibility_for_hidden_occurrences_and_respects_schema() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.product_definitions = vec![
        root_definition(
            "test:model:product-definition#assembly",
            &[
                "test:model:occurrence#visible",
                "test:model:occurrence#hidden",
            ],
        ),
        unnamed_definition("test:model:product-definition#part-0", vec![body]),
    ];
    let mut visible = named_occurrence(
        "test:model:occurrence#visible",
        "test:model:product-definition#part-0",
        "VisiblePart",
    );
    visible.visible = Some(true);
    let mut hidden = named_occurrence(
        "test:model:occurrence#hidden",
        "test:model:product-definition#part-0",
        "HiddenPart",
    );
    hidden.visible = Some(false);
    hidden.transform = Some(translation(20.0, 0.0, 0.0));
    ir.model.occurrences = vec![visible, hidden];

    let mut output = Vec::new();
    let report = write_step(
        &ir,
        &mut output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write hidden occurrence");
    let text = String::from_utf8(output.clone()).expect("STEP text");
    assert!(text.contains("INVISIBILITY("), "{text}");
    assert_eq!(
        losses(&report, StepLossCode::OccurrenceMetadataOmitted),
        0,
        "{:#?}",
        report.losses
    );

    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode hidden occurrence");
    let decoded_hidden = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("HiddenPart"))
        .expect("hidden occurrence decoded");
    assert_eq!(decoded_hidden.visible, Some(false));
    let decoded_visible = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("VisiblePart"))
        .expect("visible occurrence decoded");
    assert_ne!(decoded_visible.visible, Some(false));

    let mut ap203_output = Vec::new();
    let ap203_report = write_step(
        &ir,
        &mut ap203_output,
        StepSchema::Ap203Edition1,
        &StepWriteOptions::default(),
    )
    .expect("write ap203e1");
    let ap203_text = String::from_utf8(ap203_output).expect("STEP text");
    assert!(!ap203_text.contains("INVISIBILITY("), "{ap203_text}");
    assert!(losses(&ap203_report, StepLossCode::OccurrenceMetadataOmitted) > 0);
}

#[test]
fn reader_decodes_invisibility_targeting_nauo_and_warns_on_unresolved_target() {
    let step = "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('AP242'),'2;1');
FILE_NAME('asm','1970-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
#1=APPLICATION_CONTEXT('managed model based 3d engineering');
#2=APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',2014,#1);
#3=PRODUCT_CONTEXT('',#1,'mechanical');
#4=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#5=PRODUCT('asm','asm','',(#3));
#6=PRODUCT_DEFINITION_FORMATION('','',#5);
#7=PRODUCT_DEFINITION('asm','',#6,#4);
#8=PRODUCT('part','part','',(#3));
#9=PRODUCT_DEFINITION_FORMATION('','',#8);
#10=PRODUCT_DEFINITION('part','',#9,#4);
#11=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#12)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#13,#14,#15)) REPRESENTATION_CONTEXT('Context','3D'));
#12=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#13,'distance_accuracy_value','confused');
#13=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#14=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#15=(NAMED_UNIT(*) SOLID_ANGLE_UNIT() SI_UNIT($,.STERADIAN.));
#16=CARTESIAN_POINT('',(0.,0.,0.));
#17=DIRECTION('',(0.,0.,1.));
#18=DIRECTION('',(1.,0.,0.));
#19=AXIS2_PLACEMENT_3D('',#16,#17,#18);
#20=SHAPE_REPRESENTATION('asm',(#19),#11);
#21=PRODUCT_DEFINITION_SHAPE('','',#7);
#22=SHAPE_DEFINITION_REPRESENTATION(#21,#20);
#23=SHAPE_REPRESENTATION('part',(#19),#11);
#24=PRODUCT_DEFINITION_SHAPE('','',#10);
#25=SHAPE_DEFINITION_REPRESENTATION(#24,#23);
#26=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-1','HiddenViaNauo','',#7,#10,$);
#27=PRODUCT_DEFINITION_SHAPE('','',#26);
#28=ITEM_DEFINED_TRANSFORMATION('','',#19,#19);
#29=(REPRESENTATION_RELATIONSHIP('','',#23,#20) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#28) SHAPE_REPRESENTATION_RELATIONSHIP());
#30=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#29,#27);
#31=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-unresolved','Unresolved','',#10,#10,$);
#32=INVISIBILITY((#26));
#33=INVISIBILITY((#31));
ENDSEC;
END-ISO-10303-21;
";
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(step.as_bytes()), &DecodeOptions::default())
        .expect("decode STEP with NAUO invisibility");
    let hidden = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("HiddenViaNauo"))
        .expect("HiddenViaNauo occurrence");
    assert_eq!(
        hidden.visible,
        Some(false),
        "occ: {hidden:#?}, losses: {:#?}",
        decoded.report().losses
    );
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::DecodeWarning.kind()),
        "unresolved NAUO in INVISIBILITY must charge DecodeWarning: {:#?}",
        decoded.report().losses
    );
}

#[test]
fn reader_inverts_cto3d_when_relationship_endpoints_reverse_child_and_parent() {
    let step = "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('AP242'),'2;1');
FILE_NAME('asm','1970-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
#1=APPLICATION_CONTEXT('managed model based 3d engineering');
#2=APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',2014,#1);
#3=PRODUCT_CONTEXT('',#1,'mechanical');
#4=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#5=PRODUCT('asm','asm','',(#3));
#6=PRODUCT_DEFINITION_FORMATION('','',#5);
#7=PRODUCT_DEFINITION('asm','',#6,#4);
#8=PRODUCT('part','part','',(#3));
#9=PRODUCT_DEFINITION_FORMATION('','',#8);
#10=PRODUCT_DEFINITION('part','',#9,#4);
#11=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#12)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#13,#14,#15)) REPRESENTATION_CONTEXT('Context','3D'));
#12=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#13,'distance_accuracy_value','confused');
#13=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#14=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#15=(NAMED_UNIT(*) SOLID_ANGLE_UNIT() SI_UNIT($,.STERADIAN.));
#16=CARTESIAN_POINT('',(0.,0.,0.));
#17=DIRECTION('',(0.,0.,1.));
#18=DIRECTION('',(1.,0.,0.));
#19=AXIS2_PLACEMENT_3D('',#16,#17,#18);
#20=SHAPE_REPRESENTATION('asm',(#19,#30),#11);
#21=PRODUCT_DEFINITION_SHAPE('','',#7);
#22=SHAPE_DEFINITION_REPRESENTATION(#21,#20);
#23=SHAPE_REPRESENTATION('part',(#19),#11);
#24=PRODUCT_DEFINITION_SHAPE('','',#10);
#25=SHAPE_DEFINITION_REPRESENTATION(#24,#23);
#26=CARTESIAN_POINT('',(40.,5.,0.));
#27=DIRECTION('',(-1.,0.,0.));
#28=DIRECTION('',(0.,1.,0.));
#29=DIRECTION('',(0.,0.,1.));
#30=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','','',#27,#28,#26,1.,#29);
#31=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-1','ReversedMirrored','',#7,#10,$);
#32=PRODUCT_DEFINITION_SHAPE('','',#31);
#33=(REPRESENTATION_RELATIONSHIP('','',#20,#23) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#30) SHAPE_REPRESENTATION_RELATIONSHIP());
#34=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#33,#32);
ENDSEC;
END-ISO-10303-21;
";
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(step.as_bytes()), &DecodeOptions::default())
        .expect("decode reversed CTO3D");
    let occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("ReversedMirrored"))
        .expect("ReversedMirrored occurrence");
    let rows = occ.transform.expect("inverted transform").rows();
    assert!((rows[0][0] + 1.0).abs() <= 1.0e-9);
    assert!((rows[0][3] - 40.0).abs() <= 1.0e-9);
    assert!((rows[1][3] + 5.0).abs() <= 1.0e-9);
}
