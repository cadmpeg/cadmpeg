// SPDX-License-Identifier: Apache-2.0
//! Legacy constraint values that do not read.

use cadmpeg_ir::design::ops::sketch::SketchRelation;

use super::{
    controller_row, decode_tables, decode_tables_with_page_size, CONSTRAINTS_SQL, CONTROLLERS_SQL,
    CPP_SQL, CTRL_SQL, ELEMENTS_SQL,
};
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

#[test]
fn a_json_constraint_reports_each_value_that_it_assumes_or_drops() {
    let l1 = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let l2 = r#"{"type":0,"start":{"id":3,"x":0.0,"y":0.01},"end":{"id":4,"x":0.01,"y":0.02}}"#;
    let constraint = |rowid: u64, id: &'static str, data: &'static str| {
        (
            rowid,
            vec![
                Field::Text(id),
                Field::Int(400),
                Field::Text(data),
                Field::Int(0),
            ],
        )
    };
    let curve = |rowid: u64, data: &'static str| {
        (
            rowid,
            vec![
                Field::Int(i64::try_from(rowid).unwrap()),
                Field::Int(400),
                Field::Text(data),
                Field::Int(0),
            ],
        )
    };
    let decoded = decode_tables_with_page_size(
        16_384,
        &[
            TableData {
                name: "SketchControllers",
                sql: CTRL_SQL,
                without_rowid: false,
                rows: vec![controller_row(1, Field::Int(400), "Assumed", 0, 0.0)],
            },
            TableData {
                name: "SketchCurves",
                sql: super::CURVES_SQL,
                without_rowid: false,
                rows: vec![curve(1, l1), curve(2, l2)],
            },
            TableData {
                name: "Constraints",
                sql: super::CONSTR_SQL,
                without_rowid: false,
                rows: vec![
                    constraint(
                        1,
                        "d",
                        r#"{"type":3,"point1":1,"point2":3,"distance":0.01}"#,
                    ),
                    constraint(2, "a", r#"{"type":0,"curve1":1,"curve2":2,"angle":0.785}"#),
                    constraint(
                        3,
                        "t",
                        r#"{"type":11,"curve1":1,"curve2":2,"sharedPoint1":98,"sharedPoint2":99}"#,
                    ),
                ],
            },
        ],
    );
    let notes = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| Shapr3dLossCode::SketchRowUnreadable.matches(loss))
        .count();
    assert_eq!(notes, 4, "{:?}", decoded.report().losses);
}

#[test]
fn unreadable_is_broken_flags_are_reported_as_unbroken() {
    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CONTROLLERS_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(100), "S", 0, 0.01)],
        },
        TableData {
            name: "SketchElements",
            sql: ELEMENTS_SQL,
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Int(100), Field::Text(r#"{"elements":[{"id":1}]}"#)],
            )],
        },
        TableData {
            name: "ConstraintPointProperties",
            sql: CPP_SQL,
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(100),
                    Field::Text(
                        r#"{"locked":[],"groups":[{"id":1,"points":[1,2],"isBroken":"no"}]}"#,
                    ),
                ],
            )],
        },
        TableData {
            name: "Constraints",
            sql: CONSTRAINTS_SQL,
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(5),
                    Field::Int(100),
                    Field::Text(r#"{"type":1,"point1":1,"point2":2}"#),
                    Field::Null,
                ],
            )],
        },
    ]);
    let notes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l))
        .map(|l| l.message.as_str())
        .collect();
    assert!(notes.iter().any(|m| m.contains("isBroken")), "{notes:?}");
    assert!(notes.iter().any(|m| m.contains("IsBroken")), "{notes:?}");
}
