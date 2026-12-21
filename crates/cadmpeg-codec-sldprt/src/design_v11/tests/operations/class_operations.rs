// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation as Operation, TimelineMarker};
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
