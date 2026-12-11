// SPDX-License-Identifier: Apache-2.0
//! Severity of carriers that are not written: a construction-only carrier is
//! Info, a carrier whose absence changes the shape is not.

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::{StepSchema, StepWriteOptions};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::{loss::LossNote, Severity};
use cadmpeg_ir::topology::{CoedgeUseCurve, ParameterInterval};
use cadmpeg_ir::CadIr;

const LOCAL: &str = "test:model:curve#coedge-local";

fn written(ir: &CadIr) -> Vec<LossNote> {
    write_step(
        ir,
        &mut Vec::new(),
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .unwrap()
    .losses
}

/// A cube whose first coedge holds a local curve that no edge names.
fn cube_with_coedge_local_curve() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let id = CurveId::mint(LOCAL).unwrap();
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
    ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
        curve: id,
        parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    ir
}

fn charged<'a>(losses: &'a [LossNote], code: StepLossCode) -> Vec<&'a LossNote> {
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
