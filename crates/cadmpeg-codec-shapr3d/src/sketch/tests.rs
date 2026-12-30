// SPDX-License-Identifier: Apache-2.0
//! Public-decode-path tests for `Shapr3D` sketches, constraints, and datums.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, Contact, DefiningRole, DistanceAxis, EntityDefinition, EntityForm,
    Operand, PlanarCurve, RadialMeasure, SketchPlane, SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;

use crate::loss::Shapr3dLossCode;
use crate::test_support::{sqlite_db_with_options, zip_archive, Field, TableData};
use crate::Shapr3dCodec;

const CTRL_SQL: &str = "CREATE TABLE SketchControllers(SketchID BLOB PRIMARY KEY, Name BLOB, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)";
const CURVES_SQL: &str =
    "CREATE TABLE SketchCurves(CurveID BLOB PRIMARY KEY, SketchID BLOB, Data BLOB, IsMissingReference INT)";
const CONSTR_SQL: &str =
    "CREATE TABLE Constraints(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Data BLOB, IsBroken INT)";
const CPP_SQL: &str = "CREATE TABLE ConstraintPointProperties(SketchID BLOB, Data BLOB)";
const CS_SQL: &str =
    "CREATE TABLE ConstructionSketches(SketchID BLOB PRIMARY KEY, ConstructionCurves BLOB)";
const SCP_SQL: &str =
    "CREATE TABLE StandaloneConstraintPoints(PointID BLOB PRIMARY KEY, SketchID BLOB, Data BLOB, Type INT)";
const SYM_SQL: &str = "CREATE TABLE Symbols(SymbolID BLOB PRIMARY KEY, SketchID BLOB, Data BLOB)";

fn decode_tables(tables: &[TableData<'_>]) -> cadmpeg_ir::codec::DecodeResult {
    decode_tables_with_page_size(4096, tables)
}

fn decode_tables_with_page_size(
    page_size: usize,
    tables: &[TableData<'_>],
) -> cadmpeg_ir::codec::DecodeResult {
    let db = sqlite_db_with_options(page_size, 0, tables);
    let archive = zip_archive(&[("workspace", &db)], true);
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &options)
        .expect("decode synthetic shapr archive");
    let findings = validate_neutral(decoded.ir()).expect("validate neutral IR");
    let errors: Vec<_> = findings
        .findings
        .iter()
        .filter(|f| f.severity == cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "unexpected validation errors: {errors:?}"
    );
    decoded
}

fn controller_row<'a>(
    rowid: u64,
    id: Field<'a>,
    name: &'a str,
    hidden: i64,
    origin_z_m: f64,
) -> (u64, Vec<Field<'a>>) {
    (
        rowid,
        vec![
            id,
            Field::Text(name),
            Field::Int(hidden),
            Field::Int(0),
            Field::Float(0.0),
            Field::Float(0.0),
            Field::Float(origin_z_m),
            Field::Float(0.0),
            Field::Float(1.0),
            Field::Float(6.123_233_995_736_766e-17),
            Field::Float(1.0),
            Field::Float(0.0),
            Field::Float(0.0),
        ],
    )
}

#[test]
fn decodes_all_json_curve_types_and_validates_frames() {
    let line_json =
        r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let arc_json = r#"{"type":1,"center":{"id":3,"x":0.0,"y":0.0},"start":{"id":4,"x":0.01,"y":0.0},"end":{"id":5,"x":0.0,"y":-0.01}}"#;
    let circle_json = r#"{"type":2,"center":{"id":6,"x":0.02,"y":0.0},"radius":0.005}"#;
    let nurbs_json = r#"{"type":3,"degree":2,"periodic":false,"weights":[1.0,0.7071067811865476,1.0],"knots":[0.0,1.0],"multiplicities":[3,3],"controlPoints":[{"id":7,"x":0.0,"y":0.0},{"id":8,"x":0.01,"y":0.0},{"id":9,"x":0.01,"y":0.01}]}"#;
    let periodic_json = r#"{"type":3,"degree":2,"periodic":true,"weights":[],"knots":[0.0,1.0,2.0,3.0],"multiplicities":[1,1,1,1],"controlPoints":[{"id":10,"x":0.0,"y":0.0},{"id":11,"x":0.01,"y":0.0},{"id":12,"x":0.01,"y":0.01}]}"#;
    let fit_json = r#"{"type":4,"degree":2,"periodic":false,"parametrization":0,"weights":[],"knots":[0.0,1.0],"multiplicities":[3,3],"interpolatingPoints":[{"id":13,"x":0.0,"y":0.0},{"id":14,"x":0.01,"y":0.005}],"controlPointPositions":[{"x":0.0,"y":0.0},{"x":0.005,"y":0.005},{"x":0.01,"y":0.005}],"derivativeVectors":[{"x":1.0,"y":0.0,"forced":true},{"x":1.0,"y":0.0,"forced":false}]}"#;
    let ellipse_json = r#"{"type":5,"center":{"id":15,"x":0.0,"y":0.0},"direction":{"x":1.0,"y":0.0},"majorRadius":0.002,"minorRadius":0.004}"#;

    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(100), "Sketch 01", 1, 0.025)],
        },
        TableData {
            name: "ConstructionSketches",
            sql: CS_SQL,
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
                        r#"{"locked":[],"groups":[{"id":1,"points":[1,13],"isBroken":false}]}"#,
                    ),
                ],
            )],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Int(1),
                        Field::Int(100),
                        Field::Text(line_json),
                        Field::Int(0),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Int(2),
                        Field::Int(100),
                        Field::Text(arc_json),
                        Field::Int(1),
                    ],
                ),
                (
                    3,
                    vec![
                        Field::Int(3),
                        Field::Int(100),
                        Field::Text(circle_json),
                        Field::Int(0),
                    ],
                ),
                (
                    4,
                    vec![
                        Field::Int(4),
                        Field::Int(100),
                        Field::Text(nurbs_json),
                        Field::Int(0),
                    ],
                ),
                (
                    5,
                    vec![
                        Field::Int(5),
                        Field::Int(100),
                        Field::Text(periodic_json),
                        Field::Int(0),
                    ],
                ),
                (
                    6,
                    vec![
                        Field::Int(6),
                        Field::Int(100),
                        Field::Text(fit_json),
                        Field::Int(0),
                    ],
                ),
                (
                    7,
                    vec![
                        Field::Int(7),
                        Field::Int(100),
                        Field::Text(ellipse_json),
                        Field::Int(0),
                    ],
                ),
            ],
        },
    ]);

    let ir = decoded.ir();
    assert_eq!(ir.design.sketches.len(), 1);
    let sketch = &ir.design.sketches[0];
    assert!(sketch.name.is_none());
    assert!(sketch.id.as_str().ends_with("#100"));
    assert!(sketch.native_ref.is_none());
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("expected placed sketch plane");
    };
    let frame = plane.resolved.as_ref().expect("resolved plane frame");
    assert!((frame.origin.get().z - 25.0).abs() < 1e-9);
    assert!(frame.is_orthonormal(&ir.tolerances));

    let entities = &ir.design.sketch_entities;
    let line = entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#100-c-1"))
        .expect("line entity");
    assert_eq!(line.construction, Some(true));
    assert!(matches!(
        &line.definition,
        EntityDefinition::Free(PlanarCurve::Line { end, .. }) if (end.get().u - 10.0).abs() < 1e-9
    ));

    let arc = entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#100-c-2"))
        .expect("arc entity");
    assert!(matches!(
        &arc.definition,
        EntityDefinition::Free(PlanarCurve::Arc { start, end, .. }) if end.get() < start.get()
    ));

    let circle = entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#100-c-3"))
        .expect("circle entity");
    assert!(matches!(
        &circle.definition,
        EntityDefinition::Free(PlanarCurve::Circle { radius, .. }) if (radius.get() - 5.0).abs() < 1e-9
    ));

    let nurbs = entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#100-c-4"))
        .expect("nurbs entity");
    assert!(matches!(
        &nurbs.definition,
        EntityDefinition::Free(PlanarCurve::Nurbs(curve)) if curve.pole_rows().weights().is_some()
    ));

    let periodic = entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#100-c-5"))
        .expect("periodic nurbs entity");
    assert!(matches!(
        &periodic.definition,
        EntityDefinition::Free(PlanarCurve::Nurbs(curve)) if !curve.periodic() && curve.control_points().len() == 5
    ));

    let fit = entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#100-c-6"))
        .expect("fit spline entity");
    match &fit.definition {
        EntityDefinition::Defined {
            form,
            solved: Some(PlanarCurve::Nurbs(_)),
        } => {
            let EntityForm::Interpolated(interp) = form.as_ref() else {
                panic!("expected interpolated spline form");
            };
            let handle = interp
                .handles
                .get(&0)
                .expect("forced handle at fit point 0");
            let dir = handle.direction.expect("tangent direction");
            assert!((dir.get()[0] - 1.0).abs() < 1e-12 && dir.get()[1].abs() < 1e-12);
            assert!(handle.magnitude.is_none());
            assert!(!interp.handles.contains_key(&1));
        }
        other => panic!("expected interpolated spline definition, got {other:?}"),
    }
    let fit_roles: Vec<_> = entities
        .iter()
        .flat_map(|e| e.roles.iter())
        .filter(|r| r.of == fit.id && matches!(r.role, DefiningRole::Fit(_)))
        .collect();
    assert_eq!(fit_roles.len(), 2);

    let ellipse = entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#100-c-7"))
        .expect("ellipse entity");
    assert!(matches!(
        &ellipse.definition,
        EntityDefinition::Free(PlanarCurve::Ellipse { radii: [maj, min], .. })
            if (maj.get() - 4.0).abs() < 1e-9 && (min.get() - 2.0).abs() < 1e-9
    ));

    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchVisibilityNotTransferred.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchCurveMissingRef.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchPeriodicUnrolled.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchCurveUnverified.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchSplineMagnitudeOmitted.matches(l)));
}

#[test]
fn decodes_coincidence_chain_interior_pole_origin_symbol_and_locked_point() {
    let line_json =
        r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let nurbs_json = r#"{"type":3,"degree":2,"periodic":false,"weights":[],"knots":[0.0,0.5,1.0],"multiplicities":[3,2,3],"controlPoints":[{"id":10,"x":0.0,"y":0.0},{"id":11,"x":0.005,"y":0.005},{"id":12,"x":0.01,"y":0.0},{"id":13,"x":0.015,"y":-0.005},{"id":14,"x":0.02,"y":0.0}]}"#;
    let scp_json = r#"{"x":0.0,"y":0.0}"#;
    let sym_json = r#"{"type":0,"lines":[1],"center":{"id":99,"x":0.01,"y":0.0},"subtype":0}"#;
    let cpp_json = r#"{"locked":[1],"groups":[{"id":1,"points":[2,12,99],"isBroken":false},{"id":2,"points":[1,50],"isBroken":false},{"id":3,"points":[1,2],"isBroken":true}]}"#;

    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(200), "Chain", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Int(1),
                        Field::Int(200),
                        Field::Text(line_json),
                        Field::Int(0),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Int(2),
                        Field::Int(200),
                        Field::Text(nurbs_json),
                        Field::Int(0),
                    ],
                ),
            ],
        },
        TableData {
            name: "StandaloneConstraintPoints",
            sql: SCP_SQL,
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(50),
                    Field::Int(200),
                    Field::Text(scp_json),
                    Field::Int(1),
                ],
            )],
        },
        TableData {
            name: "Symbols",
            sql: SYM_SQL,
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Text("s1"), Field::Int(200), Field::Text(sym_json)],
            )],
        },
        TableData {
            name: "ConstraintPointProperties",
            sql: CPP_SQL,
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(200), Field::Text(cpp_json)])],
        },
    ]);

    let ir = decoded.ir();
    let constraints = &ir.design.sketch_constraints;
    let coincident_count = constraints
        .iter()
        .filter(|c| matches!(c.relation, SketchRelation::Coincident { .. }))
        .count();
    assert_eq!(coincident_count, 3);
    assert!(constraints.iter().any(|c| matches!(
        &c.relation,
        SketchRelation::Coincident {
            b: Operand::Frame(PrincipalEntity::Origin),
            ..
        }
    )));
    assert!(constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Fixed { .. })));
    assert!(ir.design.sketch_entities.iter().any(|e| {
        e.roles
            .iter()
            .any(|r| matches!(r.role, DefiningRole::Pole(2)))
    }));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchConstraintNative.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchSymbolsGroupingPending.matches(l)));
}

#[test]
fn decodes_confirmed_constraint_families_and_keeps_unknown_native() {
    let l1 = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let l2 = r#"{"type":0,"start":{"id":3,"x":0.0,"y":0.02},"end":{"id":4,"x":0.01,"y":0.02}}"#;
    let l3 = r#"{"type":0,"start":{"id":5,"x":0.0,"y":0.0},"end":{"id":6,"x":0.0,"y":0.02}}"#;
    let c1 = r#"{"type":2,"center":{"id":7,"x":0.005,"y":0.01},"radius":0.003}"#;
    let c2 = r#"{"type":2,"center":{"id":8,"x":0.02,"y":0.01},"radius":0.004}"#;
    let a1 = r#"{"type":1,"center":{"id":9,"x":0.0,"y":0.0},"start":{"id":10,"x":0.01,"y":0.0},"end":{"id":11,"x":0.0,"y":0.01}}"#;

    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(300), "Constraints", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Int(1),
                        Field::Int(300),
                        Field::Text(l1),
                        Field::Int(0),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Int(2),
                        Field::Int(300),
                        Field::Text(l2),
                        Field::Int(0),
                    ],
                ),
                (
                    3,
                    vec![
                        Field::Int(3),
                        Field::Int(300),
                        Field::Text(l3),
                        Field::Int(0),
                    ],
                ),
                (
                    4,
                    vec![
                        Field::Int(4),
                        Field::Int(300),
                        Field::Text(c1),
                        Field::Int(0),
                    ],
                ),
                (
                    5,
                    vec![
                        Field::Int(5),
                        Field::Int(300),
                        Field::Text(c2),
                        Field::Int(0),
                    ],
                ),
                (
                    6,
                    vec![
                        Field::Int(6),
                        Field::Int(300),
                        Field::Text(a1),
                        Field::Int(0),
                    ],
                ),
            ],
        },
        TableData {
            name: "Constraints",
            sql: CONSTR_SQL,
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Text("k1"),
                        Field::Int(300),
                        Field::Text(r#"{"type":2,"circle":4,"radius":0.003}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Text("k2"),
                        Field::Int(300),
                        Field::Text(r#"{"type":21,"curve":5,"radius":0.004}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    3,
                    vec![
                        Field::Text("k3"),
                        Field::Int(300),
                        Field::Text(
                            r#"{"type":3,"point1":1,"point2":2,"distance":0.01,"distanceType":2}"#,
                        ),
                        Field::Int(0),
                    ],
                ),
                (
                    4,
                    vec![
                        Field::Text("k4"),
                        Field::Int(300),
                        Field::Text(r#"{"type":5,"curve":1,"point":7}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    5,
                    vec![
                        Field::Text("k5"),
                        Field::Int(300),
                        Field::Text(r#"{"type":6,"line1":1,"line2":2}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    6,
                    vec![
                        Field::Text("k6"),
                        Field::Int(300),
                        Field::Text(r#"{"type":7,"line1":1,"line2":3}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    7,
                    vec![
                        Field::Text("k7"),
                        Field::Int(300),
                        Field::Text(r#"{"type":8,"line":1,"axis":0}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    8,
                    vec![
                        Field::Text("k8"),
                        Field::Int(300),
                        Field::Text(r#"{"type":8,"line":3,"axis":1}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    9,
                    vec![
                        Field::Text("k9"),
                        Field::Int(300),
                        Field::Text(r#"{"type":12,"line":1,"point":7}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    10,
                    vec![
                        Field::Text("k10"),
                        Field::Int(300),
                        Field::Text(r#"{"type":16,"line1":1,"line2":2,"distance":0.02}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    11,
                    vec![
                        Field::Text("k11"),
                        Field::Int(300),
                        Field::Text(r#"{"type":99,"curve":4,"radius":0.003}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    12,
                    vec![
                        Field::Text("k12"),
                        Field::Int(300),
                        Field::Text(r#"{"type":21,"curve":5,"radius":0.004}"#),
                        Field::Int(1),
                    ],
                ),
                (
                    13,
                    vec![
                        Field::Text("k13"),
                        Field::Int(300),
                        Field::Text(r#"{"type":17,"arc":6,"angle":1.5707963267948966}"#),
                        Field::Int(0),
                    ],
                ),
            ],
        },
    ]);

    let rels: Vec<_> = decoded
        .ir()
        .design
        .sketch_constraints
        .iter()
        .map(|c| &c.relation)
        .collect();
    assert_eq!(rels.len(), 13);
    assert!(rels.iter().any(|r| matches!(
        r,
        SketchRelation::Angle {
            between: AngleOperands::Sweep(_),
            ..
        }
    )));
    assert_eq!(
        rels.iter()
            .filter(|r| matches!(
                r,
                SketchRelation::Radial {
                    measure: RadialMeasure::Radius,
                    ..
                }
            ))
            .count(),
        2
    );
    assert_eq!(
        rels.iter()
            .filter(|r| matches!(
                r,
                SketchRelation::Distance {
                    along: Some(DistanceAxis::Aligned),
                    ..
                }
            ))
            .count(),
        2
    );
    assert!(rels
        .iter()
        .any(|r| matches!(r, SketchRelation::Coincident { .. })));
    assert!(rels
        .iter()
        .any(|r| matches!(r, SketchRelation::Parallel { .. })));
    assert!(rels
        .iter()
        .any(|r| matches!(r, SketchRelation::Perpendicular { .. })));
    assert!(rels
        .iter()
        .any(|r| matches!(r, SketchRelation::Horizontal { .. })));
    assert!(rels
        .iter()
        .any(|r| matches!(r, SketchRelation::Vertical { .. })));
    assert!(rels
        .iter()
        .any(|r| matches!(r, SketchRelation::Midpoint { .. })));
    assert_eq!(
        rels.iter()
            .filter(|r| matches!(r, SketchRelation::Native { .. }))
            .count(),
        2
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchConstraintNative.matches(l)));
}

#[test]
fn damaged_rows_cost_only_themselves() {
    let good_line =
        r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let zero_line = r#"{"type":0,"start":{"id":3,"x":0.0,"y":0.0},"end":{"id":4,"x":0.0,"y":0.0}}"#;
    let unknown_curve = r#"{"type":77,"foo":1}"#;

    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(400), "Damage", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Int(1),
                        Field::Int(400),
                        Field::Text(good_line),
                        Field::Int(0),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Int(2),
                        Field::Int(400),
                        Field::Text("{bad json"),
                        Field::Int(0),
                    ],
                ),
                (
                    3,
                    vec![
                        Field::Int(3),
                        Field::Int(400),
                        Field::Text(zero_line),
                        Field::Int(0),
                    ],
                ),
                (
                    4,
                    vec![
                        Field::Int(4),
                        Field::Int(400),
                        Field::Text(unknown_curve),
                        Field::Int(0),
                    ],
                ),
                (
                    5,
                    vec![
                        Field::Int(5),
                        Field::Int(999),
                        Field::Text(good_line),
                        Field::Int(0),
                    ],
                ),
            ],
        },
    ]);

    assert_eq!(decoded.ir().design.sketch_entities.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchCurveUnsupported.matches(l)));
}

#[test]
fn decodes_legacy_typed_curves_and_construction_geometry() {
    let spline_json = r#"{"degree":2,"periodic":false,"weights":[],"knots":[0.0,1.0],"multiplicities":[3,3],"controlPoints":[{"x":0.0,"y":0.0},{"x":0.01,"y":0.01},{"x":0.02,"y":0.0}]}"#;
    let decoded = decode_tables(&[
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
                (2, vec![Field::Blob(b"a1"), Field::Blob(b"sk1"), Field::Int(1)]),
                (3, vec![Field::Blob(b"c1"), Field::Blob(b"sk1"), Field::Int(2)]),
                (4, vec![Field::Blob(b"s1"), Field::Blob(b"sk1"), Field::Int(3)]),
            ],
        },
        TableData {
            name: "ConstraintPoints",
            sql: "CREATE TABLE ConstraintPoints(PointID BLOB PRIMARY KEY, SketchID BLOB, XPosition DOUBLE, YPosition DOUBLE)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"p0"), Field::Blob(b"sk1"), Field::Float(0.0), Field::Float(0.0)]),
                (2, vec![Field::Blob(b"p1"), Field::Blob(b"sk1"), Field::Float(0.01), Field::Float(0.0)]),
                (3, vec![Field::Blob(b"p2"), Field::Blob(b"sk1"), Field::Float(0.0), Field::Float(0.01)]),
                (4, vec![Field::Blob(b"pm"), Field::Blob(b"sk1"), Field::Float(0.007_071_067_811_865_476), Field::Float(0.007_071_067_811_865_476)]),
            ],
        },
        TableData {
            name: "SketchLines",
            sql: "CREATE TABLE SketchLines(LineID BLOB PRIMARY KEY, StartPointID BLOB, EndPointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"l1"), Field::Blob(b"p0"), Field::Blob(b"p1")])],
        },
        TableData {
            name: "SketchArcs",
            sql: "CREATE TABLE SketchArcs(ArcID BLOB PRIMARY KEY, StartPointID BLOB, MidPointID BLOB, EndPointID BLOB, CenterPointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"a1"), Field::Blob(b"p2"), Field::Blob(b"pm"), Field::Blob(b"p1"), Field::Blob(b"p0")])],
        },
        TableData {
            name: "SketchCircles",
            sql: "CREATE TABLE SketchCircles(CircleID BLOB PRIMARY KEY, CenterPointID BLOB, StartPointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"c1"), Field::Blob(b"p0"), Field::Blob(b"p1")])],
        },
        TableData {
            name: "SketchSplines",
            sql: "CREATE TABLE SketchSplines(SplineID BLOB PRIMARY KEY, SplineData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"s1"), Field::Text(spline_json)])],
        },
        TableData {
            name: "ConstraintMidpointOnLine",
            sql: "CREATE TABLE ConstraintMidpointOnLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LineID BLOB, PointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"m1"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"pm")])],
        },
        TableData {
            name: "ConstructionGeometryPlanes",
            sql: "CREATE TABLE ConstructionGeometryPlanes(GeometryID BLOB PRIMARY KEY, Name BLOB, IsHidden INT, CenterXPosition DOUBLE, CenterYPosition DOUBLE, CenterZPosition DOUBLE, NormalXValue DOUBLE, NormalYValue DOUBLE, NormalZValue DOUBLE, Size DOUBLE, OrderInList INT)",
            without_rowid: false,
            rows: vec![(1, vec![
                Field::Blob(b"pl1"), Field::Text("Plane 01"), Field::Int(0),
                Field::Float(0.0), Field::Float(0.0), Field::Float(0.01),
                Field::Float(0.0), Field::Float(0.0), Field::Float(1.0),
                Field::Float(0.1), Field::Int(0),
            ])],
        },
        TableData {
            name: "ConstructionGeometryLines",
            sql: "CREATE TABLE ConstructionGeometryLines(GeometryID BLOB PRIMARY KEY, Name BLOB, IsHidden INT, StartXPosition DOUBLE, StartYPosition DOUBLE, StartZPosition DOUBLE, VectorX DOUBLE, VectorY DOUBLE, VectorZ DOUBLE, OrderInList INT)",
            without_rowid: false,
            rows: vec![(1, vec![
                Field::Blob(b"ax1"), Field::Text("Axis 01"), Field::Int(0),
                Field::Float(0.0), Field::Float(0.0), Field::Float(0.0),
                Field::Float(0.0), Field::Float(0.0), Field::Float(0.05),
                Field::Int(0),
            ])],
        },
    ]);

    let ir = decoded.ir();
    let curves = ir
        .design
        .sketch_entities
        .iter()
        .filter(|e| !matches!(e.definition, EntityDefinition::Free(PlanarCurve::Point(_))))
        .count();
    assert_eq!(curves, 4);
    let shared_p0 = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#sk1-p-p0"))
        .expect("shared point p0");
    assert!(shared_p0.roles.len() >= 3);
    let arc = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#sk1-c-a1"))
        .expect("legacy arc");
    assert!(matches!(
        &arc.definition,
        EntityDefinition::Free(PlanarCurve::Arc { start, end, .. }) if start.get() < end.get()
    ));
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Midpoint { .. })));
    let datums: Vec<_> = ir
        .design
        .features
        .iter()
        .filter_map(|f| match &f.definition.operation {
            FeatureOperation::Datum(d) => Some(&d.element),
            _ => None,
        })
        .collect();
    assert_eq!(datums.len(), 2);
    assert!(datums.iter().any(|d| matches!(d, DatumElement::Plane(_))));
    assert!(datums.iter().any(|d| matches!(d, DatumElement::Axis(_))));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchConstraintNative.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l)));
}

#[test]
fn a_legacy_spline_whose_data_is_no_text_is_reported() {
    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Blob(b"sk1"), "Legacy", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql:
                "CREATE TABLE SketchCurves(CurveID BLOB PRIMARY KEY, SketchID BLOB, CurveType INT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Blob(b"s1"), Field::Blob(b"sk1"), Field::Int(3)],
            )],
        },
        TableData {
            name: "SketchSplines",
            sql: "CREATE TABLE SketchSplines(SplineID BLOB PRIMARY KEY, SplineData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"s1"), Field::Int(7)])],
        },
    ]);
    let losses = &decoded.report().losses;
    assert_eq!(
        losses
            .iter()
            .filter(|loss| Shapr3dLossCode::SketchCurveUnsupported.matches(loss))
            .count(),
        1,
        "{losses:?}"
    );
}

#[test]
fn decodes_newly_typed_json_constraints_and_keeps_sparse_types_native() {
    let l1 = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let l2 = r#"{"type":0,"start":{"id":3,"x":0.01,"y":0.0},"end":{"id":4,"x":0.02,"y":0.01}}"#;
    let a1 = r#"{"type":1,"center":{"id":5,"x":0.0,"y":0.01},"start":{"id":6,"x":0.0,"y":0.0},"end":{"id":7,"x":0.01,"y":0.01}}"#;
    let c1 = r#"{"type":2,"center":{"id":8,"x":0.03,"y":0.01},"radius":0.005}"#;
    let c2 = r#"{"type":2,"center":{"id":9,"x":0.05,"y":0.01},"radius":0.005}"#;
    let e1 = r#"{"type":5,"center":{"id":10,"x":0.0,"y":0.0},"direction":{"x":1.0,"y":0.0},"majorRadius":0.002,"minorRadius":0.004}"#;

    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(400), "Typed", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Int(1),
                        Field::Int(400),
                        Field::Text(l1),
                        Field::Int(0),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Int(2),
                        Field::Int(400),
                        Field::Text(l2),
                        Field::Int(0),
                    ],
                ),
                (
                    3,
                    vec![
                        Field::Int(3),
                        Field::Int(400),
                        Field::Text(a1),
                        Field::Int(0),
                    ],
                ),
                (
                    4,
                    vec![
                        Field::Int(4),
                        Field::Int(400),
                        Field::Text(c1),
                        Field::Int(0),
                    ],
                ),
                (
                    5,
                    vec![
                        Field::Int(5),
                        Field::Int(400),
                        Field::Text(c2),
                        Field::Int(0),
                    ],
                ),
                (
                    6,
                    vec![
                        Field::Int(6),
                        Field::Int(400),
                        Field::Text(e1),
                        Field::Int(0),
                    ],
                ),
            ],
        },
        TableData {
            name: "Constraints",
            sql: CONSTR_SQL,
            without_rowid: false,
            rows: vec![
                (
                    1,
                    vec![
                        Field::Text("a0"),
                        Field::Int(400),
                        Field::Text(
                            r#"{"type":0,"curve1":1,"curve2":2,"p1End":true,"p2End":false,"hasShared":true,"angle":2.356194490192345}"#,
                        ),
                        Field::Int(0),
                    ],
                ),
                (
                    2,
                    vec![
                        Field::Text("r1"),
                        Field::Int(400),
                        Field::Text(r#"{"type":1,"arc":3,"radius":0.01}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    3,
                    vec![
                        Field::Text("d4"),
                        Field::Int(400),
                        Field::Text(r#"{"type":4,"point":7,"line":1,"distance":0.01}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    4,
                    vec![
                        Field::Text("eq9"),
                        Field::Int(400),
                        Field::Text(r#"{"type":9,"line1":1,"line2":2}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    5,
                    vec![
                        Field::Text("t11p"),
                        Field::Int(400),
                        Field::Text(
                            r#"{"type":11,"curve1":1,"curve2":3,"curveParam1":0.0,"curveParam2":0.0}"#,
                        ),
                        Field::Int(0),
                    ],
                ),
                (
                    6,
                    vec![
                        Field::Text("t11s"),
                        Field::Int(400),
                        Field::Text(
                            r#"{"type":11,"curve1":1,"curve2":2,"sharedPoint1":2,"sharedPoint2":3}"#,
                        ),
                        Field::Int(0),
                    ],
                ),
                (
                    7,
                    vec![
                        Field::Text("t11plain"),
                        Field::Int(400),
                        Field::Text(r#"{"type":11,"curve1":1,"curve2":4}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    8,
                    vec![
                        Field::Text("d3h"),
                        Field::Int(400),
                        Field::Text(
                            r#"{"type":3,"point1":1,"point2":2,"distance":0.01,"distanceType":0}"#,
                        ),
                        Field::Int(0),
                    ],
                ),
                (
                    9,
                    vec![
                        Field::Text("eq10"),
                        Field::Int(400),
                        Field::Text(r#"{"type":10,"arc1":"","arc2":"","circle1":4,"circle2":5}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    10,
                    vec![
                        Field::Text("sy13"),
                        Field::Int(400),
                        Field::Text(r#"{"type":13,"line1":1,"line2":2,"axis":1}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    11,
                    vec![
                        Field::Text("sy15"),
                        Field::Int(400),
                        Field::Text(r#"{"type":15,"point1":1,"point2":2,"axis":1}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    12,
                    vec![
                        Field::Text("el18"),
                        Field::Int(400),
                        Field::Text(r#"{"type":18,"ellipse":6,"radius":0.002}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    13,
                    vec![
                        Field::Text("el19"),
                        Field::Int(400),
                        Field::Text(r#"{"type":19,"ellipse":6,"radius":0.004}"#),
                        Field::Int(0),
                    ],
                ),
                (
                    14,
                    vec![
                        Field::Text("pt22"),
                        Field::Int(400),
                        Field::Text(
                            r#"{"type":22,"xAmount":2,"xMeasureType":1,"yAmount":1,"yMeasureType":1,"seedToCopyPairs":[{"curvePairs":[[1,2]]}]}"#,
                        ),
                        Field::Int(0),
                    ],
                ),
                (
                    15,
                    vec![
                        Field::Text("of30"),
                        Field::Int(400),
                        Field::Text(
                            r#"{"type":30,"offsetPairing":[{"parent":1,"offset":2}],"offsetDistance":-0.005}"#,
                        ),
                        Field::Int(0),
                    ],
                ),
            ],
        },
    ]);

    let by_id = |suffix: &str| {
        decoded
            .ir()
            .design
            .sketch_constraints
            .iter()
            .find(|c| c.id.as_str().ends_with(suffix))
            .expect(suffix)
    };
    assert!(matches!(
        &by_id("#400-k-a0").relation,
        SketchRelation::Angle {
            between: AngleOperands::Between(_),
            sector: Some(AngleSector::Directed {
                second_reversed: true,
                clockwise: false,
            }),
            ..
        }
    ));
    assert!(matches!(
        &by_id("#400-k-r1").relation,
        SketchRelation::Radial {
            measure: RadialMeasure::Radius,
            ..
        }
    ));
    assert!(matches!(
        &by_id("#400-k-d4").relation,
        SketchRelation::Distance {
            along: Some(DistanceAxis::Aligned),
            ..
        }
    ));
    assert!(matches!(
        &by_id("#400-k-eq9").relation,
        SketchRelation::Equal { members } if members.len() == 2
    ));
    assert!(matches!(
        &by_id("#400-k-t11p").relation,
        SketchRelation::Tangent {
            contact: Some(Contact::Ends(_)),
            ..
        }
    ));
    assert!(matches!(
        &by_id("#400-k-t11s").relation,
        SketchRelation::Tangent {
            contact: Some(Contact::Ends(_)),
            ..
        }
    ));
    assert!(matches!(
        &by_id("#400-k-t11plain").relation,
        SketchRelation::Tangent { contact: None, .. }
    ));
    for native_id in [
        "d3h", "eq10", "sy13", "sy15", "el18", "el19", "pt22", "of30",
    ] {
        assert!(
            matches!(
                by_id(&format!("#400-k-{native_id}")).relation,
                SketchRelation::Native { .. }
            ),
            "{native_id} should remain native"
        );
    }
    let native_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|l| Shapr3dLossCode::SketchConstraintNative.matches(l))
        .count();
    assert_eq!(native_losses, 8);
}

#[test]
fn decodes_all_legacy_typed_constraint_tables() {
    let spline_json = r#"{"degree":2,"periodic":false,"weights":[],"knots":[0.0,1.0],"multiplicities":[3,3],"controlPoints":[{"x":0.0,"y":0.0},{"x":0.01,"y":0.01},{"x":0.02,"y":0.0}]}"#;
    let decoded = decode_tables_with_page_size(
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
                (3, vec![Field::Blob(b"a1"), Field::Blob(b"sk1"), Field::Int(1)]),
                (4, vec![Field::Blob(b"a2"), Field::Blob(b"sk1"), Field::Int(1)]),
                (5, vec![Field::Blob(b"c1"), Field::Blob(b"sk1"), Field::Int(2)]),
                (6, vec![Field::Blob(b"c2"), Field::Blob(b"sk1"), Field::Int(2)]),
                (7, vec![Field::Blob(b"s1"), Field::Blob(b"sk1"), Field::Int(3)]),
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
                (4, vec![Field::Blob(b"pm"), Field::Blob(b"sk1"), Field::Float(0.007_071_067_811_865_476), Field::Float(0.007_071_067_811_865_476), Field::Int(0)]),
                (5, vec![Field::Blob(b"p3"), Field::Blob(b"sk1"), Field::Float(0.02), Field::Float(0.0), Field::Int(0)]),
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
            name: "SketchArcs",
            sql: "CREATE TABLE SketchArcs(ArcID BLOB PRIMARY KEY, StartPointID BLOB, MidPointID BLOB, EndPointID BLOB, CenterPointID BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"a1"), Field::Blob(b"p1"), Field::Blob(b"pm"), Field::Blob(b"p2"), Field::Blob(b"p0")]),
                (2, vec![Field::Blob(b"a2"), Field::Blob(b"p1"), Field::Blob(b"pm"), Field::Blob(b"p2"), Field::Blob(b"p0")]),
            ],
        },
        TableData {
            name: "SketchCircles",
            sql: "CREATE TABLE SketchCircles(CircleID BLOB PRIMARY KEY, CenterPointID BLOB, StartPointID BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"c1"), Field::Blob(b"p0"), Field::Blob(b"p1")]),
                (2, vec![Field::Blob(b"c2"), Field::Blob(b"p0"), Field::Blob(b"p3")]),
            ],
        },
        TableData {
            name: "SketchSplines",
            sql: "CREATE TABLE SketchSplines(SplineID BLOB PRIMARY KEY, SplineData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"s1"), Field::Text(spline_json)])],
        },
        TableData {
            name: "SketchSplinePoints",
            sql: "CREATE TABLE SketchSplinePoints(SplineID BLOB, PointID BLOB, PointIndexInSpline INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"s1"), Field::Blob(b"p0"), Field::Int(0)]),
                (2, vec![Field::Blob(b"s1"), Field::Blob(b"pm"), Field::Int(1)]),
                (3, vec![Field::Blob(b"s1"), Field::Blob(b"p3"), Field::Int(2)]),
            ],
        },
        TableData {
            name: "ConstraintAngleBetweenCurves",
            sql: "CREATE TABLE ConstraintAngleBetweenCurves(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, CurveID1 BLOB, CurveID2 BLOB, PointOfCurve1IsEndPoint INT, PointOfCurve2IsEndPoint INT, Angle DOUBLE)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"ang"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"l2"), Field::Int(0), Field::Int(0), Field::Float(std::f64::consts::FRAC_PI_2)])],
        },
        TableData {
            name: "ConstraintArcRadius",
            sql: "CREATE TABLE ConstraintArcRadius(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, ArcID BLOB, Radius DOUBLE)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"ar"), Field::Blob(b"sk1"), Field::Blob(b"a1"), Field::Float(0.01)])],
        },
        TableData {
            name: "ConstraintCircleRadius",
            sql: "CREATE TABLE ConstraintCircleRadius(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, CircleID BLOB, Radius DOUBLE)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"cr"), Field::Blob(b"sk1"), Field::Blob(b"c1"), Field::Float(0.01)])],
        },
        TableData {
            name: "ConstraintConcentricCirclesOrArcs",
            sql: "CREATE TABLE ConstraintConcentricCirclesOrArcs(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Circle1ID BLOB, Arc1ID BLOB, Circle2ID BLOB, Arc2ID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"cc"), Field::Blob(b"sk1"), Field::Null, Field::Blob(b"a1"), Field::Blob(b"c1"), Field::Null])],
        },
        TableData {
            name: "ConstraintDistanceBetweenPointAndLine",
            sql: "CREATE TABLE ConstraintDistanceBetweenPointAndLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LineID BLOB, PointID BLOB, Distance DOUBLE)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"dpl"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"p2"), Field::Float(0.01)])],
        },
        TableData {
            name: "ConstraintDistanceBetweenPoints",
            sql: "CREATE TABLE ConstraintDistanceBetweenPoints(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, PointID1 BLOB, PointID2 BLOB, Distance DOUBLE, TypeOfConstraint INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"dpp2"), Field::Blob(b"sk1"), Field::Blob(b"p0"), Field::Blob(b"p1"), Field::Float(0.01), Field::Int(2)]),
                (2, vec![Field::Blob(b"dpp0"), Field::Blob(b"sk1"), Field::Blob(b"p0"), Field::Blob(b"p1"), Field::Float(0.01), Field::Int(0)]),
            ],
        },
        TableData {
            name: "ConstraintEqualLengthLines",
            sql: "CREATE TABLE ConstraintEqualLengthLines(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Line1ID BLOB, Line2ID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"eql"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"l2")])],
        },
        TableData {
            name: "ConstraintEqualRadiusCirclesOrArcs",
            sql: "CREATE TABLE ConstraintEqualRadiusCirclesOrArcs(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Circle1ID BLOB, Arc1ID BLOB, Circle2ID BLOB, Arc2ID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"eqr"), Field::Blob(b"sk1"), Field::Null, Field::Blob(b"a1"), Field::Null, Field::Blob(b"a2")])],
        },
        TableData {
            name: "ConstraintHorizontalOrVerticalLine",
            sql: "CREATE TABLE ConstraintHorizontalOrVerticalLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LineID BLOB, Type INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"hz"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Int(0)]),
                (2, vec![Field::Blob(b"vt"), Field::Blob(b"sk1"), Field::Blob(b"l2"), Field::Int(1)]),
            ],
        },
        TableData {
            name: "ConstraintMidpointOnLine",
            sql: "CREATE TABLE ConstraintMidpointOnLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LineID BLOB, PointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"mp"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"pm")])],
        },
        TableData {
            name: "ConstraintParallelLine",
            sql: "CREATE TABLE ConstraintParallelLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Line1ID BLOB, Line2ID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"par"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"l2")])],
        },
        TableData {
            name: "ConstraintPerpendicularLine",
            sql: "CREATE TABLE ConstraintPerpendicularLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Line1ID BLOB, Line2ID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"perp"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"l2")])],
        },
        TableData {
            name: "ConstraintPointOnArc",
            sql: "CREATE TABLE ConstraintPointOnArc(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, CircleID BLOB, PointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"poa"), Field::Blob(b"sk1"), Field::Blob(b"a1"), Field::Blob(b"pm")])],
        },
        TableData {
            name: "ConstraintPointOnCircle",
            sql: "CREATE TABLE ConstraintPointOnCircle(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, CircleID BLOB, PointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"poc"), Field::Blob(b"sk1"), Field::Blob(b"c1"), Field::Blob(b"p1")])],
        },
        TableData {
            name: "ConstraintPointOnLine",
            sql: "CREATE TABLE ConstraintPointOnLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LineID BLOB, PointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"pol"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"p1")])],
        },
        TableData {
            name: "ConstraintPointOnSpline",
            sql: "CREATE TABLE ConstraintPointOnSpline(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, SplineID BLOB, PointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"pos"), Field::Blob(b"sk1"), Field::Blob(b"s1"), Field::Blob(b"pm")])],
        },
        TableData {
            name: "ConstraintSymmetryArcOrCircle",
            sql: "CREATE TABLE ConstraintSymmetryArcOrCircle(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Circle1ID BLOB, Arc1ID BLOB, Circle2ID BLOB, Arc2ID BLOB, AxisID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"symc"), Field::Blob(b"sk1"), Field::Blob(b"c1"), Field::Null, Field::Blob(b"c2"), Field::Null, Field::Blob(b"l1")])],
        },
        TableData {
            name: "ConstraintSymmetryLineLine",
            sql: "CREATE TABLE ConstraintSymmetryLineLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Line1ID BLOB, Line2ID BLOB, AxisID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"syml"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"l2"), Field::Blob(b"l1")])],
        },
        TableData {
            name: "ConstraintSymmetryPointPoint",
            sql: "CREATE TABLE ConstraintSymmetryPointPoint(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Point1ID BLOB, Point2ID BLOB, AxisID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"symp"), Field::Blob(b"sk1"), Field::Blob(b"p1"), Field::Blob(b"p2"), Field::Blob(b"l1")])],
        },
        TableData {
            name: "ConstraintTangentArcOrCircle",
            sql: "CREATE TABLE ConstraintTangentArcOrCircle(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Circle1ID BLOB, Arc1ID BLOB, Circle2ID BLOB, Arc2ID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"tac"), Field::Blob(b"sk1"), Field::Null, Field::Blob(b"a1"), Field::Blob(b"c1"), Field::Null])],
        },
        TableData {
            name: "ConstraintTangentLineAndArcOrCircle",
            sql: "CREATE TABLE ConstraintTangentLineAndArcOrCircle(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LineID BLOB, CircleID BLOB, ArcID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"tla"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Null, Field::Blob(b"a1")])],
        },
        TableData {
            name: "ConstraintTangentLineAndLine",
            sql: "CREATE TABLE ConstraintTangentLineAndLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Line1ID BLOB, Line2ID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"tll"), Field::Blob(b"sk1"), Field::Blob(b"l1"), Field::Blob(b"l2")])],
        },
        TableData {
            name: "ConstraintTangentSplineOnCurve",
            sql: "CREATE TABLE ConstraintTangentSplineOnCurve(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Curve1ID BLOB, Curve2ID BLOB, PointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"ts"), Field::Blob(b"sk1"), Field::Blob(b"s1"), Field::Blob(b"l1"), Field::Blob(b"pm")])],
        },
        TableData {
            name: "ConstraintParameters",
            sql: "CREATE TABLE ConstraintParameters(ParameterID BLOB PRIMARY KEY, SketchID BLOB, Value DOUBLE, Type INT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"par1"), Field::Blob(b"sk1"), Field::Float(0.01), Field::Int(0)])],
        },
        TableData {
            name: "ConstraintVisuals",
            sql: "CREATE TABLE ConstraintVisuals(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LabelOffsetX DOUBLE, LabelOffsetY DOUBLE)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"cr"), Field::Blob(b"sk1"), Field::Float(0.001), Field::Float(0.002)])],
        },
    ]);

    let ir = decoded.ir();
    let by_id = |suffix: &str| {
        ir.design
            .sketch_constraints
            .iter()
            .find(|c| c.id.as_str().ends_with(suffix))
            .expect(suffix)
    };
    assert_eq!(ir.design.sketch_constraints.len(), 25);
    assert!(matches!(
        by_id("#sk1-k-ang").relation,
        SketchRelation::Angle { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-ar").relation,
        SketchRelation::Radial { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-cr").relation,
        SketchRelation::Radial { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-dpl").relation,
        SketchRelation::Distance { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-dpp2").relation,
        SketchRelation::Distance { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-eql").relation,
        SketchRelation::Equal { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-hz").relation,
        SketchRelation::Horizontal { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-vt").relation,
        SketchRelation::Vertical { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-mp").relation,
        SketchRelation::Midpoint { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-par").relation,
        SketchRelation::Parallel { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-perp").relation,
        SketchRelation::Perpendicular { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-poa").relation,
        SketchRelation::Coincident { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-poc").relation,
        SketchRelation::Coincident { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-pol").relation,
        SketchRelation::Coincident { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-pos").relation,
        SketchRelation::Coincident { .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-tac").relation,
        SketchRelation::Tangent { contact: None, .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-tla").relation,
        SketchRelation::Tangent { contact: None, .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-tll").relation,
        SketchRelation::Tangent { contact: None, .. }
    ));
    assert!(matches!(
        by_id("#sk1-k-ts").relation,
        SketchRelation::Tangent {
            contact: Some(Contact::Via(_)),
            ..
        }
    ));
    for native_id in ["cc", "dpp0", "eqr", "symc", "syml", "symp"] {
        assert!(
            matches!(
                by_id(&format!("#sk1-k-{native_id}")).relation,
                SketchRelation::Native { .. }
            ),
            "{native_id} should remain native"
        );
    }
    let native_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|l| Shapr3dLossCode::SketchConstraintNative.matches(l))
        .count();
    assert_eq!(native_losses, 6);
    let unverified_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|l| Shapr3dLossCode::SketchConstraintUnverified.matches(l))
        .count();
    assert_eq!(unverified_losses, 8);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l)));
}

#[test]
fn splits_auxiliary_table_losses_and_skips_display_caches() {
    let line = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(500), "Aux", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(500), Field::Text(line), Field::Int(0)])],
        },
        TableData {
            name: "ConstraintVisualMementos",
            sql: "CREATE TABLE ConstraintVisualMementos(ConstraintID BLOB PRIMARY KEY, SketchID INT, Data BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("k1"), Field::Int(500), Field::Text(r#"{"offsetX":0.01,"offsetY":0.02}"#)])],
        },
        TableData {
            name: "HistorySketchConstraints",
            sql: "CREATE TABLE HistorySketchConstraints(DescriptorID INT PRIMARY KEY, SketchID INT, ConstraintType INT, MaterializedOrBrokenConstraintID BLOB, Data BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(500), Field::Int(1), Field::Text("k1"), Field::Text("{}")])],
        },
        TableData {
            name: "HistoryManagedSketchPoints",
            sql: "CREATE TABLE HistoryManagedSketchPoints(ManagedPointID INT PRIMARY KEY, SketchID INT, Type INT, MaterializedPointID INT, Data BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(500), Field::Int(3), Field::Int(1), Field::Text("{}")])],
        },
        TableData {
            name: "Symbols",
            sql: SYM_SQL,
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("sym1"), Field::Int(500), Field::Text(r#"{"type":0,"lines":[1],"center":{"id":9,"x":0.005,"y":0.0},"subtype":0}"#)])],
        },
        TableData {
            name: "SketchCurveProperties",
            sql: "CREATE TABLE SketchCurveProperties(SketchID INT, Data BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(500), Field::Text("{}")])],
        },
    ]);

    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchHistoryConstraintsPending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchHistoryRefsPending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchSymbolsGroupingPending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchAuxTablesPending.matches(l)));

    let cache_only = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(501), "CacheOnly", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(501), Field::Text(line), Field::Int(0)])],
        },
        TableData {
            name: "ConstraintVisualMementos",
            sql: "CREATE TABLE ConstraintVisualMementos(ConstraintID BLOB PRIMARY KEY, SketchID INT, Data BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("k1"), Field::Int(501), Field::Text(r#"{"offsetX":0.01,"offsetY":0.02}"#)])],
        },
    ]);
    assert!(cache_only.report().losses.is_empty());
}

#[test]
fn decodes_bare_sqlite_legacy_sketch_without_zip_wrapper() {
    let db = sqlite_db_with_options(
        8192,
        0,
        &[
            TableData {
                name: "Settings",
                sql: "CREATE TABLE Settings(SettingName TEXT PRIMARY KEY, SettingValue TEXT)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Text("SchemaVersion"), Field::Text("3")])],
            },
            TableData {
                name: "SketchControllers",
                sql: CTRL_SQL,
                without_rowid: false,
                rows: vec![controller_row(1, Field::Blob(b"sk0"), "Bare", 0, 0.0)],
            },
            TableData {
                name: "SketchCurves",
                sql: "CREATE TABLE SketchCurves(CurveID BLOB PRIMARY KEY, SketchID BLOB, CurveType INT)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Blob(b"l1"), Field::Blob(b"sk0"), Field::Int(0)]),
                    (2, vec![Field::Blob(b"c1"), Field::Blob(b"sk0"), Field::Int(2)]),
                    (3, vec![Field::Blob(b"c2"), Field::Blob(b"sk0"), Field::Int(2)]),
                ],
            },
            TableData {
                name: "ConstraintPoints",
                sql: "CREATE TABLE ConstraintPoints(PointID BLOB PRIMARY KEY, SketchID BLOB, XPosition DOUBLE, YPosition DOUBLE, Type INT)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Blob(b"p0"), Field::Blob(b"sk0"), Field::Float(0.0), Field::Float(0.0), Field::Int(0)]),
                    (2, vec![Field::Blob(b"p1"), Field::Blob(b"sk0"), Field::Float(0.02), Field::Float(0.0), Field::Int(0)]),
                    (3, vec![Field::Blob(b"p2"), Field::Blob(b"sk0"), Field::Float(0.01), Field::Float(0.0), Field::Int(0)]),
                ],
            },
            TableData {
                name: "SketchLines",
                sql: "CREATE TABLE SketchLines(LineID BLOB PRIMARY KEY, StartPointID BLOB, EndPointID BLOB)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Blob(b"l1"), Field::Blob(b"p0"), Field::Blob(b"p1")])],
            },
            TableData {
                name: "SketchCircles",
                sql: "CREATE TABLE SketchCircles(CircleID BLOB PRIMARY KEY, CenterPointID BLOB, StartPointID BLOB)",
                without_rowid: false,
                rows: vec![
                    (1, vec![Field::Blob(b"c1"), Field::Blob(b"p0"), Field::Blob(b"p2")]),
                    (2, vec![Field::Blob(b"c2"), Field::Blob(b"p0"), Field::Blob(b"p1")]),
                ],
            },
            TableData {
                name: "ConstraintCircleRadius",
                sql: "CREATE TABLE ConstraintCircleRadius(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, CircleID BLOB, Radius DOUBLE)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Blob(b"r1"), Field::Blob(b"sk0"), Field::Blob(b"c1"), Field::Float(0.01)])],
            },
            TableData {
                name: "ConstraintHorizontalOrVerticalLine",
                sql: "CREATE TABLE ConstraintHorizontalOrVerticalLine(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, LineID BLOB, Type INT)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Blob(b"h1"), Field::Blob(b"sk0"), Field::Blob(b"l1"), Field::Int(0)])],
            },
            TableData {
                name: "ConstraintConcentricCirclesOrArcs",
                sql: "CREATE TABLE ConstraintConcentricCirclesOrArcs(ConstraintID BLOB PRIMARY KEY, SketchID BLOB, Circle1ID BLOB, Arc1ID BLOB, Circle2ID BLOB, Arc2ID BLOB)",
                without_rowid: false,
                rows: vec![(1, vec![Field::Blob(b"cc1"), Field::Blob(b"sk0"), Field::Blob(b"c1"), Field::Null, Field::Blob(b"c2"), Field::Null])],
            },
            TableData {
                name: "ConstructionGeometryPlanes",
                sql: "CREATE TABLE ConstructionGeometryPlanes(GeometryID BLOB PRIMARY KEY, Name BLOB, IsHidden INT, CenterXPosition DOUBLE, CenterYPosition DOUBLE, CenterZPosition DOUBLE, NormalXValue DOUBLE, NormalYValue DOUBLE, NormalZValue DOUBLE, Size DOUBLE, OrderInList INT)",
                without_rowid: false,
                rows: vec![(1, vec![
                    Field::Blob(b"pl0"), Field::Text("Plane"), Field::Int(0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.005),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(1.0),
                    Field::Float(0.05), Field::Int(0),
                ])],
            },
        ],
    );

    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&db), &options)
        .expect("decode bare sqlite shapr database");
    let findings = validate_neutral(decoded.ir()).expect("validate neutral IR");
    let errors: Vec<_> = findings
        .findings
        .iter()
        .filter(|f| f.severity == cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "unexpected validation errors: {errors:?}"
    );

    let ir = decoded.ir();
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(ir.design.sketch_constraints.len(), 3);
    assert!(ir.design.sketch_constraints.iter().any(|c| matches!(
        c.relation,
        SketchRelation::Radial {
            measure: RadialMeasure::Radius,
            ..
        }
    )));
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Horizontal { .. })));
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Native { .. })));
    assert!(ir.design.features.iter().any(|f| matches!(
        &f.definition.operation,
        FeatureOperation::Datum(d) if matches!(d.element, DatumElement::Plane(_))
    )));
    let native_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|l| Shapr3dLossCode::SketchConstraintNative.matches(l))
        .count();
    assert_eq!(native_losses, 1);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l)));
}

#[test]
fn emits_sketch_scan_capped_when_sketch_table_exceeds_btree_depth() {
    let page_size = 512_usize;
    let page_count = 36_u32;
    let mut db = vec![0_u8; page_size * usize::try_from(page_count).unwrap()];
    db[..16].copy_from_slice(b"SQLite format 3\0");
    db[16..18].copy_from_slice(&u16::try_from(page_size).unwrap().to_be_bytes());
    db[18] = 1;
    db[19] = 1;
    db[21] = 64;
    db[22] = 32;
    db[23] = 32;
    db[28..32].copy_from_slice(&page_count.to_be_bytes());
    db[56..60].copy_from_slice(&1_u32.to_be_bytes());

    let sql = CTRL_SQL;
    let master_db = crate::test_support::sqlite_db_with_options(
        page_size,
        0,
        &[TableData {
            name: "SketchControllers",
            sql,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(1), "S", 0, 0.0)],
        }],
    );
    db[..page_size].copy_from_slice(&master_db[..page_size]);
    db[28..32].copy_from_slice(&page_count.to_be_bytes());

    for page_no in 2..page_count {
        let base = usize::try_from(page_no - 1).unwrap() * page_size;
        db[base] = 0x05;
        db[base + 8..base + 12].copy_from_slice(&(page_no + 1).to_be_bytes());
    }
    let last_base = usize::try_from(page_count - 1).unwrap() * page_size;
    db[last_base] = 0x0d;

    let archive = zip_archive(&[("workspace", &db)], false);
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &options)
        .unwrap();
    assert!(decoded.ir().design.sketches.is_empty());
    assert!(decoded.ir().design.sketch_entities.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchScanCapped.matches(l)));
}

#[test]
fn rejects_radius_constraint_targeting_ellipse() {
    let ellipse_json = r#"{"type":5,"center":{"id":1,"x":0.0,"y":0.0},"direction":{"x":1.0,"y":0.0},"majorRadius":0.004,"minorRadius":0.002}"#;
    let radius_json = r#"{"type":21,"curve":1,"radius":0.004}"#;
    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![controller_row(1, Field::Int(700), "Ellipse", 0, 0.0)],
        },
        TableData {
            name: "SketchCurves",
            sql: CURVES_SQL,
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1),
                    Field::Int(700),
                    Field::Text(ellipse_json),
                    Field::Int(0),
                ],
            )],
        },
        TableData {
            name: "Constraints",
            sql: CONSTR_SQL,
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1),
                    Field::Int(700),
                    Field::Text(radius_json),
                    Field::Int(0),
                ],
            )],
        },
    ]);
    assert!(decoded.ir().design.sketch_constraints.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l)));
}

#[test]
fn rejects_legacy_curve_id_duplicated_across_sketches() {
    let decoded = decode_tables(&[
        TableData {
            name: "SketchControllers",
            sql: CTRL_SQL,
            without_rowid: false,
            rows: vec![
                controller_row(1, Field::Blob(b"s1"), "One", 0, 0.0),
                controller_row(2, Field::Blob(b"s2"), "Two", 0, 0.01),
            ],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID BLOB, SketchID BLOB, CurveType INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"dup"), Field::Blob(b"s1"), Field::Int(0)]),
                (2, vec![Field::Blob(b"dup"), Field::Blob(b"s2"), Field::Int(0)]),
            ],
        },
        TableData {
            name: "ConstraintPoints",
            sql: "CREATE TABLE ConstraintPoints(PointID BLOB PRIMARY KEY, SketchID BLOB, XPosition DOUBLE, YPosition DOUBLE, Type INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(b"p0"), Field::Blob(b"s1"), Field::Float(0.0), Field::Float(0.0), Field::Int(0)]),
                (2, vec![Field::Blob(b"p1"), Field::Blob(b"s1"), Field::Float(0.01), Field::Float(0.0), Field::Int(0)]),
            ],
        },
        TableData {
            name: "SketchLines",
            sql: "CREATE TABLE SketchLines(LineID BLOB PRIMARY KEY, StartPointID BLOB, EndPointID BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(b"dup"), Field::Blob(b"p0"), Field::Blob(b"p1")])],
        },
    ]);
    assert_eq!(decoded.ir().design.sketches.len(), 2);
    assert!(decoded.ir().design.sketch_entities.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::SketchRowUnreadable.matches(l)));
}

#[test]
fn a_legacy_constraint_reports_the_value_that_it_cannot_read() {
    let line = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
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
