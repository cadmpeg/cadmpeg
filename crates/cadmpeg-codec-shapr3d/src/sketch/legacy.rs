// SPDX-License-Identifier: Apache-2.0
//! Decoding of legacy typed `Constraint*` tables through the shared constraint builders.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::ops::sketch::{Contact, Operand, Planar};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::Shapr3dLossCode;
use crate::sqlite::{Row, ScanOutcome, SqliteDb};

use super::constraints::{
    self, angle_dim_from_rad_f64, length_dim_from_m_f64, non_negative_length_from_m,
    ConstraintOutcome, CurveEntry, SketchRefs,
};
use super::curves::CurveKind;
use super::{emit_constraint, ids, row_f64, row_item, row_sketch, SketchAccumulator};

const LEGACY_TABLES: &[&str] = &[
    "ConstraintAngleBetweenCurves",
    "ConstraintArcRadius",
    "ConstraintCircleRadius",
    "ConstraintConcentricCirclesOrArcs",
    "ConstraintDistanceBetweenPointAndLine",
    "ConstraintDistanceBetweenPoints",
    "ConstraintEqualLengthLines",
    "ConstraintEqualRadiusCirclesOrArcs",
    "ConstraintHorizontalOrVerticalLine",
    "ConstraintMidpointOnLine",
    "ConstraintParallelLine",
    "ConstraintPerpendicularLine",
    "ConstraintPointOnArc",
    "ConstraintPointOnCircle",
    "ConstraintPointOnLine",
    "ConstraintPointOnSpline",
    "ConstraintSymmetryArcOrCircle",
    "ConstraintSymmetryLineLine",
    "ConstraintSymmetryPointPoint",
    "ConstraintTangentArcOrCircle",
    "ConstraintTangentLineAndArcOrCircle",
    "ConstraintTangentLineAndLine",
    "ConstraintTangentSplineOnCurve",
];

fn row_curve(refs: &SketchRefs<'_>, row: &Row<'_, '_>, col: &str) -> Option<CurveEntry> {
    let key = ids::raw_value_key(&row.get(col))?;
    refs.curves.get(&key).cloned()
}

fn row_circle_or_arc(
    refs: &SketchRefs<'_>,
    row: &Row<'_, '_>,
    circle_col: &str,
    arc_col: &str,
) -> Option<CurveEntry> {
    row_curve(refs, row, circle_col).or_else(|| row_curve(refs, row, arc_col))
}

fn row_point(refs: &mut SketchRefs<'_>, row: &Row<'_, '_>, col: &str) -> Option<Operand<Planar>> {
    let key = ids::raw_value_key(&row.get(col))?;
    (refs.resolve_point)(&key)
}

fn need_curve(refs: &SketchRefs<'_>, row: &Row<'_, '_>, col: &str) -> Result<CurveEntry, String> {
    row_curve(refs, row, col).ok_or_else(|| format!("missing {col}"))
}

fn need_point(
    refs: &mut SketchRefs<'_>,
    row: &Row<'_, '_>,
    col: &str,
) -> Result<Operand<Planar>, String> {
    row_point(refs, row, col).ok_or_else(|| format!("missing {col}"))
}

fn need_round_pair(refs: &SketchRefs<'_>, row: &Row<'_, '_>) -> Result<[CurveEntry; 2], String> {
    let first = row_circle_or_arc(refs, row, "Circle1ID", "Arc1ID")
        .ok_or_else(|| "missing first circle/arc".to_owned())?;
    let second = row_circle_or_arc(refs, row, "Circle2ID", "Arc2ID")
        .ok_or_else(|| "missing second circle/arc".to_owned())?;
    Ok([first, second])
}

fn is_unverified_legacy_table(table: &str) -> bool {
    matches!(
        table,
        "ConstraintAngleBetweenCurves"
            | "ConstraintDistanceBetweenPointAndLine"
            | "ConstraintEqualLengthLines"
            | "ConstraintMidpointOnLine"
            | "ConstraintParallelLine"
            | "ConstraintPointOnArc"
            | "ConstraintTangentLineAndLine"
            | "ConstraintTangentSplineOnCurve"
    )
}

fn decode_row(
    table: &str,
    refs: &mut SketchRefs<'_>,
    row: &Row<'_, '_>,
    raw_id: &str,
    notes: &mut Vec<&'static str>,
) -> Result<ConstraintOutcome, String> {
    match table {
        "ConstraintAngleBetweenCurves" => {
            let c1 = need_curve(refs, row, "CurveID1")?;
            let c2 = need_curve(refs, row, "CurveID2")?;
            let value = row_f64(row, "Angle")
                .and_then(angle_dim_from_rad_f64)
                .ok_or_else(|| "invalid Angle".to_owned())?;
            let mut at_end = |column: &str, note: &'static str| {
                row.get_bool(column).unwrap_or_else(|| {
                    notes.push(note);
                    false
                })
            };
            let p1_end = at_end(
                "PointOfCurve1IsEndPoint",
                "PointOfCurve1IsEndPoint does not read; the start of the curve is assumed",
            );
            let p2_end = at_end(
                "PointOfCurve2IsEndPoint",
                "PointOfCurve2IsEndPoint does not read; the start of the curve is assumed",
            );
            // Reversing curve1 leaves the counterclockwise angle equal to reversing curve2.
            Ok(constraints::build_angle_lines(
                refs,
                raw_id,
                &c1,
                &c2,
                p1_end ^ p2_end,
                value,
                "shapr3d:legacy-angle-between-curves",
            ))
        }
        "ConstraintArcRadius" => {
            let arc = need_curve(refs, row, "ArcID")?;
            let value = row_f64(row, "Radius")
                .and_then(length_dim_from_m_f64)
                .ok_or_else(|| "invalid Radius".to_owned())?;
            constraints::build_radial(refs, raw_id, &arc, value)
        }
        "ConstraintCircleRadius" => {
            let circle = need_curve(refs, row, "CircleID")?;
            let value = row_f64(row, "Radius")
                .and_then(length_dim_from_m_f64)
                .ok_or_else(|| "invalid Radius".to_owned())?;
            constraints::build_radial(refs, raw_id, &circle, value)
        }
        "ConstraintConcentricCirclesOrArcs" => {
            let [c1, c2] = need_round_pair(refs, row)?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-concentric",
                vec![c1.operand(), c2.operand()],
                Vec::new(),
                false,
                "concentric constraint kept native".to_owned(),
            ))
        }
        "ConstraintDistanceBetweenPointAndLine" => {
            let line = need_curve(refs, row, "LineID")?;
            if line.kind != CurveKind::Line {
                return Err("point-line distance targets non-line curve".to_owned());
            }
            let point = need_point(refs, row, "PointID")?;
            let value = row_f64(row, "Distance")
                .and_then(non_negative_length_from_m)
                .ok_or_else(|| "invalid Distance".to_owned())?;
            Ok(constraints::build_distance_aligned(
                refs,
                raw_id,
                point,
                line.operand(),
                value,
            ))
        }
        "ConstraintDistanceBetweenPoints" => {
            let p1 = need_point(refs, row, "PointID1")?;
            let p2 = need_point(refs, row, "PointID2")?;
            let dist = row_f64(row, "Distance")
                .and_then(non_negative_length_from_m)
                .ok_or_else(|| "invalid Distance".to_owned())?;
            let kind = row.get_i64("TypeOfConstraint").unwrap_or_else(|| {
                notes.push("TypeOfConstraint does not read; the aligned distance is assumed");
                2
            });
            if kind == 2 {
                Ok(constraints::build_distance_aligned(
                    refs, raw_id, p1, p2, dist,
                ))
            } else {
                Ok(constraints::build_native_simple(
                    refs,
                    raw_id,
                    "shapr3d:legacy-distance-between-points",
                    vec![p1, p2],
                    vec![ScalarDimension::Length(dist)],
                    false,
                    format!("point distance TypeOfConstraint {kind} kept native"),
                ))
            }
        }
        "ConstraintEqualLengthLines" => {
            let l1 = need_curve(refs, row, "Line1ID")?;
            let l2 = need_curve(refs, row, "Line2ID")?;
            constraints::build_equal_lines(refs, raw_id, &l1, &l2)
        }
        "ConstraintEqualRadiusCirclesOrArcs" => {
            let [c1, c2] = need_round_pair(refs, row)?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-equal-radius",
                vec![c1.operand(), c2.operand()],
                Vec::new(),
                false,
                "equal-radius constraint kept native".to_owned(),
            ))
        }
        "ConstraintHorizontalOrVerticalLine" => {
            let line = need_curve(refs, row, "LineID")?;
            let Some(axis) = row.get_i64("Type") else {
                return Ok(constraints::build_native_simple(
                    refs,
                    raw_id,
                    "shapr3d:legacy-horizontal-vertical",
                    vec![line.operand()],
                    Vec::new(),
                    false,
                    "horizontal/vertical constraint missing Type kept native".to_owned(),
                ));
            };
            constraints::build_horizontal_vertical(
                refs,
                raw_id,
                &line,
                axis,
                "shapr3d:legacy-horizontal-vertical",
            )
        }
        "ConstraintMidpointOnLine" => {
            let line = need_curve(refs, row, "LineID")?;
            let point = need_point(refs, row, "PointID")?;
            constraints::build_midpoint(refs, raw_id, point, &line, "shapr3d:legacy-midpoint")
        }
        "ConstraintParallelLine" => {
            let l1 = need_curve(refs, row, "Line1ID")?;
            let l2 = need_curve(refs, row, "Line2ID")?;
            constraints::build_parallel(refs, raw_id, &l1, &l2)
        }
        "ConstraintPerpendicularLine" => {
            let l1 = need_curve(refs, row, "Line1ID")?;
            let l2 = need_curve(refs, row, "Line2ID")?;
            constraints::build_perpendicular(refs, raw_id, &l1, &l2)
        }
        // Legacy ConstraintPointOnArc names its arc foreign-key column `CircleID`.
        "ConstraintPointOnArc" => {
            let arc = row_curve(refs, row, "CircleID")
                .or_else(|| row_curve(refs, row, "ArcID"))
                .ok_or_else(|| "missing arc id".to_owned())?;
            let point = need_point(refs, row, "PointID")?;
            Ok(constraints::build_point_on_curve(refs, raw_id, point, &arc))
        }
        "ConstraintPointOnCircle" => {
            let circle = need_curve(refs, row, "CircleID")?;
            let point = need_point(refs, row, "PointID")?;
            Ok(constraints::build_point_on_curve(
                refs, raw_id, point, &circle,
            ))
        }
        "ConstraintPointOnLine" => {
            let line = need_curve(refs, row, "LineID")?;
            let point = need_point(refs, row, "PointID")?;
            Ok(constraints::build_point_on_curve(
                refs, raw_id, point, &line,
            ))
        }
        "ConstraintPointOnSpline" => {
            let spline = need_curve(refs, row, "SplineID")?;
            let point = need_point(refs, row, "PointID")?;
            Ok(constraints::build_point_on_curve(
                refs, raw_id, point, &spline,
            ))
        }
        "ConstraintSymmetryArcOrCircle" => {
            let [c1, c2] = need_round_pair(refs, row)?;
            let axis = need_curve(refs, row, "AxisID")?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-symmetry-arc-or-circle",
                vec![c1.operand(), c2.operand(), axis.operand()],
                Vec::new(),
                false,
                "symmetry constraint kept native".to_owned(),
            ))
        }
        "ConstraintSymmetryLineLine" => {
            let l1 = need_curve(refs, row, "Line1ID")?;
            let l2 = need_curve(refs, row, "Line2ID")?;
            let axis = need_curve(refs, row, "AxisID")?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-symmetry-line-line",
                vec![l1.operand(), l2.operand(), axis.operand()],
                Vec::new(),
                false,
                "symmetry constraint kept native".to_owned(),
            ))
        }
        "ConstraintSymmetryPointPoint" => {
            let p1 = need_point(refs, row, "Point1ID")?;
            let p2 = need_point(refs, row, "Point2ID")?;
            let axis = need_curve(refs, row, "AxisID")?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-symmetry-point-point",
                vec![p1, p2, axis.operand()],
                Vec::new(),
                false,
                "symmetry constraint kept native".to_owned(),
            ))
        }
        "ConstraintTangentArcOrCircle" => {
            let [c1, c2] = need_round_pair(refs, row)?;
            Ok(constraints::build_tangent(refs, raw_id, &c1, &c2, None))
        }
        "ConstraintTangentLineAndArcOrCircle" => {
            let line = need_curve(refs, row, "LineID")?;
            let other = row_circle_or_arc(refs, row, "CircleID", "ArcID")
                .ok_or_else(|| "missing circle/arc".to_owned())?;
            Ok(constraints::build_tangent(
                refs, raw_id, &line, &other, None,
            ))
        }
        "ConstraintTangentLineAndLine" => {
            let l1 = need_curve(refs, row, "Line1ID")?;
            let l2 = need_curve(refs, row, "Line2ID")?;
            Ok(constraints::build_tangent(refs, raw_id, &l1, &l2, None))
        }
        "ConstraintTangentSplineOnCurve" => {
            let c1 = need_curve(refs, row, "Curve1ID")?;
            let c2 = need_curve(refs, row, "Curve2ID")?;
            let contact = match row_point(refs, row, "PointID") {
                Some(Operand::Entity(pt)) => Some(Contact::Via(pt)),
                _ => {
                    if ids::raw_value_key(&row.get("PointID")).is_some() {
                        notes.push(
                            "PointID names no sketch point entity; the tangent states no contact",
                        );
                    }
                    None
                }
            };
            Ok(constraints::build_tangent(refs, raw_id, &c1, &c2, contact))
        }
        _ => Err(format!("unhandled legacy constraint table {table}")),
    }
}

pub(super) fn decode_legacy_constraints(
    db: &SqliteDb<'_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let mut scan_capped = false;
    let mut seen_constraints = BTreeSet::<(String, String)>::new();

    for &table in LEGACY_TABLES {
        let outcome = db.scan_table(table, |row| {
            let Some((sk_key, acc)) = row_sketch(&row, table, sketches, losses) else {
                return Ok(());
            };
            let Some(raw_id) = row_item(
                &row,
                table,
                "ConstraintID",
                Some(table),
                &sk_key,
                &mut seen_constraints,
                losses,
            ) else {
                return Ok(());
            };
            let mut notes = Vec::new();
            let result = acc.with_refs(ir, |refs| {
                decode_row(table, refs, &row, &raw_id, &mut notes)
            });
            let subject = format!("{table} row {raw_id} in sketch {sk_key}");
            losses.extend(notes.into_iter().map(|note| {
                Shapr3dLossCode::SketchRowUnreadable.note(format!("{subject}: {note}"))
            }));
            if emit_constraint(&subject, result, ir, losses) && is_unverified_legacy_table(table) {
                losses.push(Shapr3dLossCode::SketchConstraintUnverified.note(format!(
                    "{subject}: legacy table layout and semantics are not established"
                )));
            }
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    Ok(scan_capped)
}
