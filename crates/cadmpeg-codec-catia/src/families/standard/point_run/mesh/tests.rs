// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::{LoopBoundary, Sense};

use super::{decode, face_loops, FaceMesh, PointRunModel, RunStep};
use crate::families::standard::point_run::PointRunSolid;
use crate::test_support::test_point_run::{CylinderStore, Support, FACE_COUNT, SAG};

const ANGLE_TOL: f64 = 1.0e-6;

fn read(stores: &[CylinderStore]) -> Option<PointRunModel> {
    let (main, surfaces) = CylinderStore::streams(stores);
    decode(&main, &surfaces).expect("valid identities")
}

fn curve_of(model: &PointRunModel, edge: usize) -> &SolvedCurveGeometry {
    let CurveGeometry::Solved(curve) = &model.ir.geometry.curves[edge].geometry else {
        panic!("edge {edge} has a solved curve");
    };
    curve
}

fn assert_valid(model: &PointRunModel) {
    let mut document = model.ir.clone();
    cadmpeg_ir::examples::add_document_root(&mut document);
    document.finalize();
    let validation = cadmpeg_ir::validate::validate_neutral(&document).expect("validate");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
    for coedge in &model.ir.geometry.coedges {
        let partner = model
            .ir
            .geometry
            .coedges
            .iter()
            .find(|other| other.id == coedge.radial_next)
            .expect("partner coedge");
        assert_eq!(partner.edge, coedge.edge);
        assert_ne!(partner.sense, coedge.sense);
    }
}

#[test]
fn display_triangles_name_the_two_faces_of_every_run() {
    let model = read(&[CylinderStore::new([0.0; 3])]).expect("closed cylinder");
    assert_valid(&model);
    let geometry = &model.ir.geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.faces.len(), FACE_COUNT);
    assert_eq!(geometry.edges.len(), 7);
    let coedges: Vec<usize> = geometry
        .loops
        .iter()
        .map(|item| match &item.boundary {
            LoopBoundary::Ring(ring) => ring.coedges().len(),
            LoopBoundary::Vertex { .. } => 0,
        })
        .collect();
    assert_eq!(coedges, [3, 2, 5, 4]);
    assert!(geometry
        .faces
        .iter()
        .all(|face| face.sense == Sense::Forward));
    assert_eq!((model.freeform.len(), model.sampled_edges), (0, 0));
    assert!(model.fitted_cones.is_empty());
}

#[test]
fn a_two_point_run_on_a_stored_circle_is_an_arc() {
    let model = read(&[CylinderStore::new([0.0; 3])]).expect("closed cylinder");
    for (edge, sweep) in [(0, std::f64::consts::FRAC_PI_2), (2, std::f64::consts::PI)] {
        let SolvedCurveGeometry::Circle(circle) = curve_of(&model, edge) else {
            panic!("edge {edge} is an arc");
        };
        assert!((circle.radius().get() - 10.0).abs() < ANGLE_TOL);
        let range = model.ir.geometry.edges[edge]
            .param_range()
            .expect("arc range")
            .get();
        assert!(range[0].abs() < ANGLE_TOL && (range[1] - sweep).abs() < ANGLE_TOL);
    }
    assert!(matches!(curve_of(&model, 5), SolvedCurveGeometry::Line(_)));
}

#[test]
fn a_cone_without_a_half_angle_holds_the_triangles_of_its_face() {
    let mut store = CylinderStore::new([0.0; 3]);
    store.top_radius = 5.0;
    let model = read(&[store]).expect("closed cone");
    assert_valid(&model);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) =
        &model.ir.geometry.surfaces[2].geometry
    else {
        panic!("the side is a cone");
    };
    assert_eq!(cone.origin().get().z, 4.0);
    assert_eq!(cone.radius().get(), 5.0);
    assert_eq!(cone.frame().axis().as_raw().z, -1.0);
    assert!((cone.half_angle().get() - 1.25_f64.atan()).abs() < ANGLE_TOL);
    assert_eq!(model.ir.geometry.faces[2].sense, Sense::Forward);
    assert_eq!(model.fitted_cones, [2, 3]);
    let surfaces = [2, 3].map(|index: usize| model.ir.geometry.surfaces[index].id.clone());
    let output = model.into_output().expect("valid identities");
    let loss = crate::loss::CatiaLossCode::GeometryPointRunConeFitted.kind();
    assert_eq!(
        output
            .report
            .losses
            .iter()
            .filter(|note| note.code == loss)
            .count(),
        1
    );
    for surface in surfaces {
        assert_eq!(
            output.annotations.exactness()[surface.as_str()].entity(),
            cadmpeg_ir::Exactness::Derived
        );
    }
}

#[test]
fn a_stream_pair_is_decoded_once() {
    let (main, surfaces) = CylinderStore::streams(&[CylinderStore::new([0.0; 3])]);
    let brep = [main.clone(), surfaces].concat();
    let solid = PointRunSolid::default();
    assert!(solid.closes(&brep, &main));
    let model = |solid: &PointRunSolid| {
        let model = solid.model(&brep, &main).expect("valid identities");
        std::ptr::from_ref(model.expect("closed cylinder"))
    };
    assert_eq!(model(&solid), model(&solid));
}

#[test]
fn a_spline_run_stays_sampled_and_a_freeform_face_keeps_its_loops() {
    let mut store = CylinderStore::new([0.0; 3]);
    store.freeform_side = true;
    store.edges[3].1 = Support::Spline;
    let model = read(&[store]).expect("closed cylinder");
    assert_valid(&model);
    assert_eq!((model.freeform.len(), model.sampled_edges), (1, 1));
    let SolvedCurveGeometry::Polyline(polyline) = curve_of(&model, 3) else {
        panic!("the spline run is a polyline");
    };
    assert_eq!(polyline.point_count(), 3);
    assert_eq!(
        polyline
            .chordal_deflection()
            .map(cadmpeg_ir::scalar::NonNegativeReal::get),
        Some(f64::from(SAG))
    );
    assert!(matches!(
        model.ir.geometry.surfaces[2].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
}

#[test]
fn each_face_run_is_one_body() {
    let model = read(&[
        CylinderStore::new([0.0; 3]),
        CylinderStore::new([0.0, 0.0, 100.0]),
    ])
    .expect("two closed cylinders");
    assert_valid(&model);
    assert_eq!(model.ir.geometry.bodies.len(), 2);
    assert_eq!(model.ir.geometry.faces.len(), 2 * FACE_COUNT);
    let heights: Vec<f64> = [2, 2 + FACE_COUNT]
        .into_iter()
        .map(|face| match &model.ir.geometry.surfaces[face].geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                cylinder.origin().get().z
            }
            _ => f64::NAN,
        })
        .collect();
    assert_eq!(heights, [0.0, 100.0]);
}

#[test]
fn the_stored_vertices_are_those_of_every_face_run() {
    let (main, _) = CylinderStore::streams(&[
        CylinderStore::new([0.0; 3]),
        CylinderStore::new([0.0, 0.0, 100.0]),
    ]);
    let vertices = crate::families::standard::point_run::stored_vertices(&main);
    assert_eq!(vertices.len(), 10);
    assert_eq!(vertices[0], [10.0, 0.0, 0.0]);
    assert_eq!(vertices[5], [10.0, 0.0, 100.0]);
}

#[test]
fn a_run_outside_the_face_boundaries_refuses_the_store() {
    let cases: [fn(&mut CylinderStore); 4] = [
        // A run that crosses a face.
        |store| store.edges[0].0 = vec![0, 2],
        // A boundary segment without a run.
        |store| {
            store.edges.pop();
        },
        // A stored vertex that ends no run.
        |store| store.vertices.push(3),
        // A stored circle that does not hold its run.
        |store| store.edges[3].1 = Support::Circle(3.0),
    ];
    for (index, change) in cases.into_iter().enumerate() {
        let mut store = CylinderStore::new([0.0; 3]);
        change(&mut store);
        assert!(read(&[store]).is_none(), "case {index}");
    }
}

#[test]
fn a_run_ends_where_the_boundary_leaves_its_path() {
    let place = |edge, step, steps| RunStep {
        coedge: (edge, true),
        step,
        steps,
    };
    let mesh = FaceMesh {
        triangles: Vec::new(),
        cycles: vec![vec![0, 1, 2]],
    };
    let closed = [
        ((0, 1), place(4, 1, 2)),
        ((1, 2), place(7, 0, 1)),
        ((2, 0), place(4, 0, 2)),
    ];
    assert_eq!(
        face_loops(&mesh, &closed.into_iter().collect()),
        Some(vec![vec![(7, true), (4, true)]])
    );
    let broken = [
        ((0, 1), place(4, 0, 2)),
        ((1, 2), place(7, 0, 1)),
        ((2, 0), place(4, 1, 2)),
    ];
    assert!(face_loops(&mesh, &broken.into_iter().collect()).is_none());
}
