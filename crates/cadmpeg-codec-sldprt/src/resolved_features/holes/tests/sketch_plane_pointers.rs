//! Profiles bound through the plane pointer that ends their `sgSketch`
//! (`sldprt.md` §2.3).

use crate::carchive::reader::{PlaneObject, SketchPlanePointer};
use crate::classification::PrincipalPlane;
use crate::resolved_features::compact_reference_planes::{
    principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
};
use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
use crate::resolved_features::holes::{feature_input_support_frame_with_cache, LaneWalk};
use crate::resolved_features::reference_geometry::WalkedClasses;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

type Frame = (Point3, Vector3, Vector3);

const DECLARED_RECORD: std::ops::Range<usize> = 27..27 + 67;

const DATUM: u32 = 9;

fn datum_frame() -> Frame {
    (
        Point3::new(0.0, 0.0, 15.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
}

fn lane() -> (Vec<u8>, [(usize, usize); 3]) {
    let mut payload = super::profile_reference_plane_payload(false);
    let front_end = payload.len();
    let mut datum = payload[DECLARED_RECORD].to_vec();
    datum[..4].copy_from_slice(&DATUM.to_le_bytes());
    payload.extend([0u8; 8]);
    payload.extend(&datum);
    let datum_end = payload.len();
    payload.extend([0u8; 64]);
    let profile = (datum_end, payload.len());
    (payload, [(0, front_end), (front_end, datum_end), profile])
}

fn frames() -> HashMap<u32, SketchPlaneFrame> {
    HashMap::from([
        (
            2,
            SketchPlaneFrame::from_frame(
                principal_sketch_frame(PrincipalPlane::Front),
                SketchPlaneUAxisSource::Native,
            ),
        ),
        (
            DATUM,
            SketchPlaneFrame::from_frame(datum_frame(), SketchPlaneUAxisSource::Native),
        ),
    ])
}

fn pointer(site: usize, plane: Option<(usize, usize)>) -> SketchPlanePointer {
    SketchPlanePointer {
        site,
        plane: plane.map(|(start, end)| PlaneObject {
            start,
            end,
            feature: None,
        }),
    }
}

fn bind(
    payload: &[u8],
    frames: &HashMap<u32, SketchPlaneFrame>,
    pointers: &[SketchPlanePointer],
    [context, start, end]: [usize; 3],
) -> Option<(Frame, PlaneBinding)> {
    let index = CompactReferencePlaneIndex::new(payload);
    feature_input_support_frame_with_cache(
        None,
        payload,
        frames,
        &index,
        LaneWalk {
            pointers,
            classes: WalkedClasses::default(),
        },
        [context, start, end],
    )
    .map(|support| (support.frame, support.binding))
}

#[test]
fn plane_pointer_decides_over_an_own_component_frame() {
    let (mut payload, [front, datum, (start, _)]) = lane();
    let mut record = [0u8; 138];
    record[14] = 1;
    let fields = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, -0.031, 1.0,
    ];
    for (index, value) in fields.into_iter().enumerate() {
        let at = 15 + index * 8;
        record[at..at + 8].copy_from_slice(&f64::to_le_bytes(value));
    }
    record[122..126].copy_from_slice(&4u32.to_le_bytes());
    record[126..130].copy_from_slice(&[0xff; 4]);
    payload.extend(record);
    payload.extend([0u8; 16]);
    let end = payload.len();
    let frames = frames();
    let interval = [datum.0, start, end];
    let component = (
        Point3::new(0.0, 31.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    assert_eq!(
        bind(&payload, &frames, &[], interval),
        Some((component, PlaneBinding::Stored))
    );
    assert_eq!(
        bind(
            &payload,
            &frames,
            &[pointer(start + 8, Some(front))],
            interval
        ),
        Some((
            principal_sketch_frame(PrincipalPlane::Front),
            PlaneBinding::Stored
        ))
    );
}

#[test]
fn the_plane_pointer_names_the_support_of_a_profile_without_plane_records() {
    use crate::resolved_features::sketch_supports::{named_plane, NamedPlane};
    let (payload, [front, datum, (start, end)]) = lane();
    let index = CompactReferencePlaneIndex::new(&payload);
    let named = |pointers: &[SketchPlanePointer]| {
        named_plane(&index, &frames(), pointers, [datum.0, start, end])
    };
    assert_eq!(named(&[]), Some(NamedPlane::Object(DATUM)));
    assert_eq!(
        named(&[pointer(start + 8, Some(front))]),
        Some(NamedPlane::Object(2))
    );
}

/// The class of a feature makes it a sketch, also where its element has
/// another name.
#[test]
fn a_sketch_of_another_element_name_takes_its_support_frame() {
    use crate::records::{FeatureInputName, FeatureSource, ObjectId};
    use crate::resolved_features::holes::sketch_feature_frames_with_cache;
    use crate::resolved_features::lane_cache::CachedLaneContext;
    use crate::test_support::records::{feature_lane, history_feature, input_name};

    let mut lane = feature_lane("lane", super::profile_reference_plane_payload(true));
    lane.names = vec![FeatureInputName {
        object_id: ObjectId::from_value(1),
        ..input_name("name", "lane", 0, "Sketch1")
    }];
    let framed = |element: &str| {
        let mut feature = history_feature("sketch", "Sketch1", "", Some("moProfileFeature_c"));
        feature.xml_tag = element.into();
        feature.source_id = FeatureSource::from_value(1);
        let histories = [super::history(vec![feature])];
        let lanes = std::slice::from_ref(&lane);
        sketch_feature_frames_with_cache(CachedLaneContext::default(), &[], &histories, lanes)
            .all
            .remove("sketch")
            .map(|support| support.frame)
    };
    assert!(framed("Sketch").is_some());
    assert_eq!(framed("Feature"), framed("Sketch"));
}
