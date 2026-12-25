// SPDX-License-Identifier: Apache-2.0
//! Severity of carriers that are not written: a construction-only carrier is
//! Info, a carrier whose absence changes the shape is not.

use std::f64::consts::TAU;

use crate::loss::StepLossCode;
use crate::test_support::exchange::written_step;
use crate::StepSchema;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    OffsetSurfaceConstruction, SubsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::{loss::LossNote, Severity};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{CoedgeUseCurve, IncreasingParameterInterval, ParameterInterval};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, SourceObjectAssociation};

const LOCAL: &str = "test:model:curve#coedge-local";
const SENTINEL: &str = "test:model:curve#unbounded-line";

fn written(ir: &CadIr) -> Vec<LossNote> {
    written_step(ir, StepSchema::Ap214).1.losses
}

fn push_line(ir: &mut CadIr, id: &str) -> CurveId {
    let id = CurveId::mint(id).unwrap();
    ir.geometry.curves.push(Curve {
        id: id.clone(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
            ),
        )),
    });
    id
}

/// A cube whose first coedge holds a local curve that no edge names.
fn cube_with_coedge_local_curve() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let id = push_line(&mut ir, LOCAL);
    ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
        curve: id,
        parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    ir
}

fn charged(losses: &[LossNote], code: StepLossCode) -> Vec<&LossNote> {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind() && loss.message.contains(LOCAL))
        .collect()
}

/// A tolerant coedge's own curve is construction-only when its edge is
/// written on the edge's curve.
#[test]
fn a_coedge_local_curve_of_a_written_edge_is_construction_only() {
    let losses = written(&cube_with_coedge_local_curve());
    let construction = charged(&losses, StepLossCode::GeometryConstructionCarrierNotWritten);
    assert_eq!(construction.len(), 1, "{losses:?}");
    assert_eq!(construction[0].severity, Severity::Info);
    assert!(charged(&losses, StepLossCode::GeometryCarrierNotWritten).is_empty());
}

/// An edge with no curve is left out of its loop, so its coedge's local curve
/// stands for geometry that the file lacks.
#[test]
fn a_coedge_local_curve_of_an_omitted_edge_stays_a_warning() {
    let mut ir = cube_with_coedge_local_curve();
    let edge = ir.geometry.coedges[0].edge.clone();
    ir.geometry
        .edges
        .iter_mut()
        .find(|candidate| candidate.id == edge)
        .unwrap()
        .set_curve(None)
        .unwrap();
    let losses = written(&ir);
    let unwritten = charged(&losses, StepLossCode::GeometryCarrierNotWritten);
    assert_eq!(unwritten.len(), 1, "{losses:?}");
    assert_eq!(unwritten[0].severity, Severity::Warning);
    assert!(charged(&losses, StepLossCode::GeometryConstructionCarrierNotWritten).is_empty());
}

/// A cube plus one construction line that no edge names, storing the given
/// parameter interval.
fn cube_with_unused_line(parameter_range: [f64; 2]) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.geometry.curves.push(Curve {
        id: CurveId::mint(SENTINEL).unwrap(),
        parameter_range: Some(IncreasingParameterInterval::new(parameter_range).unwrap()),
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
            ),
        )),
    });
    ir
}

fn written_text(ir: &CadIr) -> String {
    written_step(ir, StepSchema::Ap214).0
}

/// A stored interval that is a sentinel for an unbounded carrier (CATIA
/// writes +-1e7 for its infinite lines) is not trimmed to: the trim would be
/// a 10 000 km edge that readers take literally.
#[test]
fn a_construction_line_with_a_sentinel_interval_is_left_out() {
    let ir = cube_with_unused_line([-1.0e7, 1.0e7]);
    let losses = written(&ir);
    assert!(
        losses.iter().any(|loss| loss.code == StepLossCode::GeometryCarrierNotWritten.kind()
            && loss.message.contains(SENTINEL)),
        "{losses:?}"
    );
    let sentinel = written_text(&ir);
    let bounded = written_text(&cube_with_unused_line([0.0, 5.0]));
    assert!(bounded.contains("TRIMMED_CURVE"), "{bounded}");
    assert_eq!(
        sentinel.matches("TRIMMED_CURVE").count() + 1,
        bounded.matches("TRIMMED_CURVE").count()
    );
}

/// A carrier that an edge also names is not construction-only.
#[test]
fn a_coedge_local_curve_that_an_edge_names_is_not_construction_only() {
    let mut ir = cube_with_coedge_local_curve();
    let edge = ir.geometry.coedges[0].edge.clone();
    let id = CurveId::mint(LOCAL).unwrap();
    ir.geometry
        .edges
        .iter_mut()
        .find(|candidate| candidate.id == edge)
        .unwrap()
        .set_curve(Some(id))
        .unwrap();
    let losses = written(&ir);
    assert!(charged(&losses, StepLossCode::GeometryConstructionCarrierNotWritten).is_empty());
}

const FIRST: &str = "test:model:curve#ruled-first";
const SECOND: &str = "test:model:curve#ruled-second";
const SUPPORT: &str = "test:model:surface#support";

/// Attaches a construction that STEP has no entity for, so the owner is
/// written from its solved carrier.
fn construct(ir: &mut CadIr, owner: &SurfaceId, definition: ProceduralSurfaceDefinition) {
    let id = format!(
        "test:model:procedural_surface#{}",
        ir.geometry.procedural_surfaces.len()
    );
    ir.geometry
        .add_procedural_surface(
            owner,
            ProceduralSurface::new(ProceduralSurfaceId::mint(id).unwrap(), definition, None),
        )
        .unwrap();
}

fn ruled(ir: &mut CadIr) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Ruled {
        first: push_line(ir, FIRST),
        second: push_line(ir, SECOND),
        cache: None,
    }
}

fn extended_offset(support: SurfaceId) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Offset(
        OffsetSurfaceConstruction::neutral(support, FiniteReal::new(1.0).unwrap())
            .with_linear_support_extension(true),
    )
}

/// A surface that no face uses, with the solved plane of the first cube face.
fn push_support(ir: &mut CadIr, geometry: Option<SurfaceGeometry>) -> SurfaceId {
    let id = SurfaceId::mint(SUPPORT).unwrap();
    let geometry = geometry.unwrap_or_else(|| ir.geometry.surfaces[0].geometry.clone());
    ir.geometry.surfaces.push(Surface {
        id: id.clone(),
        geometry,
        source_object: None,
    });
    id
}

/// Exactly one of the two carrier losses names `id`, at the expected severity.
fn assert_carrier(losses: &[LossNote], id: &str, construction_only: bool) {
    let quoted = format!("'{id}'");
    let named: Vec<_> = losses
        .iter()
        .filter(|loss| {
            (loss.code == StepLossCode::GeometryCarrierNotWritten.kind()
                || loss.code == StepLossCode::GeometryConstructionCarrierNotWritten.kind())
                && loss.message.contains(&quoted)
        })
        .map(|loss| loss.severity)
        .collect();
    let expected = if construction_only {
        Severity::Info
    } else {
        Severity::Warning
    };
    assert_eq!(named, [expected], "{id}: {losses:?}");
}

#[test]
fn curves_of_a_surface_written_from_its_solved_carrier_are_construction_only() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let definition = ruled(&mut ir);
    construct(&mut ir, &owner, definition);
    let losses = written(&ir);
    assert_carrier(&losses, FIRST, true);
    assert_carrier(&losses, SECOND, true);
}

#[test]
fn a_support_of_a_surface_written_from_its_solved_carrier_is_construction_only() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let support = push_support(&mut ir, None);
    construct(&mut ir, &owner, extended_offset(support));
    assert_carrier(&written(&ir), SUPPORT, true);
}

/// The support has its own construction and no solved carrier. It and its
/// curves construct the face surface only.
#[test]
fn inputs_of_a_construction_only_surface_are_construction_only() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let construction = ProceduralSurfaceId::mint("test:model:procedural_surface#inner").unwrap();
    let definition = ruled(&mut ir);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    let support = push_support(
        &mut ir,
        Some(SurfaceGeometry::Procedural {
            construction,
            cache: None,
        }),
    );
    construct(&mut ir, &owner, extended_offset(support));
    let losses = written(&ir);
    assert_carrier(&losses, SUPPORT, true);
    assert_carrier(&losses, FIRST, true);
    assert_carrier(&losses, SECOND, true);
}

fn shear() -> Transform {
    Transform::affine([
        [1.0, 0.5, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

/// A sheared replica has no STEP entity, so the edge curve that owns it is
/// written from its solved carrier.
fn cube_with_a_curve_shared_by_two_constructions() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let definition = ruled(&mut ir);
    construct(&mut ir, &owner, definition);
    let edge_curve = ir.geometry.edges[0].curve().unwrap().clone();
    ir.geometry
        .add_procedural_curve(
            &edge_curve,
            ProceduralCurve::new(
                "test:model:procedural_curve#replica".try_into().unwrap(),
                ProceduralCurveDefinition::Replica {
                    source: CurveId::mint(FIRST).unwrap(),
                    transform: shear(),
                },
            ),
        )
        .unwrap();
    ir
}

#[test]
fn a_curve_of_a_written_curve_and_a_written_surface_is_construction_only() {
    let losses = written(&cube_with_a_curve_shared_by_two_constructions());
    assert_carrier(&losses, FIRST, true);
}

/// A geometric set member has no face instance, and its surface is written.
#[test]
fn a_support_of_a_geometric_set_member_is_construction_only() {
    use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};
    let mut ir = CadIr::empty();
    let owner = SurfaceId::mint("test:model:surface#member").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Solved(crate::test_support::curve_bounded::unit_square_patch()),
        source_object: None,
    });
    let support = push_support(
        &mut ir,
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: None,
        })),
    );
    construct(
        &mut ir,
        &owner,
        ProceduralSurfaceDefinition::Subset(
            SubsetSurfaceConstruction::try_new(support, [[0.0, 1.0], [0.0, 1.0]], None, None, None)
                .unwrap(),
        ),
    );
    let shell = ShellId::mint("test:model:shell#member").unwrap();
    let region = RegionId::mint("test:model:region#member").unwrap();
    let body = BodyId::mint("test:model:body#member").unwrap();
    ir.geometry.faces.push(Face {
        id: FaceId::mint("test:model:face#member").unwrap(),
        shell: shell.clone(),
        surface: owner,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell]));
    ir.geometry.bodies.push(Body {
        id: body,
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    assert_carrier(&written(&ir), SUPPORT, true);
}

/// Takes the curve from one edge of the first face, which leaves the face out
/// after its surface is emitted.
fn omit_first_face(ir: &mut CadIr) {
    let face = ir.geometry.faces[0].id.clone();
    let face_loop = ir
        .geometry
        .loops
        .iter()
        .find(|candidate| candidate.face == face)
        .unwrap();
    let coedge = face_loop.coedges()[0].clone();
    let edge = ir
        .geometry
        .coedges
        .iter()
        .find(|candidate| candidate.id == coedge)
        .unwrap()
        .edge
        .clone();
    ir.geometry
        .edges
        .iter_mut()
        .find(|candidate| candidate.id == edge)
        .unwrap()
        .set_curve(None)
        .unwrap();
}

/// The face is left out after its surface is emitted, because one of its
/// edges has no curve.
#[test]
fn curves_of_a_surface_whose_face_is_omitted_stay_a_warning() {
    let mut ir = cube_with_a_curve_shared_by_two_constructions();
    let surface = ir.geometry.faces[0].surface.clone();
    omit_first_face(&mut ir);
    assert_eq!(
        ir.geometry
            .faces
            .iter()
            .filter(|face| face.surface == surface)
            .count(),
        1
    );
    let losses = written(&ir);
    assert_carrier(&losses, FIRST, false);
    assert_carrier(&losses, SECOND, false);
}

/// Circles that bound a ruled surface the writer samples.
fn push_circle(ir: &mut CadIr, id: &str, z: f64, radius: f64) -> CurveId {
    let id = CurveId::mint(id).unwrap();
    ir.geometry.curves.push(Curve {
        id: id.clone(),
        parameter_range: IncreasingParameterInterval::new([0.0, TAU]),
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
    });
    id
}

fn ruled_circles(ir: &mut CadIr) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Ruled {
        first: push_circle(ir, FIRST, 0.0, 10.0),
        second: push_circle(ir, SECOND, 10.0, 5.0),
        cache: None,
    }
}

/// A surface that has no solved carrier, so the writer samples it.
fn push_unsolved_ruled(ir: &mut CadIr) -> SurfaceId {
    let construction = ProceduralSurfaceId::mint("test:model:procedural_surface#bare").unwrap();
    let definition = ruled_circles(ir);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    push_support(
        ir,
        Some(SurfaceGeometry::Procedural {
            construction,
            cache: None,
        }),
    )
}

/// The curves bound a surface that the file states only as a fit of them.
fn assert_sampled_inputs_stay_a_warning(ir: &CadIr) {
    let losses = written(ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == StepLossCode::ProceduralSampledToBspline.kind()),
        "{losses:?}"
    );
    assert_carrier(&losses, FIRST, false);
    assert_carrier(&losses, SECOND, false);
}

#[test]
fn curves_of_a_sampled_surface_without_a_solved_carrier_stay_a_warning() {
    let mut ir = CadIr::empty();
    push_unsolved_ruled(&mut ir);
    assert_sampled_inputs_stay_a_warning(&ir);
}

/// A STEP trim of the sampled surface is written from its own construction.
#[test]
fn curves_of_a_sampled_support_of_a_written_trim_stay_a_warning() {
    let plane = cadmpeg_ir::examples::unit_cube().unwrap().geometry.surfaces[0]
        .geometry
        .clone();
    let mut ir = CadIr::empty();
    let support = push_unsolved_ruled(&mut ir);
    let owner = SurfaceId::mint("test:model:surface#trim").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: plane,
        source_object: None,
    });
    construct(
        &mut ir,
        &owner,
        ProceduralSurfaceDefinition::Subset(
            SubsetSurfaceConstruction::try_new(support, [[0.0, 1.0], [0.0, 1.0]], None, None, None)
                .unwrap(),
        ),
    );
    assert_sampled_inputs_stay_a_warning(&ir);
}

/// A solved carrier that STEP has no surface for is not what is written.
#[test]
fn curves_of_a_surface_with_an_unsupported_solved_carrier_stay_a_warning() {
    let mut ir = CadIr::empty();
    let owner = push_support(
        &mut ir,
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: None,
        })),
    );
    let definition = ruled_circles(&mut ir);
    construct(&mut ir, &owner, definition);
    assert_sampled_inputs_stay_a_warning(&ir);
}

/// A sheared replica with no solved carrier is written as a fit of its source.
#[test]
fn a_source_of_a_sampled_curve_stays_a_warning() {
    let mut ir = CadIr::empty();
    let source = push_line(&mut ir, FIRST);
    let construction = ProceduralCurve::new(
        "test:model:procedural_curve#replica".try_into().unwrap(),
        ProceduralCurveDefinition::Replica {
            source,
            transform: shear(),
        },
    );
    ir.geometry.curves.push(Curve {
        id: CurveId::mint("test:model:curve#sheared").unwrap(),
        parameter_range: IncreasingParameterInterval::new([0.0, 1.0]),
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction: construction.id.clone(),
            cache: None,
        },
    });
    ir.geometry.procedural_curves.push(construction);
    let losses = written(&ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == StepLossCode::ProceduralSampledToBspline.kind()),
        "{losses:?}"
    );
    assert_carrier(&losses, FIRST, false);
}

/// A surface that no face uses, written as a member of a geometric set.
#[test]
fn curves_of_a_standalone_surface_are_construction_only() {
    let mut ir = CadIr::empty();
    let plane = cadmpeg_ir::examples::unit_cube().unwrap().geometry.surfaces[0]
        .geometry
        .clone();
    let owner = push_support(&mut ir, Some(plane));
    let definition = ruled(&mut ir);
    construct(&mut ir, &owner, definition);
    let losses = written(&ir);
    assert_carrier(&losses, FIRST, true);
    assert_carrier(&losses, SECOND, true);
}

/// A cube whose first face is a trim of a surface that no face uses, which has
/// its own construction.
fn cube_with_a_trimmed_support() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let support = push_support(&mut ir, None);
    let definition = ruled(&mut ir);
    construct(&mut ir, &support, definition);
    construct(
        &mut ir,
        &owner,
        ProceduralSurfaceDefinition::Subset(
            SubsetSurfaceConstruction::try_new(support, [[0.0, 1.0], [0.0, 1.0]], None, None, None)
                .unwrap(),
        ),
    );
    ir
}

#[test]
fn curves_of_a_support_of_a_written_trim_are_construction_only() {
    let losses = written(&cube_with_a_trimmed_support());
    assert_carrier(&losses, FIRST, true);
    assert_carrier(&losses, SECOND, true);
}

/// The support is emitted for a face that is then left out, so nothing written
/// uses it.
#[test]
fn curves_of_a_support_of_an_omitted_face_stay_a_warning() {
    let mut ir = cube_with_a_trimmed_support();
    omit_first_face(&mut ir);
    let losses = written(&ir);
    assert_carrier(&losses, FIRST, false);
    assert_carrier(&losses, SECOND, false);
}

fn independent() -> SourceObjectAssociation {
    SourceObjectAssociation {
        format: cadmpeg_ir::codec_id!("fcstd"),
        geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Independent),
        object_id: cadmpeg_core::nonblank_literal!("authored"),
        instance_path: Vec::new(),
    }
}

/// An independent surface is authored geometry, whatever else it constructs.
#[test]
fn an_independent_support_that_is_not_written_stays_a_warning() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let support = push_support(
        &mut ir,
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: None,
        })),
    );
    ir.geometry.surfaces.last_mut().unwrap().source_object = Some(independent());
    construct(&mut ir, &owner, extended_offset(support));
    assert_carrier(&written(&ir), SUPPORT, false);
}

#[test]
fn an_independent_source_of_a_curve_that_is_not_written_stays_a_warning() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let source = CurveId::mint(FIRST).unwrap();
    ir.geometry.curves.push(Curve {
        id: source.clone(),
        parameter_range: None,
        source_object: Some(independent()),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    });
    let edge_curve = ir.geometry.edges[0].curve().unwrap().clone();
    ir.geometry
        .add_procedural_curve(
            &edge_curve,
            ProceduralCurve::new(
                "test:model:procedural_curve#replica".try_into().unwrap(),
                ProceduralCurveDefinition::Replica {
                    source,
                    transform: shear(),
                },
            ),
        )
        .unwrap();
    assert_carrier(&written(&ir), FIRST, false);
}

/// The support is also the surface of a face that is left out.
#[test]
fn a_support_that_a_face_names_stays_a_warning() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let support = ir.geometry.faces[1].surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == support)
        .unwrap()
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    construct(&mut ir, &owner, extended_offset(support.clone()));
    assert_carrier(&written(&ir), support.as_str(), false);
}

/// The curve is also the local curve of a coedge whose edge is left out. The
/// coedge is on a face that shares no edge with the face of the surface, so the
/// surface stays written.
#[test]
fn a_curve_that_a_coedge_of_an_omitted_edge_holds_stays_a_warning() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let owner = ir.geometry.faces[0].surface.clone();
    let face = ir.geometry.faces[0].id.clone();
    let loop_id = ir
        .geometry
        .loops
        .iter()
        .find(|candidate| candidate.face == face)
        .unwrap()
        .id
        .clone();
    let owner_edges: Vec<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.owner_loop == loop_id)
        .map(|coedge| coedge.edge.clone())
        .collect();
    let index = ir
        .geometry
        .coedges
        .iter()
        .position(|coedge| !owner_edges.contains(&coedge.edge))
        .unwrap();
    let edge = ir.geometry.coedges[index].edge.clone();
    let local = push_line(&mut ir, LOCAL);
    ir.geometry.coedges[index].use_curve = Some(CoedgeUseCurve {
        curve: local.clone(),
        parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    let second = push_line(&mut ir, SECOND);
    construct(
        &mut ir,
        &owner,
        ProceduralSurfaceDefinition::Ruled {
            first: local,
            second,
            cache: None,
        },
    );
    ir.geometry
        .edges
        .iter_mut()
        .find(|candidate| candidate.id == edge)
        .unwrap()
        .set_curve(None)
        .unwrap();
    let losses = written(&ir);
    assert_carrier(&losses, SECOND, true);
    assert_carrier(&losses, LOCAL, false);
}
