// SPDX-License-Identifier: Apache-2.0
//! A body the target cannot hold costs no other body.

use super::{loss, plan_losses};
use crate::test_support::container::sldprt_with_body;
use crate::test_support::ir::encode_decode;
use crate::test_support::parasolid::{owned_triangle, triangle_sheet};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::analytic::ParabolaCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{BodyKind, CoedgeUseCurve, ParameterInterval};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::source_less_cube;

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
    let source = triangle_sheet(&[owned_triangle(0, 700, 0.0), owned_triangle(200, 701, 10.0)])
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
    let parabola = ParabolaCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    let curve = state_use_curve(
        &mut ir,
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
            parabola,
        ))),
    );
    let losses = plan_losses(&ir);
    let bodies = loss(&losses, "writer.bodies-omitted").unwrap();
    assert!(
        bodies.message.starts_with("1 body or bodies") && bodies.message.contains(curve.as_str()),
        "{}",
        bodies.message
    );
    assert_eq!(encode_decode(&ir).geometry.bodies.len(), 1);
}
