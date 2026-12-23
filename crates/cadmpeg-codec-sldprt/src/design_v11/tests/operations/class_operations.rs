// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation as Operation, TimelineMarker};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, ImplicitSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp};
use cadmpeg_ir::design::selection::Picks;

use super::super::dressup::{dressed, unread};

#[test]
fn a_modeled_thread_states_its_helical_form_and_leaves_its_operands_unread() {
    dressed(
        ("Feature", "moSweepThread_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let message = unread(feature, typed);
            assert!(message.contains("the start edge of a modeled thread"));
            let Operation::Thread(thread) = &feature.definition.operation else {
                panic!("expected thread")
            };
            assert!(matches!(thread.face.picks, Picks::Unread));
            assert!(thread
                .start
                .as_ref()
                .is_some_and(|start| matches!(start.picks, Picks::Unread)));
            assert_eq!(thread.spec.modeled, Some(Dimension::Literal(true)));
            assert_eq!(thread.spec.pitch, None);
        },
    );
}

#[test]
fn a_boundary_feature_is_a_loft_whose_sections_are_unread() {
    dressed(
        ("Feature", "moNetBlend_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let message = unread(feature, typed);
            assert!(message.contains("the second-direction curves of a boundary feature"));
            let Operation::Loft(loft) = &feature.definition.operation else {
                panic!("expected loft")
            };
            assert!(loft.cross.is_empty());
        },
    );
}

#[test]
fn a_sketch_driven_pattern_names_each_unread_operand() {
    dressed(
        ("Feature", "moSketchPattern_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let message = unread(feature, typed);
            for operand in [
                "the sketch and ordered points of a sketch-driven pattern",
                "the way the reference point of a sketch-driven pattern was picked",
                "the skipped instances of a sketch-driven pattern",
                "the geometry-pattern switch of a sketch-driven pattern",
                "the seeds of a pattern",
            ] {
                assert!(message.contains(operand), "{operand}");
            }
            let Operation::Pattern(pattern) = &feature.definition.operation else {
                panic!("expected pattern")
            };
            assert!(matches!(pattern.layout, PatternLayout::Native(_)));
        },
    );
}

#[test]
fn a_sketch_picture_keeps_its_native_kind_with_the_reference_image_marker() {
    dressed(
        ("Feature", "moSketchBitmap_c"),
        &[],
        |_| Vec::new(),
        |feature, _, _| {
            let Operation::Native { marker, .. } = &feature.definition.operation else {
                panic!("expected native")
            };
            assert_eq!(*marker, Some(TimelineMarker::ReferenceImage));
        },
    );
}

/// The boolean of a loft that follows a feature of `class` in a part with
/// no other feature.
fn loft_after(class: &str) -> Option<cadmpeg_ir::design::options::Boolean> {
    let ir = super::super::part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Before" id="9"/><Feature Name="Loft" id="10"/></Keywords>"#,
        &[(class, "Before", 9), ("moBlend_c", "Loft", 10)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let (timeline, _, _) = super::super::typed_timeline(&ir, &native);
    let Operation::Loft(loft) = &super::super::timeline_feature(&timeline, "Loft")
        .definition
        .operation
    else {
        panic!("expected loft")
    };
    loft.output.boolean.clone()
}

#[test]
fn a_modeled_thread_changes_the_body_that_the_next_feature_reads() {
    use cadmpeg_ir::design::options::Boolean;

    assert_eq!(loft_after("moCosmeticThread_c"), Some(Boolean::NewBody));
    assert_ne!(loft_after("moSweepThread_c"), Some(Boolean::NewBody));
}

/// States the operation of a feature of `class` with no operand records, and checks that the loss
/// names its unread operands.
fn stated(class: &str) -> Operation {
    stated_with(class, &[])
}

fn stated_with(class: &str, dimensions: &[(&str, &str)]) -> Operation {
    let mut operation = None;
    dressed(
        ("Feature", class),
        dimensions,
        |_| Vec::new(),
        |feature, _, typed| {
            unread(feature, typed);
            operation = Some(feature.definition.operation.clone());
        },
    );
    operation.expect("the feature is checked")
}

#[test]
fn a_surface_revolve_makes_a_sheet_body_of_its_own() {
    let Operation::Revolve(revolve) = stated("moRevolvRefSurf_c") else {
        panic!("expected revolve")
    };
    assert_eq!(revolve.output.body, Some(BodyForm::Sheet));
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
}

#[test]
fn a_fill_pattern_a_face_replacement_and_a_composite_curve_state_their_operation() {
    let Operation::Pattern(pattern) = stated("moAPattern_c") else {
        panic!("expected pattern")
    };
    assert!(matches!(pattern.layout, PatternLayout::Native(_)));
    assert!(matches!(
        stated("moReplaceFace_c"),
        Operation::ReplaceFaces(_)
    ));
    assert!(matches!(stated("moCompositeCurve_c"), Operation::Curve(_)));
}

#[test]
fn a_feature_of_the_sources_own_form_states_its_family_and_kind() {
    let section = |operation: Operation| match operation {
        Operation::ImplicitSweep(sweep) => match &sweep.section {
            ImplicitSection::Native(name) => (name.as_str().to_owned(), sweep.output.clone()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let (bead, output) = section(stated("moWeldBeadFeat_c"));
    assert_eq!(bead, "sldprt:weld_bead");
    assert_eq!(
        (output.body, output.boolean),
        (None, Some(Boolean::NewBody))
    );
    let (parting, output) = section(stated("moMoldPartingGeom_c"));
    assert_eq!(parting, "sldprt:parting_surface");
    assert_eq!(output.body, Some(BodyForm::Sheet));
    for (dimension, kind, expected) in [
        ("LipHeight", "sldprt:lip", BooleanOp::Join),
        ("GrooveHeight", "sldprt:groove", BooleanOp::Cut),
    ] {
        let (name, output) = section(stated_with("moMacroFeature_c", &[(dimension, "2mm")]));
        assert_eq!(name, kind);
        match output.boolean {
            Some(Boolean::Apply { op, .. }) => assert_eq!(op, expected),
            Some(Boolean::NewBody) if expected == BooleanOp::Join => {}
            other => panic!("{kind}: {other:?}"),
        }
    }
    for (class, expected) in [
        ("moMoldPartingLine_c", "sldprt:parting_line"),
        ("moRefCurve_c", "sldprt:reference_curve"),
    ] {
        let Operation::Curve(curve) = stated(class) else {
            panic!("{class}")
        };
        assert!(
            matches!(&curve.definition, CurveDefinition::Native(name) if name.as_str() == expected)
        );
    }
    assert!(matches!(
        stated("moMoldCoreCavitySolids_c"),
        Operation::BoundaryFill(_)
    ));
    assert!(matches!(
        stated("moPPGordonFeature_c"),
        Operation::MoveFaces(_)
    ));
    assert!(matches!(stated("moMoldShutOffSrf_c"), Operation::Patch(_)));
    assert!(matches!(stated("moSketchPattern_c"), Operation::Pattern(_)));
}
