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
use super::{ids, row_bool, row_f64, row_i64, SketchAccumulator};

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

fn emit_outcome(
    table: &str,
    raw_id: &str,
    sk_key: &str,
    result: Result<ConstraintOutcome, String>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    match result {
        Ok(ConstraintOutcome::Neutral(constraint)) => {
            ir.design.sketch_constraints.push(constraint);
            if is_unverified_legacy_table(table) {
                losses.push(Shapr3dLossCode::SketchConstraintUnverified.note(format!(
                    "{table} row {raw_id} in sketch {sk_key}: legacy table layout and semantics are not established"
                )));
            }
        }
        Ok(ConstraintOutcome::Native(constraint, reason)) => {
            ir.design.sketch_constraints.push(constraint);
            losses.push(
                Shapr3dLossCode::SketchConstraintNative
                    .note(format!("{table} row {raw_id} in sketch {sk_key}: {reason}")),
            );
        }
        Err(reason) => {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("{table} row {raw_id} in sketch {sk_key}: {reason}")),
            );
        }
    }
}

fn decode_row(
    table: &str,
    refs: &mut SketchRefs<'_>,
    row: &Row<'_, '_>,
    raw_id: &str,
) -> Result<ConstraintOutcome, String> {
    match table {
        "ConstraintAngleBetweenCurves" => {
            let c1 =
                row_curve(refs, row, "CurveID1").ok_or_else(|| "missing CurveID1".to_owned())?;
            let c2 =
                row_curve(refs, row, "CurveID2").ok_or_else(|| "missing CurveID2".to_owned())?;
            let value = row_f64(row, "Angle")
                .and_then(angle_dim_from_rad_f64)
                .ok_or_else(|| "invalid Angle".to_owned())?;
            let p1_end = row_bool(row, "PointOfCurve1IsEndPoint").unwrap_or(false);
            let p2_end = row_bool(row, "PointOfCurve2IsEndPoint").unwrap_or(false);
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
            let arc = row_curve(refs, row, "ArcID").ok_or_else(|| "missing ArcID".to_owned())?;
            let value = row_f64(row, "Radius")
                .and_then(length_dim_from_m_f64)
                .ok_or_else(|| "invalid Radius".to_owned())?;
            constraints::build_radial(refs, raw_id, &arc, value)
        }
        "ConstraintCircleRadius" => {
            let circle =
                row_curve(refs, row, "CircleID").ok_or_else(|| "missing CircleID".to_owned())?;
            let value = row_f64(row, "Radius")
                .and_then(length_dim_from_m_f64)
                .ok_or_else(|| "invalid Radius".to_owned())?;
            constraints::build_radial(refs, raw_id, &circle, value)
        }
        "ConstraintConcentricCirclesOrArcs" => {
            let c1 = row_circle_or_arc(refs, row, "Circle1ID", "Arc1ID")
                .ok_or_else(|| "missing first circle/arc".to_owned())?;
            let c2 = row_circle_or_arc(refs, row, "Circle2ID", "Arc2ID")
                .ok_or_else(|| "missing second circle/arc".to_owned())?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-concentric",
                vec![Operand::Entity(c1.entity_id), Operand::Entity(c2.entity_id)],
                Vec::new(),
                false,
                "concentric constraint kept native".to_owned(),
            ))
        }
        "ConstraintDistanceBetweenPointAndLine" => {
            let line = row_curve(refs, row, "LineID").ok_or_else(|| "missing LineID".to_owned())?;
            if line.kind != CurveKind::Line {
                return Err("point-line distance targets non-line curve".to_owned());
            }
            let point =
                row_point(refs, row, "PointID").ok_or_else(|| "missing PointID".to_owned())?;
            let value = row_f64(row, "Distance")
                .and_then(non_negative_length_from_m)
                .ok_or_else(|| "invalid Distance".to_owned())?;
            Ok(constraints::build_distance_aligned(
                refs,
                raw_id,
                point,
                Operand::Entity(line.entity_id),
                value,
            ))
        }
        "ConstraintDistanceBetweenPoints" => {
            let p1 =
                row_point(refs, row, "PointID1").ok_or_else(|| "missing PointID1".to_owned())?;
            let p2 =
                row_point(refs, row, "PointID2").ok_or_else(|| "missing PointID2".to_owned())?;
            let dist = row_f64(row, "Distance")
                .and_then(non_negative_length_from_m)
                .ok_or_else(|| "invalid Distance".to_owned())?;
            let kind = row_i64(row, "TypeOfConstraint").unwrap_or(2);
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
            let l1 = row_curve(refs, row, "Line1ID").ok_or_else(|| "missing Line1ID".to_owned())?;
            let l2 = row_curve(refs, row, "Line2ID").ok_or_else(|| "missing Line2ID".to_owned())?;
            constraints::build_equal_lines(refs, raw_id, &l1, &l2)
        }
        "ConstraintEqualRadiusCirclesOrArcs" => {
            let c1 = row_circle_or_arc(refs, row, "Circle1ID", "Arc1ID")
                .ok_or_else(|| "missing first circle/arc".to_owned())?;
            let c2 = row_circle_or_arc(refs, row, "Circle2ID", "Arc2ID")
                .ok_or_else(|| "missing second circle/arc".to_owned())?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-equal-radius",
                vec![Operand::Entity(c1.entity_id), Operand::Entity(c2.entity_id)],
                Vec::new(),
                false,
                "equal-radius constraint kept native".to_owned(),
            ))
        }
        "ConstraintHorizontalOrVerticalLine" => {
            let line = row_curve(refs, row, "LineID").ok_or_else(|| "missing LineID".to_owned())?;
            let Some(axis) = row_i64(row, "Type") else {
                return Ok(constraints::build_native_simple(
                    refs,
                    raw_id,
                    "shapr3d:legacy-horizontal-vertical",
                    vec![Operand::Entity(line.entity_id)],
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
            let line = row_curve(refs, row, "LineID").ok_or_else(|| "missing LineID".to_owned())?;
            let point =
                row_point(refs, row, "PointID").ok_or_else(|| "missing PointID".to_owned())?;
            constraints::build_midpoint(refs, raw_id, point, &line, "shapr3d:legacy-midpoint")
        }
        "ConstraintParallelLine" => {
            let l1 = row_curve(refs, row, "Line1ID").ok_or_else(|| "missing Line1ID".to_owned())?;
            let l2 = row_curve(refs, row, "Line2ID").ok_or_else(|| "missing Line2ID".to_owned())?;
            constraints::build_parallel(refs, raw_id, &l1, &l2)
        }
        "ConstraintPerpendicularLine" => {
            let l1 = row_curve(refs, row, "Line1ID").ok_or_else(|| "missing Line1ID".to_owned())?;
            let l2 = row_curve(refs, row, "Line2ID").ok_or_else(|| "missing Line2ID".to_owned())?;
            constraints::build_perpendicular(refs, raw_id, &l1, &l2)
        }
        // Legacy ConstraintPointOnArc names its arc foreign-key column `CircleID`.
        "ConstraintPointOnArc" => {
            let arc = row_curve(refs, row, "CircleID")
                .or_else(|| row_curve(refs, row, "ArcID"))
                .ok_or_else(|| "missing arc id".to_owned())?;
            let point =
                row_point(refs, row, "PointID").ok_or_else(|| "missing PointID".to_owned())?;
            Ok(constraints::build_point_on_curve(refs, raw_id, point, &arc))
        }
        "ConstraintPointOnCircle" => {
            let circle =
                row_curve(refs, row, "CircleID").ok_or_else(|| "missing CircleID".to_owned())?;
            let point =
                row_point(refs, row, "PointID").ok_or_else(|| "missing PointID".to_owned())?;
            Ok(constraints::build_point_on_curve(
                refs, raw_id, point, &circle,
            ))
        }
        "ConstraintPointOnLine" => {
            let line = row_curve(refs, row, "LineID").ok_or_else(|| "missing LineID".to_owned())?;
            let point =
                row_point(refs, row, "PointID").ok_or_else(|| "missing PointID".to_owned())?;
            Ok(constraints::build_point_on_curve(
                refs, raw_id, point, &line,
            ))
        }
        "ConstraintPointOnSpline" => {
            let spline =
                row_curve(refs, row, "SplineID").ok_or_else(|| "missing SplineID".to_owned())?;
            let point =
                row_point(refs, row, "PointID").ok_or_else(|| "missing PointID".to_owned())?;
            Ok(constraints::build_point_on_curve(
                refs, raw_id, point, &spline,
            ))
        }
        "ConstraintSymmetryArcOrCircle" => {
            let c1 = row_circle_or_arc(refs, row, "Circle1ID", "Arc1ID")
                .ok_or_else(|| "missing first circle/arc".to_owned())?;
            let c2 = row_circle_or_arc(refs, row, "Circle2ID", "Arc2ID")
                .ok_or_else(|| "missing second circle/arc".to_owned())?;
            let axis = row_curve(refs, row, "AxisID").ok_or_else(|| "missing AxisID".to_owned())?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-symmetry-arc-or-circle",
                vec![
                    Operand::Entity(c1.entity_id),
                    Operand::Entity(c2.entity_id),
                    Operand::Entity(axis.entity_id),
                ],
                Vec::new(),
                false,
                "symmetry constraint kept native".to_owned(),
            ))
        }
        "ConstraintSymmetryLineLine" => {
            let l1 = row_curve(refs, row, "Line1ID").ok_or_else(|| "missing Line1ID".to_owned())?;
            let l2 = row_curve(refs, row, "Line2ID").ok_or_else(|| "missing Line2ID".to_owned())?;
            let axis = row_curve(refs, row, "AxisID").ok_or_else(|| "missing AxisID".to_owned())?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-symmetry-line-line",
                vec![
                    Operand::Entity(l1.entity_id),
                    Operand::Entity(l2.entity_id),
                    Operand::Entity(axis.entity_id),
                ],
                Vec::new(),
                false,
                "symmetry constraint kept native".to_owned(),
            ))
        }
        "ConstraintSymmetryPointPoint" => {
            let p1 =
                row_point(refs, row, "Point1ID").ok_or_else(|| "missing Point1ID".to_owned())?;
            let p2 =
                row_point(refs, row, "Point2ID").ok_or_else(|| "missing Point2ID".to_owned())?;
            let axis = row_curve(refs, row, "AxisID").ok_or_else(|| "missing AxisID".to_owned())?;
            Ok(constraints::build_native_simple(
                refs,
                raw_id,
                "shapr3d:legacy-symmetry-point-point",
                vec![p1, p2, Operand::Entity(axis.entity_id)],
                Vec::new(),
                false,
                "symmetry constraint kept native".to_owned(),
            ))
        }
        "ConstraintTangentArcOrCircle" => {
            let c1 = row_circle_or_arc(refs, row, "Circle1ID", "Arc1ID")
                .ok_or_else(|| "missing first circle/arc".to_owned())?;
            let c2 = row_circle_or_arc(refs, row, "Circle2ID", "Arc2ID")
                .ok_or_else(|| "missing second circle/arc".to_owned())?;
            Ok(constraints::build_tangent(refs, raw_id, &c1, &c2, None))
        }
        "ConstraintTangentLineAndArcOrCircle" => {
            let line = row_curve(refs, row, "LineID").ok_or_else(|| "missing LineID".to_owned())?;
            let other = row_circle_or_arc(refs, row, "CircleID", "ArcID")
                .ok_or_else(|| "missing circle/arc".to_owned())?;
            Ok(constraints::build_tangent(
                refs, raw_id, &line, &other, None,
            ))
        }
        "ConstraintTangentLineAndLine" => {
            let l1 = row_curve(refs, row, "Line1ID").ok_or_else(|| "missing Line1ID".to_owned())?;
            let l2 = row_curve(refs, row, "Line2ID").ok_or_else(|| "missing Line2ID".to_owned())?;
            Ok(constraints::build_tangent(refs, raw_id, &l1, &l2, None))
        }
        "ConstraintTangentSplineOnCurve" => {
            let c1 =
                row_curve(refs, row, "Curve1ID").ok_or_else(|| "missing Curve1ID".to_owned())?;
            let c2 =
                row_curve(refs, row, "Curve2ID").ok_or_else(|| "missing Curve2ID".to_owned())?;
            let contact = match row_point(refs, row, "PointID") {
                Some(Operand::Entity(pt)) => Some(Contact::Via(pt)),
                _ => None,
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
        if !db.has_table(table) {
            continue;
        }
        let outcome = db.scan_table(table, |row| {
            let Some(sk_key) = ids::raw_value_key(&row.get("SketchID")) else {
                losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("{table} row lacks SketchID")),
                );
                return Ok(());
            };
            let raw_id = ids::raw_value_key(&row.get("ConstraintID"))
                .or_else(|| row.rowid().map(|id| format!("{table}-{id}")));
            let Some(raw_id) = raw_id else {
                losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("{table} row in sketch {sk_key} lacks ConstraintID")),
                );
                return Ok(());
            };
            let Some(acc) = sketches.get_mut(&sk_key) else {
                losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "{table} row {raw_id} references unknown sketch {sk_key}"
                )));
                return Ok(());
            };
            if !seen_constraints.insert((sk_key.clone(), raw_id.clone())) {
                losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "duplicate legacy constraint {raw_id} in sketch {sk_key}"
                )));
                return Ok(());
            }
            let result = acc.with_refs(ir, |refs| decode_row(table, refs, &row, &raw_id));
            emit_outcome(table, &raw_id, &sk_key, result, ir, losses);
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    Ok(scan_capped)
}
