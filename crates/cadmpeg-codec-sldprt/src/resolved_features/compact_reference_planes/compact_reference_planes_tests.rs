//! Tests for the `compact_reference_planes` module.

use super::{principal_sketch_frame, CompactReferencePlaneIndex, ComponentFrame, PlaneSource};
use crate::classification::PrincipalPlane;
use crate::resolved_features::curves::SketchPlaneFrame;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

/// The plane table of a lane whose principal planes have the feature numbers
/// `first`, `first + 1` and `first + 2`.
fn principal_table(first: u32) -> HashMap<u32, SketchPlaneFrame> {
    HashMap::from([
        (first, SketchPlaneFrame::principal(PrincipalPlane::Front)),
        (first + 1, SketchPlaneFrame::principal(PrincipalPlane::Top)),
        (
            first + 2,
            SketchPlaneFrame::principal(PrincipalPlane::Right),
        ),
    ])
}

/// A padded record names the plane of the lane's plane table that is the
/// principal plane of its selector, whatever its feature number; a word
/// before it that is the feature number of another plane of the table
/// contradicts it.
#[test]
fn padded_source_resolves_through_the_principal_plane_table() {
    for first in [2u32, 3] {
        let frames = principal_table(first);
        let source = |plane, before| PlaneSource::Padded { plane, before };
        assert_eq!(
            source(PrincipalPlane::Front, None).feature(&frames),
            Some(first)
        );
        assert_eq!(
            source(PrincipalPlane::Front, Some(first)).feature(&frames),
            Some(first)
        );
        assert_eq!(
            source(PrincipalPlane::Top, Some(900)).feature(&frames),
            Some(first + 1)
        );
        assert_eq!(
            source(PrincipalPlane::Front, Some(first + 1)).feature(&frames),
            None
        );
        assert_eq!(PlaneSource::Feature(77).feature(&frames), Some(77));
    }
}

#[test]
fn indexed_component_frames_keep_complete_boundaries_and_ambiguity() {
    let first = principal_sketch_frame(PrincipalPlane::Right);
    let second = principal_sketch_frame(PrincipalPlane::Front);
    let width = super::COMPACT_COMPONENT_PLANE_RECORD_LEN;
    let index = CompactReferencePlaneIndex {
        payload_len: width * 3,
        class_end: None,
        declared: Vec::new(),
        frame_heads: Vec::new(),
        principal_components: Vec::new(),
        component_frames: [(0, 7, first), (width, 7, first), (width * 2, 9, second)]
            .into_iter()
            .map(|(start, source, frame)| {
                (
                    start,
                    ComponentFrame {
                        source,
                        end: start + width,
                        frame,
                        inward: false,
                        kind_three: false,
                    },
                )
            })
            .collect(),
    };
    assert_eq!(index.profile_component_frame(0, 0, width - 1), None);
    assert_eq!(index.profile_component_frame(0, 1, width), Some(first));
    assert_eq!(index.profile_component_frame(0, 0, width * 2), Some(first));
    assert_eq!(index.profile_component_frame(0, 0, width * 3), None);
    assert_eq!(
        index.profile_component_frame(0, width * 2, width * 3),
        Some(second)
    );
    assert_eq!(index.profile_component_frame(0, 0, width * 3 + 1), None);
}

#[test]
fn front_frame_uses_model_xy_with_positive_z_normal() {
    let (origin, normal, u_axis) = principal_sketch_frame(PrincipalPlane::Front);
    assert_eq!(origin, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(normal, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(u_axis, Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(normal.cross(u_axis), Vector3::new(0.0, 1.0, 0.0));
}

#[test]
fn principal_top_uses_positive_y_normal() {
    assert_eq!(
        principal_sketch_frame(PrincipalPlane::Top),
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0)
        )
    );
    assert_eq!(
        principal_sketch_frame(PrincipalPlane::Right),
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0)
        )
    );
}
