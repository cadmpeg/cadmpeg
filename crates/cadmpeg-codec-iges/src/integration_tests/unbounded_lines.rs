// SPDX-License-Identifier: Apache-2.0
//! Free lines that state no parameter range, written as the unbounded Type
//! 110 Form 2 and read back.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;
use crate::test_support::plan_at;
use crate::{IgesCodec, IgesVersion};

/// Bound on the error of a coordinate or direction component that crosses
/// an IGES real and back, per unit of the larger of its magnitude and 1.
const ROUND_TRIP: f64 = 1.0e-12;

/// A document whose one record is the free line through `(10, -20, 30)`
/// along `(1, 2, 2) / 3`, with no parameter range.
fn free_line() -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        id: CurveId::try_from("test:model:curve#line").expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::new(
                FinitePoint3::new(Point3::new(10.0, -20.0, 30.0)).expect("a finite origin"),
                UnitVector3::normalized(Vector3::new(1.0, 2.0, 2.0)).expect("a direction"),
            ),
        )),
        parameter_range: None,
        source_object: None,
    });
    ir
}

fn write(ir: &CadIr, version: IgesVersion) -> (Vec<u8>, Vec<LossNote>) {
    let plan = plan_at(version, ir, None).expect("plan the line");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write the line");
    (output, report.losses)
}

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() <= ROUND_TRIP * left.abs().max(right.abs()).max(1.0)
}

#[test]
fn a_free_line_without_a_range_reads_back_unbounded() {
    let (output, losses) = write(&free_line(), IgesVersion::V5_3);
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind()),
        "{losses:?}"
    );
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written line");
    let [curve] = decoded.ir().geometry.curves.as_slice() else {
        panic!("one curve: {:?}", decoded.ir().geometry.curves);
    };
    assert_eq!(curve.parameter_range, None);
    assert!(decoded.ir().geometry.edges.is_empty());
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry else {
        panic!("a line: {curve:?}");
    };
    let origin = line.origin().get();
    let direction = line.direction();
    let direction = direction.as_raw();
    assert!(close(origin.x, 10.0) && close(origin.y, -20.0) && close(origin.z, 30.0));
    assert!(
        close(direction.x, 1.0 / 3.0)
            && close(direction.y, 2.0 / 3.0)
            && close(direction.z, 2.0 / 3.0),
        "{direction:?}"
    );
}

/// IGES 4.0 defines Type 110 Form 0 only, so the line stays out and is named.
#[test]
fn iges_4_0_keeps_a_free_line_without_a_range_out() {
    let (_, losses) = write(&free_line(), IgesVersion::V4_0);
    let omitted: Vec<&str> = losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(omitted.len(), 1, "{losses:?}");
    assert!(
        omitted[0].contains("Type 110 Form 2"),
        "{omitted:?}"
    );
}
