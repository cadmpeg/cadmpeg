// SPDX-License-Identifier: Apache-2.0
//! Legacy constraint values that do not read.

use cadmpeg_ir::design::ops::sketch::SketchRelation;

use super::{controller_row, decode_tables_with_page_size, CTRL_SQL};
use crate::loss::Shapr3dLossCode;
use crate::test_support::{Field, TableData};

#[test]
fn a_legacy_constraint_reports_the_value_that_it_cannot_read() {
    let tables = |sql: &'static str, name: &'static str, row: Vec<Field<'static>>| {
        decode_tables_with_page_size(
            16_384,
            &[
                TableData {
                    name: "SketchControllers",
                    sql: CTRL_SQL,
                    without_rowid: false,
                    rows: vec![controller_row(1, Field::Blob(b"sk1"), "Legacy", 0, 0.0)],
                },
                TableData {
                    name: "SketchCurves",
                    sql: "CREATE TABLE SketchCurves(CurveID BLOB PRIMARY KEY, SketchID BLOB, CurveType INT)",
                    without_rowid: false,
                    rows: vec![
                        (1, vec![Field::Blob(b"l1"), Field::Blob(b"sk1"), Field::Int(0)]),
                        (2, vec![Field::Blob(b"l2"), Field::Blob(b"sk1"), Field::Int(0)]),
                    ],
                },
                TableData {
                    name: "ConstraintPoints",
                    sql: "CREATE TABLE ConstraintPoints(PointID BLOB PRIMARY KEY, SketchID BLOB, XPosition DOUBLE, YPosition DOUBLE, Type INT)",
                    without_rowid: false,
                    rows: vec![
                        (1, vec![Field::Blob(b"p0"), Field::Blob(b"sk1"), Field::Float(0.0), Field::Float(0.0), Field::Int(0)]),
                        (2, vec![Field::Blob(b"p1"), Field::Blob(b"sk1"), Field::Float(0.01), Field::Float(0.0), Field::Int(0)]),
                        (3, vec![Field::Blob(b"p2"), Field::Blob(b"sk1"), Field::Float(0.0), Field::Float(0.01), Field::Int(0)]),
                    ],
                },
                TableData {
                    name: "SketchLines",
                    sql: "CREATE TABLE SketchLines(LineID BLOB PRIMARY KEY, StartPointID BLOB, EndPointID BLOB)",
                    without_rowid: false,
                    rows: vec![
                        (1, vec![Field::Blob(b"l1"), Field::Blob(b"p0"), Field::Blob(b"p1")]),
                        (2, vec![Field::Blob(b"l2"), Field::Blob(b"p0"), Field::Blob(b"p2")]),
                    ],
                },
                TableData {
                    name,
                    sql,
                    without_rowid: false,
                    rows: vec![(1, row)],
                },
            ],
        )
    };
    let charged = |decoded: &cadmpeg_ir::codec::DecodeResult, code: Shapr3dLossCode| {
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| code.matches(loss))
    };

    let tangent = tables(
        "CREATE TABLE ConstraintTangentSplineOnCurve(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Curve1ID BLOB, Curve2ID BLOB, PointID BLOB)",
        "ConstraintTangentSplineOnCurve",
        vec![Field::Blob(b"ts"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"l2"), Field::Blob(b"nope")],
    );
    assert_eq!(tangent.ir().design.sketch_constraints.len(), 1);
    assert!(charged(&tangent, Shapr3dLossCode::SketchRowUnreadable));

    let distance = tables(
        "CREATE TABLE ConstraintDistanceBetweenPoints(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, PointID1 BLOB, PointID2 BLOB, Distance DOUBLE, TypeOfConstraint INT)",
        "ConstraintDistanceBetweenPoints",
        vec![Field::Blob(b"d"), Field::Blob(b"sk1"), Field::Blob(b"p1"), Field::Blob(b"p2"), Field::Float(0.01), Field::Null],
    );
    assert!(matches!(
        distance.ir().design.sketch_constraints[0].relation,
        SketchRelation::Distance { .. }
    ));
    assert!(charged(&distance, Shapr3dLossCode::SketchRowUnreadable));
}
