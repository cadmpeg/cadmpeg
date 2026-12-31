// SPDX-License-Identifier: Apache-2.0
//! Unit tests for shared exact-body lowering and plain B-rep conversion.

#![allow(
    clippy::default_trait_access,
    clippy::field_reassign_with_default,
    reason = "Fixtures state one field at a time."
)]

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::blends::BlendRadiusLaw;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{BodyKind, Coedge, Edge, LoopBoundary, Sense};
use cadmpeg_ir::CadIr;

use crate::loss::PrcLossCode;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use crate::model::common::{
    Domain, Interval, Parameterization, SurfacePlane, Transform3d, UvParameterization,
};
use crate::model::geom::MathFn3d;
use crate::model::geom::{
    BaseTopology, Blend03Station, Curve, IntersectionCrossing, PlainGeomTables, Surface, TopoBody,
    TopoContext, TopoItem,
};

use super::input::{
    BallRadius, Blend03StationInput, BodyBuildContext, BodyInput, CoedgeInput, CurveInput,
    CurveInputKind, CurveParam, EdgeInput, FaceInput, LoopInput, PcurveInput, PcurveInputKind,
    PcurveUseInput, SurfaceInput, SurfaceInputKind, VertexInput, WireEdgeInput,
};
use super::topology::assemble_body;
use super::{loss_to_note, lower_context_body, BodySlot};

/// The findings on the geometry of `topology` alone: these arenas carry no
/// product tree.
fn geometry_findings(topology: Topology) -> Vec<String> {
    let mut ir = CadIr::empty();
    ir.geometry = topology;
    ir.finalize();
    validate_neutral(&ir)
        .expect("validate_neutral ok")
        .findings
        .iter()
        .filter(|finding| !finding.rule.as_str().starts_with("products."))
        .map(|finding| format!("{finding:?}"))
        .collect()
}

fn box_body(scale_in: f64) -> BodyInput {
    let s = scale_in;
    let pts = [
        [0.0, 0.0, 0.0],
        [s, 0.0, 0.0],
        [s, s, 0.0],
        [0.0, s, 0.0],
        [0.0, 0.0, s],
        [s, 0.0, s],
        [s, s, s],
        [0.0, s, s],
    ];
    let vertices: Vec<_> = pts
        .iter()
        .map(|&position| VertexInput {
            position,
            tolerance: Some(1.0e-6),
            spread_tolerance: None,
        })
        .collect();
    let edge_pairs = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let mut curves = Vec::new();
    let mut edges = Vec::new();
    for (a, b) in edge_pairs {
        let pa = pts[a];
        let pb = pts[b];
        let dx = pb[0] - pa[0];
        let dy = pb[1] - pa[1];
        let dz = pb[2] - pa[2];
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        let u = [dx / len, dy / len, dz / len];
        let v = if u[0].abs() < 0.9 {
            let c = [0.0, -u[2], u[1]];
            let cl = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            [c[0] / cl, c[1] / cl, c[2] / cl]
        } else {
            let c = [u[2], 0.0, -u[0]];
            let cl = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            [c[0] / cl, c[1] / cl, c[2] / cl]
        };
        let w = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        curves.push(CurveInput {
            transform: Some([
                [u[0], v[0], w[0], pa[0]],
                [u[1], v[1], w[1], pa[1]],
                [u[2], v[2], w[2], pa[2]],
            ]),
            param: Some(CurveParam {
                interval: [0.0, len],
                coeff_a: 1.0,
                coeff_b: 0.0,
            }),
            kind: CurveInputKind::Line,
        });
        edges.push(EdgeInput {
            curve: Some(curves.len() - 1),
            trim: Some([0.0, len]),
            start_vertex: Some(a),
            end_vertex: Some(b),
            tolerance: Some(1.0e-6),
            degenerate: false,
        });
    }
    let plane_tx = |o: [f64; 3], x: [f64; 3], y: [f64; 3], z: [f64; 3]| {
        [
            [x[0], y[0], z[0], o[0]],
            [x[1], y[1], z[1], o[1]],
            [x[2], y[2], z[2], o[2]],
        ]
    };
    let surfaces = vec![
        SurfaceInput {
            transform: Some(plane_tx(
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, -1.0],
            )),
            uv_param: None,
            kind: SurfaceInputKind::Plane,
        },
        SurfaceInput {
            transform: Some(plane_tx(
                [0.0, 0.0, s],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            )),
            uv_param: None,
            kind: SurfaceInputKind::Plane,
        },
        SurfaceInput {
            transform: Some(plane_tx(
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, -1.0, 0.0],
            )),
            uv_param: None,
            kind: SurfaceInputKind::Plane,
        },
        SurfaceInput {
            transform: Some(plane_tx(
                [0.0, s, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0],
            )),
            uv_param: None,
            kind: SurfaceInputKind::Plane,
        },
        SurfaceInput {
            transform: Some(plane_tx(
                [0.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0],
                [-1.0, 0.0, 0.0],
            )),
            uv_param: None,
            kind: SurfaceInputKind::Plane,
        },
        SurfaceInput {
            transform: Some(plane_tx(
                [s, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            )),
            uv_param: None,
            kind: SurfaceInputKind::Plane,
        },
    ];
    let face_loops: [Vec<(usize, bool)>; 6] = [
        vec![(3, false), (2, false), (1, false), (0, false)],
        vec![(4, true), (5, true), (6, true), (7, true)],
        vec![(0, true), (9, true), (4, false), (8, false)],
        vec![(2, true), (11, true), (6, false), (10, false)],
        vec![(3, true), (8, true), (7, false), (11, false)],
        vec![(1, true), (10, true), (5, false), (9, false)],
    ];
    let faces = face_loops
        .into_iter()
        .enumerate()
        .map(|(si, seq)| FaceInput {
            shell_index: 0,
            surface: Some(si),
            same_sense: true,
            tolerance: Some(1.0e-6),
            name: Some(format!("f{si}")),
            trim: None,
            outer_loop: Some(0),
            lists_loops: true,
            loops: vec![LoopInput {
                vertex_only: None,
                coedges: seq
                    .into_iter()
                    .map(|(edge_index, same_sense)| CoedgeInput {
                        edge_index,
                        same_sense,
                        pcurve: None,
                    })
                    .collect(),
            }],
        })
        .collect();
    BodyInput {
        kind_hint: None,
        name: Some("box".to_owned()),
        vertices,
        curves,
        pcurves: Vec::new(),
        surfaces,
        shell_closed: vec![Some(true)],
        shell_connex: vec![0],
        faces,
        edges,
        wire_edges: Vec::new(),
        free_vertices: Vec::new(),
    }
}

#[test]
fn lowers_a_scaled_box_to_a_valid_solid() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    let build = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 0,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: 1000.0,
        context_tolerance: Some(1.0e-6),
    };
    let bid = assemble(&decode, &build, box_body(0.01), &mut topo, &mut losses)
        .expect("lower ok")
        .expect("body minted");
    assert_eq!(topo.bodies.len(), 1);
    assert_eq!(topo.bodies[0].id, bid);
    assert_eq!(topo.bodies[0].kind, BodyKind::Solid);
    assert_eq!(topo.faces.len(), 6);
    assert_eq!(topo.edges.len(), 12);
    assert_eq!(topo.coedges.len(), 24);
    assert_eq!(topo.vertices.len(), 8);
    // All vertices scaled from 0.01 m to 10.0 mm.
    let max_coord = topo
        .points
        .iter()
        .flat_map(|p| {
            [
                p.position().x.abs(),
                p.position().y.abs(),
                p.position().z.abs(),
            ]
        })
        .fold(0.0_f64, f64::max);
    assert!((max_coord - 10.0).abs() < 1.0e-9);
    assert!(topo.faces.iter().all(|f| f.sense == Sense::Forward));
    assert_eq!(geometry_findings(topo), Vec::<String>::new());
}

/// Assembles one body and states its losses as the report does.
fn assemble(
    ctx: &DecodeContext<'_>,
    build: &BodyBuildContext,
    input: BodyInput,
    topology: &mut Topology,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BodyId>, CodecError> {
    let mut body_losses = Vec::new();
    let body = assemble_body(ctx, build, input, topology, &mut body_losses);
    losses.extend(body_losses.into_iter().map(loss_to_note));
    body
}

/// Lowers `input` in metres and returns the arenas and the losses, after
/// requiring a model that passes validation.
fn lower_valid(input: BodyInput) -> Topology {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    let build = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 0,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: 1000.0,
        context_tolerance: Some(1.0e-9),
    };
    assemble(&decode, &build, input, &mut topo, &mut losses)
        .expect("lower ok")
        .expect("body minted");
    assert!(losses.is_empty(), "losses: {losses:?}");
    assert_eq!(geometry_findings(topo.clone()), Vec::<String>::new());
    topo
}

#[test]
fn an_edge_on_a_descending_curve_starts_where_its_curve_starts() {
    let mut input = box_body(0.01);
    // Edge 0 runs from the origin along x, on a line whose implicit parameter
    // falls as the edge parameter rises.
    let line = &mut input.curves[0];
    line.param = Some(CurveParam {
        interval: [0.0, 0.01],
        coeff_a: -1.0,
        coeff_b: 0.01,
    });
    let start = [0.01, 0.0, 0.0];
    let transform = line.transform.as_mut().expect("placed line");
    for (row, value) in transform.iter_mut().zip(start) {
        row[3] = value;
        row[0] = -row[0];
    }
    let topo = lower_valid(input);
    let range = topo.edges[0].carrier.param_range().expect("bounded edge");
    assert_eq!(range.get(), [0.0, 10.0]);
}

#[test]
fn a_polyline_stored_against_its_edge_swaps_the_edge_vertices() {
    let mut input = box_body(0.01);
    input.curves[0] = CurveInput {
        transform: None,
        param: Some(CurveParam {
            interval: [0.0, 0.01],
            coeff_a: 1.0,
            coeff_b: 0.0,
        }),
        kind: CurveInputKind::Sampled {
            points: vec![[0.01, 0.0, 0.0], [0.0, 0.0, 0.0]],
            tolerance: 0.0,
            source_kind: "polyline",
        },
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let build = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 0,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: 1000.0,
        context_tolerance: Some(1.0e-9),
    };
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    assemble(&decode, &build, input, &mut topo, &mut losses)
        .expect("lower ok")
        .expect("body minted");
    assert_eq!(geometry_findings(topo), Vec::<String>::new());
}

#[test]
fn an_edge_of_no_built_face_is_left_out() {
    let mut input = box_body(0.01);
    for face in input.faces.iter_mut().skip(1) {
        face.surface = None;
    }
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let build = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 0,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: 1000.0,
        context_tolerance: Some(1.0e-6),
    };
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    assemble(&decode, &build, input, &mut topo, &mut losses)
        .expect("lower ok")
        .expect("body minted");
    assert_eq!(topo.faces.len(), 1);
    assert_eq!(topo.edges.len(), 4);
    assert_eq!(topo.vertices.len(), 4);
    assert_eq!(topo.points.len(), 4);
    assert_eq!(geometry_findings(topo), Vec::<String>::new());
}

#[test]
fn an_edge_with_only_a_parameter_curve_takes_its_curve_from_the_face() {
    let mut input = box_body(0.01);
    input.edges[0].curve = None;
    input.edges[0].trim = None;
    input.pcurves.push(PcurveInput {
        transform2d: None,
        kind: PcurveInputKind::Nurbs {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            poles: vec![[0.0, 0.0], [0.01, 0.0]],
            weights: None,
            closed: false,
        },
    });
    let coedge = input.faces[0].loops[0]
        .coedges
        .iter_mut()
        .find(|c| c.edge_index == 0)
        .expect("edge 0 on face 0");
    // The parameter curve runs along the edge, so against this reversed use.
    coedge.pcurve = Some(PcurveUseInput {
        pcurve: 0,
        same_sense: false,
        isoparametric: None,
        interval: None,
    });
    let topo = lower_valid(input);
    assert!(topo.edges[0].carrier.curve().is_some());
    assert_eq!(topo.pcurves.len(), 1);
}

#[test]
fn an_open_wire_curve_gets_a_vertex_at_each_end() {
    let mut input = box_body(0.01);
    input.kind_hint = Some(BodyKind::Wire);
    input.faces.clear();
    input.edges.clear();
    input.vertices.clear();
    input.shell_closed.clear();
    input.shell_connex.clear();
    input.wire_edges.push(WireEdgeInput {
        curve: Some(0),
        trim: None,
        start_vertex: None,
        end_vertex: None,
        tolerance: None,
    });
    let topo = lower_valid(input);
    assert_eq!(topo.vertices.len(), 2);
    assert!(topo.edges[0].ends.is_some());
}

#[test]
fn an_untrimmed_or_closed_wire_curve_states_its_vertices() {
    let mut input = box_body(0.01);
    input.kind_hint = Some(BodyKind::Wire);
    input.faces.clear();
    input.edges.clear();
    input.vertices.clear();
    input.shell_closed.clear();
    input.shell_connex.clear();
    let polyline = |points: Vec<[f64; 3]>| CurveInput {
        transform: None,
        param: None,
        kind: CurveInputKind::Polyline {
            points,
            chord_error: None,
        },
    };
    input.curves = vec![
        polyline(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]),
        polyline(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]]),
    ];
    input.wire_edges = (0..2)
        .map(|curve| WireEdgeInput {
            curve: Some(curve),
            trim: None,
            start_vertex: None,
            end_vertex: None,
            tolerance: None,
        })
        .collect();
    let topo = lower_valid(input);
    let ends: Vec<_> = topo
        .edges
        .iter()
        .map(|edge| edge.ends.as_ref().expect("a wire edge with two vertices"))
        .collect();
    assert_eq!(ends.len(), 2);
    assert_ne!(ends[0].start, ends[0].end);
    assert_eq!(ends[1].start, ends[1].end);
    assert_eq!(topo.vertices.len(), 3);
}

#[test]
fn an_intersection_polyline_keeps_the_crossing_parameters() {
    let mut input = box_body(0.01);
    input.kind_hint = Some(BodyKind::Wire);
    input.faces.clear();
    input.edges.clear();
    input.vertices.clear();
    input.shell_closed.clear();
    input.shell_connex.clear();
    input.curves = vec![CurveInput {
        transform: None,
        param: Some(CurveParam {
            interval: [0.0, 0.5],
            coeff_a: 1.0,
            coeff_b: 0.0,
        }),
        kind: CurveInputKind::Intersection {
            surface_1: 0,
            surface_2: 0,
            crossings: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0]],
            crossing_params: vec![0.0, 0.25, 0.5],
            chord_error: None,
        },
    }];
    input.wire_edges = vec![WireEdgeInput {
        curve: Some(0),
        trim: None,
        start_vertex: None,
        end_vertex: None,
        tolerance: None,
    }];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let build = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 0,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: 1000.0,
        context_tolerance: Some(1.0e-9),
    };
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    assemble(&decode, &build, input, &mut topo, &mut losses)
        .expect("lower ok")
        .expect("body minted");
    let mut ends: Vec<[f64; 2]> = topo
        .points
        .iter()
        .map(|p| [p.position().get().x, p.position().get().y])
        .collect();
    ends.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    assert_eq!(ends, [[0.0, 0.0], [4000.0, 4000.0]]);
}

#[test]
fn a_loop_against_its_face_runs_backwards() {
    let coedge = |edge| TopoItem::CoEdge {
        base: BaseTopology::default(),
        edge: Some(edge),
        curve_uv: None,
        orientation_with_loop: 1,
        orientation_uv_with_loop: 2,
    };
    let edge = || TopoItem::Edge {
        base: BaseTopology::default(),
        curve_3d: None,
        domain: None,
        start_vertex: None,
        end_vertex: None,
        tolerance: None,
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    for (loop_orientation, face_orientation, reversed) in
        [(1, 1, false), (0, 0, false), (0, 1, true), (1, 0, true)]
    {
        let mut tables = PlainGeomTables::default();
        tables.topo_items = vec![
            edge(),
            edge(),
            coedge(1),
            coedge(2),
            TopoItem::Loop {
                base: BaseTopology::default(),
                orientation_with_surface: loop_orientation,
                coedges: vec![(Some(3), 0), (Some(4), 0)],
            },
            TopoItem::Face {
                base: BaseTopology::default(),
                surface: None,
                trim_domain: None,
                tolerance: None,
                outer_loop_index: Some(0),
                loops: vec![Some(5)],
            },
            TopoItem::Shell {
                base: BaseTopology::default(),
                is_closed: false,
                faces: vec![(Some(6), face_orientation)],
            },
            TopoItem::Connex {
                base: BaseTopology::default(),
                shells: vec![Some(7)],
            },
        ];
        let ctx = TopoContext {
            bodies: vec![TopoBody::BrepData {
                base: BaseTopology::default(),
                serial_id: 154,
                bbox_behavior: 0,
                bbox: None,
                connex_refs: vec![Some(8)],
            }],
            plain_tables: tables,
            ..TopoContext::default()
        };
        let input = super::plain::plain_body_to_input(&decode, &ctx, 0, &mut Vec::new())
            .expect("within budget")
            .expect("body");
        let coedges = &input.faces[0].loops[0].coedges;
        let order: Vec<(usize, bool)> = coedges
            .iter()
            .map(|c| (c.edge_index, c.same_sense))
            .collect();
        let expected = if reversed {
            [(1, false), (0, false)]
        } else {
            [(0, true), (1, true)]
        };
        assert_eq!(order, expected);
    }
}

/// A context with one body of one connex and one shell over `faces`, plus the
/// tables items `members`, numbered from 1.
fn one_shell(members: Vec<TopoItem>, faces: Vec<(Option<u32>, u8)>) -> TopoContext {
    let mut tables = PlainGeomTables {
        topo_items: members,
        ..PlainGeomTables::default()
    };
    tables.topo_items.push(TopoItem::Shell {
        base: BaseTopology::default(),
        is_closed: false,
        faces,
    });
    let shell = u32::try_from(tables.topo_items.len()).unwrap();
    tables.topo_items.push(TopoItem::Connex {
        base: BaseTopology::default(),
        shells: vec![Some(shell), None],
    });
    TopoContext {
        bodies: vec![TopoBody::BrepData {
            base: BaseTopology::default(),
            serial_id: 154,
            bbox_behavior: 0,
            bbox: None,
            connex_refs: vec![Some(shell + 1), None],
        }],
        plain_tables: tables,
        ..TopoContext::default()
    }
}

fn face_of(loops: Vec<Option<u32>>) -> TopoItem {
    TopoItem::Face {
        base: BaseTopology::default(),
        surface: None,
        trim_domain: None,
        tolerance: None,
        outer_loop_index: None,
        loops,
    }
}

#[test]
fn every_null_reference_of_the_topology_is_reported() {
    let members = vec![
        TopoItem::CoEdge {
            base: BaseTopology::default(),
            edge: None,
            curve_uv: None,
            orientation_with_loop: 1,
            orientation_uv_with_loop: 2,
        },
        TopoItem::Loop {
            base: BaseTopology::default(),
            orientation_with_surface: 1,
            coedges: vec![(None, 0), (Some(1), 0)],
        },
        face_of(vec![None, Some(2)]),
    ];
    let ctx = one_shell(members, vec![(None, 1), (Some(3), 1)]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut losses = Vec::new();
    let input = super::plain::plain_body_to_input(&decode, &ctx, 0, &mut losses)
        .expect("within budget")
        .expect("body");
    // The null face keeps its place, so the face after it is still the second.
    assert_eq!(input.faces.len(), 2);
    assert_eq!(input.faces[1].loops.len(), 1);
    let kinds: Vec<_> = losses.iter().map(std::mem::discriminant).collect();
    let count = |kind: fn(String) -> super::input::BodyLoss| {
        let kind = std::mem::discriminant(&kind(String::new()));
        kinds.iter().filter(|k| **k == kind).count()
    };
    // The connex and the shell.
    assert_eq!(count(super::input::BodyLoss::TopologyMalformed), 2);
    // The face.
    assert_eq!(count(super::input::BodyLoss::FaceIncomplete), 1);
    // The loop, the coedge, and the coedge without an edge.
    assert_eq!(count(super::input::BodyLoss::LoopMalformed), 3);
}

#[test]
fn a_shell_that_lists_one_face_often_is_stopped_by_the_entity_budget() {
    let members = vec![
        TopoItem::CoEdge {
            base: BaseTopology::default(),
            edge: None,
            curve_uv: None,
            orientation_with_loop: 1,
            orientation_uv_with_loop: 2,
        },
        TopoItem::Loop {
            base: BaseTopology::default(),
            orientation_with_surface: 1,
            coedges: vec![(Some(1), 0); 100],
        },
        face_of(vec![Some(2)]),
    ];
    let ctx = one_shell(members, vec![(Some(3), 1); 100]);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    // Fewer than the hundred faces times the hundred coedges.
    policy.limits.max_entities = 1_000;
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let refused = super::plain::plain_body_to_input(&decode, &ctx, 0, &mut Vec::new());
    assert!(matches!(
        refused,
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
}

#[test]
fn lowers_rational_nurbs_blend03_intersection_wire_and_scale_fallback() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    let mut tables = PlainGeomTables::default();
    // Curve 1: rational 3D NURBS stored homogeneous (x*w, y*w, z*w, w)
    tables.curves.push(Curve::Nurbs {
        content: Default::default(),
        is_rational: true,
        degree: 1,
        control_points: vec![[0.0, 0.0, 0.0, 1.0], [20.0, 0.0, 0.0, 2.0]],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        knot_type: 0,
        curve_form: 0,
    });
    // Curve 2: intersection clipped to [0.25, 0.75]
    tables.curves.push(Curve::Intersection {
        content: Default::default(),
        transform: None,
        param: Parameterization {
            interval: Interval {
                min: 0.25,
                max: 0.75,
            },
            coeff_a: 1.0,
            coeff_b: 0.0,
        },
        surface_1: Some(1),
        surface_2: Some(1),
        sense_1: true,
        sense_2: true,
        sense_cross: true,
        crossings: vec![
            IntersectionCrossing {
                position: [0.0, 0.0, 0.0],
                uv_1: [0.0, 0.0],
                uv_2: [0.0, 0.0],
                tangent: [1.0, 0.0, 0.0],
                param: 0.0,
                scale: 1.0,
                flags: 0,
            },
            IntersectionCrossing {
                position: [4.0, 0.0, 0.0],
                uv_1: [1.0, 0.0],
                uv_2: [1.0, 0.0],
                tangent: [1.0, 0.0, 0.0],
                param: 1.0,
                scale: 1.0,
                flags: 0,
            },
        ],
        start_limit: [1.0, 0.0, 0.0],
        start_limit_type: 0,
        end_limit: [3.0, 0.0, 0.0],
        end_limit_type: 0,
        chord_error: 1.0e-4,
        angle_error: 0.01,
        param_respected: true,
    });
    // Surface 1: SURF_Blend03 (degree 5 quintic Hermite)
    tables.surfaces.push(Surface::Blend03 {
        content: Default::default(),
        transform: None,
        uv: UvParameterization {
            swap_uv: false,
            domain: Domain {
                min: [0.0, 0.0],
                max: [1.0, 1.0],
            },
            u_coeff_a: 1.0,
            v_coeff_a: 1.0,
            u_coeff_b: 0.0,
            v_coeff_b: 0.0,
        },
        stations: vec![
            Blend03Station {
                parameter: 0.0,
                multiplicity: 6,
                rail_1: [1.0, 0.0, 0.0],
                rail_2: [0.0, 1.0, 0.0],
                center: [0.0, 0.0, 0.0],
                angle: std::f64::consts::FRAC_PI_2,
                d_rail_1: [0.0, 0.0, 1.0],
                d_rail_2: [0.0, 0.0, 1.0],
                d_center: [0.0, 0.0, 1.0],
                d_angle: 0.0,
                d2_rail_1: [0.0; 3],
                d2_rail_2: [0.0; 3],
                d2_center: [0.0; 3],
                d2_angle: 0.0,
            },
            Blend03Station {
                parameter: 1.0,
                multiplicity: 6,
                rail_1: [1.0, 0.0, 1.0],
                rail_2: [0.0, 1.0, 1.0],
                center: [0.0, 0.0, 1.0],
                angle: std::f64::consts::FRAC_PI_2,
                d_rail_1: [0.0, 0.0, 1.0],
                d_rail_2: [0.0, 0.0, 1.0],
                d_center: [0.0, 0.0, 1.0],
                d_angle: 0.0,
                d2_rail_1: [0.0; 3],
                d2_rail_2: [0.0; 3],
                d2_center: [0.0; 3],
                d2_angle: 0.0,
            },
        ],
        rail_2_parameter_v: 1.0,
        trim_v_min: 0.0,
        trim_v_max: 1.0,
        reserved_int: [5, 0, 0, 2, 0, 1],
        reserved_char: [1, 0, 0],
        supplemental_doubles: Vec::new(),
    });
    // Wire edge using rational NURBS (ref 1 -> topo 1)
    tables.topo_items.push(TopoItem::WireEdge {
        base: BaseTopology::default(),
        curve_3d: Some(1),
        domain: None,
    });
    let ctx = TopoContext {
        granularity: 1.0e-8,
        tolerance: 1.0e-6,
        scale: Some(0.0), // treated as 1.0 without crashing
        bodies: vec![TopoBody::SingleWire {
            base: BaseTopology::default(),
            serial_id: 153,
            bbox_behavior: 0,
            bbox: None,
            wire_edge_ref: Some(1),
        }],
        plain_tables: tables,
        ..TopoContext::default()
    };
    let wid = lower_context_body(
        &decode,
        BodySlot {
            stream: 0,
            file_structure: 0,
            context: 0,
            body: 0,
        },
        1.0,
        &ctx,
        &mut topo,
        &mut losses,
    )
    .expect("wire ok")
    .0
    .expect("wire id");
    assert_eq!(topo.bodies[0].id, wid);
    assert_eq!(topo.bodies[0].kind, BodyKind::Wire);
    // Verify homogeneous de-homogenization: [20, 0, 0, 2] -> x = 10.0
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nc)) = &topo.curves[0].geometry else {
        panic!("expected NURBS curve");
    };
    let poles: Vec<_> = nc.weighted_poles().collect();
    assert!((poles[1].0.x - 10.0).abs() < 1.0e-9);
    assert!((poles[1].1 - 2.0).abs() < 1.0e-9);

    // Direct test of Blend03 -> RollingBallJet and Intersection clipping + negative scale loss
    let build_bad = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 1,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: -1.0,
        context_tolerance: Some(1.0e-6),
    };
    let bi = BodyInput {
        kind_hint: Some(BodyKind::Wire),
        surfaces: vec![SurfaceInput {
            transform: None,
            uv_param: None,
            kind: SurfaceInputKind::Blend03 {
                degree: 5,
                v_span: 1.0,
                stations: vec![
                    Blend03StationInput {
                        knot: 0.0,
                        multiplicity: 6,
                        rail_1: [1.0, 0.0, 0.0],
                        rail_2: [0.0, 1.0, 0.0],
                        center: [0.0, 0.0, 0.0],
                        angle: std::f64::consts::FRAC_PI_2,
                        d_rail_1: [0.0, 0.0, 1.0],
                        d_rail_2: [0.0, 0.0, 1.0],
                        d_center: [0.0, 0.0, 1.0],
                        d_angle: 0.0,
                        d2_rail_1: [0.0; 3],
                        d2_rail_2: [0.0; 3],
                        d2_center: [0.0; 3],
                        d2_angle: 0.0,
                    },
                    Blend03StationInput {
                        knot: 1.0,
                        multiplicity: 6,
                        rail_1: [1.0, 0.0, 1.0],
                        rail_2: [0.0, 1.0, 1.0],
                        center: [0.0, 0.0, 1.0],
                        angle: std::f64::consts::FRAC_PI_2,
                        d_rail_1: [0.0, 0.0, 1.0],
                        d_rail_2: [0.0, 0.0, 1.0],
                        d_center: [0.0, 0.0, 1.0],
                        d_angle: 0.0,
                        d2_rail_1: [0.0; 3],
                        d2_rail_2: [0.0; 3],
                        d2_center: [0.0; 3],
                        d2_angle: 0.0,
                    },
                ],
            },
        }],
        curves: vec![CurveInput {
            transform: None,
            param: Some(CurveParam {
                interval: [0.25, 0.75],
                coeff_a: 1.0,
                coeff_b: 0.0,
            }),
            kind: CurveInputKind::Intersection {
                surface_1: 0,
                surface_2: 0,
                crossings: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0]],
                crossing_params: vec![0.0, 1.0],
                chord_error: Some(1.0e-4),
            },
        }],
        faces: vec![
            FaceInput {
                shell_index: 0,
                surface: Some(0),
                same_sense: true,
                tolerance: None,
                name: None,
                trim: None,
                outer_loop: None,
                lists_loops: false,
                loops: Vec::new(),
            },
            FaceInput {
                shell_index: 0,
                surface: None,
                same_sense: true,
                tolerance: None,
                name: None,
                trim: None,
                outer_loop: None,
                lists_loops: false,
                loops: Vec::new(),
            },
        ],
        wire_edges: vec![WireEdgeInput {
            curve: Some(0),
            trim: None,
            start_vertex: None,
            end_vertex: None,
            tolerance: None,
        }],
        ..BodyInput::default()
    };
    let mut topo2 = Topology::default();
    let mut losses2 = Vec::new();
    let _ = assemble(&decode, &build_bad, bi, &mut topo2, &mut losses2).expect("ok");
    assert!(topo2.procedural_surfaces.iter().any(|ps| matches!(
        ps.definition(),
        ProceduralSurfaceDefinition::RollingBallJet(_)
    )));
    assert!(losses2
        .iter()
        .any(|n| PrcLossCode::GeometryContextScaleInvalid.matches(n)));
    assert!(losses2
        .iter()
        .any(|n| PrcLossCode::GeometryCurveApproximated.matches(n)));
    assert!(losses2
        .iter()
        .any(|n| PrcLossCode::GeometryFaceIncomplete.matches(n)));
    assert!(matches!(
        topo2.surfaces[0].geometry,
        SurfaceGeometry::Procedural { .. }
    ));
    let _ = (
        Transform3d::default(),
        SolvedSurfaceGeometry::Unknown { record: None },
    );
}

#[test]
fn loss_codes_match_expected_descriptors() {
    for code in [
        PrcLossCode::GeometryContextScaleInvalid,
        PrcLossCode::GeometryCurveApproximated,
        PrcLossCode::GeometryCurveUnsupported,
        PrcLossCode::GeometrySurfaceUnsupported,
        PrcLossCode::GeometryPcurveUnsupported,
        PrcLossCode::GeometryFaceIncomplete,
        PrcLossCode::GeometryFaceOrientationUnstated,
        PrcLossCode::GeometryLoopMalformed,
        PrcLossCode::GeometryTopologyMalformed,
        PrcLossCode::GeometryWireAdjusted,
    ] {
        let note = code.note("detail");
        assert!(code.matches(&note), "{code:?} did not match own note");
    }
}

/// A straight degree-one spline through `points` over the knots `1..=3`.
fn polyline_spline(points: [[f64; 3]; 3]) -> Curve {
    Curve::Nurbs {
        content: Default::default(),
        is_rational: false,
        degree: 1,
        control_points: points.map(|[x, y, z]| [x, y, z, 1.0]).to_vec(),
        knots: vec![1.0, 1.0, 2.0, 3.0, 3.0],
        knot_type: 0,
        curve_form: 0,
    }
}

/// Lowers one face on the last surface of `tables`, in units of 10 mm.
fn lower_one_face(tables: PlainGeomTables) -> (Topology, Vec<LossNote>) {
    lower_loopless_faces(tables, None, &[1])
}

/// Lowers one face without loops for each entry of `orientations`, all on the
/// last surface of `tables` and in one shell, in units of 10 mm.
fn lower_loopless_faces(
    mut tables: PlainGeomTables,
    trim_domain: Option<Domain>,
    orientations: &[u8],
) -> (Topology, Vec<LossNote>) {
    let surface = u32::try_from(tables.surfaces.len()).ok();
    tables.topo_items = orientations
        .iter()
        .map(|_| TopoItem::Face {
            base: BaseTopology::default(),
            surface,
            trim_domain,
            tolerance: None,
            outer_loop_index: None,
            loops: Vec::new(),
        })
        .collect();
    lower_listed_faces(tables, orientations)
}

/// Lowers the faces that `tables` lists as its topology, one for each entry
/// of `orientations`, in one shell and in units of 10 mm.
fn lower_listed_faces(
    mut tables: PlainGeomTables,
    orientations: &[u8],
) -> (Topology, Vec<LossNote>) {
    let faces = u32::try_from(orientations.len()).unwrap();
    tables.topo_items.push(TopoItem::Shell {
        base: BaseTopology::default(),
        is_closed: false,
        faces: (1..=faces)
            .map(Some)
            .zip(orientations.iter().copied())
            .collect(),
    });
    tables.topo_items.push(TopoItem::Connex {
        base: BaseTopology::default(),
        shells: vec![Some(faces + 1)],
    });
    let topo_ctx = TopoContext {
        bodies: vec![TopoBody::BrepData {
            base: BaseTopology::default(),
            serial_id: 154,
            bbox_behavior: 0,
            bbox: None,
            connex_refs: vec![Some(faces + 2)],
        }],
        plain_tables: tables,
        ..TopoContext::default()
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    let slot = BodySlot {
        stream: 0,
        file_structure: 0,
        context: 0,
        body: 0,
    };
    lower_context_body(&decode, slot, 10.0, &topo_ctx, &mut topo, &mut losses).expect("lowers");
    (topo, losses)
}

/// The blend of the one face: its signed radius and its support sides.
fn face_blend(topo: &Topology) -> Option<(f64, [Option<bool>; 2])> {
    let SurfaceGeometry::Procedural { construction, .. } = &topo
        .surfaces
        .iter()
        .find(|s| s.id == topo.faces[0].surface)?
        .geometry
    else {
        return None;
    };
    let definition = topo
        .procedural_surfaces
        .iter()
        .find(|p| p.id == *construction)?
        .definition();
    let ProceduralSurfaceDefinition::Blend(blend) = definition else {
        return None;
    };
    assert!(blend.spine().is_some());
    let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
        return None;
    };
    let sides = blend.supports().clone().map(|s| s.map(|s| s.reversed));
    Some((signed_radius.get(), sides))
}

#[test]
fn a_blend01_of_one_radius_is_a_rolling_ball_blend() {
    for (middle, expected) in [(2.0, Some((20.0, [None, None]))), (2.5, None)] {
        let mut tables = PlainGeomTables::default();
        tables.curves = vec![
            polyline_spline([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]]),
            polyline_spline([[0.0, 0.0, 2.0], [1.0, 0.0, middle], [3.0, 2.0, 0.0]]),
        ];
        tables.surfaces = vec![Surface::Blend01 {
            content: Default::default(),
            transform: None,
            uv: UvParameterization::default(),
            center_curve: Some(1),
            origin_curve: Some(2),
            tangent_curve: None,
        }];
        let (topo, losses) = lower_one_face(tables);
        assert_eq!(face_blend(&topo), expected);
        assert_eq!(
            losses
                .iter()
                .any(|n| PrcLossCode::GeometrySurfaceUnsupported.matches(n)),
            expected.is_none()
        );
    }
}

#[test]
fn a_blend02_of_one_radius_states_the_side_of_each_support() {
    let cylinder = || Surface::Cylinder {
        content: Default::default(),
        transform: None,
        uv: UvParameterization::default(),
        radius: 5.0,
    };
    // Radius and sense of the second support; the first is `(2, set)`.
    for (radius_1, sense_1, expected) in [
        (2.0, true, Some((20.0, [Some(false), Some(false)]))),
        (-2.0, false, Some((20.0, [Some(false), Some(false)]))),
        (2.0, false, Some((20.0, [Some(false), Some(true)]))),
        (3.0, true, None),
    ] {
        let mut tables = PlainGeomTables::default();
        tables.curves = vec![polyline_spline([
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
        ])];
        tables.surfaces = vec![
            cylinder(),
            cylinder(),
            Surface::Blend02 {
                content: Default::default(),
                transform: None,
                uv: UvParameterization::default(),
                bound_surface_0: Some(1),
                bound_curve_0: None,
                bound_surface_1: Some(2),
                bound_curve_1: None,
                center_curve: Some(1),
                center_curve_sense: true,
                bound_surface_0_sense: true,
                bound_surface_1_sense: sense_1,
                radius_0: 2.0,
                radius_1,
                cliff_surface_0: None,
                cliff_surface_1: None,
                param_type: 0,
            },
        ];
        let (topo, _) = lower_one_face(tables);
        assert_eq!(face_blend(&topo), expected);
    }
}

#[test]
fn a_parameter_curve_on_a_stated_radius_blend_exchanges_its_parameters() {
    let mut input = box_body(0.01);
    let surface = input.faces[0].surface.expect("face 0 has a surface");
    input.surfaces[surface] = SurfaceInput {
        transform: None,
        uv_param: None,
        kind: SurfaceInputKind::RollingBall {
            spine: 0,
            radius: BallRadius::Stated(1.0),
            supports: [None, None],
        },
    };
    input.pcurves.push(PcurveInput {
        transform2d: None,
        kind: PcurveInputKind::Nurbs {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            poles: vec![[0.25, 0.0], [0.75, 1.0]],
            weights: None,
            closed: false,
        },
    });
    input.faces[0].loops[0].coedges[0].pcurve = Some(PcurveUseInput {
        pcurve: 0,
        same_sense: true,
        isoparametric: None,
        interval: None,
    });
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut topo = Topology::default();
    let build = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 0,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: 1.0,
        context_tolerance: None,
    };
    assemble(&decode, &build, input, &mut topo, &mut Vec::new()).expect("lowers");
    let PcurveGeometry::Nurbs { nurbs } = &topo.pcurves[0].geometry else {
        panic!("a spline parameter curve");
    };
    let ends: Vec<[f64; 2]> = nurbs
        .control_points()
        .into_iter()
        .map(|p| [p.u, p.v])
        .collect();
    assert_eq!(ends, [[0.0, 0.25], [1.0, 0.75]]);
}

fn on_surface(surface: Surface) -> PlainGeomTables {
    PlainGeomTables {
        surfaces: vec![surface],
        ..PlainGeomTables::default()
    }
}

fn uv(low: [f64; 2], high: [f64; 2]) -> UvParameterization {
    UvParameterization {
        swap_uv: false,
        domain: Domain {
            min: low,
            max: high,
        },
        u_coeff_a: 1.0,
        v_coeff_a: 1.0,
        u_coeff_b: 0.0,
        v_coeff_b: 0.0,
    }
}

fn plane(domain: Domain, u_coeff_a: f64) -> Surface {
    Surface::Plane(SurfacePlane {
        content: Default::default(),
        transform: Transform3d::default(),
        domain,
        u_coeff_a,
        v_coeff_a: 1.0,
        u_coeff_b: 0.0,
        v_coeff_b: 0.0,
    })
}

fn cylinder(low: [f64; 2], high: [f64; 2]) -> Surface {
    Surface::Cylinder {
        content: Default::default(),
        transform: None,
        uv: uv(low, high),
        radius: 1.0,
    }
}

fn sphere(low: [f64; 2], high: [f64; 2]) -> Surface {
    Surface::Sphere {
        content: Default::default(),
        transform: None,
        uv: uv(low, high),
        radius: 1.0,
    }
}

fn torus(high: [f64; 2]) -> Surface {
    Surface::Torus {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], high),
        major_radius: 5.0,
        minor_radius: 1.0,
    }
}

fn position(topo: &Topology, vertex: &VertexId) -> [f64; 3] {
    let vertex = topo.vertices.iter().find(|v| v.id == *vertex).unwrap();
    let point = topo.points.iter().find(|p| p.id == vertex.point).unwrap();
    let p = point.position().get();
    [p.x, p.y, p.z]
}

/// The coedges of a loop with their edges, in loop order.
fn ring<'a>(topo: &'a Topology, boundary: &LoopBoundary) -> Vec<(&'a Coedge, &'a Edge)> {
    let LoopBoundary::Ring(ring) = boundary else {
        return Vec::new();
    };
    ring.coedges()
        .iter()
        .map(|id| {
            let coedge = topo.coedges.iter().find(|c| c.id == *id).unwrap();
            let edge = topo.edges.iter().find(|e| e.id == coedge.edge).unwrap();
            (coedge, edge)
        })
        .collect()
}

/// The height, radius and turning direction about `z` of every loop that is
/// one circle.
fn circles(topo: &Topology) -> Vec<[f64; 3]> {
    let mut found = Vec::new();
    for boundary in &topo.loops {
        let ring = ring(topo, &boundary.boundary);
        let [(coedge, edge)] = ring[..] else {
            continue;
        };
        let curve = topo
            .curves
            .iter()
            .find(|c| Some(&c.id) == edge.curve())
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry else {
            panic!("a circle");
        };
        let sense = if coedge.sense == Sense::Forward {
            1.0
        } else {
            -1.0
        };
        found.push([
            circle.center().get().z,
            circle.radius().get(),
            circle.frame().axis().as_raw().z * sense,
        ]);
    }
    found.sort_by(|a, b| a[0].total_cmp(&b[0]));
    found
}

/// The vertices a loop passes, in traversal order.
fn corners(topo: &Topology, boundary: &LoopBoundary) -> Vec<[f64; 3]> {
    ring(topo, boundary)
        .into_iter()
        .map(|(coedge, edge)| {
            let vertex = if coedge.sense == Sense::Forward {
                edge.start()
            } else {
                edge.end()
            };
            position(topo, vertex.unwrap())
        })
        .collect()
}

fn signed_area_xy(points: &[[f64; 3]]) -> f64 {
    let twice: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    0.5 * twice
}

fn assert_close(actual: &[[f64; 3]], expected: &[[f64; 3]]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (a, e) in actual.iter().zip(expected) {
        for k in 0..3 {
            assert!((a[k] - e[k]).abs() < 1.0e-9, "{actual:?} {expected:?}");
        }
    }
}

fn assert_bounded(topo: &Topology, losses: &[LossNote]) {
    assert!(losses.is_empty(), "{losses:?}");
    assert!(topo.faces[0].loops.boundary().is_some());
    assert_eq!(geometry_findings(topo.clone()), Vec::<String>::new());
}

#[test]
fn a_cylinder_face_without_loops_is_bounded_by_the_circles_of_its_domain() {
    let tables = on_surface(cylinder([0.0, 0.0], [TAU, 2.0]));
    for (orientation, outward) in [(1, 1.0), (0, -1.0)] {
        let (topo, losses) = lower_loopless_faces(tables.clone(), None, &[orientation]);
        assert_bounded(&topo, &losses);
        assert_eq!((topo.loops.len(), topo.edges.len()), (2, 2));
        assert_close(
            &circles(&topo),
            &[[0.0, 10.0, outward], [20.0, 10.0, -outward]],
        );
    }
}

#[test]
fn the_trim_domain_of_a_face_without_loops_bounds_it() {
    let own = Domain {
        min: [0.0, 0.0],
        max: [9.0, 9.0],
    };
    let trim = Domain {
        min: [1.0, 2.0],
        max: [3.0, 5.0],
    };
    // A negative coefficient mirrors the parameters, not the face.
    for (u_coeff_a, x) in [(1.0, [10.0, 30.0]), (-1.0, [-30.0, -10.0])] {
        for (orientation, turn) in [(1, 1.0), (0, -1.0)] {
            let tables = on_surface(plane(own, u_coeff_a));
            let (topo, losses) = lower_loopless_faces(tables, Some(trim), &[orientation]);
            assert_bounded(&topo, &losses);
            assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));
            assert!(topo.curves.iter().all(|c| matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            )));
            let passed = corners(&topo, &topo.loops[0].boundary);
            let area = signed_area_xy(&passed);
            assert!((area - turn * 600.0).abs() < 1.0e-9, "{area}");
            let mut sorted = passed;
            sorted.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            assert_close(
                &sorted,
                &[
                    [x[0], 20.0, 0.0],
                    [x[0], 50.0, 0.0],
                    [x[1], 20.0, 0.0],
                    [x[1], 50.0, 0.0],
                ],
            );
        }
    }
}

/// The positions of the loops that are one vertex.
fn poles(topo: &Topology) -> Vec<[f64; 3]> {
    topo.loops
        .iter()
        .filter_map(|l| match &l.boundary {
            LoopBoundary::Vertex { vertex, .. } => Some(position(topo, vertex)),
            LoopBoundary::Ring(_) => None,
        })
        .collect()
}

#[test]
fn a_side_of_a_band_that_is_one_point_is_a_vertex_loop() {
    // The radius is 10 mm at the base and falls to zero at a height of 10 mm.
    let cone = Surface::Cone {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], [TAU, 1.0]),
        bottom_radius: 1.0,
        semi_angle: -FRAC_PI_4,
    };
    let (topo, losses) = lower_one_face(on_surface(cone));
    assert_bounded(&topo, &losses);
    assert_close(&circles(&topo), &[[0.0, 10.0, 1.0]]);
    assert_close(&poles(&topo), &[[0.0, 0.0, 10.0]]);

    let (topo, losses) = lower_one_face(on_surface(sphere([0.0, 0.0], [TAU, FRAC_PI_2])));
    assert_bounded(&topo, &losses);
    assert_close(&circles(&topo), &[[0.0, 10.0, 1.0]]);
    assert_close(&poles(&topo), &[[0.0, 0.0, 10.0]]);
}

#[test]
fn a_face_without_loops_over_a_whole_sphere_or_torus_needs_none() {
    for surface in [
        sphere([0.0, -FRAC_PI_2], [TAU, FRAC_PI_2]),
        torus([TAU, TAU]),
    ] {
        let (topo, losses) = lower_one_face(on_surface(surface));
        assert_bounded(&topo, &losses);
        assert!(topo.loops.is_empty() && topo.vertices.is_empty());
    }
}

#[test]
fn a_part_of_a_sphere_or_torus_is_bounded_by_arcs() {
    let (topo, losses) = lower_one_face(on_surface(torus([TAU, PI])));
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (2, 2));

    let (topo, losses) = lower_one_face(on_surface(torus([PI, FRAC_PI_2])));
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));

    // A lune of a sphere: two meridians between the poles.
    let lune = sphere([0.0, -FRAC_PI_2], [FRAC_PI_2, FRAC_PI_2]);
    let (topo, losses) = lower_one_face(on_surface(lune));
    assert_bounded(&topo, &losses);
    assert_eq!(
        (topo.loops.len(), topo.edges.len(), topo.vertices.len()),
        (1, 2, 2)
    );
}

#[test]
fn a_part_of_a_spline_surface_is_bounded_by_its_isoparameters() {
    let flat = Surface::Nurbs {
        content: Default::default(),
        is_rational: false,
        degree_u: 1,
        degree_v: 1,
        count_u: 2,
        count_v: 2,
        control_points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 4.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 1.0],
            [4.0, 4.0, 0.0, 1.0],
        ],
        knots_u: vec![0.0, 0.0, 4.0, 4.0],
        knots_v: vec![0.0, 0.0, 4.0, 4.0],
        knot_type: 0,
        surface_form: 0,
    };
    let (topo, losses) = lower_one_face(on_surface(flat.clone()));
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);

    let trim = Domain {
        min: [1.0, 1.0],
        max: [2.0, 3.0],
    };
    let (topo, losses) = lower_loopless_faces(on_surface(flat), Some(trim), &[1]);
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));
    let area = signed_area_xy(&corners(&topo, &topo.loops[0].boundary));
    assert!((area - 200.0).abs() < 1.0e-9, "{area}");
}

#[test]
fn a_rectangle_with_no_buildable_boundary_stays_a_loss() {
    let open = on_surface(cylinder([0.0, -12_345.0], [TAU, 12_345.0]));
    let ball = PlainGeomTables {
        curves: vec![
            polyline_spline([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]]),
            polyline_spline([[0.0, 0.0, 2.0], [1.0, 0.0, 2.0], [3.0, 2.0, 0.0]]),
        ],
        surfaces: vec![Surface::Blend01 {
            content: Default::default(),
            transform: None,
            uv: UvParameterization::default(),
            center_curve: Some(1),
            origin_curve: Some(2),
            tangent_curve: None,
        }],
        ..PlainGeomTables::default()
    };
    let trim = Domain {
        min: [0.0, 0.0],
        max: [1.0, 1.0],
    };
    for (tables, trim) in [(open, None), (ball, Some(trim))] {
        let (topo, losses) = lower_loopless_faces(tables, trim, &[1]);
        assert!(topo.loops.is_empty());
        assert_eq!(
            losses
                .iter()
                .filter(|n| PrcLossCode::GeometryFaceIncomplete.matches(n))
                .count(),
            1,
            "{losses:?}"
        );
    }
}

#[test]
fn faces_of_unstated_orientation_are_counted_once_for_their_body() {
    let whole = on_surface(sphere([0.0, -FRAC_PI_2], [TAU, FRAC_PI_2]));
    let (topo, losses) = lower_loopless_faces(whole, None, &[2, 2]);
    assert_eq!(topo.faces.len(), 2);
    assert!(topo.faces.iter().all(|f| f.sense == Sense::Forward));
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(PrcLossCode::GeometryFaceOrientationUnstated.matches(&losses[0]));
}

#[test]
fn surfaces_and_curves_referred_past_the_limit_are_left_out() {
    // Surface n is the offset of surface n - 1, and curve n likewise.
    let mut offsets = PlainGeomTables::default();
    offsets.surfaces = (0u32..70)
        .map(|below| Surface::Offset {
            content: Default::default(),
            transform: None,
            uv: UvParameterization::default(),
            base_surface: (below > 0).then_some(below),
            offset_distance: 1.0,
        })
        .collect();
    let (_, losses) = lower_one_face(offsets);
    assert!(losses
        .iter()
        .any(|n| PrcLossCode::GeometrySurfaceUnsupported.matches(n)));

    let mut swept = PlainGeomTables::default();
    swept.curves = (0u32..70)
        .map(|below| Curve::Transform {
            content: Default::default(),
            transform: None,
            param: Default::default(),
            base_curve: (below > 0).then_some(below),
            math_fn: MathFn3d::Root,
        })
        .collect();
    swept.surfaces = vec![Surface::Extrusion {
        content: Default::default(),
        transform: None,
        uv: UvParameterization::default(),
        sweep_vector: [0.0, 0.0, 1.0],
        base_curve: Some(70),
    }];
    let (_, losses) = lower_one_face(swept);
    assert!(losses
        .iter()
        .any(|n| PrcLossCode::GeometryCurveUnsupported.matches(n)));
}

/// The nine poles of a unit circle about the origin, as `(x, y, weight)` over
/// the knots of [`circle_knots`].
fn circle_poles() -> [[f64; 3]; 9] {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    [
        [1.0, 0.0, 1.0],
        [1.0, 1.0, w],
        [0.0, 1.0, 1.0],
        [-1.0, 1.0, w],
        [-1.0, 0.0, 1.0],
        [-1.0, -1.0, w],
        [0.0, -1.0, 1.0],
        [1.0, -1.0, w],
        [1.0, 0.0, 1.0],
    ]
}

fn circle_knots() -> Vec<f64> {
    vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0]
}

/// A rational spline surface whose poles are `rows` along `u`, each a
/// position and its weight.
fn spline(
    degree: [u32; 2],
    knots_u: Vec<f64>,
    knots_v: Vec<f64>,
    rows: &[Vec<[f64; 4]>],
) -> Surface {
    Surface::Nurbs {
        content: Default::default(),
        is_rational: true,
        degree_u: degree[0],
        degree_v: degree[1],
        count_u: rows.len(),
        count_v: rows[0].len(),
        control_points: rows
            .iter()
            .flatten()
            .map(|&[x, y, z, w]| [x * w, y * w, z * w, w])
            .collect(),
        knots_u,
        knots_v,
        knot_type: 0,
        surface_form: 0,
    }
}

/// The pole rows of a surface of revolution about `z` whose profile poles are
/// `(radius, height, weight)`.
fn turned_rows(profile: &[[f64; 3]]) -> Vec<Vec<[f64; 4]>> {
    circle_poles()
        .iter()
        .map(|&[x, y, wu]| {
            profile
                .iter()
                .map(|&[r, z, wv]| [x * r, y * r, z, wu * wv])
                .collect()
        })
        .collect()
}

/// The surface of revolution of `profile`.
fn turned(degree_v: u32, knots_v: Vec<f64>, profile: &[[f64; 3]]) -> Surface {
    let rows = turned_rows(profile);
    spline([2, degree_v], circle_knots(), knots_v, &rows)
}

/// The loops, edges and vertex loops of the one face, and the body kind.
fn shape(topo: &Topology) -> (usize, usize, usize, BodyKind) {
    let points = topo
        .loops
        .iter()
        .filter(|l| matches!(l.boundary, LoopBoundary::Vertex { .. }))
        .count();
    (
        topo.loops.len(),
        topo.edges.len(),
        points,
        topo.bodies[0].kind,
    )
}

fn shape_of(tables: PlainGeomTables) -> (usize, usize, usize, BodyKind) {
    let (topo, losses) = lower_one_face(tables);
    assert_bounded(&topo, &losses);
    shape(&topo)
}

#[test]
fn a_spline_surface_without_loops_is_bounded_where_its_sides_do_not_meet() {
    let line = vec![0.0, 0.0, 1.0, 1.0];
    let tube = turned(1, line.clone(), &[[1.0, 0.0, 1.0], [1.0, 2.0, 1.0]]);
    assert_eq!(
        shape_of(on_surface(tube.clone())),
        (2, 2, 0, BodyKind::Sheet)
    );

    let cone = turned(1, line, &[[1.0, 0.0, 1.0], [0.0, 2.0, 1.0]]);
    assert_eq!(shape_of(on_surface(cone)), (2, 1, 1, BodyKind::Sheet));

    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ball = turned(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        &[
            [0.0, -1.0, 1.0],
            [1.0, -1.0, w],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, w],
            [0.0, 1.0, 1.0],
        ],
    );
    assert_eq!(shape_of(on_surface(ball)), (0, 0, 0, BodyKind::Solid));

    // The first and last pole rows have the same positions, and weights in
    // two ratios, so their curves are not one curve of one parameter.
    let mut rows = turned_rows(&[[1.0, 0.0, 1.0], [1.0, 2.0, 1.0]]);
    rows[8][1][3] = 3.0;
    let parted = spline([2, 1], circle_knots(), vec![0.0, 0.0, 1.0, 1.0], &rows);
    let (topo, losses) = lower_one_face(on_surface(parted));
    assert!(losses.is_empty(), "{losses:?}");
    // The two rows end at the same points and part at each parameter between.
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(topo.loops.len(), 1);
}

#[test]
fn a_spline_closed_over_unclamped_knots_has_no_side_at_its_seam() {
    let square = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let rows: Vec<Vec<[f64; 4]>> = square
        .iter()
        .chain(&square[..2])
        .map(|&[x, y]| vec![[x, y, 0.0, 1.0], [x, y, 1.0, 1.0]])
        .collect();
    let knots = (0..9).map(f64::from).collect();
    let tube = spline([2, 1], knots, vec![0.0, 0.0, 1.0, 1.0], &rows);
    assert_eq!(shape_of(on_surface(tube)), (2, 2, 0, BodyKind::Sheet));
}

/// One face on a surface swept from the spline through `points`.
fn swept(points: [[f64; 3]; 3], surface: Surface) -> PlainGeomTables {
    PlainGeomTables {
        curves: vec![polyline_spline(points)],
        surfaces: vec![surface],
        ..PlainGeomTables::default()
    }
}

#[test]
fn a_constructed_surface_without_loops_is_bounded_like_any_other() {
    let bent = [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 1.0]];
    let extrusion = Surface::Extrusion {
        content: Default::default(),
        transform: None,
        uv: uv([1.0, 0.0], [3.0, 1.0]),
        sweep_vector: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    assert_eq!(shape_of(swept(bent, extrusion)), (1, 4, 0, BodyKind::Sheet));

    let revolution = Surface::Revolution {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 1.0], [TAU, 3.0]),
        tolerance: 0.0,
        origin: [0.0, 0.0, 0.0],
        x_dir: [1.0, 0.0, 0.0],
        y_dir: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    assert_eq!(
        shape_of(swept(bent, revolution)),
        (2, 2, 0, BodyKind::Sheet)
    );

    let replica = |base: Surface, high: [f64; 2]| PlainGeomTables {
        surfaces: vec![
            base,
            Surface::Transform {
                content: Default::default(),
                transform: None,
                uv: uv([0.0, 0.0], high),
                base_surface: Some(1),
                math_fn: MathFn3d::Linear {
                    matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                    translation: [3.0, 0.0, 0.0],
                },
            },
        ],
        ..PlainGeomTables::default()
    };
    let ring = replica(torus([TAU, TAU]), [TAU, TAU]);
    assert_eq!(shape_of(ring), (0, 0, 0, BodyKind::Solid));
    let tube = replica(cylinder([0.0, 0.0], [TAU, 1.0]), [TAU, 1.0]);
    assert_eq!(shape_of(tube), (2, 2, 0, BodyKind::Sheet));
}

/// Asserts that the one face has no loop, that its body is a sheet, and that
/// one note reports the face.
fn assert_unknown_boundary(topo: &Topology, losses: &[LossNote]) {
    assert!(topo.loops.is_empty() && topo.edges.is_empty());
    assert!(topo.faces[0].loops.is_partial());
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);
    let reported = losses
        .iter()
        .filter(|n| PrcLossCode::GeometryFaceIncomplete.matches(n))
        .count();
    assert_eq!(reported, 1, "{losses:?}");
}

#[test]
fn a_face_whose_listed_loops_cannot_be_read_gets_no_rectangle() {
    for surface in [
        cylinder([0.0, 0.0], [TAU, 1.0]),
        torus([TAU, TAU]),
        plane(uv([0.0, 0.0], [1.0, 1.0]).domain, 1.0),
    ] {
        let mut tables = on_surface(surface);
        tables.topo_items = vec![TopoItem::Face {
            base: BaseTopology::default(),
            surface: Some(1),
            trim_domain: None,
            tolerance: None,
            outer_loop_index: Some(0),
            loops: vec![None],
        }];
        let (topo, losses) = lower_listed_faces(tables, &[1]);
        assert_unknown_boundary(&topo, &losses);
    }
}

#[test]
fn a_plane_whose_rectangle_cannot_be_evaluated_is_reported_once() {
    let huge = plane(uv([0.0, 0.0], [10.0, 10.0]).domain, 1.0e308);
    let (topo, losses) = lower_one_face(on_surface(huge));
    assert_unknown_boundary(&topo, &losses);
}

#[test]
fn a_rectangle_over_an_apex_or_a_pole_bounds_no_face() {
    let cone = Surface::Cone {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], [TAU, 2.0]),
        bottom_radius: 1.0,
        semi_angle: -FRAC_PI_4,
    };
    for surface in [cone, sphere([0.0, 0.0], [TAU, 2.0])] {
        let (topo, losses) = lower_one_face(on_surface(surface));
        assert_unknown_boundary(&topo, &losses);
    }
}

#[test]
fn an_unusable_trim_domain_leaves_the_boundary_unknown() {
    let line = vec![0.0, 0.0, 1.0, 1.0];
    let tube = turned(1, line, &[[1.0, 0.0, 1.0], [1.0, 2.0, 1.0]]);
    let inverted = Domain {
        min: [1.0, 1.0],
        max: [0.0, 0.0],
    };
    for surface in [sphere([0.0, -FRAC_PI_2], [TAU, FRAC_PI_2]), tube] {
        let (topo, losses) = lower_loopless_faces(on_surface(surface), Some(inverted), &[1]);
        assert_unknown_boundary(&topo, &losses);
    }
}
