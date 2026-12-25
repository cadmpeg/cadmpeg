// SPDX-License-Identifier: Apache-2.0
//! A body or a mesh the target cannot hold costs no other body or mesh.

use super::{loss, plan_losses};
use crate::test_support::container::sldprt_with_body;
use crate::test_support::ir::encode_decode;
use crate::test_support::parasolid::{owned_triangle, triangle_sheet};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::analytic::{ConeSurface, ParabolaCurve};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{BlendSurfacePayload, LinearSweepSurfaceConstruction};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, CoedgeId, CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, NonNegativeLength, PositiveReal};
use cadmpeg_ir::tessellation::{ColorAddressing, MeshColors, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{radial_rings, BodyKind, CoedgeUseCurve, Color, ParameterInterval};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::source_less_cube;

const FIRST_MESH: &str = "other:model:tessellation#first";
const SECOND_MESH: &str = "other:model:tessellation#second";

/// Gives the first coedge of `ir` a local curve in place of parameter-space
/// curves: a copy of its edge curve, with `geometry` where stated.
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
    curve.id = CurveId::mint("other:model:curve#use").unwrap();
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

/// Two sheet bodies of one triangle each, `apart` from each other.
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

/// A curve that the encoder has no record for.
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

/// A cone on the frame of the plane `surface`. The encoder has a record for it
/// only at a `ratio` of one.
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

/// Puts the first face of `ir` on a blend that has a solved surface. The second
/// support and the spine lie on no face and no edge.
fn state_blend(ir: &mut CadIr, support: SurfaceGeometry, spine: CurveGeometry) {
    let [first, second] = [0, 1].map(|face| ir.geometry.faces[face].surface.clone());
    let support_id = SurfaceId::mint("other:model:surface#support").unwrap();
    let spine_id = CurveId::mint("other:model:curve#spine").unwrap();
    let construction = ProceduralSurfaceId::mint("other:model:blend#0").unwrap();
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
    surfaces.push(Surface {
        id: support_id,
        geometry: support,
        source_object: None,
    });
    ir.geometry.curves.push(Curve {
        id: spine_id,
        parameter_range: None,
        geometry: spine,
        source_object: None,
    });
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
    wire.id = BodyId::mint("other:model:body#wire").unwrap();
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

/// The encoder writes a face on a blend from its solved surface, so a support
/// or a spine that it has no record for costs no body.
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

/// Two sheet bodies. The second lies on a sweep that has no solved surface, and
/// only the sweep names the swept curve. The first lies on a cone that the
/// encoder has a record for where `writable`.
fn sheets_beside_a_sweep(writable: bool) -> CadIr {
    let mut ir = two_sheets(10.0);
    let [first, second] = [0, 1].map(|face| ir.geometry.faces[face].surface.clone());
    let mut directrix = ir.geometry.curves[0].clone();
    directrix.id = CurveId::mint("other:model:curve#directrix").unwrap();
    let construction = ProceduralSurfaceId::mint("other:model:sweep#0").unwrap();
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
fn a_mesh_with_stored_colours_is_written_without_them_and_they_are_named() {
    let mut ir = cube_with_two_meshes();
    let colors = MeshColors {
        addressing: ColorAddressing::Triangle,
        values: vec![Color::new(1.0, 0.0, 0.0, 1.0).unwrap()],
    };
    let mesh = ir.model.tessellations.remove(0);
    ir.model
        .tessellations
        .push(mesh.with_colors(Some(colors)).unwrap());
    let losses = plan_losses(&ir);
    assert!(
        losses.iter().any(
            |loss| loss.code.local_code() == "writer.tessellation-metadata-omitted"
                && loss
                    .message
                    .starts_with("1 tessellation colour set record(s)")
        ),
        "{losses:#?}"
    );
    assert_eq!(encode_decode(&ir).model.tessellations.len(), 2);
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
