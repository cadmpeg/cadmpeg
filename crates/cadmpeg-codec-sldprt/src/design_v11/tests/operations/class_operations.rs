// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation as Operation, TimelineMarker};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::options::{BodyForm, Boolean};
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
        ir.native.namespace("sldprt").unwrap(),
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
    let mut operation = None;
    dressed(
        ("Feature", class),
        &[],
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
