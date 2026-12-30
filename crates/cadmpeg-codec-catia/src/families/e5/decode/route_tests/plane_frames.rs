// SPDX-License-Identifier: Apache-2.0

use crate::families::e5::graph::E5BoundEntry;
use crate::families::e5::graph::E5Bounds;
use crate::families::e5::graph::{E5Edge, E5Face, E5Loop, E5Pcurve, E5PcurveKind, E5Topology};
use crate::families::e5::records::E5Surface;
use crate::families::e5::support::E5EdgeSupport;
use crate::families::e5::tests::e5_loop_members;
use crate::test_support::test_b5::finite;
use crate::test_support::test_b5::finite_pair;
use crate::test_support::test_e5::affine_support;
use crate::test_support::test_geometry::{self};
use cadmpeg_ir::math::Vector3;
use std::collections::BTreeMap;

#[test]
fn e5_vertices_derive_from_bound_parameters_outside_the_native_range() {
    use cadmpeg_ir::math::Point3;
    let mut topology = plane_line_topology();
    topology.pcurves.insert(
        20,
        E5Pcurve {
            surface: 100,
            range: finite_pair([0.0, 1.0]),
            kind: E5PcurveKind::Line {
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
            },
        },
    );
    topology.bounds.insert(
        30,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 20,
                parameter: finite(-1.0),
                code: 1,
            }],
        },
    );
    topology.bounds.insert(
        31,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 20,
                parameter: finite(3.0),
                code: 1,
            }],
        },
    );
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            &super::super::E5Carriers::new(&[], vec![surface.clone()]),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Ok(vec![
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(3.0, 0.0, 0.0)
        ])
    );
}

#[test]
fn e5_vertices_derive_from_the_image_of_a_bound_on_the_other_facet() {
    use cadmpeg_ir::math::Point3;
    let mut topology = plane_line_topology();
    let line = topology.pcurves[&20].clone();
    topology.pcurves.insert(21, line);
    topology.curve_supports.insert(
        40,
        E5EdgeSupport::Read(affine_support([21, 20], finite_pair([-1.0, 3.0]))),
    );
    topology.edges.get_mut(&10).expect("fixture edge").support = 40;
    for start in [20, 21] {
        for (bound, representation, parameter) in [(30, start, -1.0), (31, 21, 3.0)] {
            topology.bounds.insert(
                bound,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation,
                        parameter: finite(parameter),
                        code: 1,
                    }],
                },
            );
        }
        let carriers = super::super::E5Carriers::new(&[], vec![xy_plane()]);
        assert_eq!(
            crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
                ctx,
                &topology,
                &carriers,
                &mut crate::nurbs::LaneRefusals::new(),
            ))
            .expect("derive E5 vertices"),
            Ok(vec![
                Point3::new(-1.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 0.0)
            ])
        );
    }
}

#[test]
fn e5_one_sided_bounds_on_sibling_occurrences_fix_both_vertices() {
    use cadmpeg_ir::math::Point3;
    let mut topology = plane_line_topology();
    topology.faces.push(E5Face {
        record_id: 3,
        surface: 100,
        trailer_sign: crate::families::e5::graph::Sign::Positive,
        loops: vec![E5Loop {
            record_id: 4,
            surface: 100,
            members: e5_loop_members(&[21], &[10], &[true]),
            oriented_members: None,
            outer: true,
            absolute_orientation: crate::families::e5::graph::Sign::Positive,
        }],
    });
    topology.pcurves.insert(
        21,
        E5Pcurve {
            surface: 100,
            range: finite_pair([0.0, 4.0]),
            kind: E5PcurveKind::Line {
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
            },
        },
    );
    topology.bounds.insert(
        30,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 20,
                parameter: finite(0.0),
                code: 1,
            }],
        },
    );
    topology.bounds.insert(
        31,
        E5Bounds {
            entries: vec![E5BoundEntry {
                representation: 21,
                parameter: finite(1.0),
                code: 1,
            }],
        },
    );
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            &super::super::E5Carriers::new(&[], vec![surface.clone()]),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Ok(vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)])
    );
}

#[test]
fn one_pass_refuses_every_face_whose_pcurve_has_no_position() {
    let mut topology = plane_line_topology();
    for record_id in [3, 5] {
        let mut face = topology.faces[0].clone();
        face.record_id = record_id;
        face.loops[0].members = e5_loop_members(&[90 + record_id], &[10], &[false]);
        topology.faces.push(face);
    }
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            &super::super::E5Carriers::new(&[], vec![xy_plane()]),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Err(super::super::E5Unplaced::Faces(
            std::collections::HashSet::from([3, 5])
        ))
    );
}

#[test]
fn e5_vertices_without_a_named_bound_stay_unresolved() {
    let mut topology = plane_line_topology();
    topology.bounds.clear();
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            &super::super::E5Carriers::new(&[], vec![surface.clone()]),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Err(super::super::E5Unplaced::Vertices(
            std::collections::HashSet::from([1, 2])
        ))
    );
}

#[test]
fn e5_unbound_edge_follows_a_vertex_fixed_by_a_named_bound() {
    use cadmpeg_ir::math::Point3;
    let mut topology = plane_line_topology();
    topology.faces[0].loops[0].members = e5_loop_members(&[20, 21], &[10, 11], &[false, false]);
    topology.edges.insert(
        11,
        E5Edge {
            support: 0,
            start_vertex: 2,
            end_vertex: 3,
            parameter_start: 40,
            parameter_end: 41,
        },
    );
    topology.pcurves.insert(
        21,
        E5Pcurve {
            surface: 100,
            range: finite_pair([0.0, 1.0]),
            kind: E5PcurveKind::Line {
                origin: finite_pair([2.0, 0.0]),
                direction: finite_pair([-1.0, 0.0]),
            },
        },
    );
    topology.vertex_refs = vec![1, 2, 3];
    let surface = xy_plane();
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            &super::super::E5Carriers::new(&[], vec![surface.clone()]),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Ok(vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
        ])
    );
}

#[test]
fn e5_image_of_a_named_bound_places_a_vertex_before_a_native_end() {
    use cadmpeg_ir::math::Point3;

    let mut topology = plane_line_topology();
    for (face, edge, pcurve, support, bounds) in
        [(3, 11, 21, 0, [40, 41]), (5, 12, 22, 300, [42, 43])]
    {
        let mut added = topology.faces[0].clone();
        added.record_id = face;
        added.loops[0].record_id = face + 1;
        added.loops[0].members = e5_loop_members(&[pcurve], &[edge], &[false]);
        topology.faces.push(added);
        topology.edges.insert(
            edge,
            E5Edge {
                support,
                start_vertex: 2,
                end_vertex: 3,
                parameter_start: bounds[0],
                parameter_end: bounds[1],
            },
        );
    }
    for pcurve in [21, 22, 23] {
        topology.pcurves.insert(
            pcurve,
            E5Pcurve {
                surface: 100,
                range: finite_pair([0.0, 3.0]),
                kind: E5PcurveKind::Line {
                    origin: finite_pair([1.0, 0.0]),
                    direction: finite_pair([1.0, 0.0]),
                },
            },
        );
    }
    let support = affine_support([22, 23], finite_pair([0.0, 3.0]));
    topology
        .curve_supports
        .insert(300, E5EdgeSupport::Read(support));
    for (bound, parameter) in [(42, 0.0), (43, 1.0)] {
        topology.bounds.insert(
            bound,
            E5Bounds {
                entries: vec![E5BoundEntry {
                    representation: 23,
                    parameter: finite(parameter),
                    code: 1,
                }],
            },
        );
    }
    topology.vertex_refs = vec![1, 2, 3];
    assert_eq!(
        crate::test_support::with_service_context(|ctx| super::super::derive_e5_vertices(
            ctx,
            &topology,
            &super::super::E5Carriers::new(&[], vec![xy_plane()]),
            &mut crate::nurbs::LaneRefusals::new(),
        ))
        .expect("derive E5 vertices"),
        Ok(vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
        ])
    );
}

#[test]
fn e5_conflicting_vertex_candidates_keep_one_point_and_refuse_the_faces_that_miss_it() {
    let mut topology = plane_line_topology();
    let add_face = |topology: &mut E5Topology,
                    face_id: u32,
                    edge_id: u32,
                    pcurve_id: u32,
                    bounds: [u32; 2],
                    y: f64| {
        topology.pcurves.insert(
            pcurve_id,
            E5Pcurve {
                surface: 100,
                range: finite_pair([0.0, 1.0]),
                kind: E5PcurveKind::Line {
                    origin: finite_pair([0.0, y]),
                    direction: finite_pair([1.0, 0.0]),
                },
            },
        );
        topology.bounds.insert(
            bounds[0],
            E5Bounds {
                entries: vec![E5BoundEntry {
                    representation: pcurve_id,
                    parameter: finite(0.0),
                    code: 1,
                }],
            },
        );
        topology.bounds.insert(
            bounds[1],
            E5Bounds {
                entries: vec![E5BoundEntry {
                    representation: pcurve_id,
                    parameter: finite(1.0),
                    code: 1,
                }],
            },
        );
        topology.edges.insert(
            edge_id,
            E5Edge {
                support: 0,
                start_vertex: 1,
                end_vertex: 2,
                parameter_start: bounds[0],
                parameter_end: bounds[1],
            },
        );
        topology.faces.push(E5Face {
            record_id: face_id,
            surface: 100,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![E5Loop {
                record_id: face_id + 100,
                surface: 100,
                outer: true,
                absolute_orientation: crate::families::e5::graph::Sign::Positive,
                members: e5_loop_members(&[pcurve_id], &[edge_id], &[false]),
                oriented_members: None,
            }],
        });
    };
    add_face(&mut topology, 2, 11, 21, [32, 33], 5.0);
    let carriers = super::super::E5Carriers::new(&[], vec![xy_plane()]);
    let mut stated = crate::nurbs::LaneRefusals::new();
    let tie = crate::test_support::with_service_context(|ctx| {
        super::super::derive_e5_vertices(ctx, &topology, &carriers, &mut stated)
    })
    .expect("derive E5 vertices");
    // Both points have one face: the point of the lowest face record is taken.
    assert_eq!(
        tie,
        Err(super::super::E5Unplaced::Faces(
            std::collections::HashSet::from([2])
        ))
    );
    assert!(stated
        .take_notes()
        .iter()
        .any(|note| note.code == crate::loss::CatiaLossCode::TopologyE5VertexTie.kind()));

    add_face(&mut topology, 3, 12, 22, [34, 35], 5.0);
    let majority = crate::test_support::with_service_context(|ctx| {
        super::super::derive_e5_vertices(
            ctx,
            &topology,
            &carriers,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("derive E5 vertices");
    assert_eq!(
        majority,
        Err(super::super::E5Unplaced::Faces(
            std::collections::HashSet::from([1])
        ))
    );
}

fn xy_plane() -> E5Surface {
    use cadmpeg_ir::math::Point3;
    E5Surface {
        pos: 0,
        record_id: 100,
        geometry: test_geometry::xy_plane(Point3::new(0.0, 0.0, 0.0)),
        uv_scale: finite_pair([1.0, 1.0]),
        procedure: None,
        assumed_form: false,
    }
}

fn plane_line_topology() -> E5Topology {
    E5Topology {
        bodies: Vec::new(),
        faces: vec![E5Face {
            record_id: 1,
            surface: 100,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![E5Loop {
                record_id: 2,
                surface: 100,
                members: e5_loop_members(&[20], &[10], &[false]),
                oriented_members: None,
                outer: true,
                absolute_orientation: crate::families::e5::graph::Sign::Positive,
            }],
        }],
        edges: BTreeMap::from([(
            10,
            E5Edge {
                support: 0,
                start_vertex: 1,
                end_vertex: 2,
                parameter_start: 30,
                parameter_end: 31,
            },
        )]),
        pcurves: BTreeMap::from([(
            20,
            E5Pcurve {
                surface: 100,
                range: finite_pair([0.0, 1.0]),
                kind: E5PcurveKind::Line {
                    origin: finite_pair([0.0, 0.0]),
                    direction: finite_pair([1.0, 0.0]),
                },
            },
        )]),
        bounds: BTreeMap::from([
            (
                30,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 20,
                        parameter: finite(0.0),
                        code: 1,
                    }],
                },
            ),
            (
                31,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation: 20,
                        parameter: finite(1.0),
                        code: 1,
                    }],
                },
            ),
        ]),
        curve_supports: BTreeMap::new(),
        vertex_refs: vec![1, 2],
    }
}

#[test]
fn e5_plane_carrier_keeps_the_stored_frame() {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::scalar::UnitVector3;

    let axis = |row: [f64; 3]| UnitVector3::new(Vector3::from(row)).expect("unit axis");
    let mut plane =
        crate::families::e5::records::e5_planes(&crate::test_support::test_e5::e5_plane_stream())
            .remove(0);
    plane.axes = (axis([-1.0, 0.0, 0.0]), axis([0.0, 1.0, 0.0]));
    let surface = plane.surface().expect("stored frame");
    let Some(SolvedSurfaceGeometry::Plane(carrier)) = surface.geometry.solved() else {
        panic!("plane carrier");
    };
    assert_eq!(
        *carrier.frame().axis().as_raw(),
        Vector3::new(0.0, 0.0, -1.0)
    );
    assert_eq!(
        *carrier.frame().reference().as_raw(),
        Vector3::new(-1.0, 0.0, 0.0)
    );
    let uv = surface.neutral_uv([2.0, 3.0]);
    assert_eq!([uv.u, uv.v], [2.0, 3.0]);
}

#[test]
fn a_refused_face_charges_one_more_reading_of_the_loops() {
    use super::super::{place_e5_vertices, E5Carriers, MEMBER_REREADS_FLOOR};
    let place = |topology: &mut E5Topology, carriers: &E5Carriers| {
        crate::test_support::with_service_context(|ctx| {
            place_e5_vertices(
                ctx,
                topology,
                carriers,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("place the vertices")
        .0
    };
    let mut open = plane_line_topology();
    open.edges.clear();
    let carriers = E5Carriers::new(&[], vec![xy_plane()]);
    assert!(place(&mut open, &carriers).is_empty());
    assert_eq!(carriers.rereads.remaining(), MEMBER_REREADS_FLOOR - 2);

    let mut closed = plane_line_topology();
    assert_eq!(place(&mut closed, &carriers).len(), 2);
    assert_eq!(carriers.rereads.remaining(), MEMBER_REREADS_FLOOR - 2);
    carriers.rereads.exhaust();
    assert!(place(&mut closed, &carriers).is_empty());
}
