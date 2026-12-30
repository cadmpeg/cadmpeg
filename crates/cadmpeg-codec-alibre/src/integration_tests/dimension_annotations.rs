// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::pmi::{
    MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition, PmiDimensionKind,
    PmiTarget, PresentationForm,
};
use cadmpeg_test_support::losses::loss_kinds;

use crate::loss::AlibreLossCode;

fn pair(result: &DecodeResult) -> (&PmiAnnotation, &PmiAnnotation) {
    let [dimension, presentation] = result.ir().model.pmi.as_slice() else {
        panic!("{:?}", result.ir().model.pmi)
    };
    (dimension, presentation)
}

fn is_noted(result: &DecodeResult) -> bool {
    loss_kinds(result).contains(&AlibreLossCode::HistoryDimensionAnnotationUnmapped.kind())
}

fn swapped(from: &str, to: &str) -> DecodeResult {
    super::decode(&super::assembly::swap(super::BOX, from, to))
}

#[test]
fn a_box_dimension_measures_the_extrusion_along_its_axis() {
    let result = super::decode(super::BOX);
    let (dimension, _) = pair(&result);
    let PmiDefinition::Dimension(value) = &dimension.definition else {
        panic!("a dimension")
    };
    assert_eq!(value.dimension, PmiDimensionKind::Linear);
    assert_eq!(value.measured, Some(MeasuredIn::Model));
    let Some(MeasuredAlong::Direction(along)) = value.along else {
        panic!("a direction")
    };
    assert_eq!(along.as_raw().map(f64::abs), [0.0, 0.0, 1.0]);
    let Some(Dimension::Parameter(nominal)) = &value.nominal else {
        panic!("a parameter")
    };
    let design = &result.ir().design;
    let parameter = design.parameters.iter().find(|p| p.id == *nominal).unwrap();
    assert_eq!(
        parameter.name.as_ref().map(NonBlankString::as_str),
        Some("D1")
    );
    let PmiTarget::Feature { feature } = &dimension.targets[0].entity else {
        panic!("a feature")
    };
    let feature = design.features.iter().find(|f| f.id == *feature).unwrap();
    assert!(matches!(
        feature.definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Extrude(_)
    ));
    assert!(!is_noted(&result));
}

#[test]
fn a_box_dimension_is_drawn_in_millimetres_in_its_plane() {
    let result = super::decode(super::BOX);
    let (dimension, presentation) = pair(&result);
    let PmiDefinition::Presentation(shown) = &presentation.definition else {
        panic!("a presentation")
    };
    assert_eq!(shown.semantics, std::slice::from_ref(&dimension.id));
    assert!(matches!(
        shown.placement,
        Some(Placement::Plane {
            at: None,
            rotation: None,
            ..
        })
    ));
    let Some(PresentationForm::Dimension(display)) = &shown.form else {
        panic!("a dimension display")
    };
    let anchors: Vec<_> = display.anchors.iter().map(|at| at.get()).collect();
    assert_eq!(anchors, [[0.0, 10.0], [10.0, 10.0]]);
    assert_eq!(
        display.line_at.map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([5.0, 20.0])
    );
    let style = shown.text_style.as_ref().unwrap();
    assert_eq!(style.font_family.as_deref(), Some("Microsoft Sans Serif"));
    assert_eq!(style.height, None);
}

#[test]
fn a_dimension_that_disagrees_keeps_its_stored_place_and_is_noted() {
    for (what, from, to) in [
        (
            "measured value",
            "MEASUREMENT(#104,#315,1.,",
            "MEASUREMENT(#104,#315,2.,",
        ),
        ("tolerance", "TOLERANCE(0.,0.,0,", "TOLERANCE(1.,0.,0,"),
    ] {
        let result = swapped(from, to);
        assert!(is_noted(&result), "{what}");
        assert_eq!(result.ir().model.pmi.len(), 2, "{what}");
    }
}

#[test]
fn a_dimension_in_a_plane_that_is_no_frame_has_no_presentation() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(super::BOX, &arena, &policy).unwrap();
    let container = crate::container::AlibreContainer::open(&ctx, root).unwrap();
    let step = container
        .stream(&ctx, crate::container::STEP_STREAM)
        .unwrap();
    let part = crate::part21::parse(&ctx, step.window()).unwrap();
    let mut history = crate::history::read(&part).unwrap().unwrap();
    for dimension in history.dimension_annotations.values_mut() {
        dimension.plane.y = dimension.plane.x;
    }
    let (ir, losses) = super::history::synthetic::project_of(&history);
    assert_eq!(ir.model.pmi.len(), 1);
    assert!(matches!(
        ir.model.pmi[0].definition,
        PmiDefinition::Dimension(_)
    ));
    let noted = AlibreLossCode::HistoryDimensionAnnotationUnmapped.kind();
    assert_eq!(losses.iter().filter(|loss| loss.code == noted).count(), 1);
}
