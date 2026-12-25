// SPDX-License-Identifier: Apache-2.0
//! The STEP bounds of a face whose outer boundary is the natural boundary of
//! its curve-bounded surface's support.

use cadmpeg_ir::topology::Sense;

use crate::loss::StepLossCode;
use crate::test_support::curve_bounded::{
    implicit_outer_sheet, pinched_ring_patch, ruled_patch, spindle_patch, unbounded_plane,
    unit_square_patch,
};
use crate::test_support::exchange::written_with_losses;
use crate::StepSchema;

fn records(text: &str, entity: &str) -> usize {
    text.matches(&format!("= {entity}(")).count()
}

/// A plane has no natural boundary, so the face's domain is not finite and
/// STEP has no face for it: the writer omits the face and states why.
#[test]
fn implicit_outer_on_an_unbounded_plane_omits_the_face_with_a_loss() {
    let (text, losses) = written_with_losses(
        &implicit_outer_sheet(unbounded_plane(), Sense::Forward),
        StepSchema::Ap214,
    );
    assert!(losses.iter().any(|loss| {
        loss.code == StepLossCode::FaceImplicitOuterBoundUnwritable.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("the support is unbounded")
    }));
    assert_eq!(records(&text, "ADVANCED_FACE"), 0);
    assert_eq!(records(&text, "FACE_BOUND"), 0);
}

/// A NURBS support states its parameter rectangle, which the writer emits as
/// the face's outer bound beside the hole's bound.
#[test]
fn implicit_outer_on_a_nurbs_patch_writes_the_parameter_rectangle() {
    for sense in [Sense::Forward, Sense::Reversed] {
        let (text, losses) = written_with_losses(
            &implicit_outer_sheet(unit_square_patch(), sense),
            StepSchema::Ap214,
        );
        assert!(!losses
            .iter()
            .any(|loss| loss.code == StepLossCode::FaceImplicitOuterBoundUnwritable.kind()));
        assert_eq!(records(&text, "ADVANCED_FACE"), 1);
        assert_eq!(records(&text, "FACE_OUTER_BOUND"), 1);
        assert_eq!(records(&text, "FACE_BOUND"), 1);
        assert_eq!(records(&text, "EDGE_CURVE"), 8);
        assert_eq!(records(&text, "VERTEX_POINT"), 8);
    }
}

/// Two opposite sides that are one curve are one seam edge with two uses, and
/// a side at one point is a vertex.
#[test]
fn implicit_outer_writes_a_seam_once_and_leaves_out_a_side_at_a_point() {
    let ring = [[0.0, 0.0], [4.0, 0.0], [0.0, 4.0], [0.0, 0.0]];
    // A gap within the linear tolerance closes the ring as an exact one does.
    let open = [[0.0, 0.0], [4.0, 0.0], [0.0, 4.0], [1.0e-7, 0.0]];
    let tip = [[1.0, 1.0]; 4];
    let bow = [[0.0, 0.0], [1.0, -1.0], [2.0, -1.0], [3.0, 0.0]];
    let (seam, plain) = ((1, 2), (0, 0));
    for (low, high, edges, vertices, (seam_curves, seam_edges)) in [
        (ring, ring, 3, 2, seam),
        (open, open, 3, 2, seam),
        (bow, tip, 3, 3, plain),
        (tip, bow, 3, 3, plain),
    ] {
        for sense in [Sense::Forward, Sense::Reversed] {
            let (text, losses) = written_with_losses(
                &implicit_outer_sheet(ruled_patch(low, high), sense),
                StepSchema::Ap214,
            );
            assert!(!losses
                .iter()
                .any(|loss| loss.code == StepLossCode::FaceImplicitOuterBoundUnwritable.kind()));
            assert_eq!(records(&text, "ADVANCED_FACE"), 1);
            assert_eq!(records(&text, "FACE_OUTER_BOUND"), 1);
            assert_eq!(records(&text, "EDGE_CURVE"), 4 + edges);
            assert_eq!(records(&text, "VERTEX_POINT"), 4 + vertices);
            assert_eq!(records(&text, "SEAM_CURVE"), seam_curves);
            assert_eq!(records(&text, "SEAM_EDGE"), seam_edges);
        }
    }
}

/// A support with a seam whose two other sides are points, two or one, closes
/// on itself. Its natural boundary bounds nothing, so the hole is the only
/// bound.
#[test]
fn implicit_outer_on_a_support_that_closes_on_itself_writes_no_outer_bound() {
    let ring = [[0.0, 0.0], [4.0, 0.0], [0.0, 4.0], [0.0, 0.0]];
    for support in [spindle_patch, pinched_ring_patch] {
        let (text, losses) = written_with_losses(
            &implicit_outer_sheet(support(ring, [1.0, 1.0]), Sense::Forward),
            StepSchema::Ap214,
        );
        assert!(!losses
            .iter()
            .any(|loss| loss.code == StepLossCode::FaceImplicitOuterBoundUnwritable.kind()));
        assert_eq!(records(&text, "ADVANCED_FACE"), 1);
        assert_eq!(records(&text, "FACE_OUTER_BOUND"), 0);
        assert_eq!(records(&text, "FACE_BOUND"), 1);
    }
}
