//! Native feature-object range tests.

use super::{lane_with_position_reference, native_history};
use crate::resolved_features::holes::feature_object_byte_ranges;

const EPS_MARKER_FRAME: f64 = 1.0e-8;

#[test]
fn feature_object_ranges_preserve_named_object_bounds() {
    let histories = [native_history()];
    let lane = lane_with_position_reference(7);
    let ranges = feature_object_byte_ranges(&histories, &lane);
    assert_eq!(
        ranges.get("native-hole"),
        Some(&(0, 0, lane.native_payload.len()))
    );
}

#[test]
fn feature_object_ranges_preserve_equal_offset_history_order() {
    let mut history = native_history();
    let mut second = history.features[0].clone();
    second.id = "second-hole".into();
    history.features.push(second);
    let lane = lane_with_position_reference(7);
    let histories = [history];
    let ranges = feature_object_byte_ranges(&histories, &lane);
    assert_eq!(ranges.get("native-hole"), Some(&(0, 0, 0)));
    assert_eq!(
        ranges.get("second-hole"),
        Some(&(0, 0, lane.native_payload.len()))
    );
}

#[test]
fn own_principal_component_record_names_the_profile_plane() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::{
        feature_input_sketch_frame, feature_input_support_frame_with_cache,
        principal_profile_frame, reference_support_frame,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashMap;

    const QUANTUM: f64 = 1.0e-8;

    for (source, selector, matrix) in [
        (
            3u32,
            2u32,
            [1.0f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0],
        ),
        (
            4u32,
            1u32,
            [0.0f64, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0],
        ),
    ] {
        let mut payload = super::profile_reference_plane_payload(false);
        let start = payload.len();
        let mut component = [0u8; 138];
        component[..4].copy_from_slice(&source.to_le_bytes());
        component[10..14].copy_from_slice(&selector.to_le_bytes());
        component[14] = 1;
        for (index, value) in matrix.into_iter().chain([0.0, 0.0, 0.0, 1.0]).enumerate() {
            let offset = 15 + index * 8;
            component[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        component[122..126].copy_from_slice(&4u32.to_le_bytes());
        component[126..130].fill(0xff);
        payload.extend(component);
        let index = CompactReferencePlaneIndex::new(&payload);
        let front = principal_sketch_frame(PrincipalPlane::Front);
        let frames = HashMap::from([(
            2,
            SketchPlaneFrame::from_frame(front, SketchPlaneUAxisSource::Native),
        )]);
        let plane = if selector == 2 {
            PrincipalPlane::Top
        } else {
            PrincipalPlane::Right
        };
        let principal = Some((principal_sketch_frame(plane), plane));
        // The profile's own principal record names its plane, whether the
        // Front reference comes from the preceding object or the lane default,
        // for the sketch and for the hole positions that the profile gives.
        for context in [0, start] {
            assert_eq!(
                principal_profile_frame(&frames, &index, context, start, payload.len()),
                principal
            );
            assert_eq!(
                feature_input_sketch_frame(
                    &payload,
                    &frames,
                    &index,
                    context,
                    start,
                    payload.len()
                ),
                Some(principal_sketch_frame(plane))
            );
            assert_eq!(
                feature_input_support_frame_with_cache(
                    None,
                    &payload,
                    &frames,
                    &index,
                    &[],
                    [context, start, payload.len()],
                )
                .map(|support| support.binding),
                Some(PlaneBinding::Principal(plane))
            );
            // A sketch block definition takes its frame from its plane
            // reference: beside the same record it keeps the Front lane
            // fallback frame.
            assert_eq!(
                reference_support_frame(&payload, &frames, &index, context, start, payload.len())
                    .map(|support| (support.frame, support.binding)),
                Some((
                    (
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, -1.0, 0.0),
                        Vector3::new(0.0, 0.0, -1.0),
                    ),
                    PlaneBinding::FrontFallback
                ))
            );
            let frame = principal_sketch_frame(plane);
            let sketch = crate::design_read::sketches::Sketch {
                id: cadmpeg_ir::design::ids::SketchId::mint("sldprt:model:sketch#markers:1:1")
                    .unwrap(),
                name: None,
                configuration: None,
                placement: crate::design_read::sketches::SketchPlacement::try_resolved(
                    frame.0, frame.1, frame.2,
                )
                .unwrap(),
                profiles: crate::design_read::sketches::SketchProfiles::default(),
                native_ref: None,
            };
            let point = crate::resolved_features::grid::quantize(
                cadmpeg_ir::math::Point2::new(3.0, -2.0),
                QUANTUM,
            );
            let transform = crate::resolved_features::holes::feature_input_sketch_marker_transform(
                &frames,
                &index,
                [context, start, payload.len()],
                &sketch,
                QUANTUM,
                true,
            )
            .unwrap();
            // The marker pair `(a, b)` is the local sketch coordinate: Top
            // `(a, 0, -b)`, Right `(0, b, -a)`.
            assert_eq!(transform.apply(point), point.cells());
            let v_axis = frame.1.cross(frame.2);
            let model = frame.0.translated(frame.2, 3.0).translated(v_axis, -2.0);
            assert_eq!(
                model,
                match plane {
                    PrincipalPlane::Top => Point3::new(3.0, 0.0, 2.0),
                    _ => Point3::new(0.0, -2.0, -3.0),
                }
            );
        }
        let declared = super::profile_reference_plane_payload(false);
        let declared_start = b"moCompRefPlane_c".len() + 11;
        let mut reused = payload[..start].to_vec();
        let context = reused.len();
        reused.extend(&declared[declared_start..declared_start + 67]);
        let profile_start = reused.len();
        reused.extend(&payload[start..]);
        let reused_index = CompactReferencePlaneIndex::new(&reused);
        assert_eq!(
            principal_profile_frame(&frames, &reused_index, context, profile_start, reused.len()),
            principal
        );
        let mut invalid = payload.clone();
        invalid[start + 15..start + 23].copy_from_slice(&2.0f64.to_le_bytes());
        let invalid_index = CompactReferencePlaneIndex::new(&invalid);
        assert_eq!(
            feature_input_sketch_frame(&invalid, &frames, &invalid_index, 0, start, invalid.len()),
            Some(front)
        );
        let placed = (Point3::new(1.0, 0.0, 0.0), front.1, front.2);
        let frames = HashMap::from([(
            2,
            SketchPlaneFrame::from_frame(placed, SketchPlaneUAxisSource::Native),
        )]);
        assert_eq!(
            feature_input_sketch_frame(&payload, &frames, &index, 0, start, payload.len()),
            Some(principal_sketch_frame(plane))
        );
        assert_eq!(
            principal_profile_frame(&frames, &index, 0, start, payload.len()),
            principal
        );
    }
}

#[test]
fn serialized_offset_component_uses_model_plane_and_local_markers() {
    use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
    use crate::resolved_features::compact_reference_planes::CompactReferencePlaneIndex;
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::grid::quantize;
    use crate::resolved_features::holes::{
        feature_input_sketch_frame, feature_input_sketch_marker_transform,
    };
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use std::collections::HashMap;

    const QUANTUM: f64 = 1.0e-8;
    for distance in [-6.0, 6.0] {
        let mut payload = [0u8; 138];
        payload[..4].copy_from_slice(&7u32.to_le_bytes());
        payload[14] = 1;
        for (index, value) in [
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            -1.0,
            0.0,
            0.0,
            0.0,
            -distance / 1000.0,
            1.0,
        ]
        .into_iter()
        .enumerate()
        {
            let offset = 15 + index * 8;
            payload[offset..offset + 8].copy_from_slice(&f64::to_le_bytes(value));
        }
        payload[122..126].copy_from_slice(&4u32.to_le_bytes());
        payload[126..130].fill(0xff);
        let expected = (
            Point3::new(0.0, distance, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let frames = HashMap::from([(
            7,
            SketchPlaneFrame::from_frame(expected, SketchPlaneUAxisSource::ResolvedSupportPlane),
        )]);
        let index = CompactReferencePlaneIndex::new(&payload);
        let frame = feature_input_sketch_frame(&payload, &frames, &index, 0, 0, payload.len())
            .expect("paired component plane");
        assert_eq!(frame, expected);
        let sketch = Sketch {
            id: SketchId::mint("sldprt:model:sketch#synthetic-offset").unwrap(),
            name: None,
            configuration: None,
            placement: SketchPlacement::try_resolved(frame.0, frame.1, frame.2).unwrap(),
            profiles: SketchProfiles::default(),
            native_ref: None,
        };
        let transform = feature_input_sketch_marker_transform(
            &frames,
            &index,
            [0, 0, payload.len()],
            &sketch,
            QUANTUM,
            false,
        )
        .expect("local marker coordinates");
        let point = quantize(Point2::new(3.0, -2.0), QUANTUM);
        assert_eq!(transform.apply(point), point.cells());
        let v_axis = frame.1.cross(frame.2);
        let world = frame.0.translated(frame.2, 3.0).translated(v_axis, -2.0);
        assert_eq!(world, Point3::new(3.0, distance, 2.0));
        let opposite = (Point3::new(0.0, -distance, 0.0), frame.1, frame.2);
        let opposite_frames = HashMap::from([(
            7,
            SketchPlaneFrame::from_frame(opposite, SketchPlaneUAxisSource::ResolvedSupportPlane),
        )]);
        assert_eq!(
            feature_input_sketch_frame(&payload, &opposite_frames, &index, 0, 0, payload.len()),
            Some(opposite)
        );
        let rejected = feature_input_sketch_marker_transform(
            &opposite_frames,
            &index,
            [0, 0, payload.len()],
            &sketch,
            QUANTUM,
            false,
        )
        .unwrap();
        assert_ne!(rejected.apply(point), point.cells());
    }
}

#[test]
fn enclosing_custom_component_retains_its_profile_frame() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::{feature_input_sketch_frame, principal_profile_frame};
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashMap;

    let mut component = [0u8; 138];
    component[..4].copy_from_slice(&7u32.to_le_bytes());
    component[14] = 1;
    for (index, value) in [
        1.0f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .enumerate()
    {
        let offset = 15 + index * 8;
        component[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    component[122..126].copy_from_slice(&4u32.to_le_bytes());
    component[126..130].fill(0xff);
    let mut payload = super::profile_reference_plane_payload(false);
    payload.extend(component);
    let start = payload.len();
    component[..4].copy_from_slice(&3u32.to_le_bytes());
    component[10..14].copy_from_slice(&2u32.to_le_bytes());
    payload.extend(component);
    let index = CompactReferencePlaneIndex::new(&payload);
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )]);
    assert_eq!(
        principal_profile_frame(&frames, &index, 0, start, payload.len()),
        None
    );
    assert_eq!(
        feature_input_sketch_frame(&payload, &frames, &index, 0, start, payload.len()),
        Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0)
        ))
    );
}

/// The support frame records whether its Top frame comes from a plane
/// reference that names the principal Top plane: a stored plane frame equal to
/// the Top frame is not that route.
#[test]
fn support_frame_records_a_principal_top_reference() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::PlaneBinding;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::{feature_input_support_frame_with_cache, SupportFrame};
    use std::collections::HashMap;

    let mut payload = super::profile_reference_plane_payload(false);
    let source = b"moCompRefPlane_c".len() + 11;
    payload[source..source + 4].copy_from_slice(&3u32.to_le_bytes());
    let index = CompactReferencePlaneIndex::new(&payload);
    let top = principal_sketch_frame(PrincipalPlane::Top);
    for (reference, binding) in [
        (
            SketchPlaneFrame::principal(PrincipalPlane::Top),
            PlaneBinding::TopReference,
        ),
        (
            SketchPlaneFrame::from_frame(top, SketchPlaneUAxisSource::Native),
            PlaneBinding::Stored,
        ),
    ] {
        let frames = HashMap::from([(3, reference)]);
        assert_eq!(
            feature_input_support_frame_with_cache(
                None,
                &payload,
                &frames,
                &index,
                &[],
                [0, 0, payload.len()],
            ),
            Some(SupportFrame {
                frame: top,
                binding,
            })
        );
    }
}

/// A profile whose own object holds no plane record takes the reference of
/// the preceding object or the lane default, and that binding is assumed; a
/// record inside the profile is stored.
#[test]
fn support_frame_from_the_preceding_object_or_the_lane_is_assumed() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::feature_input_support_frame_with_cache;
    use std::collections::HashMap;

    let mut payload = super::profile_reference_plane_payload(false);
    let record_end = payload.len();
    payload.extend([0u8; 64]);
    let index = CompactReferencePlaneIndex::new(&payload);
    let front = principal_sketch_frame(PrincipalPlane::Front);
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(front, SketchPlaneUAxisSource::Native),
    )]);
    let binding = |context, start| {
        feature_input_support_frame_with_cache(
            None,
            &payload,
            &frames,
            &index,
            &[],
            [context, start, payload.len()],
        )
        .map(|support| (support.frame, support.binding))
    };
    assert_eq!(binding(0, 0), Some((front, PlaneBinding::Stored)));
    let borrowed = PlaneBinding::Borrowed { own_records: false };
    assert_eq!(binding(0, record_end), Some((front, borrowed)));
    assert_eq!(binding(record_end, record_end), Some((front, borrowed)));
}

/// A profile whose own object holds a declared Front record and a
/// principal-plane component record takes the principal plane, whether the
/// part numbers the principal planes from 2 or from 3, and its own declared
/// record binds it where it lies after the lane's class name.
#[test]
fn own_declared_front_record_keeps_the_principal_plane_in_both_numberings() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::{
        feature_input_support_frame_with_cache, principal_profile_frame,
    };
    use std::collections::HashMap;

    let header = super::profile_reference_plane_payload(false);
    let record_start = b"moCompRefPlane_c".len() + 11;
    let front = principal_sketch_frame(PrincipalPlane::Front);
    for front_number in [2u32, 3] {
        let mut declared = header[record_start..record_start + 67].to_vec();
        declared[..4].copy_from_slice(&front_number.to_le_bytes());
        let mut payload = header[..record_start].to_vec();
        payload.extend(&declared);
        payload.extend([0xaa; 24]);
        let start = payload.len();
        payload.extend(&declared);
        let declared_only_end = payload.len();
        let mut component = [0u8; 138];
        component[..4].copy_from_slice(&(front_number + 1).to_le_bytes());
        component[10..14].copy_from_slice(&2u32.to_le_bytes());
        component[14] = 1;
        for (index, value) in [
            1.0f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]
        .into_iter()
        .enumerate()
        {
            let offset = 15 + index * 8;
            component[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        // A trailer count of 3, as some parts write it.
        component[122..126].copy_from_slice(&3u32.to_le_bytes());
        component[126..130].fill(0xff);
        payload.extend(component);
        let index = CompactReferencePlaneIndex::new(&payload);
        let frames = HashMap::from([(
            front_number,
            SketchPlaneFrame::from_frame(front, SketchPlaneUAxisSource::Native),
        )]);
        assert_eq!(
            principal_profile_frame(&frames, &index, 0, start, payload.len()),
            Some((
                principal_sketch_frame(PrincipalPlane::Top),
                PrincipalPlane::Top
            )),
            "Front numbered {front_number}"
        );
        let support = feature_input_support_frame_with_cache(
            None,
            &payload,
            &frames,
            &index,
            &[],
            [0, start, declared_only_end],
        )
        .map(|support| (support.frame, support.binding));
        assert_eq!(support, Some((front, PlaneBinding::Stored)));
        let support = feature_input_support_frame_with_cache(
            None,
            &payload,
            &frames,
            &index,
            &[],
            [0, start, payload.len()],
        )
        .map(|support| (support.frame, support.binding));
        assert_eq!(
            support,
            Some((
                principal_sketch_frame(PrincipalPlane::Top),
                PlaneBinding::Principal(PrincipalPlane::Top)
            ))
        );
    }
}

/// A marker sketch whose own lane gives no frame takes the frame table's
/// principal Top frame, and reads its marker pairs as Top sketch coordinates
/// (`sldprt.md` §3.3) by the same decision: the projected entities and the
/// readers that follow the feature's coordinate tag agree.
#[test]
fn table_top_frame_reads_marker_pairs_by_the_same_decision() {
    use crate::classification::PrincipalPlane;
    use crate::design_read::sketches::SketchGeometryDefinition;
    use crate::resolved_features::compact_reference_planes::principal_sketch_frame;
    use crate::resolved_features::grid::quantize;
    use crate::resolved_features::transforms::feature_sketch_marker_transform;
    use cadmpeg_ir::math::Point2;

    let (history, lanes, position) = super::table_top_position_sketch();
    let mut features = vec![position];
    let (sketches, entities) = super::project_marker_sketches(&mut features, &history, &lanes);

    let [sketch] = sketches.as_slice() else {
        panic!("one marker sketch: {sketches:?}");
    };
    let (origin, normal, u_axis) = principal_sketch_frame(PrincipalPlane::Top);
    assert_eq!(
        sketch.resolved_placement().map(|(origin, normal, u_axis)| (
            origin.get(),
            normal.get(),
            u_axis.get()
        )),
        Some((origin, normal, u_axis))
    );
    assert_eq!(
        features[0].component,
        Some(
            crate::resolved_features::compact_reference_planes::PlaneBinding::Principal(
                PrincipalPlane::Top
            )
        )
    );
    let [entity] = entities.as_slice() else {
        panic!("one point entity: {entities:?}");
    };
    assert!(matches!(
        *entity.geometry.definition(),
        SketchGeometryDefinition::Point { position } if position.get() == Point2::new(2.0, 3.0)
    ));
    let stored = quantize(Point2::new(2.0, 3.0), 1.0e-8);
    assert_eq!(
        feature_sketch_marker_transform(sketch, EPS_MARKER_FRAME, &features)
            .and_then(|transform| transform.apply(stored)),
        stored.cells()
    );
}

#[test]
fn picture_object_does_not_end_the_support_interval() {
    let mut history = native_history();
    let mut picture = history.features[0].clone();
    picture.id = "picture".into();
    picture.name = "picture".into();
    picture.source_id = crate::records::FeatureSource::from_value(31);
    picture.input_class = Some("moSketchBitmap_c".into());
    history.features.push(picture);
    let mut lane = lane_with_position_reference(7);
    let mut name = lane.names[0].clone();
    name.id = "picture-name".into();
    name.value = "picture".into();
    name.object_id = crate::records::ObjectId::from_value(31);
    name.offset = 1;
    lane.names.push(name);
    let histories = [history];
    let ranges = feature_object_byte_ranges(&histories, &lane);
    assert_eq!(
        ranges.get("native-hole"),
        Some(&(0, 0, lane.native_payload.len()))
    );
    assert!(!ranges.contains_key("picture"));
}

#[test]
fn profile_face_frame_overrides_inherited_front_reference() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::reference_support_frame;
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashMap;

    let mut payload = super::profile_reference_plane_payload(false);
    let start = payload.len();
    payload.extend(b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c");
    let body = payload.len();
    payload.resize(body + 97, 0);
    for (offset, value) in [(8, 0.02_f64), (32, 1.0), (49, 1.0), (89, -1.0)] {
        payload[body + offset..body + offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[body + 48] = 1;
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )]);
    let index = CompactReferencePlaneIndex::new(&payload);
    let support =
        reference_support_frame(&payload, &frames, &index, 0, start, payload.len()).unwrap();
    assert_eq!(support.binding, PlaneBinding::Stored);
    assert_eq!(
        support.frame,
        (
            Point3::new(0.0, 20.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
    );
    payload[body + 48] = 0;
    let index = CompactReferencePlaneIndex::new(&payload);
    assert!(matches!(
        reference_support_frame(&payload, &frames, &index, 0, start, payload.len())
            .unwrap()
            .binding,
        PlaneBinding::Borrowed { .. }
    ));
}

/// A lane whose profile object `[start, end)`, after the object from
/// `context`, holds a class-referenced `moFaceRefPlnData_c` frame of the face
/// at `z = -30` with outward normal `-Z`: u-axis `-X`, stored v-axis `+Y`.
/// An earlier profile's record declares the class. The offsets of the
/// class-reference word and the frame body follow the interval.
fn class_referenced_face_payload() -> (Vec<u8>, [usize; 3], usize, usize) {
    let mut payload = super::profile_reference_plane_payload(false);
    let context = payload.len();
    payload.extend(b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c");
    payload.resize(payload.len() + 97, 0);
    let start = payload.len();
    payload.extend([0u8; 16]);
    let tag = payload.len();
    payload.extend(0x826c_u16.to_le_bytes());
    let body = payload.len();
    payload.resize(body + 97, 0);
    for (offset, value) in [(16, -0.03_f64), (40, -1.0), (49, -1.0), (81, 1.0)] {
        payload[body + offset..body + offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[body + 48] = 1;
    payload.extend([0u8; 16]);
    let end = payload.len();
    (payload, [context, start, end], tag, body)
}

/// The Front plane that the lane's declared reference names, by feature
/// number `2`.
fn front_plane_frames(
) -> std::collections::HashMap<u32, crate::resolved_features::curves::SketchPlaneFrame> {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::principal_sketch_frame;
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    std::collections::HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )])
}

/// The model-space frame of the face that [`class_referenced_face_payload`]
/// stores.
fn class_referenced_face() -> (
    cadmpeg_ir::math::Point3,
    cadmpeg_ir::math::Vector3,
    cadmpeg_ir::math::Vector3,
) {
    use cadmpeg_ir::math::{Point3, Vector3};
    (
        Point3::new(0.0, 0.0, -30.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(-1.0, 0.0, 0.0),
    )
}

/// A profile that would borrow the lane's plane takes the face frame of its
/// own class-referenced `moFaceRefPlnData_c` record, and reads its marker
/// pairs as local sketch coordinates on it.
#[test]
fn class_referenced_face_frame_replaces_a_borrowed_plane_and_reads_markers_locally() {
    use crate::classification::PrincipalPlane;
    use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::grid::quantize;
    use crate::resolved_features::holes::{
        feature_input_sketch_marker_transform, feature_input_support_frame_with_cache,
    };
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;

    const QUANTUM: f64 = 1.0e-8;
    let (payload, interval, tag, body) = class_referenced_face_payload();
    let frames = front_plane_frames();
    let face = class_referenced_face();
    let support = |payload: &[u8]| {
        let index = CompactReferencePlaneIndex::new(payload);
        feature_input_support_frame_with_cache(None, payload, &frames, &index, &[], interval)
            .map(|support| (support.frame, support.binding))
    };
    assert_eq!(
        support(&payload),
        Some((face, PlaneBinding::ClassReferencedFace { local: true }))
    );
    let mut untagged = payload.clone();
    untagged[tag + 1] = 0x02;
    assert_eq!(
        support(&untagged),
        Some((
            principal_sketch_frame(PrincipalPlane::Front),
            PlaneBinding::Borrowed { own_records: false }
        ))
    );

    let sketch = Sketch {
        id: SketchId::mint("sldprt:model:sketch#markers:1:2").unwrap(),
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(face.0, face.1, face.2).unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    };
    let transform = |payload: &[u8]| {
        let index = CompactReferencePlaneIndex::new(payload);
        let (_, binding) = support(payload).unwrap();
        feature_input_sketch_marker_transform(
            &frames,
            &index,
            interval,
            &sketch,
            QUANTUM,
            binding.local_markers(),
        )
        .unwrap()
    };
    let point = quantize(Point2::new(-193.2, 100.4), QUANTUM);
    assert_eq!(transform(&payload).apply(point), point.cells());
    assert_ne!(transform(&untagged).apply(point), point.cells());
    // A stored v-axis opposite to normal × u-axis still gives the plane, but
    // not the local reading of the marker pairs.
    let mut left_handed = payload.clone();
    left_handed[body + 81..body + 89].copy_from_slice(&(-1.0_f64).to_le_bytes());
    assert_eq!(
        support(&left_handed),
        Some((face, PlaneBinding::ClassReferencedFace { local: false }))
    );
    assert_ne!(transform(&left_handed).apply(point), point.cells());
}

/// The readers that place marker pairs outside the profile projection, the
/// revolution axis by the sketch's recorded binding and the relation points
/// by the binding its feature records, read the pairs of a sketch on a
/// class-referenced face frame as the projection reads them: on the `-Z`
/// face with u-axis `-X`, as local sketch coordinates.
#[test]
fn class_referenced_face_marker_reading_reaches_every_marker_reader() {
    use crate::design_read::nodes::{Node, Role};
    use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
    use crate::resolved_features::compact_reference_planes::{
        CompactReferencePlaneIndex, PlaneBindings,
    };
    use crate::resolved_features::grid::quantize;
    use crate::resolved_features::holes::{
        feature_input_sketch_marker_transform, feature_input_support_frame_with_cache,
    };
    use crate::resolved_features::transforms::{
        feature_sketch_marker_transform, frame_marker_transform,
        record_component_marker_coordinates,
    };
    use cadmpeg_ir::design::ids::{FeatureId, SketchId};
    use cadmpeg_ir::math::Point2;

    const QUANTUM: f64 = 1.0e-8;
    let (payload, interval, _, _) = class_referenced_face_payload();
    let frames = front_plane_frames();
    let index = CompactReferencePlaneIndex::new(&payload);
    let support =
        feature_input_support_frame_with_cache(None, &payload, &frames, &index, &[], interval)
            .unwrap();
    assert_eq!(support.frame, class_referenced_face());
    let (origin, normal, u_axis) = support.frame;
    let sketch = Sketch {
        id: SketchId::mint("sldprt:model:sketch#markers:1:2").unwrap(),
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(origin, normal, u_axis).unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    };
    let point = quantize(Point2::new(-193.2, 100.4), QUANTUM);
    let projected = feature_input_sketch_marker_transform(
        &frames,
        &index,
        interval,
        &sketch,
        QUANTUM,
        support.binding.local_markers(),
    )
    .unwrap()
    .apply(point);
    assert_eq!(projected, point.cells());

    let mut bindings = PlaneBindings::default();
    bindings.record(&sketch.id, support.binding);
    let placed_frame = sketch.resolved_placement().unwrap();
    let axis = frame_marker_transform(
        &sketch.id,
        placed_frame,
        QUANTUM,
        bindings.local_markers(&sketch.id),
    )
    .unwrap();
    assert_eq!(axis.apply(point), projected);
    let unbound = frame_marker_transform(&sketch.id, placed_frame, QUANTUM, false).unwrap();
    assert_ne!(unbound.apply(point), projected);
    let note = bindings
        .note(std::slice::from_ref(&sketch))
        .expect("one note");
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::SketchPlaneBindingAssumed.kind()
    );
    assert!(
        note.message.contains("open item EV-130"),
        "{}",
        note.message
    );

    let mut node = Node {
        id: FeatureId::mint("synthetic:test:id#face-sketch").unwrap(),
        name: None,
        suppressed: false,
        native_ref: "native-face-sketch".into(),
        role: Role::Sketch(Some(sketch.id.clone())),
        component: None,
        references: Vec::new(),
        repeats: None,
    };
    record_component_marker_coordinates(&mut node, support.binding);
    assert_eq!(
        feature_sketch_marker_transform(&sketch, QUANTUM, &[node])
            .unwrap()
            .apply(point),
        projected
    );
}

#[test]
fn profile_face_frame_yields_to_a_plane_record_of_the_profile() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::reference_support_frame;
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashMap;

    let start = super::profile_reference_plane_payload(false).len();
    let mut payload = super::profile_reference_plane_payload(true);
    payload.extend(b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c");
    let body = payload.len();
    payload.resize(body + 97, 0);
    for (offset, value) in [(8, 0.02_f64), (32, 1.0), (49, 1.0), (89, -1.0)] {
        payload[body + offset..body + offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[body + 48] = 1;
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )]);
    let index = CompactReferencePlaneIndex::new(&payload);
    assert!(index.holds_plane_record(start, payload.len()));
    let face = (
        Point3::new(0.0, 20.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let support = reference_support_frame(&payload, &frames, &index, 0, start, payload.len());
    assert!(support.is_none_or(|support| support.frame != face));
}

#[test]
fn a_hole_block_runs_through_its_profile_sketches_to_the_next_feature() {
    use crate::records::TreeParent;
    use crate::resolved_features::holes::feature_block_in;
    use std::collections::HashMap;

    let mut history = native_history();
    let hole = history.features[0].clone();
    let mut sketch = |id: &str, parent: Option<&str>| {
        let mut feature = hole.clone();
        feature.id = id.into();
        feature.kind = "ProfileFeature".into();
        feature.source_id = None;
        feature.tree_parent = parent.map(|record_id| TreeParent::Record {
            record_id: record_id.into(),
            source_id: None,
        });
        history.features.push(feature.clone());
        feature
    };
    sketch("size-sketch", Some("native-hole"));
    sketch("position-sketch", Some("native-hole"));
    sketch("next-sketch", None);
    let ranges = HashMap::from([
        ("native-hole", (0, 10, 20)),
        ("size-sketch", (10, 20, 30)),
        ("position-sketch", (20, 30, 40)),
        ("next-sketch", (30, 40, 90)),
    ]);
    let histories = [history];
    assert_eq!(
        feature_block_in(&ranges, &histories, &hole, 90),
        Some((10, 40))
    );
    let mut alone = ranges.clone();
    alone.remove("next-sketch");
    assert_eq!(
        feature_block_in(&alone, &histories, &hole, 90),
        Some((10, 90))
    );
}
