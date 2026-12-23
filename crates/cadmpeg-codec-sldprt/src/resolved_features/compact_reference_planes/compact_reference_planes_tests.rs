//! Tests for the `compact_reference_planes` module.

use super::{principal_sketch_frame, CompactReferencePlaneIndex, ComponentFrame, PlaneSource};
use crate::classification::PrincipalPlane;
use crate::resolved_features::curves::SketchPlaneFrame;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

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

/// A Front record can turn the plane's axes about its normal: the sketch's
/// u-axis is then not the model X axis. It names no Front fallback.
#[test]
fn a_turned_front_record_gives_the_sketch_axes() {
    // Columns: u = +Y, v = -X, n = +Z.
    let turned = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let record = principal_record_bytes(3, turned, Second::None);
    let index = CompactReferencePlaneIndex::new(&record);
    let placement = index
        .principal_profile_plane(0, record.len())
        .expect("a Front record");
    assert_eq!(placement.plane, PrincipalPlane::Front);
    assert_eq!(
        placement.frame,
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
    );
    assert!(!placement.axes_assumed);
    assert_eq!(index.preserved_principal_fallback(0, record.len()), None);
    // A matrix whose normal is not the Front normal is no Front record.
    let top = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0];
    let record = principal_record_bytes(3, top, Second::None);
    let index = CompactReferencePlaneIndex::new(&record);
    assert_eq!(index.principal_profile_plane(0, record.len()), None);
}
