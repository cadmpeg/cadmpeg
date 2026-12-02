//! Reference-plane frames of hole position sketches.

use super::profile_reference_plane_payload;
use crate::resolved_features::compact_reference_planes::CompactReferencePlaneIndex;
use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
use crate::resolved_features::holes::feature_input_sketch_frame;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

fn plane_index(payload: &[u8]) -> CompactReferencePlaneIndex {
    CompactReferencePlaneIndex::new(payload)
}

#[test]
fn midplane_sketch_uses_component_basis_and_never_arbitrary_datum_axis() {
    let plane_frame = SketchPlaneFrame::from_frame(
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
        SketchPlaneUAxisSource::ConstructedMidPlane,
    );
    let frames = HashMap::from([(2, plane_frame)]);

    let with_component = profile_reference_plane_payload(true);
    let index = plane_index(&with_component);
    assert_eq!(
        feature_input_sketch_frame(&with_component, &frames, &index, 0, 0, with_component.len()),
        Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ))
    );

    let without_component = profile_reference_plane_payload(false);
    let index = plane_index(&without_component);
    assert_eq!(
        feature_input_sketch_frame(
            &without_component,
            &frames,
            &index,
            0,
            0,
            without_component.len(),
        ),
        None
    );
}
