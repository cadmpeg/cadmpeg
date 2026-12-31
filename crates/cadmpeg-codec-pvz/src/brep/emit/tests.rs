// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{BodyKind, Sense};

use cadmpeg_ir::ids::BodyId;

use super::{emit, emit_with_work, Sink};
use crate::brep::model::{CurveGeometry, ExactModel};
use crate::loss::PvzLossCode;
use crate::test_support::exact::{cube_and_sheet_stream, cube_stream, Stream, CUBE_SIZE};

fn emit_stream(stream: Stream) -> (CadIr, Vec<LossNote>, Vec<BodyId>) {
    emit_stream_with(stream, None)
}

fn emit_stream_with(stream: Stream, work: Option<usize>) -> (CadIr, Vec<LossNote>, Vec<BodyId>) {
    emit_edited(stream, work, |_| {})
}

fn emit_edited(
    stream: Stream,
    work: Option<usize>,
    edit: impl FnOnce(&mut ExactModel),
) -> (CadIr, Vec<LossNote>, Vec<BodyId>) {
    try_emit(stream, work, edit).unwrap()
}

/// As [`emit_edited`], with the refusal of the stream.
fn try_emit(
    stream: Stream,
    work: Option<usize>,
    edit: impl FnOnce(&mut ExactModel),
) -> Result<(CadIr, Vec<LossNote>, Vec<BodyId>), CodecError> {
    let id = stream.id();
    let bytes = stream.finish();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut model = crate::brep::parse(&ctx, id, root).unwrap();
    edit(&mut model);
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut losses = Vec::new();
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("part.ol"));
    let scope = IdentityKey::encode_segment("part.ol");
    let mut sink = Sink {
        geometry: &mut ir.geometry,
        annotations: &mut annotations,
        losses: &mut losses,
        stream: &stream,
        member: "plate.ol",
    };
    let body = match work {
        Some(work) => emit_with_work(&ctx, &model, &scope, &mut sink, work),
        None => emit(&ctx, &model, &scope, &mut sink),
    }?;
    ir.finalize();
    Ok((ir, losses, body))
}

#[test]
fn cube_becomes_a_valid_outward_solid() {
    let (ir, losses, body) = emit_stream(cube_stream(
        false,
        [true, false, false, true, false, true],
        [false, true, false, false, true, true],
    ));
    assert!(losses.is_empty(), "{losses:?}");
    let geometry = &ir.geometry;
    assert_eq!(body, [geometry.bodies[0].id.clone()]);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!((geometry.faces.len(), geometry.shells.len()), (6, 1));
    assert_eq!(
        (
            geometry.edges.len(),
            geometry.vertices.len(),
            geometry.coedges.len()
        ),
        (12, 8, 24)
    );
    let serious = serious_findings(&ir);
    assert!(serious.is_empty(), "{serious:?}");
    let centre_mm = CUBE_SIZE * 1000.0 / 2.0;
    for face in &geometry.faces {
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            panic!("plane carrier");
        };
        let normal = plane.frame().axis().as_raw();
        let side = if face.sense == Sense::Forward {
            1.0
        } else {
            -1.0
        };
        let origin = plane.origin().get();
        let outward = (origin.x - centre_mm) * normal.x
            + (origin.y - centre_mm) * normal.y
            + (origin.z - centre_mm) * normal.z;
        assert!(outward * side > 0.0, "{}", face.id);
    }
}

#[test]
fn opaque_records_are_reported() {
    let mut stream = cube_stream(true, [false; 6], [false; 6]);
    stream.record(0x0a_u32, &[0; 12]);
    let (_, losses, body) = emit_stream(stream);
    assert_eq!(body.len(), 1);
    assert!(losses
        .iter()
        .any(|note| note.code == PvzLossCode::ExactRecordUninterpreted.kind()));
}

#[test]
fn faces_without_loops_are_left_out() {
    let stream = cube_stream(true, [false; 6], [false; 6]);
    let (ir, losses, body) = emit_edited(stream, None, |model| {
        let mut face = model.faces[0].clone();
        face.loops.clear();
        model.faces.push(face);
    });
    assert_eq!(body.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(
        (ir.geometry.faces.len(), ir.geometry.surfaces.len()),
        (6, 6)
    );
    let note = losses
        .iter()
        .find(|note| note.code == PvzLossCode::ExactFaceUnboundedOmitted.kind())
        .unwrap();
    assert_eq!(note.count, Some(1));
    let mut lone = Stream::new(true);
    lone.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let (ir, _, body) = emit_stream(lone);
    assert!(body.is_empty());
    assert!(ir.geometry.faces.is_empty());
}

#[test]
fn open_shells_form_a_sheet_body_beside_the_solid() {
    let stream = cube_stream(true, [false; 6], [false; 6]);
    let (ir, _, body) = emit_edited(stream, None, |model| {
        let mut face = model.faces[0].clone();
        let mut record = model.loops[face.loops[0]].clone();
        record.face = model.faces.len();
        record.coedges.truncate(1);
        record.coedges[0].edge = Some(model.edges.len());
        model.edges.push(model.edges[0].clone());
        face.loops = vec![model.loops.len()];
        model.loops.push(record);
        model.faces.push(face);
    });
    assert_eq!(body.len(), 2);
    let kinds: Vec<BodyKind> = ir.geometry.bodies.iter().map(|body| body.kind).collect();
    assert_eq!(kinds, [BodyKind::Solid, BodyKind::Sheet]);
    assert_eq!(ir.geometry.shells.len(), 2);
}

#[derive(Default)]
struct PlaneLoops {
    edges: Vec<([f64; 3], [f64; 3])>,
    pcurves: Vec<([f64; 2], [f64; 2])>,
}

impl PlaneLoops {
    /// A loop around the square `[low, low + size]²` of the plane `z = 0`,
    /// counter-clockwise unless `clockwise`, with loop `marker`.
    fn square(
        &mut self,
        stream: &mut Stream,
        low: [f64; 2],
        size: f64,
        marker: i32,
        clockwise: bool,
    ) {
        let mut corners = [
            low,
            [low[0] + size, low[1]],
            [low[0] + size, low[1] + size],
            [low[0], low[1] + size],
        ];
        if clockwise {
            corners.reverse();
        }
        stream.loop_record(marker);
        for position in 0..4 {
            let (a, b) = (corners[position], corners[(position + 1) % 4]);
            let direction = [b[0] - a[0], b[1] - a[1]];
            let edge = u32::try_from(self.edges.len()).unwrap();
            let pcurve = u32::try_from(self.pcurves.len()).unwrap();
            self.edges
                .push(([a[0], a[1], 0.0], [direction[0], direction[1], 0.0]));
            self.pcurves.push((a, direction));
            stream.coedge(edge, 1, pcurve, crate::test_support::exact::NONE);
        }
        stream.terminator();
    }

    fn finish(self, stream: &mut Stream) {
        for (origin, direction) in self.edges {
            stream.line_edge(origin, direction);
        }
        for (origin, direction) in self.pcurves {
            stream.line_pcurve(origin, direction);
        }
    }
}

fn two_region_plane() -> Stream {
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let mut loops = PlaneLoops::default();
    loops.square(&mut stream, [0.0, 0.0], 0.01, -2, false);
    loops.square(&mut stream, [0.02, 0.0], 0.01, -2, false);
    loops.square(&mut stream, [0.0225, 0.0025], 0.005, 0, true);
    loops.finish(&mut stream);
    stream
}

#[test]
fn exhausted_nesting_is_reported() {
    let (ir, losses, _) = emit_stream_with(two_region_plane(), Some(1));
    assert_eq!(ir.geometry.faces.len(), 1);
    assert!(losses
        .iter()
        .any(|note| note.code == PvzLossCode::ExactTopologyWorkExhausted.kind()));
}

fn serious_findings(ir: &CadIr) -> Vec<cadmpeg_ir::report::check::Finding> {
    let mut ir = ir.clone();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= Severity::Warning)
        .collect()
}

#[test]
fn edges_stored_once_per_use_become_shared_edges() {
    for reverse in [false, true] {
        let (ir, losses, _) =
            emit_edited(cube_stream(true, [false; 6], [false; 6]), None, |model| {
                crate::test_support::exact::split_shared_edges(model, reverse);
            });
        let geometry = &ir.geometry;
        assert_eq!(geometry.bodies[0].kind, BodyKind::Solid);
        assert_eq!(geometry.shells.len(), 1);
        assert_eq!((geometry.edges.len(), geometry.vertices.len()), (12, 8));
        assert!(geometry.edges.iter().all(|edge| edge.tolerance.is_some()));
        let findings = serious_findings(&ir);
        assert!(findings.is_empty(), "{findings:?}");
        assert!(losses
            .iter()
            .any(|note| note.code == PvzLossCode::ExactEdgeUsesMerged.kind()));
    }
}

/// Two cubes meet along one edge line, where four edge uses coincide.
#[test]
fn edge_uses_that_coincide_with_further_uses_are_paired_and_charged() {
    use crate::test_support::solids::{cube, polyhedron_stream, PlanarCarrier};

    let mut cubes = cube(|_| PlanarCarrier::Plane);
    let second = cubes.clone();
    let first = cubes.vertices.len();
    cubes.vertices.extend(
        second
            .vertices
            .iter()
            .map(|[x, y, z]| [x + CUBE_SIZE, y + CUBE_SIZE, *z]),
    );
    cubes.faces.extend(second.faces.into_iter().map(|mut face| {
        for corner in &mut face.outer {
            *corner += first;
        }
        face
    }));
    let (ir, losses, _) = emit_edited(polyhedron_stream(&cubes), None, |model| {
        crate::test_support::exact::split_shared_edges(model, false);
    });
    assert_eq!(ir.geometry.edges.len(), 24);
    assert!(losses
        .iter()
        .any(|note| note.code == PvzLossCode::ExactEdgePartnerAssumed.kind()));
}

/// A cube of half the size inside a cube, where the shell that `open` names
/// has an open boundary.
#[test]
fn an_open_shell_neither_holds_a_void_nor_is_one() {
    use crate::test_support::solids::{nested_cubes, polyhedron_stream};
    use std::collections::BTreeMap;

    let centre = [CUBE_SIZE / 2.0; 3];
    let cut_corner = |cut: usize| {
        let mut cubes = nested_cubes(&[1.0, 0.5]);
        let mut near = BTreeMap::new();
        for face in &mut cubes.faces {
            let Some(position) = face.outer.iter().position(|corner| *corner == cut) else {
                continue;
            };
            let count = face.outer.len();
            let points = [count - 1, 1].map(|step| {
                let neighbour = face.outer[(position + step) % count];
                *near.entry(neighbour).or_insert_with(|| {
                    let (from, to) = (cubes.vertices[cut], cubes.vertices[neighbour]);
                    cubes.vertices.push(std::array::from_fn(|axis| {
                        from[axis] + 0.1 * (to[axis] - from[axis])
                    }));
                    cubes.vertices.len() - 1
                })
            });
            face.outer.splice(position..=position, points);
        }
        polyhedron_stream(&cubes)
    };
    let edgeless = |model: &mut ExactModel| {
        let shared = model.loops[0].coedges[0].edge;
        for coedge in model.loops.iter_mut().flat_map(|it| &mut it.coedges) {
            if coedge.edge == shared {
                coedge.edge = None;
            }
        }
    };
    let cases = [
        ("outer corner", emit_stream(cut_corner(0))),
        ("inner corner", emit_stream(cut_corner(8))),
        (
            "outer edge",
            emit_edited(
                polyhedron_stream(&nested_cubes(&[1.0, 0.5])),
                None,
                edgeless,
            ),
        ),
    ];
    for (open, (ir, losses, _)) in cases {
        let geometry = &ir.geometry;
        let kinds: Vec<BodyKind> = geometry.bodies.iter().map(|body| body.kind).collect();
        assert_eq!(kinds, [BodyKind::Solid, BodyKind::Sheet], "{open}");
        assert!(
            losses
                .iter()
                .all(|note| note.code != PvzLossCode::ExactShellVoidAssumed.kind()),
            "{open}"
        );
        assert_eq!(geometry.faces.len(), 12);
        for face in &geometry.faces {
            let surface = geometry.surfaces.iter().find(|it| it.id == face.surface);
            let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) =
                surface.map(|surface| &surface.geometry)
            else {
                panic!("plane carrier");
            };
            let [x, y, z] = centre.map(|value| value * 1000.0);
            let height = plane.project(cadmpeg_ir::math::Point3::new(x, y, z)).1;
            let height = if face.sense == Sense::Forward {
                height
            } else {
                -height
            };
            assert!(height < 0.0, "{open}: {} turns inward", face.id);
        }
    }
}

#[test]
fn polyline_pcurve_carries_its_chord_deviation() {
    let (radius, segments) = (0.01, 8_u32);
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream
        .loop_record(-2)
        .coedge(0, 1, 0, crate::test_support::exact::NONE)
        .terminator();
    let circle = stream
        .payload()
        .u8(1)
        .u8(0)
        .scalars(&[0.0, 0.0, 0.0, radius, 0.0, 0.0, 0.0, radius, 0.0])
        .u8(0)
        .bytes();
    stream.record(crate::layout::token::EXACT_EDGE_CURVE, &circle);
    let points: Vec<f64> = (0..=segments)
        .flat_map(|step| {
            let angle = std::f64::consts::TAU * f64::from(step) / f64::from(segments);
            [radius * angle.cos(), radius * angle.sin()]
        })
        .collect();
    let polyline = stream
        .payload()
        .u8(7)
        .u8(0)
        .u32(segments + 1)
        .scalars(&points)
        .u8(0)
        .bytes();
    stream.record(crate::layout::token::EXACT_PCURVE, &polyline);
    let (ir, _, _) = emit_stream(stream);
    let sagitta_mm = radius * (1.0 - (std::f64::consts::PI / f64::from(segments)).cos()) * 1000.0;
    let fit = ir.geometry.pcurves[0].fit_tolerance().unwrap().get();
    assert!(
        fit >= sagitta_mm && fit <= 2.0 * sagitta_mm,
        "{fit} {sagitta_mm}"
    );
}

fn square_with_collapsed_corner(extent: f64) -> Stream {
    let size = 0.01;
    let corners = [[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]];
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream.loop_record(-2);
    for (edge, slot) in [0_u32, 1, 4, 2, 3].into_iter().zip(0_u32..) {
        stream.coedge(edge, 1, slot, crate::test_support::exact::NONE);
    }
    stream.terminator();
    let singular = stream.payload().u32(4).scalar(0.0).scalar(1.0).bytes();
    stream
        .record(crate::layout::token::EXACT_SINGULAR_USE, &singular)
        .terminator();
    for position in 0..4 {
        let (a, b): ([f64; 2], [f64; 2]) = (corners[position], corners[(position + 1) % 4]);
        stream.line_edge([a[0], a[1], 0.0], [b[0] - a[0], b[1] - a[1], 0.0]);
    }
    stream.line_edge([size, size, 0.0], [0.0; 3]);
    for position in [0, 1, 4, 2, 3] {
        if position == 4 {
            stream.line_pcurve(corners[2], [extent, 0.0]);
            continue;
        }
        let (a, b) = (corners[position], corners[(position + 1) % 4]);
        stream.line_pcurve(a, [b[0] - a[0], b[1] - a[1]]);
    }
    stream
}

#[test]
fn collapsed_singular_coedge_leaves_its_loop() {
    let (ir, losses, _) = emit_stream(square_with_collapsed_corner(0.0));
    assert_eq!(ir.geometry.coedges.len(), 4);
    assert_eq!(ir.geometry.edges.len(), 4);
    assert!(losses
        .iter()
        .any(|note| note.code == PvzLossCode::ExactCoedgeDegenerateOmitted.kind()));
    let (ir, losses, _) = emit_stream(square_with_collapsed_corner(1.0));
    assert_eq!(ir.geometry.coedges.len(), 5);
    assert!(!losses
        .iter()
        .any(|note| note.code == PvzLossCode::ExactCoedgeDegenerateOmitted.kind()));
}

fn torus_with_secondary_pcurves(major: f64, minor: f64) -> Stream {
    let mut stream = Stream::new(true);
    let payload = stream
        .payload()
        .u8(9)
        .u8(0)
        .u8(0)
        .scalars(&[0.0, 0.0, 0.0])
        .scalars(&[major, 0.0, 0.0, 0.0, major, 0.0, 0.0, 0.0, 1.0])
        .scalars(&[minor, 0.0, 0.0, 0.0, 0.0, minor, 0.0, -1.0, 0.0])
        .u8(4)
        .u8(0)
        .u8(0)
        .u8(0)
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(2)
        .u32(2)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.01, 0.0, 1.0])
        .scalars(&[0.01, 0.0, 0.0, 1.0, 0.01, 0.01, 0.0, 1.0])
        .bytes();
    stream.record(crate::layout::token::EXACT_SURFACE, &payload);
    stream
        .loop_record(-2)
        .coedge(0, 1, crate::test_support::exact::NONE, 0)
        .terminator();
    stream.line_edge([0.0; 3], [0.01, 0.0, 0.0]);
    stream.line_pcurve([0.0, 0.0], [1.0, 0.0]);
    stream
}

#[test]
fn spindle_torus_with_secondary_pcurves_is_written_as_its_bspline() {
    let has =
        |losses: &[LossNote], code: PvzLossCode| losses.iter().any(|note| note.code == code.kind());
    let (ir, losses, _) = emit_stream(torus_with_secondary_pcurves(0.004, 0.037));
    assert!(matches!(
        ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ));
    assert!(has(&losses, PvzLossCode::ExactSurfaceAsBspline));
    assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
    let (ir, losses, _) = emit_stream(torus_with_secondary_pcurves(0.05, 0.01));
    assert!(matches!(
        ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_))
    ));
    assert!(has(&losses, PvzLossCode::ExactSecondaryPcurveOmitted));
    assert!(ir.geometry.coedges[0].pcurves.is_empty());
}

#[test]
fn edgeless_plane_with_secondary_pcurves_is_written_as_its_bspline() {
    let mut stream = Stream::new(true);
    let payload = stream
        .payload()
        .u8(5)
        .u8(0)
        .u8(0)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
        .u8(4)
        .u8(0)
        .u8(0)
        .u8(0)
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(2)
        .u32(4)
        .scalars(&[0.0, 0.0, 1.0, 1.0])
        .u32(2)
        .u32(2)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.01, 0.0, 1.0])
        .scalars(&[0.01, 0.0, 0.0, 1.0, 0.01, 0.01, 0.0, 1.0])
        .bytes();
    stream.record(crate::layout::token::EXACT_SURFACE, &payload);
    stream
        .loop_record(-2)
        .coedge(
            crate::test_support::exact::NONE,
            1,
            crate::test_support::exact::NONE,
            0,
        )
        .terminator();
    stream.line_pcurve([0.0, 0.0], [1.0, 0.0]);
    let (ir, losses, _) = emit_stream(stream);
    assert!(matches!(
        ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ));
    assert!(reports(&losses, PvzLossCode::ExactSurfaceAsBspline));
    assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
}

fn reports(losses: &[LossNote], code: PvzLossCode) -> bool {
    losses.iter().any(|note| note.code == code.kind())
}

/// One square plane face of side 0.01 m whose loop has the coedges of
/// `positions` (0 to 3, counter-clockwise from the origin).
fn square_face(positions: &[usize]) -> Stream {
    let size = 0.01;
    let corners = [[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]];
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream.loop_record(-2);
    for (slot, _) in (0_u32..).zip(positions) {
        stream.coedge(slot, 1, slot, crate::test_support::exact::NONE);
    }
    stream.terminator();
    for position in positions {
        let (a, b) = (corners[*position], corners[(position + 1) % 4]);
        stream.line_edge([a[0], a[1], 0.0], [b[0] - a[0], b[1] - a[1], 0.0]);
    }
    for position in positions {
        let (a, b) = (corners[*position], corners[(position + 1) % 4]);
        stream.line_pcurve(a, [b[0] - a[0], b[1] - a[1]]);
    }
    stream
}

#[test]
fn undefined_surface_type_is_reported() {
    let mut stream = Stream::new(true);
    stream.record(crate::layout::token::EXACT_SURFACE, &[3, 0, 0, 7, 7, 7]);
    stream
        .loop_record(-2)
        .coedge(0, 1, 0, crate::test_support::exact::NONE)
        .terminator();
    stream.line_edge([0.0; 3], [0.01, 0.0, 0.0]);
    stream.line_pcurve([0.0, 0.0], [0.01, 0.0]);
    let (ir, losses, _) = emit_stream(stream);
    assert!(reports(&losses, PvzLossCode::ExactSurfaceUntyped));
    assert!(matches!(
        ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
}

#[test]
fn composite_edge_curve_is_reported() {
    let (ir, losses, _) = emit_edited(square_face(&[0, 1, 2, 3]), None, |model| {
        let last = model.edges.len() - 1;
        let member = model.edges[last].clone();
        model.edges.push(member);
        model.edges[last].geometry = CurveGeometry::Composite(vec![last + 1]);
    });
    assert!(reports(&losses, PvzLossCode::ExactCurveUntyped));
    assert_eq!(ir.geometry.curves.len(), 3);
}

#[test]
fn coedges_without_pcurves_are_reported() {
    let (ir, losses, _) = emit_edited(square_face(&[0, 1, 2, 3]), None, |model| {
        for coedge in &mut model.loops[0].coedges {
            coedge.pcurve = None;
        }
    });
    assert!(reports(&losses, PvzLossCode::ExactPcurveUntransferred));
    assert!(ir
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
}

#[test]
fn pcurve_ends_off_the_edge_are_admitted_by_the_face_tolerance() {
    let offset = 2.5 * crate::tolerance::ENDPOINT_TOLERANCE;
    let (ir, losses, _) = emit_edited(square_face(&[0, 1, 2, 3]), None, |model| {
        for pcurve in &mut model.pcurves {
            if let CurveGeometry::Line { origin, .. } = &mut pcurve.geometry {
                origin[1] += offset;
            }
        }
    });
    assert!(reports(&losses, PvzLossCode::ExactEndpointMismatch));
    let tolerance = ir.geometry.faces[0].tolerance.unwrap().get();
    assert!(tolerance >= offset * 1000.0, "{tolerance}");
}

#[test]
fn loop_that_does_not_close_is_reported() {
    let (_, losses, _) = emit_stream(square_face(&[0, 1, 2]));
    assert!(reports(&losses, PvzLossCode::ExactLoopOpen));
}

#[test]
fn face_side_of_an_open_sheet_is_a_gauge() {
    let (ir, losses, _) = emit_stream(square_face(&[0, 1, 2, 3]));
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert!(reports(&losses, PvzLossCode::ExactFaceSideGauge));
}

#[test]
fn unknown_head_bits_are_named_and_the_face_is_kept() {
    let mut stream = square_face(&[0, 1, 2, 3]);
    let surface = stream
        .payload()
        .u8(5)
        .u8(0x40)
        .u8(0x02)
        .scalars(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
        .u8(0)
        .bytes();
    let pcurve = stream
        .payload()
        .u8(5)
        .u8(0x10)
        .scalars(&[0.0, 0.01, 0.0, -0.01])
        .u8(0)
        .bytes();
    stream.replace_record(crate::layout::token::EXACT_SURFACE, 0, &surface);
    stream.replace_record(crate::layout::token::EXACT_PCURVE, 3, &pcurve);
    let (ir, losses, _) = emit_stream(stream);
    assert_eq!(ir.geometry.faces.len(), 1);
    let notes: Vec<&LossNote> = losses
        .iter()
        .filter(|note| note.code == PvzLossCode::ExactHeadBitsUnknown.kind())
        .collect();
    let [note] = notes.as_slice() else {
        panic!("one note: {losses:?}");
    };
    assert_eq!(note.count, Some(2));

    let (_, losses, _) = emit_stream(square_face(&[0, 1, 2, 3]));
    assert!(!reports(&losses, PvzLossCode::ExactHeadBitsUnknown));
}

/// The one note of `losses` that gives up a record.
fn given_up(losses: &[LossNote]) -> &LossNote {
    let notes: Vec<&LossNote> = losses
        .iter()
        .filter(|note| cadmpeg_ir::unknown::part::gives_up(&note.code))
        .collect();
    let [note] = notes.as_slice() else {
        panic!("one give-up: {losses:?}");
    };
    note
}

#[test]
fn a_face_with_an_undefined_loop_marker_opens_the_solid_and_is_named() {
    let mut stream = cube_stream(true, [false; 6], [false; 6]);
    stream.set_loop_marker(2, -1);
    let (ir, losses, bodies) = emit_stream(stream);
    let geometry = &ir.geometry;
    assert_eq!(bodies.len(), 1);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!((geometry.faces.len(), geometry.shells.len()), (5, 1));
    assert_eq!((geometry.edges.len(), geometry.coedges.len()), (12, 20));
    let note = given_up(&losses);
    assert_eq!(
        note.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(!reports(&losses, PvzLossCode::ExactFaceUnboundedOmitted));
    let findings = serious_findings(&ir);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn a_left_out_face_beside_a_closed_solid_leaves_the_solid_closed() {
    let mut stream = cube_and_sheet_stream(true);
    stream.set_loop_marker(6, -7);
    let (ir, losses, bodies) = emit_stream(stream);
    assert_eq!(bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!((ir.geometry.faces.len(), ir.geometry.edges.len()), (6, 12));
    assert!(cadmpeg_ir::unknown::part::gives_up(&given_up(&losses).code));
}

#[test]
fn a_member_whose_only_face_is_left_out_has_no_exact_body() {
    let mut stream = square_face(&[0, 1, 2, 3]);
    stream.set_loop_marker(0, -1);
    let (ir, losses, bodies) = emit_stream(stream);
    assert!(bodies.is_empty());
    assert!(ir.geometry.faces.is_empty() && ir.geometry.edges.is_empty());
    assert!(cadmpeg_ir::unknown::part::gives_up(&given_up(&losses).code));
    assert!(!reports(&losses, PvzLossCode::ExactFaceUnboundedOmitted));
}

#[test]
fn each_face_without_a_loop_is_named_with_its_surface() {
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream.cylinder(
        [0.0; 3],
        [0.01, 0.0, 0.0],
        [0.0, 0.01, 0.0],
        [0.0, 0.0, 1.0],
    );
    stream.singular_use(0, [0.0, 1.0]);
    stream.line_edge([0.0; 3], [0.01, 0.0, 0.0]);
    let (_, losses, bodies) = emit_stream(stream);
    assert!(bodies.is_empty());
    let [note] = losses.as_slice() else {
        panic!("one note: {losses:?}");
    };
    assert_eq!(note.code, PvzLossCode::ExactFaceUnboundedOmitted.kind());
    assert_eq!(note.count, Some(2));
}

/// The cube with record `index` of `tag` cut to its two head bytes.
fn cube_with_cut_record(tag: u8, index: usize) -> (CadIr, Vec<LossNote>) {
    let mut stream = cube_stream(true, [false; 6], [false; 6]);
    stream.replace_record(tag, index, &[5, 0]);
    let (ir, losses, bodies) = emit_stream(stream);
    let geometry = &ir.geometry;
    assert_eq!(bodies.len(), 1);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(
        (
            geometry.faces.len(),
            geometry.edges.len(),
            geometry.vertices.len(),
            geometry.coedges.len()
        ),
        (6, 12, 8, 24)
    );
    let note = given_up(&losses);
    assert_eq!(
        note.code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    (ir, losses)
}

#[test]
fn a_surface_record_that_does_not_read_costs_the_surface_of_its_face_only() {
    let (ir, losses) = cube_with_cut_record(crate::layout::token::EXACT_SURFACE, 2);
    let untyped = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
        .count();
    assert_eq!((ir.geometry.surfaces.len(), untyped), (6, 1));
    assert!(cadmpeg_ir::unknown::part::gives_up(&given_up(&losses).code));
}

#[test]
fn an_edge_record_that_does_not_read_costs_the_curve_of_its_edge_only() {
    let (ir, losses) = cube_with_cut_record(crate::layout::token::EXACT_EDGE_CURVE, 3);
    assert_eq!(ir.geometry.curves.len(), 11);
    assert!(cadmpeg_ir::unknown::part::gives_up(&given_up(&losses).code));
}

#[test]
fn a_pcurve_record_that_does_not_read_costs_the_pcurve_of_its_coedge_only() {
    let (ir, losses) = cube_with_cut_record(crate::layout::token::EXACT_PCURVE, 7);
    assert_eq!(ir.geometry.pcurves.len(), 23);
    let gauges: Vec<&LossNote> = losses
        .iter()
        .filter(|note| note.code == PvzLossCode::ExactFaceSideGauge.kind())
        .collect();
    assert_eq!(gauges.len(), 1, "{losses:?}");
    assert!(cadmpeg_ir::unknown::part::gives_up(&given_up(&losses).code));
}

/// Without an edge curve, the pcurve images place the vertices.
#[test]
fn vertices_without_an_edge_curve_lie_at_the_pcurve_images() {
    let undefined = |model: &mut ExactModel| {
        for edge in &mut model.edges {
            edge.geometry = CurveGeometry::Undefined { curve_type: 5 };
        }
    };
    let cube = || cube_stream(true, [false; 6], [false; 6]);
    let corners = |ir: &CadIr| {
        let mut corners: Vec<[i64; 3]> = ir
            .geometry
            .points
            .iter()
            .map(|point| {
                let point = point.position().get();
                [point.x, point.y, point.z].map(|value| {
                    cadmpeg_core::convert::truncate_f64_to_i64((value * 1000.0).round()).unwrap()
                })
            })
            .collect();
        corners.sort_unstable();
        corners
    };
    let (expected, _, _) = emit_stream(cube());
    let (ir, _, _) = emit_edited(cube(), None, undefined);
    assert_eq!(ir.geometry.points.len(), 8);
    assert_eq!(corners(&ir), corners(&expected));
}

/// A vertex that nothing places refuses the stream; it does not go to the
/// origin.
#[test]
fn a_vertex_without_a_position_refuses_the_stream() {
    let refused = try_emit(cube_stream(true, [false; 6], [false; 6]), None, |model| {
        for edge in &mut model.edges {
            edge.geometry = CurveGeometry::Undefined { curve_type: 5 };
        }
        for pcurve in &mut model.pcurves {
            pcurve.geometry = CurveGeometry::Undefined { curve_type: 5 };
        }
    });
    let Err(CodecError::NotImplemented(_)) = refused else {
        panic!("refused stream");
    };
}

#[test]
fn two_boxes_sharing_one_edge_form_a_solid() {
    let shift = |p: [f64; 3]| [p[0] + CUBE_SIZE, p[1] + CUBE_SIZE, p[2]];
    let (ir, _losses, body) =
        emit_edited(cube_stream(true, [false; 6], [false; 6]), None, |model| {
            let base_faces = model.faces.len();
            let base_loops = model.loops.len();
            let base_edges = model.edges.len();
            let base_pcurves = model.pcurves.len();
            // Find the vertical edge at (CUBE_SIZE, CUBE_SIZE, *).
            let shared = (0..base_edges)
                .find(|&i| match &model.edges[i].geometry {
                    CurveGeometry::Line { origin, direction } => {
                        let a = origin;
                        let b = [
                            origin[0] + direction[0],
                            origin[1] + direction[1],
                            origin[2] + direction[2],
                        ];
                        (a[0] - CUBE_SIZE).abs() < 1e-9
                            && (a[1] - CUBE_SIZE).abs() < 1e-9
                            && (b[0] - CUBE_SIZE).abs() < 1e-9
                            && (b[1] - CUBE_SIZE).abs() < 1e-9
                    }
                    _ => false,
                })
                .expect("shared corner edge");
            // Second cube corner at (0, 0, z) shifted by (CUBE_SIZE, CUBE_SIZE, 0) lands on `shared`.
            let match_shifted = (0..base_edges)
                .find(|&i| match &model.edges[i].geometry {
                    CurveGeometry::Line { origin, direction } => {
                        let a = origin;
                        let b = [
                            origin[0] + direction[0],
                            origin[1] + direction[1],
                            origin[2] + direction[2],
                        ];
                        a[0].abs() < 1e-9
                            && a[1].abs() < 1e-9
                            && b[0].abs() < 1e-9
                            && b[1].abs() < 1e-9
                    }
                    _ => false,
                })
                .expect("shifted corner edge");
            for i in 0..base_edges {
                let mut edge = model.edges[i].clone();
                if let CurveGeometry::Line { origin, .. } = &mut edge.geometry {
                    *origin = shift(*origin);
                }
                model.edges.push(edge);
            }
            for i in 0..base_pcurves {
                model.pcurves.push(model.pcurves[i].clone());
            }
            for i in 0..base_loops {
                let mut lp = model.loops[i].clone();
                lp.face += base_faces;
                for coedge in &mut lp.coedges {
                    if let Some(edge) = &mut coedge.edge {
                        *edge = if *edge == match_shifted {
                            shared
                        } else {
                            *edge + base_edges
                        };
                    }
                    if let Some(pcurve) = &mut coedge.pcurve {
                        *pcurve += base_pcurves;
                    }
                }
                model.loops.push(lp);
            }
            for i in 0..base_faces {
                let mut face = model.faces[i].clone();
                if let crate::brep::model::SurfaceGeometry::Plane { origin, .. } =
                    &mut face.surface.geometry
                {
                    *origin = shift(*origin);
                }
                for lp in &mut face.loops {
                    *lp += base_loops;
                }
                model.faces.push(face);
            }
        });
    assert_eq!(body.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
}

#[test]
fn a_non_finite_edge_interval_leaves_the_edge_unbounded() {
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    stream
        .loop_record(-2)
        .coedge(0, 1, 0, crate::test_support::exact::NONE)
        .terminator();
    let circle = stream
        .payload()
        .u8(1)
        .u8(0x08)
        .scalars(&[
            0.0,
            0.0,
            0.0,
            0.01,
            0.0,
            0.0,
            0.0,
            0.01,
            0.0,
            0.0,
            f64::INFINITY,
        ])
        .u8(0)
        .bytes();
    stream.record(crate::layout::token::EXACT_EDGE_CURVE, &circle);
    stream.line_pcurve([0.0, 0.0], [0.01, 0.0]);
    let (ir, _, _) = emit_stream(stream);
    assert_eq!(ir.geometry.edges.len(), 1);
    assert!(matches!(
        ir.geometry.edges[0].carrier,
        cadmpeg_ir::topology::EdgeCarrier::Curve(_)
    ));
}

#[test]
fn sample_step_handles_empty_boundary_and_usize_max() {
    assert_eq!(super::sample_step(0, 16), 1);
    assert_eq!(super::sample_step(1, 16), 1);
    assert_eq!(super::sample_step(16, 16), 1);
    assert_eq!(super::sample_step(17, 16), 2);
    assert_eq!(
        super::sample_step(usize::MAX, 16),
        (usize::MAX - 1) / 16 + 1
    );
}
