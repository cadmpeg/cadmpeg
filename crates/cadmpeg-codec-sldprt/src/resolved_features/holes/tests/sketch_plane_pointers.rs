//! Profiles bound through the plane pointer that ends their `sgSketch`
//! (`sldprt.md` §2.3).

use crate::carchive::reader::{PlaneObject, SketchPlanePointer};
use crate::classification::PrincipalPlane;
use crate::layout::constructed_reference_plane_fixed_frame as fixed_plane;
use crate::resolved_features::compact_reference_planes::{
    principal_sketch_frame, CompactReferencePlaneIndex, PlaneBinding,
};
use crate::resolved_features::curves::{SketchPlaneFrame, SketchPlaneUAxisSource};
use crate::resolved_features::holes::{feature_input_support_frame_with_cache, LaneWalk};
use crate::resolved_features::reference_geometry::WalkedClasses;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

type Frame = (Point3, Vector3, Vector3);

/// The declared `moCompRefPlane_c` record of the helper payload.
const DECLARED_RECORD: std::ops::Range<usize> = 27..27 + 67;

/// A datum plane's feature number and frame, distinct from Front.
const DATUM: u32 = 9;

fn datum_frame() -> Frame {
    (
        Point3::new(0.0, 0.0, 15.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
}

/// Plane objects, then a profile object that holds no plane record:
/// `[A: declared Front][B: declared datum][profile]`. Returns the payload and
/// the extents of A, B and the profile.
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

/// A back-reference in the profile's `sgSketch` to a plane object read
/// earlier binds the profile to that object's plane, not to the plane of the
/// preceding object.
#[test]
fn back_referenced_plane_object_binds_the_profile() {
    let (payload, [front, datum, (start, end)]) = lane();
    let frames = frames();
    let interval = [datum.0, start, end];
    let borrowed = PlaneBinding::Borrowed { own_records: false };
    assert_eq!(
        bind(&payload, &frames, &[], interval),
        Some((datum_frame(), borrowed)),
        "without a pointer the preceding object's plane is assumed"
    );
    let front_frame = principal_sketch_frame(PrincipalPlane::Front);
    assert_eq!(
        bind(
            &payload,
            &frames,
            &[pointer(start + 8, Some(front))],
            interval
        ),
        Some((front_frame, PlaneBinding::Stored))
    );
    assert_eq!(
        bind(
            &payload,
            &frames,
            &[pointer(start + 8, Some(datum))],
            interval
        ),
        Some((datum_frame(), PlaneBinding::Stored))
    );
    // Every pointer of the profile naming the same object binds it.
    assert_eq!(
        bind(
            &payload,
            &frames,
            &[
                pointer(start + 8, Some(front)),
                pointer(start + 16, Some(front))
            ],
            interval,
        ),
        Some((front_frame, PlaneBinding::Stored))
    );
}

/// Pointers that do not name one plane object of the profile leave the
/// assumed binding in place.
#[test]
fn unsettled_plane_pointers_keep_the_assumed_binding() {
    let (payload, [front, datum, (start, end)]) = lane();
    let frames = frames();
    let interval = [datum.0, start, end];
    let assumed = Some((datum_frame(), PlaneBinding::Borrowed { own_records: false }));
    for pointers in [
        // Read outside the profile object.
        vec![pointer(start - 1, Some(front)), pointer(end, Some(front))],
        // A null pointer, or one naming an object the walk did not read.
        vec![pointer(start + 8, None)],
        vec![pointer(start + 8, Some(front)), pointer(start + 16, None)],
        // Two objects.
        vec![
            pointer(start + 8, Some(front)),
            pointer(start + 16, Some(datum)),
        ],
        // An object whose own bytes hold no plane record.
        vec![pointer(start + 8, Some((start, end)))],
    ] {
        assert_eq!(
            bind(&payload, &frames, &pointers, interval),
            assumed,
            "{pointers:?}"
        );
    }
}

/// A plane object without a declared record names no inherited plane: the
/// frame its own plane data stores binds the profile, where the lane default
/// would otherwise be assumed. This is the in-place plane (feature number
/// `-1`) of a Hole Wizard profile sketch.
#[test]
fn in_place_plane_frame_binds_the_profile_over_the_lane_default() {
    let mut payload = super::profile_reference_plane_payload(false);
    let profile_start = payload.len();
    payload.extend([0u8; 24]);
    let plane_start = payload.len();
    payload.extend((-1i32).to_le_bytes());
    payload.extend([0u8; 12]);
    let mut frame = [0u8; fixed_plane::LEN];
    let put = |frame: &mut [u8], offset: usize, values: [f64; 3]| {
        for (index, value) in values.into_iter().enumerate() {
            let at = offset + index * 8;
            frame[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    };
    put(&mut frame, fixed_plane::ORIGIN, [0.005, 0.02, 0.01]);
    put(&mut frame, fixed_plane::NORMAL, [1.0, 0.0, 0.0]);
    frame[fixed_plane::FRAME_MARKER] = 1;
    put(&mut frame, fixed_plane::U_AXIS, [0.0, 0.0, 1.0]);
    put(&mut frame, fixed_plane::V_AXIS, [0.0, -1.0, 0.0]);
    payload.extend(frame);
    payload.extend([0u8; 12]);
    let plane = (plane_start, payload.len());
    payload.extend([0u8; 40]);
    let interval = [profile_start, profile_start, payload.len()];
    let frames = frames();
    let front = principal_sketch_frame(PrincipalPlane::Front);
    assert_eq!(
        bind(&payload, &frames, &[], interval),
        Some((front, PlaneBinding::LaneDefault { own_records: false })),
        "without a pointer the lane default is assumed"
    );
    let hole_frame = (
        Point3::new(5.0, 20.0, 10.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    assert_eq!(
        bind(
            &payload,
            &frames,
            &[pointer(plane_start, Some(plane))],
            interval
        ),
        Some((hole_frame, PlaneBinding::Stored))
    );
}

/// A profile whose own object settles its plane keeps it whatever its
/// pointer names.
#[test]
fn own_plane_record_decides_over_the_pointer() {
    let (payload, [front, datum, _]) = lane();
    let frames = frames();
    assert_eq!(
        bind(
            &payload,
            &frames,
            &[pointer(datum.0 + 2, Some(front))],
            [front.0, datum.0, datum.1],
        ),
        Some((datum_frame(), PlaneBinding::Stored))
    );
}

/// The feature number that the named plane object stores names the plane
/// where no record of the object is read: a lane whose plane objects hold no
/// record that the byte scan of the lane admits.
#[test]
fn feature_number_of_the_named_object_names_the_plane() {
    let (payload, [front, datum, (start, end)]) = lane();
    let frames = frames();
    let interval = [datum.0, start, end];
    let named = |feature| SketchPlanePointer {
        site: start + 8,
        plane: Some(PlaneObject {
            start,
            end,
            feature,
        }),
    };
    let borrowed = Some((datum_frame(), PlaneBinding::Borrowed { own_records: false }));
    assert_eq!(
        bind(&payload, &frames, &[named(Some(2))], interval),
        Some((
            principal_sketch_frame(PrincipalPlane::Front),
            PlaneBinding::Stored
        ))
    );
    // A feature number no plane of the lane has, or none.
    assert_eq!(
        bind(&payload, &frames, &[named(Some(77))], interval),
        borrowed
    );
    assert_eq!(bind(&payload, &frames, &[named(None)], interval), borrowed);
    // A record the object holds decides over its feature number.
    let pointer = SketchPlanePointer {
        site: start + 8,
        plane: Some(PlaneObject {
            start: front.0,
            end: front.1,
            feature: Some(DATUM),
        }),
    };
    assert_eq!(
        bind(&payload, &frames, &[pointer], interval),
        Some((
            principal_sketch_frame(PrincipalPlane::Front),
            PlaneBinding::Stored
        ))
    );
}

/// A component frame record of the profile object without a feature number
/// binds the profile over the preceding object's plane, and the plane object
/// that the profile's pointer names decides over the record.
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
