// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::{contradicted, placed_axis, unstated_axis};
use crate::brep::attrib::NativeIdentity;

/// The source id of the pattern.
const PATTERN: u32 = 30;

/// The stored list of a seed face: a face that sketch entity 1 of the
/// feature with source id 8 generates.
const SEED: [u32; 5] = [74, 8, 100, 0, 1];

/// The faces of a stored solid, each with its surface and its stored list.
#[derive(Default)]
struct Solid {
    identities: Vec<NativeIdentity<FaceId>>,
    faces: Vec<Face>,
    surfaces: Vec<Surface>,
}

impl Solid {
    fn face(&mut self, geometry: SolvedSurfaceGeometry, list: Vec<u32>) {
        self.face_in(0, geometry, list);
    }

    /// A face of shell `shell`.
    fn face_in(&mut self, shell: usize, geometry: SolvedSurfaceGeometry, list: Vec<u32>) {
        let key = self.faces.len();
        let surface = SurfaceId::mint(format!("sldprt:test:surface#{key}")).unwrap();
        let face = FaceId::mint(format!("sldprt:test:face#{key}")).unwrap();
        self.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        self.faces.push(Face {
            id: face.clone(),
            shell: ShellId::mint(format!("sldprt:test:shell#{shell}")).unwrap(),
            surface,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        self.identities.push(NativeIdentity {
            target: face,
            values: list,
        });
    }

    /// Whether the copies contradict the axis through `centre` along z.
    fn contradict(&self, centre: [f64; 3]) -> bool {
        let (wrapped, native) = self.lists();
        contradicted(
            &z_axis(centre),
            PATTERN,
            &wrapped,
            &native,
            &self.faces,
            &self.surfaces,
        )
    }

    /// The point of the axis along z that the copies place where they
    /// contradict the axis through `centre`.
    fn place(&self, centre: [f64; 3]) -> Option<Point3> {
        let (wrapped, native) = self.lists();
        placed_axis(
            &z_axis(centre),
            PATTERN,
            &wrapped,
            &native,
            &self.faces,
            &self.surfaces,
        )
        .map(|axis| axis.origin.get())
    }

    /// The axis that the copies state for a pattern whose objects state
    /// none: its point nearest the origin and its direction.
    fn state(&self) -> Option<(Point3, Vector3)> {
        let (wrapped, native) = self.lists();
        unstated_axis(PATTERN, &wrapped, &native, &self.faces, &self.surfaces).map(|axis| {
            let point = axis.origin.get();
            let direction = *axis.direction.as_raw();
            let along = Vector3::new(point.x, point.y, point.z).dot(direction);
            (point.translated(direction, -along), direction)
        })
    }

    /// The wrapped lists, then the native lists.
    fn lists(&self) -> (Vec<NativeIdentity<FaceId>>, Vec<NativeIdentity<FaceId>>) {
        self.identities
            .iter()
            .cloned()
            .partition::<Vec<_>, _>(|identity| identity.values.len() > 7)
    }
}

/// The axis through `centre` along z.
fn z_axis(centre: [f64; 3]) -> AxisValue {
    AxisValue {
        origin: FinitePoint3::new(Point3::new(centre[0], centre[1], centre[2])).unwrap(),
        direction: UnitVector3::Z_AXIS,
    }
}

/// The stored list of copy `instance` of the seed face under hop `code`.
fn copy(code: u32, instance: u32) -> Vec<u32> {
    let mut list = vec![code, PATTERN, 200, 0, instance];
    if code == 124 {
        list.push(0);
    }
    list.extend(SEED);
    list
}

/// A cylinder of radius 1 along z through (x, y).
fn hole(x: f64, y: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(x, y, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    )
}

/// Four holes 10 apart from the line through (2, 3) along z, a quarter
/// turn apart, the seed's list first and the copies under hop `code`.
fn holes(code: u32) -> Solid {
    let mut solid = Solid::default();
    for instance in 0..4u32 {
        let turn = TAU * f64::from(instance) / 4.0;
        let geometry = hole(2.0 + 10.0 * turn.cos(), 3.0 + 10.0 * turn.sin());
        let list = if instance == 0 {
            SEED.to_vec()
        } else {
            copy(code, instance)
        };
        solid.face(geometry, list);
    }
    solid
}

#[test]
fn copies_that_stand_about_the_axis_do_not_contradict_it() {
    for code in [52, 124] {
        assert!(!holes(code).contradict([2.0, 3.0, 7.0]), "{code}");
    }
}

#[test]
fn copies_that_stand_about_another_line_contradict_the_axis() {
    assert!(holes(52).contradict([2.0, 3.005, 0.0]));
}

#[test]
fn planes_turned_about_the_axis_test_it() {
    let mut solid = Solid::default();
    for instance in 0..3u32 {
        let turn = TAU * f64::from(instance) / 3.0;
        let (cos, sin) = (turn.cos(), turn.sin());
        let plane = PlaneSurface::try_new(
            Point3::new(5.0 * cos, 5.0 * sin, 0.0),
            Vector3::new(-sin, cos, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap();
        let list = if instance == 0 {
            SEED.to_vec()
        } else {
            copy(52, instance)
        };
        solid.face(SolvedSurfaceGeometry::Plane(plane), list);
    }
    assert!(!solid.contradict([0.0, 0.0, 0.0]));
    assert!(solid.contradict([0.0, 1.0, 0.0]));
}

#[test]
fn coaxial_copies_and_copies_another_hop_wraps_do_not_test_the_axis() {
    let mut solid = Solid::default();
    solid.face(hole(2.0, 3.0), SEED.to_vec());
    solid.face(hole(2.0, 3.0), copy(52, 1));
    let mut mirrored = vec![59, 40, 300, 0];
    mirrored.extend(copy(52, 1));
    solid.face(hole(9.0, 3.0), mirrored);
    assert!(!solid.contradict([2.0, 3.0, 0.0]));
}

#[test]
fn the_copies_of_another_pattern_do_not_test_the_axis() {
    let mut solid = Solid::default();
    solid.face(hole(12.0, 3.0), SEED.to_vec());
    let mut other = copy(52, 1);
    other[1] = PATTERN + 1;
    solid.face(hole(2.0, 13.0), other);
    assert!(!solid.contradict([0.0, 0.0, 0.0]));
}

#[test]
fn a_seed_face_of_another_shell_does_not_join_the_copies() {
    let mut solid = Solid::default();
    solid.face(hole(12.0, 3.0), SEED.to_vec());
    solid.face(hole(2.0, 13.0), copy(52, 1));
    solid.face_in(1, hole(40.0, 3.0), SEED.to_vec());
    assert!(!solid.contradict([2.0, 3.0, 0.0]));
}

/// A seed 10 mm from the axis through (2, 3) and its one hop-`124` copy
/// 20 mm from that axis.
fn seed_and_one_copy() -> Solid {
    let mut solid = Solid::default();
    solid.face(hole(12.0, 3.0), SEED.to_vec());
    solid.face(hole(22.0, 3.0), copy(124, 1));
    solid
}

#[test]
fn a_seed_and_its_one_copy_whose_distances_disagree_contradict_the_axis() {
    assert!(seed_and_one_copy().contradict([2.0, 3.0, 0.0]));
}

#[test]
fn a_single_copy_with_its_seed_absent_does_not_test_the_axis() {
    let mut solid = Solid::default();
    solid.face(hole(22.0, 3.0), copy(124, 1));
    assert!(!solid.contradict([2.0, 3.0, 0.0]));
}

#[test]
fn copies_that_contradict_the_axis_place_a_parallel_axis_through_their_centre() {
    let placed = holes(52)
        .place([2.0, 3.005, 7.0])
        .expect("the four holes place the axis");
    assert!(
        placed.distance(Point3::new(2.0, 3.0, 7.0)) <= 1e-9,
        "{placed:?}"
    );
}

#[test]
fn copies_far_from_the_stated_axis_place_it() {
    let placed = holes(52)
        .place([4002.0, 5.5, 7.0])
        .expect("the four holes place the axis");
    assert!(
        placed.distance(Point3::new(2.0, 3.0, 7.0)) <= 1e-9,
        "{placed:?}"
    );
}

#[test]
fn fewer_than_three_distinct_centres_place_no_axis() {
    let mut solid = Solid::default();
    solid.face(hole(12.0, 3.0), SEED.to_vec());
    solid.face(hole(2.0, 13.0), copy(52, 1));
    assert!(solid.contradict([2.0, 3.005, 0.0]));
    assert_eq!(solid.place([2.0, 3.005, 0.0]), None);
}

#[test]
fn centres_off_one_circle_place_no_axis() {
    let mut solid = holes(52);
    let moved = solid.faces.len();
    solid.face(hole(2.0, -7.1), copy(52, 4));
    assert_eq!(solid.faces.len(), moved + 1);
    assert_eq!(solid.place([2.0, 3.005, 0.0]), None);
}

#[test]
fn copies_state_the_axis_of_a_pattern_that_states_none() {
    let (point, direction) = holes(52).state().expect("the four holes state the axis");
    assert!(
        point.distance(Point3::new(2.0, 3.0, 0.0)) <= 1e-9,
        "{point:?}"
    );
    assert!((direction - Vector3::new(0.0, 0.0, 1.0)).norm() <= 1e-12);
}

#[test]
fn the_first_copy_directs_the_stated_axis() {
    let mut solid = Solid::default();
    for instance in 0..4u32 {
        let turn = -TAU * f64::from(instance) / 4.0;
        let list = if instance == 0 {
            SEED.to_vec()
        } else {
            copy(52, instance)
        };
        solid.face(hole(2.0 + 10.0 * turn.cos(), 3.0 + 10.0 * turn.sin()), list);
    }
    let (_, direction) = solid.state().expect("the four holes state the axis");
    assert!((direction - Vector3::new(0.0, 0.0, -1.0)).norm() <= 1e-12);
}

/// Three copies on the second arm, which turns against the axis, a quarter
/// turn apart from the seed on.
fn second_arm() -> Solid {
    let mut solid = Solid::default();
    solid.face(hole(12.0, 3.0), SEED.to_vec());
    for instance in 1..4u32 {
        let turn = -TAU * f64::from(instance) / 4.0;
        let mut list = vec![124, PATTERN, 200, 0, 0, instance];
        list.extend(SEED);
        solid.face(hole(2.0 + 10.0 * turn.cos(), 3.0 + 10.0 * turn.sin()), list);
    }
    solid
}

#[test]
fn copies_on_the_second_arm_test_and_state_the_axis() {
    assert!(!second_arm().contradict([2.0, 3.0, 7.0]));
    assert!(second_arm().contradict([2.0, 3.005, 0.0]));
    let (point, direction) = second_arm().state().expect("the four holes state the axis");
    assert!(
        point.distance(Point3::new(2.0, 3.0, 0.0)) <= 1e-9,
        "{point:?}"
    );
    assert!((direction - Vector3::new(0.0, 0.0, 1.0)).norm() <= 1e-12);
}

#[test]
fn copies_of_unparallel_axes_state_no_axis() {
    let mut solid = holes(52);
    solid.face(
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(2.0, -7.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        ),
        copy(52, 4),
    );
    assert_eq!(solid.state(), None);
}
