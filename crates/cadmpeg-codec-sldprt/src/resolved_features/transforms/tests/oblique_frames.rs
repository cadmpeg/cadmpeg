//! Placement-derived marker transforms on support-plane and computed frames.

use crate::design_read::sketches::{Sketch, SketchPlacement};
use crate::resolved_features::transforms::{sketch_frame_marker_transform, MarkerTransform};
use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};

const QUANTUM: f64 = 1.0e-8;
const TOLERANCE: f64 = 1.0e-7;
const MARKER_SKETCH: &str = "sldprt:model:sketch#markers:1:30";
const FACE_SKETCH: &str = "sldprt:model:sketch#38:0:0";

struct Frame {
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
}

impl Frame {
    fn transform(&self, id: &str) -> MarkerTransform {
        let sketch = Sketch {
            id: SketchId::mint(id).unwrap(),
            name: None,
            configuration: None,
            placement: SketchPlacement::try_resolved(self.origin, self.normal, self.u_axis)
                .unwrap(),
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: None,
        };
        sketch_frame_marker_transform(&sketch, QUANTUM).expect("frame")
    }

    fn place(&self, transform: MarkerTransform, (a, b): (f64, f64)) -> Point3 {
        let (u, v) = transform.apply(cells(a, b)).expect("placed");
        self.origin
            .translated(self.u_axis, f64_from_i64(u).unwrap() * QUANTUM)
            .translated(
                self.normal.cross(self.u_axis),
                f64_from_i64(v).unwrap() * QUANTUM,
            )
    }

    fn reads_model_components(&self, transform: MarkerTransform) -> bool {
        [(10.0, 20.0), (-4.0, 3.5)].into_iter().all(|(a, b)| {
            let placed = self.place(transform, (a, b));
            (placed.x - a).abs() <= TOLERANCE && (placed.y - b).abs() <= TOLERANCE
        })
    }
}

fn cells(u: f64, v: f64) -> (i64, i64) {
    let cell = |value: f64| {
        cadmpeg_core::convert::truncate_f64_to_i64((value / QUANTUM).round())
            .expect("coordinate fits i64")
    };
    (cell(u), cell(v))
}

#[test]
fn oblique_support_plane_frame_reads_markers_as_sketch_coordinates() {
    let frame = Frame {
        origin: Point3::new(5.0, -3.0, 7.0),
        normal: Vector3::new(2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0),
        u_axis: Vector3::new(3.0 / 7.0, -6.0 / 7.0, 2.0 / 7.0),
    };
    let transform = frame.transform(MARKER_SKETCH);

    assert_eq!(transform, MarkerTransform::identity());
    for (a, b) in [(0.0, 0.0), (3.0, 0.0), (0.0, 4.0), (-12.5, 31.25)] {
        assert_eq!(transform.apply(cells(a, b)), Some(cells(a, b)));
    }
}

/// A frame the decoder computed keeps the model-component reading, which is
/// open item DI-80.
#[test]
fn oblique_computed_frame_keeps_the_model_component_reading() {
    let frame = Frame {
        origin: Point3::new(5.0, -3.0, 7.0),
        normal: Vector3::new(2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0),
        u_axis: Vector3::new(3.0 / 7.0, -6.0 / 7.0, 2.0 / 7.0),
    };
    let transform = frame.transform(FACE_SKETCH);

    assert_ne!(transform, MarkerTransform::identity());
    assert!(frame.reads_model_components(transform));
}

fn frame(origin: (f64, f64, f64), normal: (f64, f64, f64), u_axis: (f64, f64, f64)) -> Frame {
    Frame {
        origin: Point3::new(origin.0, origin.1, origin.2),
        normal: Vector3::new(normal.0, normal.1, normal.2),
        u_axis: Vector3::new(u_axis.0, u_axis.1, u_axis.2),
    }
}

fn tilted(tilt: f64) -> Frame {
    let normal = Vector3::new(tilt.sin(), 0.0, tilt.cos());
    let tangent = Vector3::new(tilt.cos(), 0.0, -tilt.sin());
    let (sin, cos) = 30.0_f64.to_radians().sin_cos();
    let u_axis = Vector3::new(cos * tangent.x, sin + cos * tangent.y, cos * tangent.z);
    Frame {
        origin: Point3::new(5.0, -3.0, 7.0),
        normal,
        u_axis,
    }
}

#[track_caller]
fn assert_reads_markers_locally(frame: &Frame, expected: (f64, f64, f64)) {
    let transform = frame.transform(MARKER_SKETCH);
    assert_eq!(transform, MarkerTransform::identity());
    let expected = Point3::new(expected.0, expected.1, expected.2);
    assert!(
        frame.place(transform, (10.0, 20.0)).distance(expected) <= TOLERANCE,
        "{:?}",
        frame.normal
    );
}

/// On the frame of its support plane, a marker sketch reads the pair `(a, b)`
/// as the local sketch coordinate (`sldprt.md` §2): the model point
/// `origin + a * U + b * V` with `V = N x U`, whatever the normal, u-axis and
/// origin of an axis-parallel frame.
#[test]
fn support_frames_read_markers_as_sketch_coordinates() {
    for (frame, expected) in [
        (
            frame((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.0, -1.0)),
            (0.0, 20.0, -10.0),
        ),
        (
            frame((26.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.0, 1.0)),
            (26.0, -20.0, 10.0),
        ),
        (
            frame((7.0, 3.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.0, -1.0)),
            (7.0, 23.0, -10.0),
        ),
        (
            frame((0.0, 0.0, 6.0), (-1.0, 0.0, 0.0), (0.0, 0.0, 1.0)),
            (0.0, 20.0, 16.0),
        ),
        (
            frame((0.0, 0.0, 0.0), (0.0, 1.0, 0.0), (1.0, 0.0, 0.0)),
            (10.0, 0.0, -20.0),
        ),
        (
            frame((3.0, 5.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 0.0, 0.0)),
            (-7.0, 5.0, 20.0),
        ),
        (
            frame((0.0, 0.0, 0.0), (0.0, -1.0, 0.0), (0.0, 0.0, -1.0)),
            (20.0, 0.0, -10.0),
        ),
        (
            frame((0.0, 0.0, 4.0), (0.0, 0.0, -1.0), (-1.0, 0.0, 0.0)),
            (-10.0, 20.0, 4.0),
        ),
        (
            frame((0.0, 0.0, 0.0), (0.0, 0.0, -1.0), (-1.0, 0.0, 0.0)),
            (-10.0, 20.0, 0.0),
        ),
        (
            frame((0.0, 0.0, 4.0), (0.0, 0.0, -1.0), (-1.0, 0.0, 0.0)),
            (-10.0, 20.0, 4.0),
        ),
    ] {
        assert_reads_markers_locally(&frame, expected);
    }
}

#[test]
fn axis_parallel_computed_frame_keeps_the_model_component_reading() {
    let frame = frame((0.0, 0.0, 0.0), (0.0, 1.0, 0.0), (1.0, 0.0, 0.0));
    let transform = frame.transform(FACE_SKETCH);
    assert!(
        frame
            .place(transform, (10.0, 20.0))
            .distance(Point3::new(10.0, 0.0, 20.0))
            <= TOLERANCE
    );
}

#[test]
fn support_plane_sketch_kinds_read_markers_as_sketch_coordinates() {
    let frame = frame((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.0, -1.0));
    for id in [
        "sldprt:model:sketch#markers:1:30",
        "sldprt:model:sketch#compact:1:30",
        "sldprt:model:sketch#legacy-config:1:30",
    ] {
        assert_eq!(frame.transform(id), MarkerTransform::identity(), "{id}");
    }
    assert_ne!(
        frame.transform("sldprt:model:sketch#bore:1:30"),
        MarkerTransform::identity()
    );
}

#[test]
fn tilted_frames_split_the_readings_by_sketch_kind() {
    for frame in [tilted(1.0e-5), tilted(1.0e-3)] {
        assert_eq!(frame.transform(MARKER_SKETCH), MarkerTransform::identity());
        assert!(frame.reads_model_components(frame.transform(FACE_SKETCH)));
    }
}

#[test]
fn local_pair_frame_families_read_markers_as_sketch_coordinates() {
    for (frame, expected) in [
        (
            frame((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.0, -1.0)),
            (0.0, 20.0, -10.0),
        ),
        (
            frame((7.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.0, -1.0)),
            (7.0, 20.0, -10.0),
        ),
        (
            frame((0.0, 0.0, 0.0), (-1.0, 0.0, 0.0), (0.0, 0.0, 1.0)),
            (0.0, 20.0, 10.0),
        ),
        (
            frame((0.0, 5.0, 0.0), (0.0, 1.0, 0.0), (1.0, 0.0, 0.0)),
            (10.0, 5.0, -20.0),
        ),
        (
            frame((0.0, -5.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 0.0, 0.0)),
            (-10.0, -5.0, 20.0),
        ),
        (
            frame((0.0, 0.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 0.0, 0.0)),
            (-10.0, 0.0, 20.0),
        ),
        (
            frame((-3.0, 0.0, 0.0), (-1.0, 0.0, 0.0), (0.0, 0.0, 1.0)),
            (-3.0, 20.0, 10.0),
        ),
        (
            frame((0.0, 0.0, 0.0), (0.0, 0.0, -1.0), (-1.0, 0.0, 0.0)),
            (-10.0, 20.0, 0.0),
        ),
        (
            frame((0.0, 0.0, 4.0), (0.0, 0.0, -1.0), (-1.0, 0.0, 0.0)),
            (-10.0, 20.0, 4.0),
        ),
    ] {
        assert_reads_markers_locally(&frame, expected);
    }
}
