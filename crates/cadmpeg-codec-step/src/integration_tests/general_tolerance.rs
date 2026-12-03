// SPDX-License-Identifier: Apache-2.0
//! A dimension that states a general tolerance keeps its characteristic.
//! The tolerance table is not written, and the write charges the loss.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{
    PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::products::{GeneralTolerance, LinearGeneral};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FiniteReal;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::{StepSchema, StepWriteOptions};

#[test]
fn a_stated_general_tolerance_is_dropped_and_the_characteristic_is_written() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    let definition_id = {
        let definition = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.is_root())
            .expect("root definition");
        definition.general_tolerance = Some(GeneralTolerance {
            linear: Some(LinearGeneral::Uniform(Deviations {
                lower: FiniteReal::new(-0.1).expect("finite lower"),
                upper: FiniteReal::new(0.1).expect("finite upper"),
            })),
            angular: None,
        });
        definition.id.as_str().to_owned()
    };
    let face = ir.geometry.faces[0].id.clone();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(Dimension::Literal(
        PmiValue::new(12.5, PmiQuantity::Length).expect("finite nominal"),
    ));
    dimension.tolerance = Some(Tolerance::General);
    let annotation_id = PmiId::mint("test:model:pmi#width").expect("annotation identity");
    let mut annotation = PmiAnnotation::new(
        annotation_id.clone(),
        vec![PmiTarget::Face { face }.into()],
        PmiDefinition::Dimension(dimension),
    );
    annotation.name = Some("width".to_owned());
    ir.model.pmi.push(annotation);

    let mut output = Vec::new();
    let report = write_step(
        &ir,
        &mut output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write the dimension");
    let dropped: Vec<_> = report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "general_tolerance.dropped")
        .collect();
    let [loss] = dropped.as_slice() else {
        panic!("one general-tolerance loss: {dropped:?}");
    };
    assert_eq!(loss.code.namespace(), "export");
    assert_eq!(loss.severity, Severity::Warning);
    let message = loss.message.as_str();
    assert!(names(message, annotation_id.as_str()), "{message}");
    assert!(names(message, &definition_id), "{message}");
    assert!(!report
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::PmiAnnotationNotWritten.kind() }));
    let text = String::from_utf8(output).expect("STEP text");
    assert!(text.contains("DIMENSIONAL_SIZE("), "{text}");
    assert!(
        text.contains("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION("),
        "{text}"
    );
    assert!(text.contains("LENGTH_MEASURE(12.5)"), "{text}");
    assert!(!text.contains("PLUS_MINUS_TOLERANCE("), "{text}");
    assert!(!text.contains("DEFAULT_TOLERANCE_TABLE("), "{text}");
}

/// Whether `message` names `id` as a whole token (§3.2).
fn names(message: &str, id: &str) -> bool {
    message
        .split(|character: char| character.is_whitespace() || matches!(character, ',' | ';'))
        .any(|token| token == id)
}
