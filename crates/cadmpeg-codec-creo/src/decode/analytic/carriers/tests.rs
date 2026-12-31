// SPDX-License-Identifier: Apache-2.0

use crate::test_support::feature_row;
use crate::test_support::positional_cylinder_frame;
use crate::test_support::resolved_surface_parameters;
use crate::test_support::visible_surface;
use std::collections::{BTreeMap, BTreeSet};

use super::super::equations::CarrierEquation;
use super::{
    placed_carriers, report_non_visible_carriers, topology_bound_cylinder_frame,
    topology_bound_cylinder_reversed, transfer_topology_bound_cylinders,
};
use crate::plane::PlaneEquation;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};

fn carrier_surface(id: u32, geometry: SurfaceGeometry) -> Surface {
    Surface::new(
        SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry,
    )
}

fn cylinder_surface(id: u32, radius: f64) -> Surface {
    carrier_surface(
        id,
        SurfaceGeometry::Solved(cadmpeg_test_support::model::z_cylinder(radius)),
    )
}

fn carrier_row(id: u32, kind: crate::surface::SurfaceKind) -> crate::surface::SurfaceRow {
    crate::surface::SurfaceRow {
        boundary_type: crate::surface::BoundaryType::Code01,
        ..crate::test_support::surface_row(id, kind, 1, 0)
    }
}

#[test]
fn native_surface_lookups_match_the_identity_matcher_scan() {
    use super::super::super::surfaces::NativeSurfaceNamespaces;
    use super::super::pcurves::{ModelSurfaceIndex, ModelSurfacePositions, NamedSurfaces};
    use crate::surface::SurfaceKind;

    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces
        .rows
        .extend([1, 2, 2, 5].map(|id| carrier_row(id, SurfaceKind::Plane)));
    scan.surfaces
        .nonvisible_rows
        .extend([2, 3, 4].map(|id| carrier_row(id, SurfaceKind::Plane)));
    for id in [4, 6] {
        scan.planes
            .datum_cylinders
            .push(crate::datum::DatumCylinder {
                id,
                feature_id: 1,
                reversed: false,
                frame: positional_cylinder_frame(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    1.0,
                    None,
                ),
                offset_in_payload: 0,
            });
    }
    let mut ir = CadIr::empty();
    for id in [
        "creo:visibgeom:surface#1",
        "creo:visibgeom:surface#2",
        "creo:novisgeom:surface#2",
        "creo:visibgeom:surface#02",
        "creo:novisgeom:surface#3",
        "creo:novisgeom:surface#4",
        "creo:actdatums:surface#4",
        "creo:visibgeom:surface#5",
        "creo:visibgeom:surface#5",
        "creo:actdatums:surface#6",
        "creo:visibgeom:surface#6",
        "creo:visibgeom:surface#7",
        "creo:novisgeom:surface#8",
    ] {
        let mut surface = cylinder_surface(0, 1.0);
        surface.id = SurfaceId::mint(id.to_owned()).expect("identity grammar");
        ir.geometry.surfaces.push(surface);
    }
    let namespaces = NativeSurfaceNamespaces::new(&scan);
    let scanned = |surfaces: &[Surface], id: u32| {
        let prefix = namespaces.prefix(id);
        let mut matches = surfaces.iter().enumerate().filter(|(_, surface)| {
            crate::identity::matches_numbered_identity(surface.id.as_str(), prefix, id)
        });
        match (matches.next(), matches.next()) {
            (None, _) => None,
            (Some((position, _)), None) => Some(Some(position)),
            (Some(_), Some(_)) => Some(None),
        }
    };
    let as_option = |named: NamedSurfaces<usize>| match named {
        NamedSurfaces::Unique(position) => Some(position),
        NamedSurfaces::Duplicate => None,
    };
    let index = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    for id in 0..=9 {
        let indexed = index
            .named(namespaces.prefix(id), id)
            .map(|named| match named {
                NamedSurfaces::Unique(surface) => ir
                    .geometry
                    .surfaces
                    .iter()
                    .position(|candidate| std::ptr::eq(candidate, surface)),
                NamedSurfaces::Duplicate => None,
            });
        assert_eq!(indexed, scanned(&ir.geometry.surfaces, id), "{id}");
    }

    let mut positions = ModelSurfacePositions::new(&ir.geometry.surfaces[..3]);
    for appended in 3..=ir.geometry.surfaces.len() {
        let surfaces = &ir.geometry.surfaces[..appended];
        for id in 0..=9 {
            assert_eq!(
                positions.named(namespaces.prefix(id), id).map(as_option),
                scanned(surfaces, id),
                "{id} after {appended} surfaces"
            );
        }
        if appended < ir.geometry.surfaces.len() {
            positions.admit(&ir.geometry.surfaces, appended);
        }
    }
}

#[test]
fn placed_carriers_prefers_unique_positional_cylinder_frame() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces
        .rows
        .push(carrier_row(7, crate::surface::SurfaceKind::Cylinder));
    scan.surfaces.parameters.push(resolved_surface_parameters(
        7,
        0,
        crate::surface::InlineSurfaceCarrier::Cylinder {
            frame: positional_cylinder_frame(
                [-12.5, 4.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                0.75,
                Some(34.0),
            ),
            split_bounds: None,
        },
    ));
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(cylinder_surface(7, 0.75));
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 12.5),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            0.75,
        )
        .expect("valid CylinderSurface fixture"),
    ));

    let carriers = crate::decode::with_service_context(|ctx| {
        placed_carriers(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the placed carriers");
    assert!(matches!(
        carriers.get(&7),
        Some(CarrierEquation::Cylinder(cylinder))
            if cylinder.origin == [-12.5, 4.0, 0.0]
                && cylinder.axis == [0.0, 1.0, 0.0]
                && cylinder.ref_direction == [1.0, 0.0, 0.0]
                && cylinder.radius == 0.75
    ));
}

#[test]
fn placed_carriers_keeps_non_inline_class913_model_carrier() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        913,
        Some(crate::feature::schema::SchemaClass::Round),
    ));
    let mut row = carrier_row(7, crate::surface::SurfaceKind::Cylinder);
    row.feature_id = 913;
    scan.surfaces.rows.push(row);
    scan.surfaces.parameters.push(resolved_surface_parameters(
        7,
        0,
        crate::surface::InlineSurfaceCarrier::Cylinder {
            frame: positional_cylinder_frame(
                [-30.0, 6.5, -14.0],
                [
                    std::f64::consts::FRAC_1_SQRT_2,
                    0.0,
                    std::f64::consts::FRAC_1_SQRT_2,
                ],
                [0.0, -1.0, 0.0],
                0.8,
                Some(0.282_842_712_474_619),
            ),
            split_bounds: None,
        },
    ));
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(cylinder_surface(7, 0.2));

    let carriers = crate::decode::with_service_context(|ctx| {
        placed_carriers(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the placed carriers");
    assert!(matches!(
        carriers.get(&7),
        Some(CarrierEquation::Cylinder(cylinder)) if cylinder.origin == [0.0, 0.0, 0.0]
            && cylinder.axis == [0.0, 0.0, 1.0]
            && cylinder.radius == 0.2
    ));
}

#[test]
fn duplicate_model_surface_ids_remove_native_carrier() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces
        .rows
        .push(carrier_row(7, crate::surface::SurfaceKind::Plane));
    scan.planes
        .positional_frames
        .push(crate::surface::OutlinePlane {
            surface_id: 7,
            origin: [0.0, 0.0, 0.0],
            normal: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            offset: 0,
        });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        carrier_surface(
            7,
            SurfaceGeometry::Solved(crate::test_support::plane_geometry(
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            )),
        ),
        carrier_surface(
            7,
            SurfaceGeometry::Solved(crate::test_support::plane_geometry(
                [0.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            )),
        ),
    ]);

    assert!(!crate::decode::with_service_context(|ctx| placed_carriers(
        ctx,
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default()
    ))
    .expect("resolve the placed carriers")
    .contains_key(&7));
}

#[test]
fn placed_carriers_resolve_each_row_namespace_once() {
    const ROWS: u32 = 2_000;
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces
        .rows
        .extend((1..=ROWS).map(|id| carrier_row(id, crate::surface::SurfaceKind::Cylinder)));
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend((1..=ROWS).map(|id| cylinder_surface(id, f64::from(id))));

    let carriers = crate::decode::with_service_context(|ctx| {
        placed_carriers(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the placed carriers");
    assert_eq!(carriers.len(), 2_000);
    assert!((1..=ROWS).all(|id| matches!(
        carriers.get(&id),
        Some(CarrierEquation::Cylinder(cylinder)) if cylinder.radius == f64::from(id)
    )));
}

#[test]
fn loop_classifier_rejects_inner_edge_crossing_concave_outer() {
    let outer = crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        (0..8)
            .map(|index| crate::topology::HalfEdgeId {
                curve_id: 10 + index,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let inner = crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        (0..3)
            .map(|index| crate::topology::HalfEdgeId {
                curve_id: 20 + index,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    );
    let vertices = [
        (1, [0.0, 0.0, 0.0]),
        (2, [6.0, 0.0, 0.0]),
        (3, [6.0, 1.0, 0.0]),
        (4, [2.0, 1.0, 0.0]),
        (5, [2.0, 5.0, 0.0]),
        (6, [6.0, 5.0, 0.0]),
        (7, [6.0, 6.0, 0.0]),
        (8, [0.0, 6.0, 0.0]),
        (9, [1.0, 0.5, 0.0]),
        (10, [5.0, 0.5, 0.0]),
        (11, [5.0, 5.5, 0.0]),
    ];
    let bindings = outer
        .half_edges()
        .iter()
        .copied()
        .zip(1..=8)
        .chain(inner.half_edges().iter().copied().zip(9..=11))
        .map(
            |(half_edge, start_vertex_id)| crate::topology::HalfEdgeVertexIncidence {
                half_edge,
                start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                    .expect("one-based vertex fixture"),
                end_vertex_id: None,
            },
        )
        .collect::<Vec<_>>();
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let solved_vertices = vertices.into_iter().collect::<BTreeMap<_, _>>();

    assert!(super::ordered_planar_face_loops(
        vec![&outer, &inner],
        PlaneEquation {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
        },
        &incidence,
        &solved_vertices
    )
    .is_none());
}

#[test]
fn the_loop_around_all_others_comes_first() {
    let square = |low: f64, high: f64| vec![[low, low], [high, low], [high, high], [low, high]];
    let loops: Vec<_> = (0..3)
        .map(|loop_index| {
            crate::test_support::closed_loop(
                std::num::NonZeroU32::new(5),
                (0..4)
                    .map(|index| crate::topology::HalfEdgeId {
                        curve_id: 10 * loop_index + index,
                        side: crate::topology::Side::Zero,
                    })
                    .collect(),
            )
        })
        .collect();
    let ordered = |polygons: &[Vec<[f64; 2]>]| {
        super::ordered_parameter_face_loops(loops.iter().collect(), polygons)
            .map(|ordered| ordered[0].half_edges()[0].curve_id)
    };

    let apart = [square(1.0, 2.0), square(0.0, 9.0), square(3.0, 4.0)];
    assert_eq!(ordered(&apart), Some(10));
    let island = [square(1.0, 6.0), square(0.0, 9.0), square(3.0, 4.0)];
    assert_eq!(ordered(&island), None);
    let none = [square(1.0, 2.0), square(5.0, 9.0), square(3.0, 4.0)];
    assert_eq!(ordered(&none), None);
}

#[test]
fn a_face_with_a_self_crossing_loop_is_not_ordered() {
    let loops: Vec<_> = (0..2)
        .map(|loop_index| {
            crate::test_support::closed_loop(
                std::num::NonZeroU32::new(5),
                (0..4)
                    .map(|index| crate::topology::HalfEdgeId {
                        curve_id: 10 * loop_index + index,
                        side: crate::topology::Side::Zero,
                    })
                    .collect(),
            )
        })
        .collect();
    let ordered = |polygons: &[Vec<[f64; 2]>]| {
        super::ordered_parameter_face_loops(loops.iter().collect(), polygons).is_some()
    };
    let bow = vec![[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 8.0]];
    let square = vec![[7.0, 4.0], [9.0, 4.0], [9.0, 6.0], [7.0, 6.0]];
    assert!(!ordered(&[bow, square.clone()]));
    let outer = vec![[0.0, 0.0], [12.0, 0.0], [12.0, 12.0], [0.0, 12.0]];
    let crossed_hole = vec![[2.0, 2.0], [6.0, 6.0], [6.0, 2.0], [2.0, 5.0]];
    assert!(!ordered(&[outer, crossed_hole]));
}

#[test]
fn topology_bound_cylinder_winding_marks_a_positive_loop_reversed() {
    let face = 7u32;
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let vertices = [
        (1, [1.0, 0.0, 0.0]),
        (2, [0.0, 1.0, 0.0]),
        (3, [0.0, 1.0, 2.0]),
        (4, [1.0, 0.0, 2.0]),
    ]
    .into_iter()
    .collect::<BTreeMap<_, _>>();
    let half_edges = (1..=4)
        .map(|curve_id| crate::topology::HalfEdgeId {
            curve_id,
            side: crate::topology::Side::Zero,
        })
        .collect::<Vec<_>>();
    let lp = crate::test_support::closed_loop(
        Some(std::num::NonZeroU32::new(face).expect("one-based face")),
        half_edges.clone(),
    );
    let incidence = half_edges
        .iter()
        .copied()
        .zip(1..=4)
        .map(|(half_edge, start)| {
            let binding = crate::topology::HalfEdgeVertexIncidence {
                half_edge,
                start_vertex_id: std::num::NonZeroU32::new(start).expect("one-based vertex"),
                end_vertex_id: Some(
                    std::num::NonZeroU32::new(if start == 4 { 1 } else { start + 1 })
                        .expect("one-based vertex"),
                ),
            };
            (half_edge, binding)
        })
        .collect::<BTreeMap<_, _>>();
    let incidence_refs = incidence
        .iter()
        .map(|(id, binding)| (*id, binding))
        .collect();
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 1,
            faces: [face, 8],
            samples: vec![
                [[0.0, 0.0], [0.0, 0.0]],
                [[std::f64::consts::FRAC_PI_4, 0.0], [0.0, 0.0]],
                [[std::f64::consts::FRAC_PI_2, 0.0], [0.0, 0.0]],
            ],
            offset: 0,
        });
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 3,
            faces: [face, 8],
            samples: vec![
                [[std::f64::consts::FRAC_PI_2, 2.0], [0.0, 0.0]],
                [[std::f64::consts::FRAC_PI_4, 2.0], [0.0, 0.0]],
                [[0.0, 2.0], [0.0, 0.0]],
            ],
            offset: 0,
        });
    let line = |origin: [f64; 3]| {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::from(origin),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("valid LineCurve fixture"),
        ))
    };
    let lines = [line([0.0, 1.0, 0.0]), line([1.0, 0.0, 2.0])];
    let boundary = BTreeMap::from([(2, &lines[0]), (4, &lines[1])]);
    assert_eq!(
        topology_bound_cylinder_reversed(
            face,
            &[&lp],
            &cylinder,
            &crate::curve::ChartPaths::new(&scan.curves.two_chart_pcurves),
            &boundary,
            &vertices,
            &incidence_refs,
        ),
        Some(true)
    );
}

fn topology_bound_cylinder_transfer_fixture(
    directions: [u8; 2],
    line_vertices: [u32; 2],
) -> (crate::container::ContainerScan<'static>, CadIr) {
    let face = std::num::NonZeroU32::new(9).expect("one-based face");
    let other = std::num::NonZeroU32::new(10).expect("one-based face");
    let vertex = |id: u32| std::num::NonZeroU32::new(id).expect("one-based vertex");
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 9,
        kind: crate::surface::SurfaceKind::Cylinder,
        feature_id: 1,
        reversed: true,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 3,
        faces: [Some(face), Some(other)],
        face_0_endpoints: [[0.0, 0.0], [0.0, 3.0]],
        face_1_endpoints: [[0.0, 0.0], [0.0, 3.0]],
        offset: 0,
    });
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 3,
            type_byte: 0,
            feature_id: 1,
            directions,
            faces: [Some(face), Some(other)],
            next_edges: [3, 0],
            offset: 0,
        });
    scan.topology.half_edge_vertex_incidence.extend([
        crate::topology::HalfEdgeVertexIncidence {
            half_edge: crate::topology::HalfEdgeId {
                curve_id: 3,
                side: crate::topology::Side::Zero,
            },
            start_vertex_id: vertex(line_vertices[0]),
            end_vertex_id: Some(vertex(line_vertices[1])),
        },
        crate::topology::HalfEdgeVertexIncidence {
            half_edge: crate::topology::HalfEdgeId {
                curve_id: 3,
                side: crate::topology::Side::One,
            },
            start_vertex_id: vertex(line_vertices[1]),
            end_vertex_id: Some(vertex(line_vertices[0])),
        },
    ]);
    scan.topology.loops.push(crate::test_support::closed_loop(
        Some(face),
        [1u32, 2, 3]
            .into_iter()
            .map(|curve_id| crate::topology::HalfEdgeId {
                curve_id,
                side: crate::topology::Side::Zero,
            })
            .collect(),
    ));
    let mut ir = CadIr::empty();
    let circle = |id: u32, z: f64| {
        Curve::new(
            CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                )
                .expect("valid CircleCurve fixture"),
            )),
        )
    };
    let line = Curve::new(
        CurveId::mint("creo:visibgeom:curve#3".to_string()).expect("identity grammar"),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("valid LineCurve fixture"),
        )),
    );
    ir.geometry
        .curves
        .extend([circle(1, 0.0), circle(2, 3.0), line]);
    ir.geometry.surfaces.push(carrier_surface(
        10,
        SurfaceGeometry::Solved(crate::test_support::plane_geometry(
            [2.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        )),
    ));
    ir.geometry.surfaces.push(carrier_surface(
        9,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
    ));
    (scan, ir)
}

#[test]
fn topology_bound_cylinder_replaces_an_unknown_visible_carrier() {
    let (scan, mut ir) = topology_bound_cylinder_transfer_fixture([0x01, 0xf6], [10, 11]);
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let carrier_state = super::PlacedCarrierState::new(&scan).expect("carrier state");
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_topology_bound_cylinders(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::annotations::AnnotationBuilder::new(),
            super::TopologicalVertexSource::Solve {
                carrier_state: &carrier_state,
                nurbs_endpoint_witnesses: &BTreeSet::new(),
            },
            &mut carriers,
        )
    })
    .expect("valid source object identity");
    assert_eq!(transferred, 1);
    let surface = visible_surface(&ir.geometry.surfaces, 9);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = &surface.geometry
    else {
        panic!("{:?}", surface.geometry);
    };
    assert_eq!(cylinder.origin().get(), Point3::new(0.0, 0.0, 0.0));
    assert_eq!(
        *cylinder.frame().axis().as_raw(),
        Vector3::new(0.0, 0.0, 1.0)
    );
    assert_eq!(
        *cylinder.frame().reference().as_raw(),
        Vector3::new(1.0, 0.0, 0.0)
    );
    assert_eq!(cylinder.radius().get(), 2.0);
    assert_eq!(
        carriers.topology_bound_cylinder_sense(&surface.id),
        Some(true)
    );
}

#[test]
fn topology_bound_cylinder_orders_reversed_line_vertices() {
    let (scan, ir) = topology_bound_cylinder_transfer_fixture([0xf6, 0x01], [11, 10]);
    let face = 9u32;
    let boundary = BTreeMap::from([
        (1, &ir.geometry.curves[0].geometry),
        (2, &ir.geometry.curves[1].geometry),
        (3, &ir.geometry.curves[2].geometry),
    ]);
    let solved_vertices = BTreeMap::from([(10, [2.0, 0.0, 0.0]), (11, [2.0, 0.0, 3.0])]);
    let vertex = |id: u32| std::num::NonZeroU32::new(id).expect("one-based vertex");
    let edge_vertices = BTreeMap::from([(3, [vertex(11), vertex(10)])]);
    let frame =
        topology_bound_cylinder_frame(&scan, face, &boundary, &solved_vertices, &edge_vertices)
            .expect("topology-bound cylinder frame");
    assert_eq!(frame.origin, [0.0, 0.0, 0.0]);
    assert_eq!(frame.axis, [0.0, 0.0, 1.0]);
    assert_eq!(frame.reference, [1.0, 0.0, 0.0]);
    assert_eq!(frame.radius, 2.0);
}

mod predicates;

#[test]
fn a_non_visible_namespace_carrier_charges_its_visibility() {
    let mut ir = CadIr::empty();
    for (id, object) in [(1, "NovisGeom:7"), (2, "VisibGeom:8")] {
        let mut surface = cylinder_surface(id, 1.0);
        surface.source_object = Some(cadmpeg_ir::SourceObjectAssociation::new(
            cadmpeg_ir::codec_id!("creo"),
            cadmpeg_core::text::NonBlankString::new(object).expect("object id"),
        ));
        ir.geometry.surfaces.push(surface);
    }
    let mut losses = Vec::new();
    report_non_visible_carriers(&ir, &mut losses);
    let [loss] = losses.as_slice() else {
        panic!("{losses:#?}");
    };
    assert_eq!(
        loss.code,
        crate::loss::CreoLossCode::NonVisibleCarrierVisibilityNotStated.kind()
    );
    assert!(
        loss.message.starts_with("1 surface carrier(s)"),
        "{}",
        loss.message
    );
}

#[test]
fn topology_bound_cylinder_winding_sums_each_loop_with_its_holes() {
    let face = 7u32;
    let plane = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        [1.0, 0.0, 0.0],
    ));
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid LineCurve fixture"),
    ));
    let boundary = (1..=16).map(|id| (id, &line)).collect::<BTreeMap<_, _>>();
    let outer = [[0.0, 0.0], [0.0, 2.0], [2.5, 2.0], [2.5, 0.0]];
    let holes = [
        [[0.86, 0.02], [1.64, 0.02], [1.64, 1.98], [0.86, 1.98]],
        [[1.68, 0.02], [2.48, 0.02], [2.48, 1.98], [1.68, 1.98]],
        [[0.82, 1.98], [0.02, 1.98], [0.02, 0.02], [0.82, 0.02]],
    ];
    let build = |outer: [[f64; 2]; 4], holes: &[[[f64; 2]; 4]; 3]| {
        let mut vertices = BTreeMap::new();
        let mut incidence = BTreeMap::new();
        let mut loops = Vec::new();
        let mut add_loop = |first_vertex: u32, first_curve: u32, points: [[f64; 2]; 4]| {
            let half_edges = (0..4)
                .map(|offset| crate::topology::HalfEdgeId {
                    curve_id: first_curve + u32::try_from(offset).expect("four loop offsets"),
                    side: crate::topology::Side::Zero,
                })
                .collect::<Vec<_>>();
            for (offset, point) in points.into_iter().enumerate() {
                let vertex_offset = u32::try_from(offset).expect("four loop offsets");
                let vertex = first_vertex + vertex_offset;
                vertices.insert(vertex, [point[0], point[1], 0.0]);
                let next = first_vertex + ((vertex_offset + 1) % 4);
                let half_edge = half_edges[offset];
                incidence.insert(
                    half_edge,
                    crate::topology::HalfEdgeVertexIncidence {
                        half_edge,
                        start_vertex_id: std::num::NonZeroU32::new(vertex)
                            .expect("one-based vertex"),
                        end_vertex_id: Some(
                            std::num::NonZeroU32::new(next).expect("one-based vertex"),
                        ),
                    },
                );
            }
            crate::test_support::closed_loop(
                Some(std::num::NonZeroU32::new(face).expect("one-based face")),
                half_edges,
            )
        };
        loops.push(add_loop(1, 1, outer));
        for (index, hole) in holes.iter().enumerate() {
            let base = u32::try_from(index).expect("three holes");
            loops.push(add_loop(5 + base * 4, 5 + base * 4, *hole));
        }
        (loops, vertices, incidence)
    };
    let (loops, vertices, incidence) = build(outer, &holes);
    let loop_refs = loops.iter().collect::<Vec<_>>();
    let incidence_refs = incidence
        .iter()
        .map(|(id, binding)| (*id, binding))
        .collect::<BTreeMap<_, _>>();
    let scan = crate::test_support::empty_container_scan();
    assert_eq!(
        topology_bound_cylinder_reversed(
            face,
            &loop_refs,
            &plane,
            &crate::curve::ChartPaths::new(&scan.curves.two_chart_pcurves),
            &boundary,
            &vertices,
            &incidence_refs,
        ),
        Some(true)
    );
    let reversed_outer = [[0.0, 0.0], [2.5, 0.0], [2.5, 2.0], [0.0, 2.0]];
    let (loops, vertices, incidence) = build(reversed_outer, &holes);
    let loop_refs = loops.iter().collect::<Vec<_>>();
    let incidence_refs = incidence
        .iter()
        .map(|(id, binding)| (*id, binding))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        topology_bound_cylinder_reversed(
            face,
            &loop_refs,
            &plane,
            &crate::curve::ChartPaths::new(&scan.curves.two_chart_pcurves),
            &boundary,
            &vertices,
            &incidence_refs,
        ),
        Some(false)
    );
}

#[test]
fn uv_agrees_does_not_scale_angle_tolerance_by_axial_height() {
    assert!(!super::uv_agrees([0.0, 10_000.0], [0.05, 10_000.0]));
    assert!(super::uv_agrees([0.0, 10_000.0], [0.0, 10_000.05]));
    assert!(super::uv_agrees(
        [0.0, 10_000.0],
        [std::f64::consts::TAU, 10_000.0]
    ));
    assert!(!super::uv_agrees([0.0, 10_000.0], [0.0, 10_001.0]));
}

#[test]
fn a_polygon_inside_another_one_is_found_from_the_near_edges() {
    // The answer with every pair of edges.
    let from_all_edges = |outer: &[[f64; 2]], inner: &[[f64; 2]]| {
        let edge =
            |points: &[[f64; 2]], index: usize| [points[index], points[(index + 1) % points.len()]];
        inner
            .first()
            .is_none_or(|corner| super::encloses(outer.iter().copied(), *corner))
            && inner
                .iter()
                .all(|point| super::polygon_strictly_contains(outer, *point))
            && (0..inner.len()).all(|index| {
                (0..outer.len())
                    .all(|other| !super::segments_intersect(edge(inner, index), edge(outer, other)))
            })
    };
    let square =
        |left: f64, right: f64| vec![[left, left], [right, left], [right, right], [left, right]];
    let outer = square(0.0, 10.0);
    // The boxes are 10 and 3 long on both axes.
    let margin = 2.0 * super::EPS_AGREE * (10.0 + 3.0 + 10.0 + 3.0);
    for (left, near, inside) in [
        (3.0, 0, true),
        (1.01 * margin, 0, true),
        (0.99 * margin, 2, true),
        (0.0, 2, false),
        (-0.99 * margin, 2, false),
        (-1.0, 2, false),
        (-3.0 - 0.99 * margin, 2, false),
        (-3.0 - 1.01 * margin, 0, false),
    ] {
        let inner: Vec<_> = square(0.0, 3.0)
            .iter()
            .map(|point| point.map(|value| value + left))
            .collect();
        assert_eq!(
            super::outer_edges_near(&outer, &inner).len(),
            near,
            "{left}"
        );
        assert_eq!(
            super::polygon_strictly_contains_polygon(&outer, &inner),
            inside,
            "{left}"
        );
        assert_eq!(from_all_edges(&outer, &inner), inside, "{left}");
    }

    // Every edge is near when a coordinate is not finite.
    let with = |mut points: Vec<[f64; 2]>, value: f64| {
        points[2][0] = value;
        points
    };
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for (outer, inner) in [
            (outer.clone(), with(square(2.0, 3.0), value)),
            (with(outer.clone(), value), square(2.0, 3.0)),
        ] {
            assert_eq!(super::outer_edges_near(&outer, &inner).len(), outer.len());
            assert_eq!(
                super::polygon_strictly_contains_polygon(&outer, &inner),
                from_all_edges(&outer, &inner),
                "{value}"
            );
        }
    }
    for (outer, inner) in [
        (outer.clone(), Vec::new()),
        (Vec::new(), square(2.0, 3.0)),
        (Vec::new(), Vec::new()),
    ] {
        assert_eq!(
            super::polygon_strictly_contains_polygon(&outer, &inner),
            from_all_edges(&outer, &inner)
        );
    }
}
