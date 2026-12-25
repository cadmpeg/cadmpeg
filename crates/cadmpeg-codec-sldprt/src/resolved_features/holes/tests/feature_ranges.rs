//! Native feature-object range tests.

use super::{lane_with_position_reference, native_history};
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::resolved_features::holes::{hole_data_block, profile_interval, profile_objects};
use crate::resolved_features::scalars::FeatureObjects;
use cadmpeg_test_support::ids::mint;

const EPS_MARKER_FRAME: f64 = 1.0e-8;

fn interval(
    histories: &[FeatureHistory],
    lane: &FeatureInputLane,
    feature: &Feature,
) -> Option<[usize; 3]> {
    profile_interval(&profile_objects(histories, lane), feature)
}

#[test]
fn feature_object_ranges_preserve_named_object_bounds() {
    let histories = [native_history()];
    let lane = lane_with_position_reference(7);
    assert_eq!(
        interval(&histories, &lane, &histories[0].features[0]),
        Some([0, 0, lane.native_payload.len()])
    );
}

/// Two features that one object name states both hold its bytes.
#[test]
fn features_at_one_offset_hold_one_object() {
    let mut history = native_history();
    let mut second = history.features[0].clone();
    second.id = "second-hole".into();
    history.features.push(second);
    let lane = lane_with_position_reference(7);
    let histories = [history];
    for feature in &histories[0].features {
        assert_eq!(
            interval(&histories, &lane, feature),
            Some([0, 0, lane.native_payload.len()])
        );
    }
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
        principal_profile_frame, reference_support_frame, LaneWalk,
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
                principal_profile_frame(&frames, &index, context, start, payload.len())
                    .map(|placement| (placement.frame, placement.plane)),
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
                    LaneWalk::default(),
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
                id: mint::<cadmpeg_ir::design::ids::SketchId>("sldprt:model:sketch#markers:1:1"),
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
            let transform = crate::resolved_features::transforms::sketch_frame_marker_transform(
                &sketch, QUANTUM,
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
            principal_profile_frame(&frames, &reused_index, context, profile_start, reused.len())
                .map(|placement| (placement.frame, placement.plane)),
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
            principal_profile_frame(&frames, &index, 0, start, payload.len())
                .map(|placement| (placement.frame, placement.plane)),
            principal
        );
    }
}

#[test]
fn serialized_offset_component_places_the_model_plane() {
    use crate::resolved_features::compact_reference_planes::CompactReferencePlaneIndex;
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::feature_input_sketch_frame;
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashMap;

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
        let opposite = (Point3::new(0.0, -distance, 0.0), frame.1, frame.2);
        let opposite_frames = HashMap::from([(
            7,
            SketchPlaneFrame::from_frame(opposite, SketchPlaneUAxisSource::ResolvedSupportPlane),
        )]);
        assert_eq!(
            feature_input_sketch_frame(&payload, &opposite_frames, &index, 0, 0, payload.len()),
            Some(opposite)
        );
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
        principal_profile_frame(&frames, &index, 0, start, payload.len())
            .map(|placement| (placement.frame, placement.plane)),
        None
    );
    assert_eq!(
        feature_input_sketch_frame(&payload, &frames, &index, 0, start, payload.len()),
        Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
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
    use crate::resolved_features::holes::{
        feature_input_support_frame_with_cache, LaneWalk, SupportFrame,
    };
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
                LaneWalk::default(),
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
    use crate::resolved_features::holes::{feature_input_support_frame_with_cache, LaneWalk};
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
            LaneWalk::default(),
            [context, start, payload.len()],
        )
        .map(|support| (support.frame, support.binding))
    };
    assert_eq!(binding(0, 0), Some((front, PlaneBinding::Stored)));
    let borrowed = PlaneBinding::Borrowed { own_records: false };
    assert_eq!(binding(0, record_end), Some((front, borrowed)));
    assert_eq!(
        binding(record_end, record_end),
        Some((front, PlaneBinding::LaneDefault { own_records: false })),
        "the lane default is the plane the profile takes where no object before it states one"
    );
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
        feature_input_support_frame_with_cache, principal_profile_frame, LaneWalk,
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
            principal_profile_frame(&frames, &index, 0, start, payload.len())
                .map(|placement| (placement.frame, placement.plane)),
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
            LaneWalk::default(),
            [0, start, declared_only_end],
        )
        .map(|support| (support.frame, support.binding));
        assert_eq!(support, Some((front, PlaneBinding::Stored)));
        let support = feature_input_support_frame_with_cache(
            None,
            &payload,
            &frames,
            &index,
            LaneWalk::default(),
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

/// A profile whose own object holds a principal-plane component record that
/// turns the Top axes about the normal, with a second frame, lies on Top with
/// the turned axes, over the lane's declared Front record (`sldprt.md` §2,
/// §3.3).
#[test]
fn turned_principal_record_places_the_profile_on_its_axes() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::{feature_input_support_frame_with_cache, LaneWalk};
    use crate::test_support::plane_records::{
        principal_record_bytes, Second, QUARTER_TURN, TOP_TURNED,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashMap;

    let mut payload = super::profile_reference_plane_payload(false);
    let start = payload.len();
    payload.extend(principal_record_bytes(
        2,
        TOP_TURNED,
        Second::Rotation(QUARTER_TURN),
    ));
    payload.extend([0u8; 16]);
    let index = CompactReferencePlaneIndex::new(&payload);
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )]);
    let support = feature_input_support_frame_with_cache(
        None,
        &payload,
        &frames,
        &index,
        LaneWalk::default(),
        [0, start, payload.len()],
    )
    .map(|support| (support.frame, support.binding));
    assert_eq!(
        support,
        Some((
            (
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
            ),
            PlaneBinding::Principal(PrincipalPlane::Top),
        ))
    );
}

/// A marker sketch whose own lane gives no frame takes the frame table's
/// principal Top frame, and reads its marker pairs as Top sketch coordinates
/// (`sldprt.md` §2, §3.3): the projected entities and the later readers
/// agree.
#[test]
fn table_top_frame_reads_marker_pairs_by_the_same_decision() {
    use crate::classification::PrincipalPlane;
    use crate::design_read::sketches::SketchGeometryDefinition;
    use crate::resolved_features::compact_reference_planes::principal_sketch_frame;
    use crate::resolved_features::grid::quantize;
    use crate::resolved_features::transforms::sketch_frame_marker_transform;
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
    let [entity] = entities.as_slice() else {
        panic!("one point entity: {entities:?}");
    };
    assert!(matches!(
        *entity.geometry.definition(),
        SketchGeometryDefinition::Point { position } if position.get() == Point2::new(2.0, 3.0)
    ));
    let stored = quantize(Point2::new(2.0, 3.0), 1.0e-8);
    assert_eq!(
        sketch_frame_marker_transform(sketch, EPS_MARKER_FRAME)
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
    assert_eq!(
        interval(&histories, &lane, &histories[0].features[0]),
        Some([0, 0, lane.native_payload.len()])
    );
}

/// A `moFaceRefPlnData_c` body with flag `1` (`sldprt.md` §2) for the face
/// `y = 20` mm: the origin `(0, 0.02, 0)` m, the normal `(0, 1, 0)`, the flag
/// and the row-major matrix whose columns are the u-axis `(0, 0, 1)`, the
/// v-axis `(1, 0, 0)` and the normal. Its first row, `(0, 1, 0)`, is no
/// in-plane axis.
fn face_plane_body() -> Vec<u8> {
    use crate::layout::constructed_reference_plane_matrix_frame as matrix_plane;
    let mut body = vec![0; matrix_plane::LEN];
    for (offset, values) in [
        (matrix_plane::ORIGIN, [0.0_f64, 0.02, 0.0]),
        (matrix_plane::NORMAL, [0.0, 1.0, 0.0]),
        (matrix_plane::BASIS_MATRIX, [0.0, 1.0, 0.0]),
        (matrix_plane::BASIS_MATRIX + 24, [0.0, 0.0, 1.0]),
        (matrix_plane::BASIS_MATRIX + 48, [1.0, 0.0, 0.0]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            let at = offset + index * 8;
            body[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    body[matrix_plane::FRAME_MARKER] = 1;
    body
}

/// The frame that `face_plane_body` stores.
fn face_plane_frame() -> (
    cadmpeg_ir::math::Point3,
    cadmpeg_ir::math::Vector3,
    cadmpeg_ir::math::Vector3,
) {
    use cadmpeg_ir::math::{Point3, Vector3};
    (
        Point3::new(0.0, 20.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    )
}

/// A face-plane data object written as a class token places a profile whose
/// own object holds no plane record. The frame is stored where the walk's
/// class map names the token's class, and assumed where the walk stopped
/// before the class declaration; a walk that names another class, or no walk,
/// leaves the inherited plane.
#[test]
fn profile_face_frame_from_a_class_token() {
    use crate::carchive::WalkStop;
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::{feature_input_support_frame_with_cache, LaneWalk};
    use crate::resolved_features::reference_geometry::WalkedClasses;
    use std::collections::HashMap;

    const INDEX: u16 = 0x0123;
    let mut payload = super::profile_reference_plane_payload(false);
    let start = payload.len();
    payload.extend([0; 6]);
    payload.extend((0x8000 | INDEX).to_le_bytes());
    payload.extend(face_plane_body());
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )]);
    let index = CompactReferencePlaneIndex::new(&payload);
    let face = face_plane_frame();
    let bind = |classes| {
        feature_input_support_frame_with_cache(
            None,
            &payload,
            &frames,
            &index,
            LaneWalk {
                pointers: &[],
                classes,
            },
            [0, start, payload.len()],
        )
        .map(|support| (support.frame, support.binding))
    };
    let named = HashMap::from([(INDEX, "moFaceRefPlnData_c".to_owned())]);
    assert_eq!(
        bind(WalkedClasses {
            tags: Some(&named),
            stop: None
        }),
        Some((face, PlaneBinding::Stored))
    );
    let walked = HashMap::from([(0x0100, "moCompFace_c".to_owned())]);
    assert_eq!(
        bind(WalkedClasses {
            tags: Some(&walked),
            stop: Some(WalkStop {
                at: start,
                counter: 0x0110
            }),
        }),
        Some((face, PlaneBinding::FaceClassAssumed))
    );
    let inherited = Some((
        principal_sketch_frame(PrincipalPlane::Front),
        PlaneBinding::Borrowed { own_records: false },
    ));
    assert_eq!(bind(WalkedClasses::default()), inherited);
    let other = HashMap::from([
        (INDEX, "moFixedRefPlnData_c".to_owned()),
        (0x0200, "moFaceRefPlnData_c".to_owned()),
    ]);
    assert_eq!(
        bind(WalkedClasses {
            tags: Some(&other),
            stop: None
        }),
        inherited
    );
}

/// A record whose first frame reads as a component frame keeps a profile off
/// its face frame, whether the decoder reads the record or not: the record's
/// first frame is the sketch frame, and the face frame is that frame turned by
/// the record's second rotation (`sldprt.md` §2).
#[test]
fn a_frame_record_keeps_the_profile_off_its_face_frame() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::reference_support_frame;
    use std::collections::HashMap;

    const KIND: usize = 122;
    let header = super::profile_reference_plane_payload(false);
    let record = super::profile_reference_plane_payload(true)[header.len()..].to_vec();
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )]);
    let bind = |kind: u32| {
        let mut record = record.clone();
        record[KIND..KIND + 4].copy_from_slice(&kind.to_le_bytes());
        let start = header.len();
        let mut payload = header.clone();
        payload.extend(record);
        payload.extend(b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c");
        payload.extend(face_plane_body());
        let index = CompactReferencePlaneIndex::new(&payload);
        reference_support_frame(&payload, &frames, &index, 0, start, payload.len())
            .map(|support| (support.frame, support.binding))
    };
    let unread = bind(2);
    assert_ne!(unread.map(|(frame, _)| frame), Some(face_plane_frame()));
    assert!(matches!(
        unread,
        Some((_, PlaneBinding::Borrowed { own_records: false }))
    ));
    assert_ne!(bind(4).map(|(frame, _)| frame), Some(face_plane_frame()));
}

#[test]
fn profile_face_frame_overrides_inherited_front_reference() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::reference_support_frame;
    use std::collections::HashMap;

    let mut payload = super::profile_reference_plane_payload(false);
    let start = payload.len();
    payload.extend(b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c");
    let body = payload.len();
    payload.extend(face_plane_body());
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
    assert_eq!(support.frame, face_plane_frame());
    payload[body + 48] = 0;
    let index = CompactReferencePlaneIndex::new(&payload);
    assert!(matches!(
        reference_support_frame(&payload, &frames, &index, 0, start, payload.len())
            .unwrap()
            .binding,
        PlaneBinding::Borrowed { .. }
    ));
}

#[test]
fn profile_face_frame_yields_to_a_plane_record_of_the_profile() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::compact_reference_planes::{
        principal_sketch_frame, CompactReferencePlaneIndex,
    };
    use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
    use crate::resolved_features::holes::reference_support_frame;
    use std::collections::HashMap;

    let start = super::profile_reference_plane_payload(false).len();
    let mut payload = super::profile_reference_plane_payload(true);
    payload.extend(b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c");
    payload.extend(face_plane_body());
    let frames = HashMap::from([(
        2,
        SketchPlaneFrame::from_frame(
            principal_sketch_frame(PrincipalPlane::Front),
            SketchPlaneUAxisSource::Native,
        ),
    )]);
    let index = CompactReferencePlaneIndex::new(&payload);
    assert!(index.holds_plane_record(start, payload.len()));
    let support = reference_support_frame(&payload, &frames, &index, 0, start, payload.len());
    assert!(support.is_none_or(|support| support.frame != face_plane_frame()));
}

#[test]
fn a_hole_data_block_runs_past_other_objects_to_the_next_hole() {
    let mut history = native_history();
    let hole = history.features[0].clone();
    let mut lane = lane_with_position_reference(7);
    lane.native_payload = vec![0; 90].into();
    lane.names[0].offset = 10;
    let hole_name = lane.names[0].clone();
    let mut feature = |id: &str, tag: &str, class: Option<&str>, source: u32| {
        let mut feature = hole.clone();
        feature.id = id.into();
        feature.name = id.into();
        feature.source_id = crate::records::FeatureSource::from_value(source);
        feature.xml_tag = tag.into();
        feature.kind = "localized".into();
        feature.input_class = class.map(Into::into);
        history.features.push(feature);
        let mut name = hole_name.clone();
        name.id = id.into();
        name.value = id.into();
        name.object_id = crate::records::ObjectId::from_value(source);
        name.offset = u64::from(source % 100);
        lane.names.push(name);
    };
    feature("legacy-sketch", "Feature", Some("moProfileFeature_c"), 120);
    feature("legacy-thread", "Feature", Some("moCosmeticThread_c"), 130);
    feature("legacy-hole", "Feature", Some("moHoleWzd_c"), 140);
    feature("tagged-hole", "HoleWizard", None, 150);
    let histories = [history];
    let block =
        |lane: &FeatureInputLane| hole_data_block(&FeatureObjects::new(&histories, lane), &hole);
    assert_eq!(block(&lane), Some(10..40));
    lane.names.retain(|name| name.id != "legacy-hole");
    assert_eq!(block(&lane), Some(10..50));
    lane.names.retain(|name| name.id != "tagged-hole");
    assert_eq!(block(&lane), Some(10..90));
}
