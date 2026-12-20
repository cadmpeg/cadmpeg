// SPDX-License-Identifier: Apache-2.0
//! STEP writer handling of a face that encloses no area.

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::{CoedgeId, EdgeId, FaceId, LoopId, PcurveId, ShellId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse,
    Sense, Shell,
};
use cadmpeg_ir::CadIr;

use crate::export::write_step;
use crate::{StepSchema, StepWriteOptions};

const ZERO_AREA: &str = "step/topology.face-zero-area-omitted";

fn line_pcurve(id: &str, u: f64) -> Pcurve {
    Pcurve {
        id: PcurveId::mint(id).unwrap(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                PcurveNurbsPoles::Polynomial {
                    points: vec![Point2::new(u, 0.0), Point2::new(u, 1.0)],
                },
                false,
            )
            .unwrap(),
        },
        metadata: PcurveMetadata::default(),
    }
}

/// Adds a seam edge on the first edge of a [`unit_cube`] loop and two
/// coedges of it in `loop_id`, forward on the pcurve line `u = 0` and
/// reversed on the line `u = reversed_u` in its own record.
fn seam_ring(source: &mut CadIr, loop_id: &LoopId, reversed_u: f64) -> Vec<CoedgeId> {
    let first = source
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.coedges().len() >= 3)
        .expect("unit cube has an edge loop")
        .coedges()[0]
        .clone();
    let line = {
        let coedge = source
            .geometry
            .coedges
            .iter()
            .find(|coedge| coedge.id == first)
            .unwrap();
        source
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap()
            .clone()
    };
    let seam = EdgeId::mint("test:model:edge#seam").unwrap();
    let ends = line.ends.as_ref().unwrap();
    source.geometry.edges.push(Edge {
        id: seam.clone(),
        carrier: EdgeCarrier::unbounded(line.curve().cloned()),
        ends: Some(EdgeEnds::new(ends.start.clone(), ends.end.clone())),
        tolerance: None,
    });
    let forward = line_pcurve("test:model:pcurve#forward", 0.0);
    let reversed = line_pcurve("test:model:pcurve#reversed", reversed_u);
    let up = CoedgeId::mint("test:model:coedge#up").unwrap();
    let down = CoedgeId::mint("test:model:coedge#down").unwrap();
    for (id, next, sense, pcurve) in [
        (&up, &down, Sense::Forward, &forward.id),
        (&down, &up, Sense::Reversed, &reversed.id),
    ] {
        source.geometry.coedges.push(Coedge {
            id: id.clone(),
            owner_loop: loop_id.clone(),
            edge: seam.clone(),
            radial_next: next.clone(),
            sense,
            use_curve: None,
            pcurves: vec![PcurveUse {
                pcurve: pcurve.clone(),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
            }],
        });
    }
    source.geometry.pcurves.extend([forward, reversed]);
    vec![up, down]
}

/// [`unit_cube`] with one face's loop replaced by a [`seam_ring`].
fn cube_with_a_seam_face(reversed_u: f64) -> CadIr {
    let mut source = unit_cube().expect("unit cube fixture is admitted");
    let loop_index = source
        .geometry
        .loops
        .iter()
        .position(|loop_| loop_.coedges().len() >= 3)
        .expect("unit cube has an edge loop");
    let loop_id = source.geometry.loops[loop_index].id.clone();
    let ring = seam_ring(&mut source, &loop_id, reversed_u);
    source.geometry.loops[loop_index]
        .replace_ring(ring, Vec::new())
        .expect("the seam ring is valid");
    source
}

/// [`unit_cube`] with a second shell in its region whose one face is bounded
/// by a [`seam_ring`] with two equal pcurves.
fn cube_with_a_zero_area_shell() -> CadIr {
    let mut source = unit_cube().expect("unit cube fixture is admitted");
    let shell_id = ShellId::mint("test:model:shell#zero-area").unwrap();
    let face_id = FaceId::mint("test:model:face#zero-area").unwrap();
    let loop_id = LoopId::mint("test:model:loop#zero-area").unwrap();
    let region = &mut source.geometry.regions[0];
    region.push_shell(shell_id.clone());
    let region_id = region.id.clone();
    source.geometry.shells.push(Shell::with_members(
        shell_id.clone(),
        region_id,
        Vec::new(),
        Vec::new(),
    ));
    let surface = source.geometry.faces[0].surface.clone();
    let ring = seam_ring(&mut source, &loop_id, 0.0);
    source.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap()),
    });
    source.geometry.faces.push(Face {
        id: face_id,
        shell: shell_id,
        surface,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![loop_id]),
        non_boundary_wires: Vec::new(),
        name: None,
        color: None,
        tolerance: None,
    });
    source
}

fn written(source: &CadIr) -> (usize, Vec<String>, String) {
    let mut bytes = Vec::new();
    let report = write_step(
        source,
        &mut bytes,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .expect("the cube writes");
    let text = String::from_utf8(bytes).expect("STEP is UTF-8");
    (
        text.matches("ADVANCED_FACE(").count(),
        report
            .losses
            .iter()
            .map(|loss| loss.code.to_string())
            .collect(),
        text,
    )
}

/// A seam edge used forward and reversed on two equal pcurves runs out and
/// back on one (u, v) line: the face encloses no area and is left out.
#[test]
fn writer_omits_a_face_whose_seam_loop_has_two_equal_pcurves() {
    let (plain, _, _) = written(&unit_cube().expect("unit cube fixture is admitted"));
    let (faces, losses, _) = written(&cube_with_a_seam_face(0.0));
    assert_eq!(faces, plain - 1);
    assert!(losses.contains(&ZERO_AREA.to_owned()), "{losses:?}");
}

/// A seam whose two pcurves differ bounds a band, and its face is kept.
#[test]
fn writer_keeps_a_face_whose_seam_loop_has_two_different_pcurves() {
    let (plain, _, _) = written(&unit_cube().expect("unit cube fixture is admitted"));
    let (faces, losses, _) = written(&cube_with_a_seam_face(1.0));
    assert_eq!(faces, plain);
    assert!(!losses.contains(&ZERO_AREA.to_owned()), "{losses:?}");
}

/// A shell whose only face encloses no area is left out with that face:
/// the region keeps its solid, with no void-shell or wire-recovery loss.
#[test]
fn writer_leaves_out_a_shell_of_only_a_zero_area_face() {
    let (plain, _, plain_text) = written(&unit_cube().expect("unit cube fixture is admitted"));
    let (faces, losses, text) = written(&cube_with_a_zero_area_shell());
    assert_eq!(faces, plain);
    assert!(losses.contains(&ZERO_AREA.to_owned()), "{losses:?}");
    for code in [
        "step/topology.shell-omitted-unclassified-face",
        "step/topology.region-omitted-void-shell",
        "step/topology.region-edges-recovered",
        "step/topology.region-solid-reduced-to-sheet",
    ] {
        assert!(!losses.contains(&code.to_owned()), "{losses:?}");
    }
    assert_eq!(
        text.matches("MANIFOLD_SOLID_BREP(").count(),
        plain_text.matches("MANIFOLD_SOLID_BREP(").count()
    );
}
