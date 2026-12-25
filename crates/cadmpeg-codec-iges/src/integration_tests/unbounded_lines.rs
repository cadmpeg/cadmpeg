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
use crate::test_support::test_curves_and_surfaces::line_file;
use crate::{IgesCodec, IgesVersion};

const ROUND_TRIP: f64 = 1.0e-12;

fn free_line_at(origin: Point3, direction: Vector3) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        id: CurveId::try_from("test:model:curve#line").expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(origin).expect("a finite origin"),
            UnitVector3::normalized(direction).expect("a direction"),
        ))),
        parameter_range: None,
        source_object: None,
    });
    ir
}

fn free_line() -> CadIr {
    free_line_at(Point3::new(10.0, -20.0, 30.0), Vector3::new(1.0, 2.0, 2.0))
}

fn read_line(output: Vec<u8>) -> (Point3, Vector3, CadIr) {
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written line");
    let ir = decoded.ir().clone();
    let [curve] = ir.geometry.curves.as_slice() else {
        panic!("one curve: {:?}", decoded.report().losses);
    };
    assert_eq!(curve.parameter_range, None);
    assert!(ir.geometry.edges.is_empty());
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry else {
        panic!("a line: {curve:?}");
    };
    (line.origin().get(), *line.direction().as_raw(), ir)
}

fn line_form(ir: &CadIr) -> i64 {
    let records = &ir
        .native
        .namespace_any("iges")
        .expect("IGES records")
        .arenas()["entities"];
    let [record] = records.as_slice() else {
        panic!("one entity: {records:?}");
    };
    record
        .field("form")
        .and_then(|value| value.as_i64())
        .expect("a form")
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
    for version in [IgesVersion::V5_1, IgesVersion::V5_2, IgesVersion::V5_3] {
        let (output, losses) = write(&free_line(), version);
        assert!(
            !losses
                .iter()
                .any(|loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind()),
            "{version:?}: {losses:?}"
        );
        let (origin, direction, ir) = read_line(output);
        assert_eq!(line_form(&ir), 2);
        assert!(close(origin.x, 10.0) && close(origin.y, -20.0) && close(origin.z, 30.0));
        assert!(
            close(direction.x, 1.0 / 3.0)
                && close(direction.y, 2.0 / 3.0)
                && close(direction.z, 2.0 / 3.0),
            "{version:?}: {direction:?}"
        );
    }
}

#[test]
fn a_free_line_far_from_the_origin_keeps_its_direction() {
    let (output, _) = write(
        &free_line_at(Point3::new(1.0e15, 0.0, 0.0), Vector3::new(0.6, 0.8, 0.0)),
        IgesVersion::V5_3,
    );
    let (origin, direction, _) = read_line(output);
    assert!(close(origin.x, 1.0e15) && close(origin.y, 0.0) && close(origin.z, 0.0));
    assert!(
        close(direction.x, 0.6) && close(direction.y, 0.8) && close(direction.z, 0.0),
        "{direction:?}"
    );
}

#[test]
fn an_iges_line_without_a_range_keeps_its_form() {
    for form in [1, 2] {
        let source = IgesCodec
            .decode(&mut Cursor::new(line_file(form)), &DecodeOptions::default())
            .expect("decode the source line");
        let (output, _) = write(source.ir(), IgesVersion::V5_3);
        let (_, _, ir) = read_line(output);
        assert_eq!(line_form(&ir), form);
    }
}

/// A line whose step overflows has no second point that states its
/// direction, so it stays out and is named.
#[test]
fn a_line_whose_points_do_not_state_its_direction_stays_out() {
    let (_, losses) = write(
        &free_line_at(Point3::new(1.0e308, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        IgesVersion::V5_3,
    );
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind())
            .count(),
        1,
        "{losses:?}"
    );
}

#[test]
fn the_line_of_a_segment_is_not_written_unbounded() {
    let mut source = IgesCodec
        .decode(&mut Cursor::new(line_file(0)), &DecodeOptions::default())
        .expect("decode the source segment")
        .ir()
        .clone();
    source.geometry.bodies.clear();
    source.geometry.regions.clear();
    source.geometry.shells.clear();
    source.geometry.edges.clear();
    source.geometry.vertices.clear();
    source.geometry.points.clear();
    let (output, _) = write(&source, IgesVersion::V5_3);
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written file");
    let forms: Vec<i64> = decoded
        .ir()
        .native
        .namespace_any("iges")
        .and_then(|namespace| namespace.arenas().get("entities"))
        .into_iter()
        .flatten()
        .filter(|record| record.field("entity_type").and_then(|value| value.as_i64()) == Some(110))
        .filter_map(|record| record.field("form").and_then(|value| value.as_i64()))
        .collect();
    assert!(forms.iter().all(|form| *form == 0), "{forms:?}");
}

#[test]
fn iges_4_0_and_5_0_keep_a_free_line_without_a_range_out() {
    for version in [IgesVersion::V4_0, IgesVersion::V5_0] {
        let (_, losses) = write(&free_line(), version);
        let omitted: Vec<&str> = losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind())
            .map(|loss| loss.message.as_str())
            .collect();
        assert_eq!(omitted.len(), 1, "{version:?}: {losses:?}");
        assert!(omitted[0].contains("Type 110 Form 2"), "{omitted:?}");
    }
}
