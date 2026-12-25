// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface};
use cadmpeg_ir::math::{Point3, Vector3};

const RADIUS: f64 = 2.0;
const HALF_ANGLE: f64 = std::f64::consts::FRAC_PI_3;

fn cylinder(origin: [f64; 3], radius: f64) -> CylinderSurface {
    CylinderSurface::try_new(
        Point3::new(origin[0], origin[1], origin[2]),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    )
    .expect("valid CylinderSurface fixture")
}

fn cone(apex: [f64; 3], radius: f64, half_angle: f64) -> ConeSurface {
    ConeSurface::try_new(
        Point3::new(apex[0], apex[1], apex[2]),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
        1.0,
        half_angle,
    )
    .expect("valid ConeSurface fixture")
}

fn tip_height() -> f64 {
    RADIUS / HALF_ANGLE.tan()
}

fn read(
    cylinders: [&CylinderSurface; 2],
    cones: [&ConeSurface; 2],
    entry: (u32, Point3, [f64; 3]),
    junction: Point3,
) -> Option<super::BoundaryDrilledHole> {
    super::drilled_hole_from_parts(cylinders, cones, entry, junction)
}

fn entry() -> (u32, Point3, [f64; 3]) {
    (7, Point3::new(1.0, 2.0, 10.0), [0.0, 0.0, 1.0])
}

fn junction() -> Point3 {
    Point3::new(1.0, 2.0, 0.0)
}

fn apex() -> [f64; 3] {
    [1.0, 2.0, -tip_height()]
}

#[test]
fn coaxial_cylinders_and_cones_give_diameter_entry_direction_depth_and_point_angle() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let second = cylinder([1.0, 2.0, 5.0], RADIUS);
    let near = cone(apex(), 0.0, HALF_ANGLE);
    let far = cone(apex(), 0.0, HALF_ANGLE);
    let hole = read([&first, &second], [&near, &far], entry(), junction()).expect("hole read");
    assert_eq!(hole.entry_face, 7);
    assert_eq!(hole.position, Point3::new(1.0, 2.0, 10.0));
    assert!((hole.direction.z + 1.0).abs() < 1e-12 && hole.direction.x.abs() < 1e-12);
    assert!((hole.diameter - 4.0).abs() < 1e-12);
    assert!((hole.depth - 10.0).abs() < 1e-12);
    assert!((hole.point_angle - 2.0 * HALF_ANGLE).abs() < 1e-12);
}

#[test]
fn a_cone_apex_on_the_entry_side_of_the_shoulder_is_refused() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let second = cylinder([1.0, 2.0, 5.0], RADIUS);
    let flipped = cone([1.0, 2.0, tip_height()], 0.0, HALF_ANGLE);
    assert!(read([&first, &second], [&flipped, &flipped], entry(), junction()).is_none());
}

mod boundaries {
    use crate::test_support::circle_curve;
    use crate::test_support::feature_entity_table;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{Curve, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};
    use cadmpeg_test_support::ids::mint;

    use crate::decode::source_carriers::SourceUnitCarriers;
    use crate::surface::SurfaceKind;
    use crate::test_support::table_entry;

    const FEATURE: u32 = 9;

    fn row(id: u32, kind: SurfaceKind, feature_id: u32) -> crate::surface::SurfaceRow {
        crate::test_support::surface_row(id, kind, feature_id, 0)
    }

    fn edge(id: u32, faces: [u32; 2]) -> crate::curve::CurveTopologyRow {
        crate::test_support::curve_topology_row(id, FEATURE, faces)
    }

    fn circle(id: u32, height: f64) -> Curve {
        circle_curve(id, [1.0, 2.0, height], super::RADIUS, [1.0, 0.0, 0.0])
    }

    fn solid(id: u32, geometry: SolvedSurfaceGeometry, ir: &mut CadIr) {
        ir.geometry.surfaces.push(Surface {
            id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        ir.geometry.faces.push(Face {
            id: FaceId::mint(format!("creo:visibgeom:face#{id}")).expect("identity grammar"),
            shell: mint::<ShellId>("creo:visibgeom:shell#1"),
            surface: SurfaceId::mint(format!("creo:visibgeom:surface#{id}"))
                .expect("identity grammar"),
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
    }

    fn scene(shoulder: [f64; 2]) -> (crate::container::ContainerScan<'static>, CadIr) {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.extend([
            row(1, SurfaceKind::Plane, 0),
            row(11, SurfaceKind::Cone, FEATURE),
            row(12, SurfaceKind::Cone, FEATURE),
            row(13, SurfaceKind::Cylinder, FEATURE),
            row(14, SurfaceKind::Cylinder, FEATURE),
        ]);
        scan.curves.topology_rows.extend([
            edge(21, [13, 1]),
            edge(22, [14, 1]),
            edge(23, [13, 11]),
            edge(24, [14, 12]),
        ]);
        scan.planes
            .positional_frames
            .push(crate::surface::OutlinePlane {
                surface_id: 1,
                origin: [0.0, 0.0, 10.0],
                normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
                u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
                offset: 1,
            });
        let mut ir = CadIr::empty();
        ir.geometry.curves.extend([
            circle(21, 10.0),
            circle(22, 10.0),
            circle(23, shoulder[0]),
            circle(24, shoulder[1]),
        ]);
        for id in [13, 14] {
            solid(
                id,
                SolvedSurfaceGeometry::Cylinder(super::cylinder([1.0, 2.0, 3.0], super::RADIUS)),
                &mut ir,
            );
        }
        for id in [11, 12] {
            solid(
                id,
                SolvedSurfaceGeometry::Cone(super::cone(super::apex(), 0.0, super::HALF_ANGLE)),
                &mut ir,
            );
        }
        (scan, ir)
    }

    fn table() -> crate::feature::entity::FeatureEntityTable {
        table_of([11, 12, 13, 14])
    }

    fn table_of(entity_ids: [u32; 4]) -> crate::feature::entity::FeatureEntityTable {
        let entries = entity_ids
            .into_iter()
            .map(|entity_id| table_entry(entity_id, 200, Some(entity_id)))
            .collect();
        feature_entity_table(FEATURE, 29, entries).with_surface_ids(entity_ids)
    }

    #[test]
    fn the_recipe_surfaces_and_their_boundary_circles_give_the_hole() {
        let (scan, ir) = scene([0.0, 0.0]);
        let hole = super::super::drilled_hole_from_boundaries(
            &scan,
            &ir,
            &SourceUnitCarriers::default(),
            FEATURE,
            &table(),
        )
        .expect("scan reads")
        .expect("hole read");
        assert_eq!(hole.entry_face, 1);
        assert_eq!(hole.position, Point3::new(1.0, 2.0, 10.0));
        assert!((hole.depth - 10.0).abs() < 1e-12);
    }
}
