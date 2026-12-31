// SPDX-License-Identifier: Apache-2.0
//! Body volume, centroid, closure and orientation readings, with
//! expectations from geometry.

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::translate;

use crate::reason::{Category, UnavailableReason};
use crate::report::BodyMeasures;
use crate::select::Selection;
use crate::test_support::builders::{
    assert_measured, cuboid_stated_twice_with_split_edges, cuboids_in_one_shell,
    cuboids_sharing_an_edge, cylinders_crossing_at_an_ellipse, disk_and_ring_sharing_a_circle,
    measure, plate_with_hole, prisms_in_one_shell, Builder, TEST_ABSOLUTE_FLOOR,
};
use crate::value::{Quantity, Reading};

const CLOSURE_ROUNDING: f64 = 1.0e-9;

fn only_body(report: &crate::report::MeasureReport) -> &BodyMeasures {
    let [body] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    body
}

fn assert_point(quantity: &Quantity<crate::value::Point>, expected: [f64; 3], scale: f64) {
    let measured = quantity.measured().expect("a measured point");
    let point = measured.value().value.get();
    let numeric = measured.numeric_error().get();
    for (value, expected) in [point.x, point.y, point.z].into_iter().zip(expected) {
        assert!(
            (value - expected).abs() <= numeric + TEST_ABSOLUTE_FLOOR * expected.abs().max(scale),
            "{value} vs {expected}"
        );
    }
}

#[test]
fn the_cube_encloses_its_volume_about_its_centre() {
    let cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
    let report = measure(&cube, &Selection::default());
    let body = only_body(&report);
    assert_measured(body.volume().as_ref().expect("volume"), 1000.0, 1000.0);
    assert_point(
        body.centroid().as_ref().expect("centroid"),
        [5.0, 5.0, 5.0],
        10.0,
    );
    assert!(body.area_centroid().is_none());
    assert_eq!(*body.orientation().consistent(), Some(true));
    let closure = body.orientation().closure_flux().as_ref().expect("closure");
    let magnitude = closure
        .face_sense()
        .measured()
        .expect("closure")
        .value()
        .value
        .get();
    assert!(magnitude <= CLOSURE_ROUNDING * 100.0, "{magnitude}");
    let shell_volume = body.shells()[0].volume().as_ref().expect("shell volume");
    assert_measured(shell_volume, 1000.0, 1000.0);
    assert_measured(
        report.document().closed_volume().as_ref().expect("total"),
        1000.0,
        1000.0,
    );
}

#[test]
fn a_flipped_cube_face_leaves_the_volume_to_its_readings() {
    let mut cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
    let flipped = cube.geometry.faces[0].id.as_str().to_owned();
    cube.geometry.faces[0].sense = match cube.geometry.faces[0].sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    };
    let report = measure(&cube, &Selection::default());
    let body = only_body(&report);
    let Quantity::Unavailable(volume) = body.volume().as_ref().expect("volume") else {
        panic!("the volume is unavailable");
    };
    assert_eq!(
        volume.reason(),
        UnavailableReason::VolumeOrientationConflict
    );
    assert_eq!(volume.category(), Category::Input);
    let candidate = |reading: Reading| {
        volume
            .candidates()
            .iter()
            .find(|candidate| candidate.reading() == reading)
            .map(|candidate| candidate.value().value.get())
            .expect("candidate")
    };
    assert!((candidate(Reading::FaceSense) - 2000.0 / 3.0).abs() <= TEST_ABSOLUTE_FLOOR * 1000.0);
    assert!((candidate(Reading::LoopWinding) - 1000.0).abs() <= TEST_ABSOLUTE_FLOOR * 1000.0);
    let closure = body.orientation().closure_flux().as_ref().expect("closure");
    let flux = |quantity: &Quantity<crate::value::Scalar>| {
        quantity.measured().expect("closure").value().value.get()
    };
    assert!((flux(closure.face_sense()) - 200.0).abs() <= TEST_ABSOLUTE_FLOOR * 200.0);
    assert!(flux(closure.loop_winding()) <= CLOSURE_ROUNDING * 100.0);
    assert_eq!(
        body.orientation().inconsistent(),
        std::slice::from_ref(&flipped)
    );
    assert_eq!(*body.orientation().consistent(), Some(false));
    assert_eq!(report.document().orientation().inconsistent(), &[flipped]);
}

#[test]
fn an_open_sheet_has_no_volume_and_an_area_centroid() {
    let plate = plate_with_hole(true);
    let report = measure(&plate, &Selection::default());
    let body = only_body(&report);
    let Quantity::Unavailable(volume) = body.volume().as_ref().expect("volume") else {
        panic!("the volume is unavailable");
    };
    assert_eq!(volume.reason(), UnavailableReason::VolumeShellOpen);
    assert_eq!(volume.category(), Category::Undefined);
    assert!(!*body.shells()[0].closed());
    assert_point(
        body.area_centroid().as_ref().expect("area centroid"),
        [20.0, 20.0, 0.0],
        40.0,
    );
}

#[test]
fn a_solid_that_touches_itself_along_an_edge_is_closed() {
    let mut boxes = cuboids_sharing_an_edge();
    let report = measure(&boxes, &Selection::default());
    let body = only_body(&report);
    assert!(*body.shells()[0].closed());
    assert_measured(body.volume().as_ref().expect("volume"), 2.0, 2.0);
    assert_point(
        body.centroid().as_ref().expect("centroid"),
        [1.0, 1.0, 0.5],
        2.0,
    );
    // One of its four uses the wrong way round leaves the shell open.
    let mut uses = std::collections::BTreeMap::<String, usize>::new();
    for coedge in &boxes.geometry.coedges {
        *uses.entry(coedge.edge.as_str().to_owned()).or_default() += 1;
    }
    let turned = boxes
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| uses.get(coedge.edge.as_str()) == Some(&4))
        .expect("the shared edge");
    turned.sense = match turned.sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    };
    let report = measure(&boxes, &Selection::default());
    let body = only_body(&report);
    assert!(!*body.shells()[0].closed());
    let Quantity::Unavailable(volume) = body.volume().as_ref().expect("volume") else {
        panic!("the volume is unavailable");
    };
    assert_eq!(volume.reason(), UnavailableReason::VolumeShellOpen);
}

#[test]
fn a_box_stated_twice_in_one_shell_stays_open() {
    let twice = cuboids_in_one_shell(&[([0.0; 3], [1.0; 3]); 2]);
    // The second six faces on the surfaces of the first six, not on equal ones.
    let mut one_surface = twice.clone();
    let surfaces: Vec<_> = twice
        .geometry
        .faces
        .iter()
        .map(|face| face.surface.clone())
        .collect();
    for (face, surface) in one_surface.geometry.faces[6..].iter_mut().zip(surfaces) {
        face.surface = surface;
    }
    for boxes in [twice, one_surface] {
        assert_open(&boxes, 12);
    }
}

#[test]
fn a_box_stated_twice_in_another_way_stays_open() {
    // The nine edges both statements use; the split ones have two uses each.
    assert_open(&cuboid_stated_twice_with_split_edges(), 9);
    // The second six planes with another origin and another axis.
    let mut turned = cuboids_in_one_shell(&[([0.0; 3], [1.0; 3]); 2]);
    for surface in &mut turned.geometry.surfaces[6..] {
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
            panic!("a box has planes");
        };
        let normal = *plane.frame().axis().as_raw();
        let axis = Vector3::new(normal.y, normal.z, normal.x);
        let origin = plane.origin().get().translated(axis, 0.25);
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(origin, normal, axis).expect("plane"),
        ));
    }
    assert_open(&turned, 12);
}

#[test]
fn boxes_that_overlap_from_a_shared_edge_on_stay_open() {
    let boxes = cuboids_in_one_shell(&[([0.0; 3], [1.0; 3]), ([0.0; 3], [0.5, 1.0, 1.0])]);
    assert_open(&boxes, 4);
}

fn assert_closed(ir: &CadIr, volume: f64) {
    let report = measure(ir, &Selection::default());
    let body = only_body(&report);
    assert!(*body.shells()[0].closed());
    assert_measured(body.volume().as_ref().expect("volume"), volume, volume);
}

/// A right-angled corner at the origin, and a narrow wedge inside it that
/// shares no direction with it.
const CORNER: [[f64; 2]; 3] = [[0.0, 0.0], [4.0, 0.0], [0.0, 4.0]];
const WEDGE_INSIDE: [[f64; 2]; 3] = [[0.0, 0.0], [1.0, 0.5], [0.5, 1.0]];
const WEDGE_OPPOSITE: [[f64; 2]; 3] = [[0.0, 0.0], [-1.0, -0.5], [-0.5, -1.0]];

#[test]
fn a_wedge_inside_another_at_a_shared_edge_stays_open() {
    // The four faces leave the edge in four directions. The senses of their
    // coedges do not alternate.
    for sense in [Sense::Forward, Sense::Reversed] {
        assert_open(&prisms_in_one_shell(&[&CORNER, &WEDGE_INSIDE], sense), 1);
    }
}

#[test]
fn prisms_joined_along_a_whole_face_stay_open() {
    // At both ends of the side y = 0, each prism has a face that leaves the
    // edge along that side. The coedges of the two have opposite senses, so
    // only the equal directions tell that no space lies between them.
    let below: [[f64; 2]; 3] = [[0.0, 0.0], [0.0, -4.0], [4.0, 0.0]];
    for sense in [Sense::Forward, Sense::Reversed] {
        assert_open(&prisms_in_one_shell(&[&CORNER, &below], sense), 2);
        assert_open(&prisms_in_one_shell(&[&below, &CORNER], sense), 2);
    }
}

#[test]
fn wedges_beside_each_other_at_a_shared_edge_are_closed() {
    for sense in [Sense::Forward, Sense::Reversed] {
        // The corner has the area 8, the wedge 0.375.
        assert_closed(
            &prisms_in_one_shell(&[&CORNER, &WEDGE_OPPOSITE], sense),
            8.375,
        );
        // Three triangles of the area 0.5 that point away from one edge.
        let three: [&[[f64; 2]]; 3] = [
            &[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            &[[0.0, 0.0], [-1.0, 1.0], [-1.0, 0.0]],
            &[[0.0, 0.0], [-1.0, -1.0], [0.0, -1.0]],
        ];
        assert_closed(&prisms_in_one_shell(&three, sense), 1.5);
    }
}

#[test]
fn solids_that_touch_along_a_circle_are_closed() {
    // The disk has the volume pi, the ring 3 pi.
    assert_closed(
        &disk_and_ring_sharing_a_circle(),
        4.0 * std::f64::consts::PI,
    );
}

#[test]
fn faces_that_change_their_order_along_an_edge_leave_it_open() {
    let open_edges = |range| {
        let report = measure(
            &cylinders_crossing_at_an_ellipse(range),
            &Selection::default(),
        );
        *only_body(&report).shells()[0].open_edge_count()
    };
    let tangent = std::f64::consts::FRAC_PI_2;
    assert_eq!(open_edges([tangent - 1.4, tangent - 0.2]), 0);
    assert_eq!(open_edges([tangent + 0.2, tangent + 1.4]), 0);
    // The senses alternate on both sides of the tangent point.
    assert_eq!(open_edges([tangent - 1.4, tangent + 0.6]), 1);
}

#[test]
fn a_placed_surface_orders_the_faces_at_a_shared_edge() {
    let mut boxes = cuboids_sharing_an_edge();
    for surface in &mut boxes.geometry.surfaces {
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
            panic!("a box has planes");
        };
        // Moved along itself, the plane stays where it is.
        let normal = *plane.frame().axis().as_raw();
        let placed = PlacedSurface::try_new(
            Box::new(SolvedSurfaceGeometry::Plane(*plane)),
            translate(normal.y.abs(), normal.z.abs(), normal.x.abs()),
        )
        .expect("placed plane");
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(placed));
    }
    assert_closed(&boxes, 2.0);
}

#[test]
fn an_edge_that_its_surfaces_do_not_order_stays_open() {
    let touching = prisms_in_one_shell(&[&CORNER, &WEDGE_OPPOSITE], Sense::Forward);
    // The third face is the side y = 0 of the corner, at the shared edge.
    let side = touching.geometry.faces[2].surface.clone();
    let mut builder = Builder::new();
    builder.nurbs(
        (1, vec![0.0, 0.0, 1.0, 1.0]),
        (1, vec![0.0, 0.0, 1.0, 1.0]),
        &[
            vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 0.0, 1.0], 1.0)],
            vec![([4.0, 0.0, 0.0], 1.0), ([4.0, 0.0, 1.0], 1.0)],
        ],
    );
    let patch = builder.finish(BodyKind::Sheet).geometry.surfaces[0]
        .geometry
        .clone();
    // The same plane away from the edge, which then does not lie on it.
    let away = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            cadmpeg_ir::math::Point3::new(0.0, -0.5, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    ));
    for geometry in [patch, away] {
        let mut ir = touching.clone();
        let surface = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == side)
            .expect("the side's surface");
        surface.geometry = geometry;
        let report = measure(&ir, &Selection::default());
        let shell = &only_body(&report).shells()[0];
        assert!(!*shell.closed());
        assert_eq!(*shell.open_edge_count(), 1);
    }
}

fn assert_open(ir: &CadIr, open_edges: usize) {
    let report = measure(ir, &Selection::default());
    let body = only_body(&report);
    assert!(!*body.shells()[0].closed());
    assert_eq!(*body.shells()[0].open_edge_count(), open_edges);
    let Quantity::Unavailable(volume) = body.volume().as_ref().expect("volume") else {
        panic!("the volume is unavailable");
    };
    assert_eq!(volume.reason(), UnavailableReason::VolumeShellOpen);
}

#[test]
fn a_face_on_natural_domain_edges_opens_its_shell() {
    for sense in [Sense::Forward, Sense::Reversed] {
        let mut builder = Builder::new();
        let surface = builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 2.0, 0.0], 1.0)],
                vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 2.0, 0.0], 1.0)],
            ],
        );
        let face = builder.face(&surface, sense, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let report = measure(&ir, &Selection::default());
        let body = only_body(&report);
        let shell = &body.shells()[0];
        assert!(!*shell.closed());
        assert_eq!(shell.natural_edge_faces(), &[face.as_str().to_owned()]);
        let Quantity::Unavailable(volume) = body.volume().as_ref().expect("volume") else {
            panic!("the volume is unavailable");
        };
        assert_eq!(volume.reason(), UnavailableReason::VolumeShellOpen);
        assert_point(
            body.area_centroid().as_ref().expect("area centroid"),
            [1.0, 1.0, 0.0],
            2.0,
        );
    }
}

fn cuboid_volume_model(side: Option<f64>, edge: Option<f64>, corner: f64) -> f64 {
    let mut ir = crate::test_support::builders::cuboid([0.0; 3], [10.0, 10.0, 1.0]);
    if let Some(point) = ir
        .geometry
        .points
        .iter_mut()
        .find(|point| point.position().get() == cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
    {
        point.set_position(
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, corner))
                .expect("finite"),
        );
    }
    let faces = Selection {
        all_faces: true,
        ..Selection::default()
    };
    let report = measure(&ir, &faces);
    let at = |value: &crate::value::BoxValue, x: [f64; 2], z: [f64; 2]| {
        let (min, max) = (value.min.get(), value.max.get());
        [min.x, max.x] == x && [min.z, max.z] == z
    };
    let found = report
        .faces()
        .iter()
        .find(|row| {
            row.measures()
                .bbox()
                .measured()
                .is_some_and(|bbox| at(bbox.value(), [10.0, 10.0], [0.0, 1.0]))
        })
        .expect("the side x = 10")
        .face()
        .clone();
    let face = ir
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.id.as_str() == found)
        .expect("the side's face");
    face.tolerance = side.and_then(cadmpeg_ir::scalar::PositiveLength::new);
    let edges = Selection {
        all_edges: true,
        ..Selection::default()
    };
    let report = measure(&ir, &edges);
    let found = report
        .edges()
        .iter()
        .find(|row| {
            row.bbox()
                .measured()
                .is_some_and(|bbox| at(bbox.value(), [10.0, 10.0], [0.0, 0.0]))
        })
        .expect("the edge x = 10, z = 0")
        .edge()
        .clone();
    let model_edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|candidate| candidate.id.as_str() == found)
        .expect("the edge");
    model_edge.tolerance = edge.and_then(cadmpeg_ir::scalar::PositiveLength::new);
    let report = measure(&ir, &Selection::default());
    let volume = only_body(&report)
        .volume()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("volume");
    volume.model_uncertainty().get()
}

#[test]
fn each_face_and_edge_bounds_the_volume_by_its_own_tolerance() {
    let reach = 50.25_f64.sqrt();
    let linear = crate::test_support::builders::cuboid([0.0; 3], [10.0, 10.0, 1.0])
        .tolerances
        .linear
        .get();
    let model = cuboid_volume_model(None, None, 0.0);
    let base = 240.0 * linear + 168.0 / 3.0 * linear * reach;
    assert!((model - base).abs() <= 1.0e-12, "{model} {base}");
    let model = cuboid_volume_model(Some(1.0e-3), None, 0.0);
    let expected = base + 10.0 * (1.0e-3 - linear);
    assert!((model - expected).abs() <= 1.0e-12, "{model} {expected}");
    let model = cuboid_volume_model(None, Some(1.0e-3), 0.0);
    let expected = base + 2.0 * 10.0 / 3.0 * (1.0e-3 - linear) * reach;
    assert!((model - expected).abs() <= 1.0e-12, "{model} {expected}");
    let gap = 1.0e-3;
    let model = cuboid_volume_model(None, None, gap);
    let expected = base + 2.0 * (10.0 + 10.0 + 1.0) / 3.0 * (gap - linear) * reach;
    assert!((model - expected).abs() <= 1.0e-12, "{model} {expected}");
}
