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

#[test]
fn an_apex_that_does_not_close_the_cone_at_the_cylinder_radius_is_refused() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let second = cylinder([1.0, 2.0, 5.0], RADIUS);
    let short = cone([1.0, 2.0, -tip_height() - 0.5], 0.0, HALF_ANGLE);
    assert!(read([&first, &second], [&short, &short], entry(), junction()).is_none());
}

#[test]
fn cylinders_of_different_radius_or_axis_line_are_refused() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let near = cone(apex(), 0.0, HALF_ANGLE);
    let wide = cylinder([1.0, 2.0, 5.0], RADIUS + 0.5);
    assert!(read([&first, &wide], [&near, &near], entry(), junction()).is_none());
    let displaced = cylinder([1.5, 2.0, 5.0], RADIUS);
    assert!(read([&first, &displaced], [&near, &near], entry(), junction()).is_none());
}

#[test]
fn cones_of_different_angle_or_with_a_base_radius_are_refused() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let second = cylinder([1.0, 2.0, 5.0], RADIUS);
    let near = cone(apex(), 0.0, HALF_ANGLE);
    let steeper = cone(apex(), 0.0, HALF_ANGLE + 0.1);
    assert!(read([&first, &second], [&near, &steeper], entry(), junction()).is_none());
    let truncated = cone(apex(), 0.5, HALF_ANGLE);
    assert!(read([&first, &second], [&near, &truncated], entry(), junction()).is_none());
}

#[test]
fn a_cone_apex_off_the_cylinder_axis_is_refused() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let second = cylinder([1.0, 2.0, 5.0], RADIUS);
    let near = cone(apex(), 0.0, HALF_ANGLE);
    let off = cone([1.5, 2.0, -tip_height()], 0.0, HALF_ANGLE);
    assert!(read([&first, &second], [&near, &off], entry(), junction()).is_none());
}

#[test]
fn cone_apexes_shifted_along_the_axis_from_each_other_are_refused() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let second = cylinder([1.0, 2.0, 5.0], RADIUS);
    let near = cone(apex(), 0.0, HALF_ANGLE);
    let shifted = cone([1.0, 2.0, -tip_height() - 1.0], 0.0, HALF_ANGLE);
    assert!(read([&first, &second], [&near, &shifted], entry(), junction()).is_none());
}

#[test]
fn boundary_circles_off_the_axis_or_without_depth_are_refused() {
    let first = cylinder([1.0, 2.0, 3.0], RADIUS);
    let second = cylinder([1.0, 2.0, 5.0], RADIUS);
    let near = cone(apex(), 0.0, HALF_ANGLE);
    let cones = [&near, &near];
    assert!(read(
        [&first, &second],
        cones,
        (7, Point3::new(1.5, 2.0, 10.0), [0.0, 0.0, 1.0]),
        junction()
    )
    .is_none());
    assert!(read(
        [&first, &second],
        cones,
        entry(),
        Point3::new(1.0, 2.5, 0.0)
    )
    .is_none());
    assert!(read(
        [&first, &second],
        cones,
        (7, Point3::new(1.0, 2.0, 0.0), [0.0, 0.0, 1.0]),
        junction()
    )
    .is_none());
    assert!(read(
        [&first, &second],
        cones,
        (7, Point3::new(1.0, 2.0, 10.0), [1.0, 0.0, 0.0]),
        junction()
    )
    .is_none());
}

mod boundaries {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, FaceId, ShellId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

    use crate::decode::source_carriers::SourceUnitCarriers;
    use crate::surface::SurfaceKind;

    const FEATURE: u32 = 9;

    fn row(id: u32, kind: SurfaceKind, feature_id: u32) -> crate::surface::SurfaceRow {
        crate::surface::SurfaceRow {
            id,
            kind,
            feature_id,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        }
    }

    fn edge(id: u32, faces: [u32; 2]) -> crate::curve::CurveTopologyRow {
        crate::curve::CurveTopologyRow {
            id,
            type_byte: 0,
            feature_id: FEATURE,
            directions: [1, 1],
            faces: faces.map(std::num::NonZeroU32::new),
            next_edges: [id, id],
            offset: 0,
        }
    }

    fn circle(id: u32, height: f64) -> Curve {
        Curve {
            parameter_range: None,
            id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(1.0, 2.0, height),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    super::RADIUS,
                )
                .expect("valid CircleCurve fixture"),
            )),
            source_object: None,
        }
    }

    fn solid(id: u32, geometry: SolvedSurfaceGeometry, ir: &mut CadIr) {
        ir.geometry.surfaces.push(Surface {
            id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        ir.geometry.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: FaceId::mint(format!("creo:visibgeom:face#{id}")).expect("identity grammar"),
            shell: ShellId::mint("creo:visibgeom:shell#1").expect("identity grammar"),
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
            .map(
                |entity_id| crate::feature::entity::FeatureEntityTableEntry {
                    payload: crate::feature::entity::entry_payload(
                        200,
                        Some(entity_id),
                        None,
                        None,
                    ),
                    entity_id,
                    prefixed: false,
                    offset: 0,
                    end_offset: 0,
                },
            )
            .collect();
        crate::feature::entity::FeatureEntityTable::new(
            FEATURE,
            29,
            entries,
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids(entity_ids)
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

    #[test]
    fn cone_circles_that_do_not_agree_give_no_hole() {
        let (scan, ir) = scene([0.0, 1.0]);
        assert!(super::super::drilled_hole_from_boundaries(
            &scan,
            &ir,
            &SourceUnitCarriers::default(),
            FEATURE,
            &table(),
        )
        .expect("scan reads")
        .is_none());
    }

    #[test]
    fn a_cone_edge_without_its_circle_gives_no_hole() {
        let (scan, mut ir) = scene([0.0, 0.0]);
        ir.geometry
            .curves
            .retain(|curve| curve.id.as_str() != "creo:visibgeom:curve#24");
        assert!(super::super::drilled_hole_from_boundaries(
            &scan,
            &ir,
            &SourceUnitCarriers::default(),
            FEATURE,
            &table(),
        )
        .expect("scan reads")
        .is_none());
    }

    #[test]
    fn a_table_without_two_cylinders_and_two_cones_gives_no_hole() {
        let (mut scan, ir) = scene([0.0, 0.0]);
        scan.surfaces.rows[4].kind = SurfaceKind::Plane;
        assert!(super::super::drilled_hole_from_boundaries(
            &scan,
            &ir,
            &SourceUnitCarriers::default(),
            FEATURE,
            &table(),
        )
        .expect("scan reads")
        .is_none());
    }

    fn read_hole(
        scan: &crate::container::ContainerScan,
        ir: &CadIr,
        table: &crate::feature::entity::FeatureEntityTable,
    ) -> Option<super::super::BoundaryDrilledHole> {
        super::super::drilled_hole_from_boundaries(
            scan,
            ir,
            &SourceUnitCarriers::default(),
            FEATURE,
            table,
        )
        .expect("scan reads")
    }

    #[test]
    fn a_table_listing_one_cylinder_and_one_cone_twice_gives_no_hole() {
        let (scan, ir) = scene([0.0, 0.0]);
        let repeated = table_of([11, 11, 13, 13]);
        assert_eq!(
            repeated.surface_ids_iter().collect::<Vec<_>>(),
            [11, 11, 13, 13]
        );
        assert!(read_hole(&scan, &ir, &repeated).is_none());
    }

    #[test]
    fn a_cylinder_with_a_second_plane_circle_gives_no_hole() {
        let (mut scan, mut ir) = scene([0.0, 0.0]);
        scan.surfaces.rows.push(row(2, SurfaceKind::Plane, 0));
        scan.curves.topology_rows.push(edge(25, [13, 2]));
        scan.planes
            .positional_frames
            .push(crate::surface::OutlinePlane {
                surface_id: 2,
                origin: [0.0, 0.0, 5.0],
                normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
                u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
                offset: 2,
            });
        ir.geometry.curves.push(circle(25, 5.0));
        assert!(read_hole(&scan, &ir, &table()).is_none());
    }

    #[test]
    fn two_cone_edges_on_one_cylinder_give_no_hole() {
        let (mut scan, mut ir) = scene([0.0, 0.0]);
        scan.curves.topology_rows.push(edge(25, [13, 12]));
        ir.geometry.curves.push(circle(25, 0.0));
        assert!(read_hole(&scan, &ir, &table()).is_none());
    }

    #[test]
    fn entry_circles_that_differ_between_the_patches_give_no_hole() {
        let (scan, mut ir) = scene([0.0, 0.0]);
        for curve in &mut ir.geometry.curves {
            if curve.id.as_str() == "creo:visibgeom:curve#22" {
                *curve = circle(22, 10.0);
                let CurveGeometry::Solved(SolvedCurveGeometry::Circle(moved)) = &mut curve.geometry
                else {
                    unreachable!("fixture circle");
                };
                *moved = CircleCurve::try_new(
                    Point3::new(1.5, 2.0, 10.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    super::RADIUS,
                )
                .expect("valid CircleCurve fixture");
            }
        }
        assert!(read_hole(&scan, &ir, &table()).is_none());
    }
}
