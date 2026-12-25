// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface};
use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::{placed_bodies, restated_placed_surface};

/// The largest stretch of the shear `(x, y, z) ↦ (x + y, y, z)`, the golden
/// ratio.
const SHEAR_STRETCH: f64 = 1.618_033_988_749_895;
/// Bound on the error of a placed vertex or deflection.
const PLACED: f64 = 1.0e-12;
const DEFLECTION: f64 = 0.1;

/// A sheet body under `transform` whose one face lies on a polygonal
/// surface of two triangles.
fn polygonal_sheet(transform: Option<Transform>) -> CadIr {
    let mut ir = CadIr::empty();
    let geometry = &mut ir.geometry;
    let id = |kind: &str| format!("test:model:{kind}#sheet");
    geometry.surfaces.push(Surface {
        id: SurfaceId::try_from(id("surface")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(
            PolygonalSurface::new(
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(4.0, 0.0, 1.0),
                    Point3::new(4.0, 3.0, 2.0),
                    Point3::new(0.0, 3.0, 1.0),
                ],
                vec![[0, 1, 2], [0, 2, 3]],
                DEFLECTION,
            )
            .expect("a polygonal surface"),
        )),
        source_object: None,
    });
    geometry.faces.push(Face {
        id: FaceId::try_from(id("face")).expect("identity grammar"),
        shell: ShellId::try_from(id("shell")).expect("identity grammar"),
        surface: SurfaceId::try_from(id("surface")).expect("identity grammar"),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    geometry.shells.push(Shell::new(
        ShellId::try_from(id("shell")).expect("identity grammar"),
        RegionId::try_from(id("region")).expect("identity grammar"),
    ));
    geometry.regions.push(Region::new(
        RegionId::try_from(id("region")).expect("identity grammar"),
        BodyId::try_from(id("body")).expect("identity grammar"),
        vec![ShellId::try_from(id("shell")).expect("identity grammar")],
    ));
    geometry.bodies.push(Body {
        id: BodyId::try_from(id("body")).expect("identity grammar"),
        kind: BodyKind::Sheet,
        transform,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

fn polygonal(ir: &CadIr) -> &PolygonalSurface {
    match &ir.geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)) => polygonal,
        other => panic!("the support is placed as {other:?}"),
    }
}

#[test]
fn a_polygonal_surface_maps_its_vertices_and_scales_its_deflection_by_the_largest_stretch() {
    let rows = [
        [1.0, 1.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, -1.0],
        [0.0, 0.0, 1.0, 0.5],
    ];
    let source = polygonal_sheet(Transform::affine(rows));
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (placed, _) = placed_bodies(&ctx, &source).expect("the body is placed");
    let placed = polygonal(placed.as_ref());
    let expected = polygonal(&source)
        .vertices()
        .iter()
        .map(|vertex| {
            let vertex = vertex.get();
            rows.map(|row| {
                row[0].mul_add(vertex.x, row[1].mul_add(vertex.y, row[2] * vertex.z)) + row[3]
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(placed.vertices().len(), expected.len());
    for (vertex, expected) in placed.vertices().iter().zip(&expected) {
        let vertex = vertex.get();
        assert!(
            [vertex.x, vertex.y, vertex.z]
                .iter()
                .zip(expected)
                .all(|(actual, expected)| (actual - expected).abs() <= PLACED),
            "{vertex:?} differs from {expected:?}"
        );
    }
    assert_eq!(placed.triangles(), polygonal(&source).triangles());
    let deflection = placed
        .chordal_deflection()
        .expect("the source records a deflection")
        .get();
    assert!(
        (deflection - DEFLECTION * SHEAR_STRETCH).abs() <= PLACED,
        "the deflection {deflection} is not scaled by the largest stretch"
    );
}

/// The rotation by a quarter turn about Z followed by the translation
/// `(1, 2, 3)`.
fn quarter_turn() -> Transform {
    Transform::affine([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .expect("a rigid motion")
}

fn close(left: [f64; 3], right: [f64; 3]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| (left - right).abs() <= PLACED)
}

fn coordinates(vector: &cadmpeg_ir::units::UnitVector3) -> [f64; 3] {
    let vector = vector.as_raw();
    [vector.x, vector.y, vector.z]
}

fn unit_plane() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane"),
    )
}

fn cylinder() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("a cylinder"),
    )
}

#[test]
fn a_rigid_placement_keeps_the_parameters_of_a_plane_and_a_cylinder() {
    let Ok(SolvedSurfaceGeometry::Plane(plane)) =
        restated_placed_surface(&unit_plane(), quarter_turn())
    else {
        panic!("a placed plane");
    };
    let origin = plane.origin().get();
    assert!(close([origin.x, origin.y, origin.z], [1.0, 2.0, 3.0]));
    assert!(close(coordinates(plane.frame().axis()), [0.0, 0.0, 1.0]));
    assert!(close(
        coordinates(plane.frame().reference()),
        [0.0, 1.0, 0.0]
    ));

    let Ok(SolvedSurfaceGeometry::Cylinder(placed)) =
        restated_placed_surface(&cylinder(), quarter_turn())
    else {
        panic!("a placed cylinder");
    };
    let origin = placed.origin().get();
    assert!(close([origin.x, origin.y, origin.z], [1.0, 2.0, 3.0]));
    assert!(close(coordinates(placed.frame().axis()), [0.0, 0.0, 1.0]));
    assert!(close(
        coordinates(placed.frame().reference()),
        [0.0, 1.0, 0.0]
    ));
    assert!((placed.radius().get() - 2.0).abs() <= PLACED);
}

/// A scaled or mirrored cylinder changes the parameters of its basis: the
/// radius scales its angle's arc length, and a mirror reverses its angle.
#[test]
fn a_scaled_or_mirrored_cylinder_is_not_placed() {
    let scaled = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("a similarity");
    assert!(restated_placed_surface(&cylinder(), scaled).is_err());
    let mirrored = Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("a mirror");
    assert!(restated_placed_surface(&cylinder(), mirrored).is_err());
}

/// A mirrored plane `(u, v) ↦ (-u, v, 0)` is the plane with reference
/// `-X`, binormal `Y` and normal `-Z`, with the same parameters.
#[test]
fn a_mirrored_plane_keeps_its_parameters() {
    let mirrored = Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("a mirror");
    let Ok(SolvedSurfaceGeometry::Plane(plane)) = restated_placed_surface(&unit_plane(), mirrored)
    else {
        panic!("a placed plane");
    };
    assert!(close(
        coordinates(plane.frame().reference()),
        [-1.0, 0.0, 0.0]
    ));
    assert!(close(
        coordinates(&plane.frame().binormal()),
        [0.0, 1.0, 0.0]
    ));
    assert!(close(coordinates(plane.frame().axis()), [0.0, 0.0, -1.0]));
}

/// A sphere under a uniform scale keeps its two angles and scales its
/// radius.
#[test]
fn a_scaled_sphere_keeps_its_parameters() {
    let sphere = SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
        )
        .expect("a sphere"),
    );
    let scaled = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("a similarity");
    let Ok(SolvedSurfaceGeometry::Sphere(placed)) = restated_placed_surface(&sphere, scaled) else {
        panic!("a placed sphere");
    };
    let center = placed.center().get();
    assert!(close([center.x, center.y, center.z], [2.0, 0.0, 0.0]));
    assert!((placed.radius().get() - 6.0).abs() <= PLACED);
}

/// A plane stretched along its normal keeps its parameters: the stretch
/// moves no point of the plane.
#[test]
fn a_plane_stretched_along_its_normal_keeps_its_parameters() {
    let stretched = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("a stretch");
    let Ok(SolvedSurfaceGeometry::Plane(plane)) = restated_placed_surface(&unit_plane(), stretched)
    else {
        panic!("a placed plane");
    };
    assert!(close(coordinates(plane.frame().axis()), [0.0, 0.0, 1.0]));
}

/// A surface under a singular transform has no image of its dimension.
#[test]
fn a_surface_under_a_singular_transform_is_not_placed() {
    let flattened = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("a projection");
    assert_eq!(
        restated_placed_surface(&unit_plane(), flattened),
        Err("is under a singular transform")
    );
    assert_eq!(
        restated_placed_surface(&cylinder(), flattened),
        Err("is under a singular transform")
    );
}

/// A placed surface whose basis is itself placed is placed by the composed
/// transform, which here flattens the plane, so it is not restated.
#[test]
fn a_nested_placement_is_tested_as_composed() {
    let flattened = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ])
    .expect("a projection");
    let inner = SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(Box::new(cylinder()), flattened)
            .expect("a placed surface"),
    );
    assert_eq!(
        restated_placed_surface(&inner, Transform::identity()),
        Err("is under a singular transform")
    );
    let rigid = SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(Box::new(unit_plane()), quarter_turn())
            .expect("a placed surface"),
    );
    assert!(matches!(
        restated_placed_surface(&rigid, quarter_turn()),
        Ok(SolvedSurfaceGeometry::Plane(_))
    ));
}

/// The cache of a procedural surface that is a placed surface is restated as
/// a solved surface is, and the construction stays.
#[test]
fn a_placed_procedural_cache_is_restated() {
    let mut ir = CadIr::empty();
    let construction: cadmpeg_ir::ids::ProceduralSurfaceId = "test:model:construction#placed"
        .try_into()
        .expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::try_from("test:model:surface#placed").expect("identity grammar"),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: Some(SolvedSurfaceGeometry::Transformed(
                cadmpeg_ir::geometry::PlacedSurface::try_new(
                    Box::new(unit_plane()),
                    quarter_turn(),
                )
                .expect("a placed surface"),
            )),
        },
        source_object: None,
    });
    let resolved = super::resolve_placed_surfaces(&ir);
    let SurfaceGeometry::Procedural {
        construction: kept,
        cache: Some(SolvedSurfaceGeometry::Plane(_)),
    } = &resolved.geometry.surfaces[0].geometry
    else {
        panic!(
            "a restated cache: {:?}",
            resolved.geometry.surfaces[0].geometry
        );
    };
    assert_eq!(*kept, construction);
}

#[test]
fn a_scaled_body_scales_the_tolerances_of_its_records() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example builds");
    ir.geometry.bodies[0].transform = Some(
        Transform::affine([
            [1000.0, 0.0, 0.0, 0.0],
            [0.0, 1000.0, 0.0, 0.0],
            [0.0, 0.0, 1000.0, 0.0],
        ])
        .expect("a scale"),
    );
    ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.01);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (placed, _) = placed_bodies(&ctx, &ir)
        .map_err(|unwritten| unwritten.error)
        .expect("a placed cube");
    let tolerance = placed.geometry.edges[0].tolerance.expect("a tolerance");
    assert!((tolerance.get() - 10.0).abs() <= PLACED);
}
