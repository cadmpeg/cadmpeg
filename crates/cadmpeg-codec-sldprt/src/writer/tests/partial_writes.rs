// SPDX-License-Identifier: Apache-2.0
//! A body or a mesh the target cannot hold costs no other body or mesh.

use super::{loss, plan_losses};
use crate::design_read::configurations::Configuration;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::ir::encode_decode;
use crate::test_support::parasolid::{owned_triangle, triangle_body, triangle_sheet};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::geometry::analytic::{ConeSurface, ParabolaCurve};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::pcurve::{CirclePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{BlendSurfacePayload, LinearSweepSurfaceConstruction};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, CoedgeId, CurveId, PcurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, NonNegativeLength, PositiveReal};
use cadmpeg_ir::scalar::{DirectedParameterRange, ParameterInterval};
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{radial_rings, BodyKind, CoedgeUseCurve, PcurveUse};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::solids::source_less_cube;

const FIRST_MESH: &str = "other:model:tessellation#first";
const SECOND_MESH: &str = "other:model:tessellation#second";

fn state_use_curve(ir: &mut CadIr, geometry: Option<CurveGeometry>) -> CurveId {
    let coedge = &mut ir.geometry.coedges[0];
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .unwrap();
    let mut curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .unwrap()
        .clone();
    curve.id = mint::<CurveId>("other:model:curve#use");
    if let Some(geometry) = geometry {
        curve.geometry = geometry;
    }
    coedge.pcurves.clear();
    coedge.use_curve = Some(CoedgeUseCurve {
        curve: curve.id.clone(),
        parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    let id = curve.id.clone();
    ir.geometry.curves.push(curve);
    id
}

fn two_sheets(apart: f64) -> CadIr {
    let source = triangle_sheet(&[owned_triangle(0, 700, 0.0), owned_triangle(200, 701, apart)])
        .stream_body();
    let mut ir = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(sldprt_with_body(&source)),
            &DecodeOptions::default(),
        )
        .unwrap()
        .into_parts()
        .0;
    ir.source = None;
    ir.native = cadmpeg_ir::Native::default();
    assert_eq!(ir.geometry.bodies.len(), 2);
    ir
}

fn parabola() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ))
}

fn cone_on(surface: &SurfaceGeometry, ratio: f64) -> SurfaceGeometry {
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.solved() else {
        panic!("a plane");
    };
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(ConeSurface::new(
        plane.origin(),
        *plane.frame(),
        NonNegativeLength::new(1.0).unwrap(),
        PositiveReal::new(ratio).unwrap(),
        Angle::new(0.3).unwrap(),
    )))
}

fn state_blend(ir: &mut CadIr, support: SurfaceGeometry, spine: CurveGeometry) {
    let [first, second] = [0, 1].map(|face| ir.geometry.faces[face].surface.clone());
    let support_id = mint::<SurfaceId>("other:model:surface#support");
    let spine_id = mint::<CurveId>("other:model:curve#spine");
    let construction = mint::<ProceduralSurfaceId>("other:model:blend#0");
    let side = |surface: &SurfaceId| {
        Some(BlendSupport {
            surface: surface.clone(),
            reversed: false,
        })
    };
    let blend = BlendSurfacePayload::try_new(
        [side(&second), side(&support_id)],
        Some(spine_id.clone()),
        BlendRadiusLaw::constant(1.0).unwrap(),
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    let surfaces = &mut ir.geometry.surfaces;
    let blended = surfaces
        .iter_mut()
        .find(|surface| surface.id == first)
        .unwrap();
    blended.geometry = SurfaceGeometry::Procedural {
        construction,
        cache: blended.geometry.solved().cloned(),
    };
    surfaces.push(Surface::new(support_id, support));
    ir.geometry.curves.push(Curve::new(spine_id, spine));
    ir.finalize();
}

fn cube_with_two_meshes() -> CadIr {
    let mut ir = source_less_cube();
    for id in [FIRST_MESH, SECOND_MESH] {
        let mesh = TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        };
        ir.model
            .tessellations
            .push(Tessellation::new(id.try_into().unwrap(), mesh, Vec::new()).unwrap());
    }
    ir
}

#[test]
fn a_body_keeps_the_local_curve_of_its_coedge_when_another_body_is_left_out() {
    let mut ir = source_less_cube();
    state_use_curve(&mut ir, None);
    let mut wire = ir.geometry.bodies[0].clone();
    wire.id = mint::<BodyId>("other:model:body#wire");
    wire.kind = BodyKind::Wire;
    ir.geometry.bodies.push(wire);
    let losses = plan_losses(&ir);
    let bodies = loss(&losses, "writer.bodies-omitted").unwrap();
    assert!(
        bodies.message.contains("other:model:body#wire")
            && !bodies
                .message
                .contains(&format!("{} (", ir.geometry.bodies[0].id.as_str())),
        "{}",
        bodies.message
    );
    let decoded = encode_decode(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
    assert!(decoded
        .geometry
        .coedges
        .iter()
        .any(|coedge| coedge.use_curve.is_some()));
}

#[test]
fn bodies_without_faces_push_out_no_body_with_faces() {
    for kind in [BodyKind::Wire, BodyKind::Solid] {
        let mut ir = source_less_cube();
        let cube = ir.geometry.bodies[0].clone();
        let bare = ["first", "second"].map(|name| {
            let mut body = cube.clone();
            body.id = mint::<BodyId>(&format!("other:model:body#{name}"));
            body.kind = kind;
            body
        });
        ir.geometry.bodies.splice(0..0, bare);
        let losses = plan_losses(&ir);
        let message = &loss(&losses, "writer.bodies-omitted").unwrap().message;
        assert!(
            message.starts_with("2 body or bodies")
                && !message.contains(&format!("{} (", cube.id.as_str())),
            "{message}"
        );
        assert_eq!(encode_decode(&ir).geometry.faces.len(), 6);
    }
}

#[test]
fn a_local_curve_the_encoder_cannot_write_leaves_out_only_its_body() {
    let mut ir = two_sheets(10.0);
    let curve = state_use_curve(&mut ir, Some(parabola()));
    let losses = plan_losses(&ir);
    let bodies = loss(&losses, "writer.bodies-omitted").unwrap();
    assert!(
        bodies.message.starts_with("1 body or bodies") && bodies.message.contains(curve.as_str()),
        "{}",
        bodies.message
    );
    assert_eq!(encode_decode(&ir).geometry.bodies.len(), 1);
}

#[test]
fn a_construction_carrier_the_encoder_cannot_write_leaves_out_no_body() {
    let cube = source_less_cube();
    let plane = &cube.geometry.surfaces[0].geometry;
    let line = &cube.geometry.curves[0].geometry;
    for (ratio, spine) in [(1.0, line.clone()), (0.5, line.clone()), (1.0, parabola())] {
        let mut ir = cube.clone();
        state_blend(&mut ir, cone_on(plane, ratio), spine);
        assert_eq!(encode_decode(&ir).geometry.faces.len(), 6);
    }
}

fn sheets_beside_a_sweep(writable: bool) -> CadIr {
    let mut ir = two_sheets(10.0);
    let [first, second] = [0, 1].map(|face| ir.geometry.faces[face].surface.clone());
    let mut directrix = ir.geometry.curves[0].clone();
    directrix.id = mint::<CurveId>("other:model:curve#directrix");
    let construction = mint::<ProceduralSurfaceId>("other:model:sweep#0");
    let sweep =
        LinearSweepSurfaceConstruction::try_new(directrix.id.clone(), Vector3::new(0.3, 0.5, 0.8))
            .unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::LinearSweep(sweep),
        None,
    ));
    ir.geometry.curves.push(directrix);
    for surface in &mut ir.geometry.surfaces {
        if surface.id == second {
            surface.geometry = SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            };
        } else if surface.id == first && !writable {
            surface.geometry = cone_on(&surface.geometry, 0.5);
        }
    }
    ir.finalize();
    ir
}

#[test]
fn a_body_on_a_sweep_keeps_the_swept_curve_when_another_body_is_left_out() {
    for (writable, bodies) in [(true, 2), (false, 1)] {
        let ir = sheets_beside_a_sweep(writable);
        let decoded = encode_decode(&ir);
        assert_eq!(decoded.geometry.bodies.len(), bodies, "{writable}");
        assert_eq!(decoded.geometry.faces.len(), bodies, "{writable}");
    }
}

#[test]
fn a_body_that_shares_its_edges_with_a_body_that_is_left_out_is_written() {
    let mut ir = two_sheets(0.0);
    let geometry = &mut ir.geometry;
    let [kept, moved] = [0, 1].map(|at| geometry.loops[at].coedges().to_vec());
    for (kept, moved) in kept.iter().zip(&moved) {
        let edge_of = |id: &CoedgeId| {
            let coedge = geometry.coedges.iter().find(|coedge| coedge.id == *id);
            coedge.unwrap().edge.clone()
        };
        let edge = edge_of(kept);
        let coedge = geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id == *moved);
        coedge.unwrap().edge = edge;
    }
    let used = geometry
        .coedges
        .iter()
        .map(|coedge| coedge.edge.clone())
        .collect::<Vec<_>>();
    geometry.edges.retain(|edge| used.contains(&edge.id));
    radial_rings::link(&mut geometry.coedges);
    let face = &geometry.loops[0].face;
    let face = geometry.faces.iter().find(|row| row.id == *face).unwrap();
    let surface = geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == face.surface)
        .unwrap();
    surface.geometry = cone_on(&surface.geometry, 0.5);
    ir.finalize();
    assert_eq!(encode_decode(&ir).geometry.bodies.len(), 1);
}

#[test]
fn a_mesh_the_display_list_cannot_hold_is_left_out_and_the_others_are_written() {
    let mut ir = cube_with_two_meshes();
    ir.model.tessellations[0]
        .edit_vertices(|vertex| {
            vertex.x = f64::MAX;
            Ok(())
        })
        .unwrap();
    let losses = plan_losses(&ir);
    let left_out = loss(&losses, "value.unwritable").unwrap();
    assert!(
        left_out.message.contains(FIRST_MESH) && !left_out.message.contains(SECOND_MESH),
        "{}",
        left_out.message
    );
    assert_eq!(encode_decode(&ir).model.tessellations.len(), 1);
}

#[test]
fn an_edge_on_an_offset_without_a_solved_form_is_written_as_a_fitted_curve() {
    let mut ir = source_less_cube();
    let curve = cadmpeg_test_support::cacheless::state_first_edge_as_an_offset(&mut ir);
    let losses = plan_losses(&ir);
    let fitted = losses
        .iter()
        .find(|loss| loss.code == crate::loss::SldprtLossCode::WriterEdgeCurvesFitted.kind())
        .unwrap_or_else(|| panic!("{losses:#?}"));
    assert!(fitted.message.contains(curve.as_str()), "{fitted:?}");
    let back = encode_decode(&ir);
    assert_eq!(back.geometry.faces.len(), 6);
    assert!(back
        .geometry
        .edges
        .iter()
        .all(|edge| edge.curve().is_some()));
}

#[test]
fn a_mesh_without_triangles_hides_no_mesh_behind_it() {
    let mut ir = cube_with_two_meshes();
    let empty = TessellationMesh::List {
        vertices: vec![Point3::new(0.0, 0.0, 0.0)],
        triangles: Vec::new(),
    };
    ir.model.tessellations[0] =
        Tessellation::new(FIRST_MESH.try_into().unwrap(), empty, Vec::new()).unwrap();
    let losses = plan_losses(&ir);
    let left_out = loss(&losses, "value.unwritable").map(|loss| loss.message.as_str());
    assert!(
        left_out.is_some_and(|text| text.contains(FIRST_MESH) && !text.contains(SECOND_MESH)),
        "{left_out:?}"
    );
    let decoded = encode_decode(&ir);
    assert_eq!(decoded.model.tessellations.len(), 1);
    assert_eq!(decoded.model.tessellations[0].triangle_count(), 1);
}

#[test]
fn a_failure_that_names_no_record_leaves_out_only_the_body_that_causes_it() {
    let ir = two_sheets(10.0);
    let [kept, failing] = [0, 1].map(|at| ir.geometry.bodies[at].id.clone());
    let encoded = crate::writer::body_drop::encode_without_unwritable_bodies(&ir, None, |trial| {
        if trial.geometry.bodies.iter().any(|body| body.id == failing) {
            return Err(cadmpeg_core::CodecError::malformed("the node count overflows").into());
        }
        Ok(trial.geometry.bodies.len())
    })
    .unwrap();
    assert_eq!(encoded.partitions, 1);
    assert_eq!(encoded.reduced.unwrap().geometry.bodies[0].id, kept);
    let [loss] = encoded.losses.as_slice() else {
        panic!("one loss: {:?}", encoded.losses);
    };
    assert!(loss.message.contains(failing.as_str()) && !loss.message.contains(kept.as_str()));
}

#[test]
fn a_body_that_is_left_out_takes_its_construction_along() {
    let ir = sheets_beside_a_sweep(true);
    let plane = |ir: &CadIr| {
        ir.geometry.faces.iter().find_map(|face| {
            let surface = ir
                .geometry
                .surfaces
                .iter()
                .find(|row| row.id == face.surface)?;
            surface.geometry.solved().map(|_| face.id.clone())
        })
    };
    let face = plane(&ir).unwrap();
    for body in &ir.geometry.bodies {
        let subset = crate::writer::body_subset(&ir, std::slice::from_ref(&body.id)).unwrap();
        let on_plane = subset.geometry.faces.iter().any(|row| row.id == face);
        assert_eq!(
            subset.geometry.procedural_surfaces.len(),
            usize::from(!on_plane),
            "{}",
            body.id
        );
    }
}

/// The writer regenerates the B-rep of a document it has no partition for.
#[test]
fn a_generated_partition_reports_its_omissions_beside_an_opaque_curve() {
    let source = sldprt_with_body(&triangle_body());
    let decoded =
        crate::SldprtCodec.decode(&mut std::io::Cursor::new(source), &DecodeOptions::default());
    let mut ir = decoded.unwrap().ir().clone();
    let omitted = "writer.coedge-pcurve-uses-omitted";
    assert!(loss(&plan_losses(&ir), omitted).is_some());
    ir.geometry.curves.push(Curve::new(
        mint::<CurveId>("other:model:curve#opaque"),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
    ir.finalize();
    assert!(loss(&plan_losses(&ir), omitted).is_some());
}

#[test]
fn bodies_that_refusals_name_are_left_out_in_one_further_encode() {
    let source = triangle_sheet(&[
        owned_triangle(0, 700, 0.0),
        owned_triangle(200, 701, 10.0),
        owned_triangle(400, 702, 20.0),
        owned_triangle(600, 703, 30.0),
    ])
    .stream_body();
    let mut ir = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(sldprt_with_body(&source)),
            &DecodeOptions::default(),
        )
        .unwrap()
        .into_parts()
        .0;
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(bodies.len(), 4);
    let owners = ir.geometry.body_owners();
    let surface_of = |body: &BodyId| {
        let faces = owners.of_faces(&ir.geometry.faces);
        let face = ir
            .geometry
            .faces
            .iter()
            .find(|face| faces[&face.id] == body);
        face.unwrap().surface.clone()
    };
    let cones = [surface_of(&bodies[1]), surface_of(&bodies[3])];
    for surface in &mut ir.geometry.surfaces {
        if cones.contains(&surface.id) {
            surface.geometry = cone_on(&surface.geometry, 0.5);
        }
    }
    ir.geometry.bodies[2].kind = BodyKind::Wire;
    // Each partition holds one body that encodes and one that is refused.
    let configurations = [[0, 1], [2, 3]]
        .into_iter()
        .zip(0..)
        .map(|(members, index)| Configuration {
            id: mint::<ConfigurationId>(&format!("other:model:configuration#{index}")),
            ordinal: index,
            active: index == 0,
            source_index: Some(index),
            name: None,
            material: None,
            properties: std::collections::BTreeMap::default(),
            bodies: Some(
                members
                    .map(|at| bodies[at].clone())
                    .into_iter()
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap(),
            ),
            native_ref: None,
        })
        .collect::<Vec<_>>();
    let encodes = std::cell::Cell::new(0);
    let encoded = crate::writer::body_drop::encode_without_unwritable_bodies(&ir, None, |trial| {
        encodes.set(encodes.get() + 1);
        crate::writer::generated_partitions(
            trial,
            &configurations,
            cadmpeg_parasolid::precision::DEFAULT_LINEAR_RESOLUTION,
        )
    })
    .unwrap();
    assert_eq!(encodes.get(), 2);
    let kept = encoded.reduced.unwrap().geometry.bodies;
    assert_eq!(
        kept.iter().map(|body| &body.id).collect::<Vec<_>>(),
        [&bodies[0]]
    );
    let [loss] = encoded.losses.as_slice() else {
        panic!("one loss: {:?}", encoded.losses);
    };
    assert!(loss.message.starts_with("3 body or bodies"));
    for body in &bodies[1..] {
        assert!(loss.message.contains(body.as_str()), "{}", loss.message);
    }
}

/// One sheet alone holds the shared circle within the arcs of a conic, and the
/// other does too; the extent of both does not.
#[test]
fn a_shared_conic_pcurve_too_long_for_both_bodies_leaves_out_only_one() {
    let mut ir = two_sheets(0.0);
    let geometry = &mut ir.geometry;
    let pcurve = mint::<PcurveId>("other:model:pcurve#shared");
    let [first, second] = [0, 1].map(|at| geometry.loops[at].coedges()[0].clone());
    let (center, x_axis, y_axis, radius) = {
        let coedge = geometry.coedges.iter().find(|row| row.id == first).unwrap();
        let edge = geometry.edges.iter().find(|row| row.id == coedge.edge);
        let ends = edge.unwrap().ends.as_ref().unwrap();
        let ends = coedge.sense.along([&ends.start, &ends.end]);
        let face = &geometry.loops[0].face;
        let face = geometry.faces.iter().find(|row| row.id == *face).unwrap();
        let surface = geometry.surfaces.iter().find(|row| row.id == face.surface);
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.unwrap().geometry.solved() else {
            panic!("a plane");
        };
        let [start, end] = ends.map(|id| {
            let vertex = geometry.vertices.iter().find(|row| row.id == *id).unwrap();
            let point = geometry.points.iter().find(|row| row.id == vertex.point);
            let point = point.unwrap().position().get();
            plane.project_direction(point.vector_from(plane.origin().get()))
        });
        let center = Point2::new(f64::midpoint(start.u, end.u), f64::midpoint(start.v, end.v));
        let radius = (start.u - center.u).hypot(start.v - center.v);
        let x_axis = Point2::new((start.u - center.u) / radius, (start.v - center.v) / radius);
        (center, x_axis, Point2::new(-x_axis.v, x_axis.u), radius)
    };
    let circle = CirclePcurve::try_new(center, x_axis, y_axis, radius).unwrap();
    geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Circle(circle),
        metadata: PcurveMetadata::default(),
    });
    let half = std::f64::consts::PI;
    for (coedge, turns) in [(first, 0.0), (second, 4.0)] {
        let coedge = geometry.coedges.iter_mut().find(|row| row.id == coedge);
        coedge.unwrap().pcurves = vec![PcurveUse {
            parameter_range: Some(
                DirectedParameterRange::new([turns * half, (turns + 1.0) * half]).unwrap(),
            ),
            ..PcurveUse::new(pcurve.clone())
        }];
    }
    ir.finalize();
    let bodies = [0, 1].map(|at| ir.geometry.bodies[at].id.clone());
    let losses = plan_losses(&ir);
    let omitted = &loss(&losses, "writer.bodies-omitted").unwrap().message;
    assert!(
        omitted.starts_with("1 body or bodies")
            && omitted.contains(bodies[1].as_str())
            && !omitted.contains(&format!("{} (", bodies[0].as_str())),
        "{omitted}"
    );
}
