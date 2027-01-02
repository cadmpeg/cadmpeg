// SPDX-License-Identifier: Apache-2.0
//! Decoding of `Shapr3D` sketches, constraints, and construction geometry.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod constraints;
mod curves;
mod ids;
pub(crate) use ids::field_id_key;
mod legacy;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{AxisValue, Construction, FrameValue, PlaneValue};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve, Sketch, SketchEntity,
    SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::{IdentityKey, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector3};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::{identity_key, CadIr};
use serde_json::Value;

use crate::history::value::METRES_TO_MM;
use crate::loss::Shapr3dLossCode;
use crate::sqlite::{Row, ScanOutcome, SqliteDb, SqliteValue};

use self::constraints::{ConstraintOutcome, CurveEntry, SketchRefs};
use self::curves::{
    decode_json_curve, decode_nurbs_value, finite_point2_mm, make_arc_curve, mm_from_m,
    orient_legacy_arc_ccw, CurveDecodeError, CurveKind, CurveWarning, DecodedCurve, PointRecord,
    EPS_LEN_MM,
};

const HISTORY_CONSTRAINT_TABLES: &[&str] = &[
    "HistorySketchConstraints",
    "HistorySketchDescriptorOrder",
    "HistorySketchPointCoincidences",
    "SketchPatternCurveTracking",
];

const HISTORY_REF_TABLES: &[&str] = &[
    "HistoryManagedSketchCurves",
    "HistoryManagedSketchPoints",
    "MaterializedCurveNameToCurveID",
    "MaterializedPointNameToPointID",
    "MissingReferenceNamesToCurves",
    "BrokenCurveIDToSourceName",
    "SketchCurveSuccessors",
];

const AUX_PENDING_TABLES: &[&str] = &[
    "SketchCurveProperties",
    "ConstraintsToMissingReferencePoints",
];

const ORIGIN_EPS_MM: f64 = 1e-9;

fn row_f64(row: &Row<'_, '_>, name: &str) -> Option<f64> {
    match row.get(name) {
        SqliteValue::Float(value) => Some(value),
        SqliteValue::Int(value) => f64_from_i64(value),
        _ => None,
    }
}

/// The sketch that owns `row`; reports a row whose sketch is not readable.
fn row_sketch<'a>(
    row: &Row<'_, '_>,
    table: &str,
    sketches: &'a mut BTreeMap<String, SketchAccumulator>,
    losses: &mut Vec<LossNote>,
) -> Option<(String, &'a mut SketchAccumulator)> {
    let Some(key) = ids::raw_value_key(&row.get("SketchID")) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note(format!("{table} row lacks a readable SketchID")),
        );
        return None;
    };
    let Some(sketch) = sketches.get_mut(&key) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note(format!("{table} row references unknown sketch {key}")),
        );
        return None;
    };
    Some((key, sketch))
}

/// The key of `row` in its sketch, from `column` or from the row id under
/// `rowid_prefix`. A key that the sketch already holds is reported.
fn row_item(
    row: &Row<'_, '_>,
    table: &str,
    column: &str,
    rowid_prefix: Option<&str>,
    sketch: &str,
    seen: &mut BTreeSet<(String, String)>,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    let from_rowid = || Some(format!("{}-{}", rowid_prefix?, row.rowid()?));
    let Some(key) = ids::raw_value_key(&row.get(column)).or_else(from_rowid) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note(format!("{table} row in sketch {sketch} lacks {column}")),
        );
        return None;
    };
    if !seen.insert((sketch.to_owned(), key.clone())) {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "duplicate {table} {column} {key} in sketch {sketch}"
        )));
        return None;
    }
    Some(key)
}

/// The JSON document in `column`; `None` when it is absent or was reported.
fn row_json(
    ctx: &DecodeContext<'_>,
    row: &Row<'_, '_>,
    column: &str,
    operation: &'static str,
    subject: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Value>, CodecError> {
    let Some(text) = row.get_text(column) else {
        return Ok(None);
    };
    Shapr3dLossCode::SketchRowUnreadable.optional(
        ctx.parse_json_value(&text, operation),
        format_args!("{operation} of {subject} unreadable"),
        losses,
    )
}

fn row_vec3(row: &Row<'_, '_>, columns: [&str; 3], scale: f64) -> Option<Vector3> {
    let [x, y, z] = columns.map(|column| row_f64(row, column).map(|value| value * scale));
    Some(Vector3::new(x?, y?, z?))
}

fn note_hidden(settings: &mut NativeOptions, subject: &str, losses: &mut Vec<LossNote>) {
    settings.insert(
        cadmpeg_ir::codec_name!("shapr3d:hidden"),
        NativeOption::Bool(Dimension::Literal(true)),
    );
    losses.push(
        Shapr3dLossCode::SketchVisibilityNotTransferred.note(format!(
            "{subject} visibility flag (hidden) has no neutral representation"
        )),
    );
}

fn push_group(
    ir: &mut CadIr,
    definition: &ProductDefinitionId,
    key: IdentityKey,
    name: &str,
    features: Vec<Feature>,
) {
    let id = crate::ids::container_id(key);
    ir.design.containers.push(Container::Unordered {
        id: id.clone(),
        name: Some(name.to_owned()),
        kind: UnorderedKind::Group,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
    });
    ir.design.features.extend(features);
    ir.scope_entry(definition).roots.push(id);
}

struct SketchAccumulator {
    key: String,
    sketch_id: SketchId,
    feature_id: cadmpeg_ir::design::ids::FeatureId,
    name: Option<String>,
    hidden: bool,
    frame: FrameValue,
    construction_ids: BTreeSet<String>,
    has_construction_row: bool,
    curves: BTreeMap<String, CurveEntry>,
    points: BTreeMap<String, PointSource>,
    emitted_helpers: BTreeMap<String, SketchEntityId>,
}

#[derive(Clone)]
enum PointSource {
    CurveRoles {
        roles: Vec<(SketchEntityId, DefiningRole)>,
        pos_mm: FinitePoint2,
    },
    Origin,
    Standalone {
        tag: &'static str,
        pos_mm: FinitePoint2,
    },
}

fn push_unique_role(
    roles: &mut Vec<(SketchEntityId, DefiningRole)>,
    curve_entity: SketchEntityId,
    role: DefiningRole,
) {
    if !roles
        .iter()
        .any(|(existing, existing_role)| existing == &curve_entity && existing_role == &role)
    {
        roles.push((curve_entity, role));
    }
}

fn emit_point_operand(
    controller_key: &str,
    sketch_id: &SketchId,
    points: &BTreeMap<String, PointSource>,
    emitted_helpers: &mut BTreeMap<String, SketchEntityId>,
    entities: &mut Vec<SketchEntity<Planar>>,
    point_key: &str,
) -> Option<Operand<Planar>> {
    if let Some(existing) = emitted_helpers.get(point_key) {
        return Some(Operand::Entity(existing.clone()));
    }
    let source = points.get(point_key)?.clone();
    let mut emit = |tag: &str, roles, pos_mm| {
        let id = ids::entity_id(controller_key, tag, point_key);
        entities.push(SketchEntity {
            roles,
            ..SketchEntity::new(
                id.clone(),
                sketch_id.clone(),
                EntityDefinition::Free(PlanarCurve::Point(pos_mm)),
            )
        });
        emitted_helpers.insert(point_key.to_owned(), id.clone());
        Operand::Entity(id)
    };
    match source {
        PointSource::Origin => Some(constraints::origin_operand()),
        PointSource::CurveRoles { roles, pos_mm } => {
            let roles = roles
                .into_iter()
                .map(|(of, role)| EntityRole { of, role })
                .collect();
            Some(emit("p", roles, pos_mm))
        }
        PointSource::Standalone { tag, pos_mm } => Some(emit(tag, Vec::new(), pos_mm)),
    }
}

impl SketchAccumulator {
    fn add_curve_role(
        &mut self,
        point_key: String,
        curve_entity: SketchEntityId,
        role: DefiningRole,
        pos_mm: FinitePoint2,
    ) {
        match self.points.get_mut(&point_key) {
            Some(PointSource::CurveRoles { roles, .. }) => {
                push_unique_role(roles, curve_entity, role);
            }
            Some(PointSource::Standalone { .. }) | None => {
                self.points.insert(
                    point_key,
                    PointSource::CurveRoles {
                        roles: vec![(curve_entity, role)],
                        pos_mm,
                    },
                );
            }
            Some(PointSource::Origin) => {}
        }
    }

    fn resolve_point(
        &mut self,
        point_key: &str,
        entities: &mut Vec<SketchEntity<Planar>>,
    ) -> Option<Operand<Planar>> {
        emit_point_operand(
            &self.key,
            &self.sketch_id,
            &self.points,
            &mut self.emitted_helpers,
            entities,
            point_key,
        )
    }

    fn with_refs<R>(&mut self, ir: &mut CadIr, f: impl FnOnce(&mut SketchRefs<'_>) -> R) -> R {
        let Self {
            key,
            sketch_id,
            curves,
            points,
            emitted_helpers,
            ..
        } = self;
        let entities = &mut ir.design.sketch_entities;
        let mut resolve = |pt_key: &str| {
            emit_point_operand(key, sketch_id, points, emitted_helpers, entities, pt_key)
        };
        let mut refs = SketchRefs {
            controller_key: key,
            sketch_id,
            curves,
            resolve_point: &mut resolve,
        };
        f(&mut refs)
    }
}

pub(crate) fn decode_into(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut scan_capped = false;
    let mut sketches = BTreeMap::<String, SketchAccumulator>::new();
    let mut sketch_order = Vec::<String>::new();

    let outcome = db.scan_table("SketchControllers", |row| {
        read_controller_row(&row, &mut sketches, &mut sketch_order, losses);
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;

    if !sketches.is_empty() {
        let outcome = db.scan_table("ConstructionSketches", |row| {
            read_construction_row(ctx, &row, &mut sketches, losses)
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;

        let is_json_curves = db
            .table("SketchCurves")
            .is_some_and(|schema| schema.has_column("Data"));
        if is_json_curves {
            scan_capped |= decode_json_curves_table(ctx, db, &mut sketches, ir, losses)?;
        } else if db.has_table("SketchCurves") {
            scan_capped |= decode_legacy_curves(ctx, db, &mut sketches, ir, losses)?;
            scan_capped |= legacy::decode_legacy_constraints(db, &mut sketches, ir, losses)?;
        }

        let outcome = db.scan_table("StandaloneConstraintPoints", |row| {
            read_standalone_point(ctx, &row, &mut sketches, losses)
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;

        if db.has_table("Symbols") {
            let mut symbol_rows = 0_usize;
            let outcome = db.scan_table("Symbols", |row| {
                symbol_rows = symbol_rows
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("Symbols row count overflow"))?;
                read_symbol_center(ctx, &row, &mut sketches, losses)?;
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
            if symbol_rows > 0 {
                losses.push(Shapr3dLossCode::SketchSymbolsGroupingPending.note(format!(
                    "Symbols table has {symbol_rows} row(s); center points indexed, symbol grouping unread"
                )));
            }
        }

        let outcome = db.scan_table("ConstraintPointProperties", |row| {
            read_cpp_row(ctx, &row, &mut sketches, ir, losses)
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;

        if db.has_table("Constraints")
            && db
                .table("Constraints")
                .is_some_and(|s| s.has_column("SketchID") && s.has_column("Data"))
        {
            let mut seen_constraints = BTreeSet::<(String, String)>::new();
            let outcome = db.scan_table("Constraints", |row| {
                read_constraint_row(ctx, &row, &mut sketches, &mut seen_constraints, ir, losses)
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }

        report_non_empty_tables(
            db,
            HISTORY_CONSTRAINT_TABLES,
            Shapr3dLossCode::SketchHistoryConstraintsPending,
            "history sketch constraint table(s) not yet decoded",
            losses,
        )?;
        report_non_empty_tables(
            db,
            HISTORY_REF_TABLES,
            Shapr3dLossCode::SketchHistoryRefsPending,
            "history sketch reference table(s) not yet decoded",
            losses,
        )?;
        report_non_empty_tables(
            db,
            AUX_PENDING_TABLES,
            Shapr3dLossCode::SketchAuxTablesPending,
            "auxiliary sketch table(s) not yet mapped",
            losses,
        )?;
    }

    let mut datum_features = Vec::new();
    let outcome = db.scan_table("ConstructionGeometryPlanes", |row| {
        read_cg_datum(&row, &CG_PLANE, cg_plane, &mut datum_features, losses);
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;
    let outcome = db.scan_table("ConstructionGeometryLines", |row| {
        read_cg_datum(&row, &CG_LINE, cg_line, &mut datum_features, losses);
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;

    if scan_capped {
        losses.push(
            Shapr3dLossCode::SketchScanCapped
                .note("sketch or construction geometry table scan reached its work bound"),
        );
    }

    if sketches.is_empty() && datum_features.is_empty() {
        return Ok(());
    }

    let Some(root) = ir.state_root_definition(
        ctx,
        crate::ids::root_definition_id(),
        ExternalDocument::default(),
    )?
    else {
        return Ok(());
    };
    let def_id = root.id.clone();

    if !sketches.is_empty() {
        let mut features = Vec::with_capacity(sketch_order.len());
        for key in sketch_order {
            let Some(acc) = sketches.remove(&key) else {
                continue;
            };
            let mut source_settings = NativeOptions::new();
            if acc.hidden {
                note_hidden(&mut source_settings, &format!("sketch {}", acc.key), losses);
            }
            let sketch = Sketch {
                origin: Some(cadmpeg_ir::design::ops::sketch::SketchOrigin::Stored),
                source_settings,
                ..Sketch::new(
                    acc.sketch_id.clone(),
                    acc.feature_id.clone(),
                    SketchPlane::Placed(Box::new(Construction::new(Vec::new(), Some(acc.frame)))),
                    SketchSolve::new(EvaluationStatus::Current),
                )
            };
            ir.design.sketches.push(sketch);
            features.push(Feature {
                name: acc.name,
                ..Feature::new(
                    acc.feature_id,
                    FeatureDefinition::new(FeatureOperation::Sketch(acc.sketch_id)),
                )
            });
        }
        push_group(ir, &def_id, identity_key!("sketches"), "Sketches", features);
    }

    if !datum_features.is_empty() {
        push_group(
            ir,
            &def_id,
            identity_key!("datums"),
            "Construction",
            datum_features,
        );
    }

    Ok(())
}

fn read_controller_row(
    row: &Row<'_, '_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    order: &mut Vec<String>,
    losses: &mut Vec<LossNote>,
) {
    let raw_id = row.get("SketchID");
    let Some(key) = ids::raw_value_key(&raw_id) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note("SketchControllers row lacks a readable SketchID"),
        );
        return;
    };
    if sketches.contains_key(&key) {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note(format!("duplicate SketchControllers SketchID {key}")),
        );
        return;
    }
    let Some(frame) = read_frame(row, SKETCH_FRAME_COLS) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "SketchControllers row {key} has an invalid plane frame"
        )));
        return;
    };
    let name = row.get_text("Name").filter(|s| !s.is_empty());
    let hidden = match row.get_optional_bool("IsHidden") {
        Ok(val) => val.unwrap_or(false),
        Err(()) => {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "SketchControllers row {key}: IsHidden does not read as a boolean; false is assumed"
            )));
            false
        }
    };
    let sketch_id = crate::ids::sketch_id(&key);
    let feature_id = crate::ids::feature_id("sketch", &key);
    order.push(key.clone());
    sketches.insert(
        key.clone(),
        SketchAccumulator {
            key,
            sketch_id,
            feature_id,
            name,
            hidden,
            frame,
            construction_ids: BTreeSet::new(),
            has_construction_row: false,
            curves: BTreeMap::new(),
            points: BTreeMap::new(),
            emitted_helpers: BTreeMap::new(),
        },
    );
}

#[derive(Clone, Copy)]
struct FrameCols {
    origin: [&'static str; 3],
    normal: [&'static str; 3],
    u_dir: [&'static str; 3],
}

const SKETCH_FRAME_COLS: FrameCols = FrameCols {
    origin: ["PlaneCenterX", "PlaneCenterY", "PlaneCenterZ"],
    normal: ["PlaneNormX", "PlaneNormY", "PlaneNormZ"],
    u_dir: ["PlaneUDirX", "PlaneUDirY", "PlaneUDirZ"],
};

fn read_frame(row: &Row<'_, '_>, cols: FrameCols) -> Option<FrameValue> {
    let origin = row_point3(row, cols.origin)?;
    let z_axis = UnitVector3::normalized(row_vec3(row, cols.normal, 1.0)?)?;
    let x_axis = z_axis.perpendicular_direction(row_vec3(row, cols.u_dir, 1.0)?)?;
    FrameValue::from_axes(origin, z_axis, x_axis)
}

fn read_construction_row(
    ctx: &DecodeContext<'_>,
    row: &Row<'_, '_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some((sk_key, acc)) = row_sketch(row, "ConstructionSketches", sketches, losses) else {
        return Ok(());
    };
    let Some(value) = row_json(
        ctx,
        row,
        "ConstructionCurves",
        "ConstructionSketches.ConstructionCurves",
        &format!("sketch {sk_key}"),
        losses,
    )?
    else {
        return Ok(());
    };
    acc.has_construction_row = true;
    if let Some(elements) = value.get("elements").and_then(Value::as_array) {
        for element in elements {
            let id = element
                .as_object()
                .and_then(|object| ids::field_id_key(object, "id"))
                .or_else(|| ids::json_id_key(element));
            if let Some(id) = id {
                acc.construction_ids.insert(id);
            }
        }
    }
    Ok(())
}

fn decode_json_curves_table(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let mut seen_curves = BTreeSet::<(String, String)>::new();
    let outcome = db.scan_table("SketchCurves", |row| {
        let Some((sk_key, acc)) = row_sketch(&row, "SketchCurves", sketches, losses) else {
            return Ok(());
        };
        let Some(curve_key) = row_item(
            &row,
            "SketchCurves",
            "CurveID",
            None,
            &sk_key,
            &mut seen_curves,
            losses,
        ) else {
            return Ok(());
        };
        let subject = format!("sketch curve {curve_key} in sketch {sk_key}");
        if row.get_text("Data").is_none() {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable.note(format!("{subject} lacks readable Data")),
            );
            return Ok(());
        }
        let Some(json) = row_json(ctx, &row, "Data", "SketchCurves.Data", &subject, losses)? else {
            return Ok(());
        };
        let construction = acc
            .has_construction_row
            .then(|| acc.construction_ids.contains(&curve_key));
        let missing_ref = match row.get_optional_bool("IsMissingReference") {
            Ok(val) => val.unwrap_or(false),
            Err(()) => {
                losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "{subject}: IsMissingReference does not read as a boolean; false is assumed"
                )));
                false
            }
        };
        if missing_ref {
            losses.push(
                Shapr3dLossCode::SketchCurveMissingRef
                    .note(format!("{subject} carries IsMissingReference")),
            );
        }
        match decode_json_curve(
            &sk_key,
            &acc.sketch_id,
            &curve_key,
            &json,
            construction,
            missing_ref,
        ) {
            Ok(decoded) => register_decoded_curve(acc, decoded, ir, losses),
            Err(CurveDecodeError::Unreadable(reason)) => {
                losses.push(
                    Shapr3dLossCode::SketchRowUnreadable.note(format!("{subject}: {reason}")),
                );
            }
            Err(CurveDecodeError::Unsupported(reason)) => {
                losses.push(
                    Shapr3dLossCode::SketchCurveUnsupported.note(format!("{subject}: {reason}")),
                );
            }
        }
        Ok(())
    })?;
    Ok(outcome == ScanOutcome::Capped)
}

fn register_decoded_curve(
    acc: &mut SketchAccumulator,
    decoded: DecodedCurve,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let curve_key = decoded.key;
    for warning in decoded.warnings {
        match warning {
            CurveWarning::PeriodicUnrolled => {
                losses.push(Shapr3dLossCode::SketchPeriodicUnrolled.note(format!(
                    "periodic NURBS curve {curve_key} in sketch {} unrolled to open clamped form",
                    acc.key
                )));
            }
            CurveWarning::PeriodicFlagUnreadable => {
                losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "NURBS curve {curve_key} in sketch {}: periodic does not read as a boolean; false is assumed",
                    acc.key
                )));
            }
            CurveWarning::EllipseUnverified => {
                losses.push(Shapr3dLossCode::SketchCurveUnverified.note(format!(
                    "ellipse curve {curve_key} in sketch {} major-axis ordering and direction convention are not established",
                    acc.key
                )));
            }
            CurveWarning::SplineMagnitudeOmitted(count) => {
                losses.push(Shapr3dLossCode::SketchSplineMagnitudeOmitted.note(format!(
                    "fit spline curve {curve_key} in sketch {} omits {count} derivative magnitude(s) with no neutral parameter-scale unit",
                    acc.key
                )));
            }
        }
    }
    let mut start_pt = None;
    let mut end_pt = None;
    for PointRecord {
        key,
        curve_entity,
        role,
        pos_mm,
    } in decoded.points
    {
        match role {
            DefiningRole::Start => start_pt = Some(key.clone()),
            DefiningRole::End => end_pt = Some(key.clone()),
            _ => {}
        }
        acc.add_curve_role(key, curve_entity, role, pos_mm);
    }
    acc.curves.insert(
        curve_key,
        CurveEntry {
            entity_id: decoded.entity_id,
            kind: decoded.kind,
            start_pt,
            end_pt,
        },
    );
    for (pt_key, helper_id) in decoded.pre_emitted_helpers {
        acc.emitted_helpers.insert(pt_key, helper_id);
    }
    ir.design.sketch_entities.push(decoded.entity);
    ir.design.sketch_entities.extend(decoded.fit_helpers);
}

fn decode_legacy_curves(
    ctx: &DecodeContext<'_>,
    db: &SqliteDb<'_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let mut scan_capped = false;
    let mut points = BTreeMap::<String, FinitePoint2>::new();
    let mut point_sketch = BTreeMap::<String, String>::new();
    let outcome = db.scan_table("ConstraintPoints", |row| {
        let Some(pid) = ids::raw_value_key(&row.get("PointID")) else {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable.note("ConstraintPoints row lacks PointID"),
            );
            return Ok(());
        };
        let Some(sk_key) = ids::raw_value_key(&row.get("SketchID")) else {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("ConstraintPoints row {pid} lacks SketchID")),
            );
            return Ok(());
        };
        let (Some(x), Some(y)) = (
            row_f64(&row, "XPosition").and_then(mm_from_m),
            row_f64(&row, "YPosition").and_then(mm_from_m),
        ) else {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "ConstraintPoints row {pid} has invalid coordinates"
            )));
            return Ok(());
        };
        if let Some(pt) = FinitePoint2::new(cadmpeg_ir::math::Point2::new(x, y)) {
            if let Some(acc) = sketches.get_mut(&sk_key) {
                acc.points
                    .entry(pid.clone())
                    .or_insert(PointSource::Standalone {
                        tag: "p",
                        pos_mm: pt,
                    });
            }
            point_sketch.insert(pid.clone(), sk_key);
            points.insert(pid, pt);
        }
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;

    let mut curve_sketch = BTreeMap::<String, String>::new();
    let mut ambiguous_curves = BTreeSet::<String>::new();
    let outcome = db.scan_table("SketchCurves", |row| {
        if let (Some(cid), Some(sid)) = (
            ids::raw_value_key(&row.get("CurveID")),
            ids::raw_value_key(&row.get("SketchID")),
        ) {
            if ambiguous_curves.contains(&cid) {
                return Ok(());
            }
            if let Some(prev) = curve_sketch.get(&cid).cloned() {
                if prev != sid {
                    curve_sketch.remove(&cid);
                    ambiguous_curves.insert(cid.clone());
                    losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                        "legacy CurveID {cid} appears in multiple sketches ({prev} and {sid})"
                    )));
                }
            } else {
                curve_sketch.insert(cid, sid);
            }
        }
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;

    let mut seen_curves = BTreeSet::<(String, String)>::new();
    let mut curve_points = BTreeMap::<(String, String), Option<()>>::new();

    let mut legacy = LegacyCtx {
        points: &points,
        curve_sketch: &curve_sketch,
        ambiguous_curves: &ambiguous_curves,
        seen_curves: &mut seen_curves,
        curve_points: &mut curve_points,
        point_sketch: &point_sketch,
        sketches,
        ir,
        losses,
    };

    let outcome = db.scan_table("SketchLines", |row| {
        let Some((cid, [(sk, sp), (ek, ep)])) = legacy.point_row(
            &row,
            "SketchLines",
            "LineID",
            ["StartPointID", "EndPointID"],
        ) else {
            return Ok(());
        };
        if (ep.get().u - sp.get().u).hypot(ep.get().v - sp.get().v) <= EPS_LEN_MM {
            legacy.losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("SketchLines row {cid} has zero length")),
            );
            return Ok(());
        }
        if let Some((sk_key, entity_id)) = legacy.push(
            &cid,
            CurveKind::Line,
            PlanarCurve::Line { start: sp, end: ep },
            Some(sk.clone()),
            Some(ek.clone()),
        ) {
            legacy.attach_role(&sk_key, &sk, &entity_id, DefiningRole::Start, sp);
            legacy.attach_role(&sk_key, &ek, &entity_id, DefiningRole::End, ep);
        }
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;

    let outcome = db.scan_table("SketchArcs", |row| {
        let Some((cid, [(sk, sp), (_, mp), (ek, ep), (ck, cp)])) = legacy.point_row(
            &row,
            "SketchArcs",
            "ArcID",
            ["StartPointID", "MidPointID", "EndPointID", "CenterPointID"],
        ) else {
            return Ok(());
        };
        let (start, end) = orient_legacy_arc_ccw(cp, sp, mp, ep);
        let swapped = start != sp;
        let (start_key, end_key) = if swapped { (ek, sk) } else { (sk, ek) };
        match make_arc_curve(cp, start, end) {
            Ok(curve) => {
                if let Some((sk_key, entity_id)) = legacy.push(
                    &cid,
                    CurveKind::Arc,
                    curve,
                    Some(start_key.clone()),
                    Some(end_key.clone()),
                ) {
                    legacy.attach_role(&sk_key, &start_key, &entity_id, DefiningRole::Start, start);
                    legacy.attach_role(&sk_key, &end_key, &entity_id, DefiningRole::End, end);
                    legacy.attach_role(&sk_key, &ck, &entity_id, DefiningRole::Center, cp);
                }
            }
            Err(CurveDecodeError::Unreadable(reason) | CurveDecodeError::Unsupported(reason)) => {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("SketchArcs row {cid}: {reason}")),
                );
            }
        }
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;

    let outcome = db.scan_table("SketchCircles", |row| {
        let Some((cid, [(ck, cp), (_, sp)])) = legacy.point_row(
            &row,
            "SketchCircles",
            "CircleID",
            ["CenterPointID", "StartPointID"],
        ) else {
            return Ok(());
        };
        let r = (sp.get().u - cp.get().u).hypot(sp.get().v - cp.get().v);
        let Some(radius) =
            cadmpeg_ir::scalar::PositiveLength::new(r).filter(|l| l.get() > EPS_LEN_MM)
        else {
            legacy.losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("SketchCircles row {cid} has non-positive radius")),
            );
            return Ok(());
        };
        if let Some((sk_key, entity_id)) = legacy.push(
            &cid,
            CurveKind::Circle,
            PlanarCurve::Circle { center: cp, radius },
            None,
            None,
        ) {
            legacy.attach_role(&sk_key, &ck, &entity_id, DefiningRole::Center, cp);
        }
        Ok(())
    })?;
    scan_capped |= outcome == ScanOutcome::Capped;

    if db.has_table("SketchSplines") {
        let mut spline_pts = BTreeMap::<String, Vec<(i64, String, FinitePoint2)>>::new();
        let outcome = db.scan_table("SketchSplinePoints", |row| {
            if let (Some(sid), Some(pid), Some(idx)) = (
                ids::raw_value_key(&row.get("SplineID")),
                ids::raw_value_key(&row.get("PointID")),
                row.get_i64("PointIndexInSpline"),
            ) {
                if let Some(pt) = points.get(&pid).copied() {
                    spline_pts.entry(sid).or_default().push((idx, pid, pt));
                }
            }
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;

        let outcome = db.scan_table("SketchSplines", |row| {
            let Some(cid) = ids::raw_value_key(&row.get("SplineID")) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable.note("SketchSplines row lacks SplineID"),
                );
                return Ok(());
            };
            let states_data = !row.get("SplineData").is_null();
            let has_text = row.get_text("SplineData").is_some();
            let data = row_json(
                ctx,
                &row,
                "SplineData",
                "SketchSplines.SplineData",
                &format!("SketchSplines row {cid}"),
                legacy.losses,
            )?;
            if has_text && data.is_none() {
                return Ok(());
            }
            if let Some(obj) = data.as_ref().and_then(Value::as_object) {
                match decode_nurbs_value(obj, "controlPoints") {
                    Ok((nurbs, _, periodic, periodic_unreadable)) => {
                        if periodic_unreadable {
                            legacy
                                .losses
                                .push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                                "legacy NURBS curve {cid}: periodic does not read as a boolean; false is assumed"
                            )));
                        }
                        if periodic {
                            legacy
                                .losses
                                .push(Shapr3dLossCode::SketchPeriodicUnrolled.note(format!(
                                "legacy periodic NURBS curve {cid} unrolled to open clamped form"
                            )));
                        }
                        if let Some((sk_key, entity_id)) = legacy.push(
                            &cid,
                            CurveKind::Nurbs,
                            PlanarCurve::Nurbs(nurbs),
                            None,
                            None,
                        ) {
                            if let Some(mut pts) = spline_pts.remove(&cid) {
                                pts.sort_by_key(|(idx, _, _)| *idx);
                                for (idx, pid, pt) in pts {
                                    if let Ok(idx_u32) = u32::try_from(idx) {
                                        legacy.attach_role(
                                            &sk_key,
                                            &pid,
                                            &entity_id,
                                            DefiningRole::Pole(idx_u32),
                                            pt,
                                        );
                                    }
                                }
                            }
                        }
                        return Ok(());
                    }
                    Err(
                        CurveDecodeError::Unreadable(reason)
                        | CurveDecodeError::Unsupported(reason),
                    ) => {
                        legacy.losses.push(
                            Shapr3dLossCode::SketchCurveUnsupported
                                .note(format!("SketchSplines row {cid}: {reason}")),
                        );
                        return Ok(());
                    }
                }
            }
            let points = spline_pts.remove(&cid).map_or(0, |points| points.len());
            if states_data || points >= 2 {
                legacy
                    .losses
                    .push(Shapr3dLossCode::SketchCurveUnsupported.note(format!(
                        "legacy SketchSplines row {cid} has no SplineData NURBS payload"
                    )));
            }
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    // Emit shared legacy points once all curve roles have been collected.
    for ((sk_key, pt_key), once) in curve_points {
        if once.is_some() {
            continue;
        }
        if let Some(acc) = sketches.get_mut(&sk_key) {
            if acc
                .resolve_point(&pt_key, &mut ir.design.sketch_entities)
                .is_none()
            {
                losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "shared legacy point {pt_key} in sketch {sk_key} could not be resolved"
                )));
            }
        }
    }

    Ok(scan_capped)
}

struct LegacyCtx<'a> {
    points: &'a BTreeMap<String, FinitePoint2>,
    curve_sketch: &'a BTreeMap<String, String>,
    ambiguous_curves: &'a BTreeSet<String>,
    seen_curves: &'a mut BTreeSet<(String, String)>,
    curve_points: &'a mut BTreeMap<(String, String), Option<()>>,
    point_sketch: &'a BTreeMap<String, String>,
    sketches: &'a mut BTreeMap<String, SketchAccumulator>,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
}

impl LegacyCtx<'_> {
    /// The key of a curve row and the points that its `columns` name.
    fn point_row<const N: usize>(
        &mut self,
        row: &Row<'_, '_>,
        table: &str,
        id_column: &str,
        columns: [&str; N],
    ) -> Option<(String, [(String, FinitePoint2); N])> {
        let Some(key) = ids::raw_value_key(&row.get(id_column)) else {
            self.losses.push(
                Shapr3dLossCode::SketchRowUnreadable.note(format!("{table} row lacks {id_column}")),
            );
            return None;
        };
        let points: Option<Vec<_>> = columns
            .into_iter()
            .map(|column| {
                let point = ids::raw_value_key(&row.get(column))?;
                let position = *self.points.get(&point)?;
                Some((point, position))
            })
            .collect();
        let points = points.and_then(|points| points.try_into().ok());
        if points.is_none() {
            self.losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("{table} row {key} references missing point")),
            );
        }
        Some((key, points?))
    }

    fn push(
        &mut self,
        curve_key: &str,
        kind: CurveKind,
        curve: PlanarCurve,
        start_pt: Option<String>,
        end_pt: Option<String>,
    ) -> Option<(String, SketchEntityId)> {
        if self.ambiguous_curves.contains(curve_key) {
            return None;
        }
        let Some(sk_key) = self.curve_sketch.get(curve_key) else {
            self.losses
                .push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "legacy curve {curve_key} lacks SketchCurves owner row"
                )));
            return None;
        };
        let Some(acc) = self.sketches.get_mut(sk_key) else {
            self.losses
                .push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "legacy curve {curve_key} references unknown sketch {sk_key}"
                )));
            return None;
        };
        if !self
            .seen_curves
            .insert((sk_key.clone(), curve_key.to_owned()))
        {
            self.losses
                .push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "duplicate legacy curve {curve_key} in sketch {sk_key}"
                )));
            return None;
        }
        let entity_id = ids::entity_id(sk_key, "c", curve_key);
        acc.curves.insert(
            curve_key.to_owned(),
            CurveEntry {
                entity_id: entity_id.clone(),
                kind,
                start_pt,
                end_pt,
            },
        );
        self.ir.design.sketch_entities.push(SketchEntity::new(
            entity_id.clone(),
            acc.sketch_id.clone(),
            EntityDefinition::Free(curve),
        ));
        Some((sk_key.clone(), entity_id))
    }

    fn attach_role(
        &mut self,
        sk_key: &str,
        pt_key: &str,
        curve_entity: &SketchEntityId,
        role: DefiningRole,
        pos_mm: FinitePoint2,
    ) {
        if self.point_sketch.get(pt_key).map(String::as_str) != Some(sk_key) {
            return;
        }
        if let Some(acc) = self.sketches.get_mut(sk_key) {
            acc.add_curve_role(pt_key.to_owned(), curve_entity.clone(), role, pos_mm);
            let pair = (sk_key.to_owned(), pt_key.to_owned());
            cadmpeg_core::decode::insert_unique(self.curve_points, pair, ());
        }
    }
}

fn report_non_empty_tables(
    db: &SqliteDb<'_>,
    tables: &[&str],
    code: Shapr3dLossCode,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut non_empty = Vec::new();
    for &table in tables {
        if db.table_has_rows(table)? {
            non_empty.push(table);
        }
    }
    if !non_empty.is_empty() {
        losses.push(code.note(format!("{label}: {}", non_empty.join(", "))));
    }
    Ok(())
}

fn read_standalone_point(
    ctx: &DecodeContext<'_>,
    row: &Row<'_, '_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some((_, acc)) = row_sketch(row, "StandaloneConstraintPoints", sketches, losses) else {
        return Ok(());
    };
    let Some(pt_key) = ids::raw_value_key(&row.get("PointID")) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note("StandaloneConstraintPoints row lacks PointID"),
        );
        return Ok(());
    };
    let Some(value) = row_json(
        ctx,
        row,
        "Data",
        "StandaloneConstraintPoints.Data",
        &format!("point {pt_key}"),
        losses,
    )?
    else {
        return Ok(());
    };
    let Some((_, pos_mm)) = finite_point2_mm(&value) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "StandaloneConstraintPoints row {pt_key} has invalid coordinates"
        )));
        return Ok(());
    };
    let p = pos_mm.get();
    let source = if p.u.abs() <= ORIGIN_EPS_MM && p.v.abs() <= ORIGIN_EPS_MM {
        PointSource::Origin
    } else {
        PointSource::Standalone { tag: "sp", pos_mm }
    };
    acc.points.entry(pt_key).or_insert(source);
    Ok(())
}

fn read_symbol_center(
    ctx: &DecodeContext<'_>,
    row: &Row<'_, '_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some((sk_key, acc)) = row_sketch(row, "Symbols", sketches, losses) else {
        return Ok(());
    };
    let subject = format!("sketch {sk_key}");
    let Some(value) = row_json(ctx, row, "Data", "Symbols.Data", &subject, losses)? else {
        return Ok(());
    };
    if let Some((Some(pt_key), pos_mm)) = value.get("center").and_then(finite_point2_mm) {
        acc.points
            .entry(pt_key)
            .or_insert(PointSource::Standalone { tag: "sym", pos_mm });
    }
    Ok(())
}

fn read_cpp_row(
    ctx: &DecodeContext<'_>,
    row: &Row<'_, '_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some((sk_key, acc)) = row_sketch(row, "ConstraintPointProperties", sketches, losses) else {
        return Ok(());
    };
    let subject = format!("sketch {sk_key}");
    let Some(value) = row_json(
        ctx,
        row,
        "Data",
        "ConstraintPointProperties.Data",
        &subject,
        losses,
    )?
    else {
        return Ok(());
    };

    if let Some(groups) = value.get("groups").and_then(Value::as_array) {
        for (group_idx, group) in groups.iter().enumerate() {
            let broken = match group.get("isBroken") {
                None | Some(Value::Null) => false,
                Some(raw) => match raw.as_bool() {
                    Some(broken) => broken,
                    None => {
                        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                            "{subject} coincidence group {group_idx}: isBroken does not read; an unbroken group is assumed"
                        )));
                        false
                    }
                },
            };
            let Some(raw_points) = group.get("points").and_then(Value::as_array) else {
                continue;
            };
            let mut members = Vec::with_capacity(raw_points.len());
            for entry in raw_points {
                if let Some(pt_key) = ids::json_id_key(entry) {
                    if let Some(op) = acc.resolve_point(&pt_key, &mut ir.design.sketch_entities) {
                        members.push(op);
                    }
                }
            }
            let mut push = |tag: &str, key: &str, relation| {
                let constraint = constraints::make_constraint(
                    &sk_key,
                    &acc.sketch_id,
                    tag,
                    key,
                    relation,
                    broken,
                );
                ir.design.sketch_constraints.push(constraint);
            };
            if broken {
                if !members.is_empty() {
                    push(
                        "cppb",
                        &group_idx.to_string(),
                        SketchRelation::Native {
                            kind: cadmpeg_core::nonblank_const!("shapr3d:coincidence-group"),
                            operands: members,
                            values: Vec::new(),
                        },
                    );
                    losses.push(Shapr3dLossCode::SketchConstraintNative.note(format!(
                        "broken coincidence group {group_idx} in sketch {sk_key} kept native"
                    )));
                }
                continue;
            }
            for (pair_idx, pair) in members.windows(2).enumerate() {
                let relation = SketchRelation::Coincident {
                    a: pair[0].clone(),
                    b: pair[1].clone(),
                };
                push("cpp", &format!("{group_idx}-{pair_idx}"), relation);
            }
        }
    }

    if let Some(locked) = value.get("locked").and_then(Value::as_array) {
        let mut seen = BTreeSet::new();
        for entry in locked {
            if let Some(pt_key) = ids::json_id_key(entry) {
                if !seen.insert(pt_key.clone()) {
                    continue;
                }
                if let Some(op) = acc.resolve_point(&pt_key, &mut ir.design.sketch_entities) {
                    ir.design
                        .sketch_constraints
                        .push(constraints::make_constraint(
                            &sk_key,
                            &acc.sketch_id,
                            "lock",
                            &pt_key,
                            SketchRelation::Fixed { of: op },
                            false,
                        ));
                }
            }
        }
    }

    Ok(())
}

fn read_constraint_row(
    ctx: &DecodeContext<'_>,
    row: &Row<'_, '_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    seen_constraints: &mut BTreeSet<(String, String)>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some((sk_key, acc)) = row_sketch(row, "Constraints", sketches, losses) else {
        return Ok(());
    };
    let Some(raw_id) = row_item(
        row,
        "Constraints",
        "ConstraintID",
        Some("row"),
        &sk_key,
        seen_constraints,
        losses,
    ) else {
        return Ok(());
    };
    let subject = format!("constraint {raw_id} in sketch {sk_key}");
    if row.get_text("Data").is_none() {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable.note(format!("{subject} lacks readable Data")),
        );
        return Ok(());
    }
    let Some(value) = row_json(ctx, row, "Data", "Constraints.Data", &subject, losses)? else {
        return Ok(());
    };
    let mut notes = Vec::new();
    let broken = match row.get_optional_bool("IsBroken") {
        Ok(val) => val.unwrap_or(false),
        Err(()) => {
            notes.push("IsBroken does not read; an unbroken constraint is assumed");
            false
        }
    };
    let result = acc.with_refs(ir, |refs| {
        constraints::decode_constraint_row(refs, &raw_id, &value, broken, &mut notes)
    });
    losses.extend(
        notes
            .into_iter()
            .map(|note| Shapr3dLossCode::SketchRowUnreadable.note(format!("{subject}: {note}"))),
    );
    emit_constraint(&subject, result, ir, losses);
    Ok(())
}

/// Adds the decoded constraint to the design and reports what it does not carry.
/// Returns whether the constraint is neutral.
fn emit_constraint(
    subject: &str,
    result: Result<ConstraintOutcome, String>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> bool {
    let (code, reason) = match result {
        Ok(ConstraintOutcome::Neutral(constraint)) => {
            ir.design.sketch_constraints.push(constraint);
            return true;
        }
        Ok(ConstraintOutcome::Native(constraint, reason)) => {
            ir.design.sketch_constraints.push(constraint);
            (Shapr3dLossCode::SketchConstraintNative, reason)
        }
        Err(reason) => (Shapr3dLossCode::SketchRowUnreadable, reason),
    };
    losses.push(code.note(format!("{subject}: {reason}")));
    false
}

/// The kind of a construction geometry row: its table, feature key and name.
struct CgKind {
    table: &'static str,
    feature: &'static str,
    label: &'static str,
}

const CG_PLANE: CgKind = CgKind {
    table: "ConstructionGeometryPlanes",
    feature: "cg-plane",
    label: "construction plane",
};

const CG_LINE: CgKind = CgKind {
    table: "ConstructionGeometryLines",
    feature: "cg-axis",
    label: "construction axis",
};

/// Adds the datum of one construction geometry row. `read` gives the datum and
/// its drawn size in millimetres.
fn read_cg_datum(
    row: &Row<'_, '_>,
    kind: &CgKind,
    read: impl FnOnce(&Row<'_, '_>) -> Option<(DatumElement, Option<Length>)>,
    out: &mut Vec<Feature>,
    losses: &mut Vec<LossNote>,
) {
    let table = kind.table;
    let Some(key) = ids::raw_value_key(&row.get("GeometryID")) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable.note(format!("{table} row lacks GeometryID")),
        );
        return;
    };
    let Some((element, size)) = read(row) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "{table} row {key} has an invalid position or direction"
        )));
        return;
    };
    let mut source_settings = NativeOptions::new();
    if let Some(size) = size {
        source_settings.insert(
            cadmpeg_ir::codec_name!("shapr3d:display_size"),
            NativeOption::Length(Dimension::Literal(size)),
        );
    }
    let is_hidden = match row.get_optional_bool("IsHidden") {
        Ok(val) => val.unwrap_or(false),
        Err(()) => {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "{table} row {key}: IsHidden does not read as a boolean; false is assumed"
            )));
            false
        }
    };
    if is_hidden {
        note_hidden(
            &mut source_settings,
            &format!("{} {key}", kind.label),
            losses,
        );
    }
    out.push(Feature {
        name: row.get_text("Name").filter(|name| !name.is_empty()),
        ..Feature::new(
            crate::ids::feature_id(kind.feature, &key),
            FeatureDefinition::new(FeatureOperation::Datum(Box::new(Datum {
                source_settings,
                ..Datum::new(element)
            }))),
        )
    });
}

fn row_point3(row: &Row<'_, '_>, columns: [&str; 3]) -> Option<FinitePoint3> {
    let point = row_vec3(row, columns, METRES_TO_MM)?;
    FinitePoint3::new(Point3::new(point.x, point.y, point.z))
}

fn cg_plane(row: &Row<'_, '_>) -> Option<(DatumElement, Option<Length>)> {
    let origin = row_point3(
        row,
        ["CenterXPosition", "CenterYPosition", "CenterZPosition"],
    )?;
    let normal = row_vec3(row, ["NormalXValue", "NormalYValue", "NormalZValue"], 1.0)?;
    let normal = UnitVector3::normalized(normal)?;
    let reference = ["ReferenceXValue", "ReferenceYValue", "ReferenceZValue"];
    let x_axis = row_vec3(row, reference, 1.0)
        .and_then(|reference| normal.perpendicular_direction(reference))
        .unwrap_or_else(|| normal.derived_reference());
    let size = row_f64(row, "Size")
        .and_then(mm_from_m)
        .and_then(Length::new);
    let plane = PlaneValue {
        origin,
        normal,
        x_axis,
    };
    let element = DatumElement::Plane(Construction::new(Vec::new(), Some(plane)));
    Some((element, size))
}

fn cg_line(row: &Row<'_, '_>) -> Option<(DatumElement, Option<Length>)> {
    let origin = row_point3(row, ["StartXPosition", "StartYPosition", "StartZPosition"])?;
    let vector = row_vec3(row, ["VectorX", "VectorY", "VectorZ"], METRES_TO_MM)?;
    let axis = AxisValue {
        origin,
        direction: UnitVector3::normalized(vector)?,
    };
    let element = DatumElement::Axis(Construction::new(Vec::new(), Some(axis)));
    Some((element, Length::new(vector.norm())))
}

#[cfg(test)]
mod tests;
