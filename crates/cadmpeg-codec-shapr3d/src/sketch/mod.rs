// SPDX-License-Identifier: Apache-2.0
//! Decoding of `Shapr3D` sketches, constraints, and construction geometry.

mod constraints;
mod curves;
mod ids;
mod legacy;

use std::collections::{BTreeMap, BTreeSet};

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
    SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::ExternalDocument;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;
use serde_json::Value;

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

fn row_i64(row: &Row<'_, '_>, name: &str) -> Option<i64> {
    match row.get(name) {
        SqliteValue::Int(value) => Some(value),
        _ => None,
    }
}

fn row_bool(row: &Row<'_, '_>, name: &str) -> Option<bool> {
    match row.get(name) {
        SqliteValue::Int(value) => Some(value != 0),
        SqliteValue::Text(text) => parse_bool_text(text.as_ref()),
        SqliteValue::Blob(bytes) => std::str::from_utf8(bytes.as_ref())
            .ok()
            .and_then(parse_bool_text),
        SqliteValue::Float(_) | SqliteValue::Null => None,
    }
}

fn parse_bool_text(text: &str) -> Option<bool> {
    match text.trim() {
        "0" | "false" | "FALSE" => Some(false),
        "1" | "true" | "TRUE" => Some(true),
        _ => None,
    }
}

fn row_f64(row: &Row<'_, '_>, name: &str) -> Option<f64> {
    match row.get(name) {
        SqliteValue::Float(value) => Some(value),
        SqliteValue::Int(value) => {
            let hi = i32::try_from(value.div_euclid(1_i64 << 32)).ok()?;
            let lo = u32::try_from(value.rem_euclid(1_i64 << 32)).ok()?;
            Some(f64::from(hi) * 4_294_967_296.0 + f64::from(lo))
        }
        _ => None,
    }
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
    match source {
        PointSource::Origin => Some(constraints::origin_operand()),
        PointSource::CurveRoles { roles, pos_mm } => {
            let helper_id = ids::point_entity_id(controller_key, "p", point_key);
            entities.push(SketchEntity {
                id: helper_id.clone(),
                sketch: sketch_id.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(pos_mm)),
                roles: roles
                    .into_iter()
                    .map(|(of, role)| EntityRole { of, role })
                    .collect(),
                construction: None,
                centerline: None,
                native: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
            });
            emitted_helpers.insert(point_key.to_owned(), helper_id.clone());
            Some(Operand::Entity(helper_id))
        }
        PointSource::Standalone { tag, pos_mm } => {
            let helper_id = ids::point_entity_id(controller_key, tag, point_key);
            entities.push(SketchEntity {
                id: helper_id.clone(),
                sketch: sketch_id.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(pos_mm)),
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
            });
            emitted_helpers.insert(point_key.to_owned(), helper_id.clone());
            Some(Operand::Entity(helper_id))
        }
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

    if db.has_table("SketchControllers") {
        let outcome = db.scan_table("SketchControllers", |row| {
            read_controller_row(&row, &mut sketches, &mut sketch_order, losses);
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    if !sketches.is_empty() {
        if db.has_table("ConstructionSketches") {
            let outcome = db.scan_table("ConstructionSketches", |row| {
                read_construction_row(ctx, &row, &mut sketches, losses)?;
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }

        let is_json_curves = db
            .table("SketchCurves")
            .is_some_and(|schema| schema.has_column("Data"));
        if is_json_curves {
            scan_capped |= decode_json_curves_table(ctx, db, &mut sketches, ir, losses)?;
        } else if db.has_table("SketchCurves") {
            scan_capped |= decode_legacy_curves(ctx, db, &mut sketches, ir, losses)?;
            scan_capped |= legacy::decode_legacy_constraints(db, &mut sketches, ir, losses)?;
        }

        if db.has_table("StandaloneConstraintPoints") {
            let outcome = db.scan_table("StandaloneConstraintPoints", |row| {
                read_standalone_point(ctx, &row, &mut sketches, losses)?;
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }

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

        if db.has_table("ConstraintPointProperties") {
            let outcome = db.scan_table("ConstraintPointProperties", |row| {
                read_cpp_row(ctx, &row, &mut sketches, ir, losses)?;
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }

        if db.has_table("Constraints")
            && db
                .table("Constraints")
                .is_some_and(|s| s.has_column("SketchID") && s.has_column("Data"))
        {
            let mut seen_constraints = BTreeSet::<(String, String)>::new();
            let outcome = db.scan_table("Constraints", |row| {
                read_constraint_row(ctx, &row, &mut sketches, &mut seen_constraints, ir, losses)?;
                Ok(())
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
    if db.has_table("ConstructionGeometryPlanes") {
        let outcome = db.scan_table("ConstructionGeometryPlanes", |row| {
            read_cg_plane(&row, &mut datum_features, losses);
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }
    if db.has_table("ConstructionGeometryLines") {
        let outcome = db.scan_table("ConstructionGeometryLines", |row| {
            read_cg_line(&row, &mut datum_features, losses);
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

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
        crate::decode::root_definition_id(),
        ExternalDocument::default(),
    )?
    else {
        return Ok(());
    };
    let def_id = root.id.clone();

    if !sketches.is_empty() {
        let mut members = Vec::with_capacity(sketch_order.len());
        for key in sketch_order {
            let Some(acc) = sketches.remove(&key) else {
                continue;
            };
            let mut source_settings: NativeOptions = BTreeMap::new();
            if acc.hidden {
                source_settings.insert(
                    cadmpeg_ir::codec_name!("shapr3d:hidden"),
                    NativeOption::Bool(Dimension::Literal(true)),
                );
                losses.push(
                    Shapr3dLossCode::SketchVisibilityNotTransferred.note(format!(
                        "sketch {} visibility flag (hidden) has no neutral representation",
                        acc.key
                    )),
                );
            }
            let sketch = Sketch {
                id: acc.sketch_id.clone(),
                owner: acc.feature_id.clone(),
                name: None,
                plane: SketchPlane::Placed(Box::new(Construction::new(
                    Vec::new(),
                    Some(acc.frame),
                ))),
                origin: Some(cadmpeg_ir::design::ops::sketch::SketchOrigin::Stored),
                solve: SketchSolve {
                    state: None,
                    status: EvaluationStatus::Current,
                },
                loops: Vec::new(),
                native_options: BTreeMap::new(),
                source_settings,
                native_ref: None,
            };
            let feature = Feature {
                id: acc.feature_id.clone(),
                name: acc.name,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::Sketch(acc.sketch_id),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            };
            members.push(Member::Feature(acc.feature_id));
            ir.design.sketches.push(sketch);
            ir.design.features.push(feature);
        }
        let container_id = ids::sketches_container_id();
        ir.design.containers.push(Container::Unordered {
            id: container_id.clone(),
            name: Some("Sketches".to_owned()),
            kind: UnorderedKind::Group,
            members: members.into_iter().collect(),
        });
        ir.scope_entry(&def_id).roots.push(container_id);
    }

    if !datum_features.is_empty() {
        let mut members = Vec::with_capacity(datum_features.len());
        for feature in datum_features {
            members.push(Member::Feature(feature.id.clone()));
            ir.design.features.push(feature);
        }
        let container_id = ids::datums_container_id();
        ir.design.containers.push(Container::Unordered {
            id: container_id.clone(),
            name: Some("Construction".to_owned()),
            kind: UnorderedKind::Group,
            members: members.into_iter().collect(),
        });
        ir.scope_entry(&def_id).roots.push(container_id);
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
    let hidden = row_bool(row, "IsHidden").unwrap_or(false);
    let sketch_id = ids::sketch_id(&key);
    let feature_id = ids::sketch_feature_id(&key);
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
    let ox = mm_from_m(row_f64(row, cols.origin[0])?)?;
    let oy = mm_from_m(row_f64(row, cols.origin[1])?)?;
    let oz = mm_from_m(row_f64(row, cols.origin[2])?)?;
    let nx = row_f64(row, cols.normal[0])?;
    let ny = row_f64(row, cols.normal[1])?;
    let nz = row_f64(row, cols.normal[2])?;
    let ux = row_f64(row, cols.u_dir[0])?;
    let uy = row_f64(row, cols.u_dir[1])?;
    let uz = row_f64(row, cols.u_dir[2])?;
    let origin = FinitePoint3::new(Point3::new(ox, oy, oz))?;
    let z_axis = UnitVector3::normalized(Vector3::new(nx, ny, nz))?;
    let x_axis = z_axis.perpendicular_direction(Vector3::new(ux, uy, uz))?;
    FrameValue::from_axes(origin, z_axis, x_axis)
}

fn read_construction_row(
    ctx: &DecodeContext<'_>,
    row: &Row<'_, '_>,
    sketches: &mut BTreeMap<String, SketchAccumulator>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(sk_key) = ids::raw_value_key(&row.get("SketchID")) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note("ConstructionSketches row lacks a readable SketchID"),
        );
        return Ok(());
    };
    let Some(acc) = sketches.get_mut(&sk_key) else {
        return Ok(());
    };
    let Some(text) = row.get_text("ConstructionCurves") else {
        return Ok(());
    };
    let value = match ctx.parse_json_value(&text, "ConstructionSketches.ConstructionCurves") {
        Ok(value) => value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "ConstructionSketches row for sketch {sk_key} could not be parsed: {error}"
            )));
            return Ok(());
        }
    };
    acc.has_construction_row = true;
    if let Some(elements) = value.get("elements").and_then(Value::as_array) {
        for element in elements {
            let id = element
                .get("id")
                .and_then(ids::json_id_key)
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
        let Some(sk_key) = ids::raw_value_key(&row.get("SketchID")) else {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note("SketchCurves row lacks a readable SketchID"),
            );
            return Ok(());
        };
        let Some(curve_key) = ids::raw_value_key(&row.get("CurveID")) else {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("SketchCurves row in sketch {sk_key} lacks CurveID")),
            );
            return Ok(());
        };
        let Some(acc) = sketches.get_mut(&sk_key) else {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "SketchCurves row {curve_key} references unknown sketch {sk_key}"
            )));
            return Ok(());
        };
        if !seen_curves.insert((sk_key.clone(), curve_key.clone())) {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "duplicate SketchCurves CurveID {curve_key} in sketch {sk_key}"
            )));
            return Ok(());
        }
        let Some(data_text) = row.get_text("Data") else {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "SketchCurves row {curve_key} in sketch {sk_key} lacks Data"
            )));
            return Ok(());
        };
        let json = match ctx.parse_json_value(&data_text, "SketchCurves.Data") {
            Ok(value) => value,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "SketchCurves row {curve_key} JSON unreadable: {error}"
                )));
                return Ok(());
            }
        };
        let construction = acc
            .has_construction_row
            .then(|| acc.construction_ids.contains(&curve_key));
        let missing_ref = row_bool(&row, "IsMissingReference").unwrap_or(false);
        if missing_ref {
            losses.push(Shapr3dLossCode::SketchCurveMissingRef.note(format!(
                "sketch curve {curve_key} in sketch {sk_key} carries IsMissingReference"
            )));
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
                losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                    "sketch curve {curve_key} in sketch {sk_key}: {reason}"
                )));
            }
            Err(CurveDecodeError::Unsupported(reason)) => {
                losses.push(Shapr3dLossCode::SketchCurveUnsupported.note(format!(
                    "sketch curve {curve_key} in sketch {sk_key}: {reason}"
                )));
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
    if db.has_table("ConstraintPoints") {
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
    }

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
    let mut seen_once = BTreeSet::<(String, String)>::new();
    let mut shared_points = BTreeSet::<(String, String)>::new();

    let mut legacy = LegacyCtx {
        curve_sketch: &curve_sketch,
        ambiguous_curves: &ambiguous_curves,
        seen_curves: &mut seen_curves,
        seen_once: &mut seen_once,
        shared_points: &mut shared_points,
        point_sketch: &point_sketch,
        sketches,
        ir,
        losses,
    };

    if db.has_table("SketchLines") {
        let outcome = db.scan_table("SketchLines", |row| {
            let Some(cid) = ids::raw_value_key(&row.get("LineID")) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable.note("SketchLines row lacks LineID"),
                );
                return Ok(());
            };
            let (Some(sk), Some(ek)) = (
                ids::raw_value_key(&row.get("StartPointID")),
                ids::raw_value_key(&row.get("EndPointID")),
            ) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("SketchLines row {cid} references missing endpoint")),
                );
                return Ok(());
            };
            let (Some(sp), Some(ep)) = (points.get(&sk).copied(), points.get(&ek).copied()) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("SketchLines row {cid} references missing endpoint")),
                );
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
    }

    if db.has_table("SketchArcs") {
        let outcome = db.scan_table("SketchArcs", |row| {
            let Some(cid) = ids::raw_value_key(&row.get("ArcID")) else {
                legacy
                    .losses
                    .push(Shapr3dLossCode::SketchRowUnreadable.note("SketchArcs row lacks ArcID"));
                return Ok(());
            };
            let (Some(sk), Some(mk), Some(ek), Some(ck)) = (
                ids::raw_value_key(&row.get("StartPointID")),
                ids::raw_value_key(&row.get("MidPointID")),
                ids::raw_value_key(&row.get("EndPointID")),
                ids::raw_value_key(&row.get("CenterPointID")),
            ) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("SketchArcs row {cid} references missing point")),
                );
                return Ok(());
            };
            let (Some(sp), Some(mp), Some(ep), Some(cp)) = (
                points.get(&sk).copied(),
                points.get(&mk).copied(),
                points.get(&ek).copied(),
                points.get(&ck).copied(),
            ) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("SketchArcs row {cid} references missing point")),
                );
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
                        legacy.attach_role(
                            &sk_key,
                            &start_key,
                            &entity_id,
                            DefiningRole::Start,
                            start,
                        );
                        legacy.attach_role(&sk_key, &end_key, &entity_id, DefiningRole::End, end);
                        legacy.attach_role(&sk_key, &ck, &entity_id, DefiningRole::Center, cp);
                    }
                }
                Err(
                    CurveDecodeError::Unreadable(reason) | CurveDecodeError::Unsupported(reason),
                ) => {
                    legacy.losses.push(
                        Shapr3dLossCode::SketchRowUnreadable
                            .note(format!("SketchArcs row {cid}: {reason}")),
                    );
                }
            }
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    if db.has_table("SketchCircles") {
        let outcome = db.scan_table("SketchCircles", |row| {
            let Some(cid) = ids::raw_value_key(&row.get("CircleID")) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable.note("SketchCircles row lacks CircleID"),
                );
                return Ok(());
            };
            let (Some(ck), Some(sk)) = (
                ids::raw_value_key(&row.get("CenterPointID")),
                ids::raw_value_key(&row.get("StartPointID")),
            ) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("SketchCircles row {cid} references missing point")),
                );
                return Ok(());
            };
            let (Some(cp), Some(sp)) = (points.get(&ck).copied(), points.get(&sk).copied()) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable
                        .note(format!("SketchCircles row {cid} references missing point")),
                );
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
    }

    if db.has_table("SketchSplines") {
        let mut spline_pts = BTreeMap::<String, Vec<(i64, String, FinitePoint2)>>::new();
        if db.has_table("SketchSplinePoints") {
            let outcome = db.scan_table("SketchSplinePoints", |row| {
                if let (Some(sid), Some(pid), Some(idx)) = (
                    ids::raw_value_key(&row.get("SplineID")),
                    ids::raw_value_key(&row.get("PointID")),
                    row_i64(&row, "PointIndexInSpline"),
                ) {
                    if let Some(pt) = points.get(&pid).copied() {
                        spline_pts.entry(sid).or_default().push((idx, pid, pt));
                    }
                }
                Ok(())
            })?;
            scan_capped |= outcome == ScanOutcome::Capped;
        }

        let outcome = db.scan_table("SketchSplines", |row| {
            let Some(cid) = ids::raw_value_key(&row.get("SplineID")) else {
                legacy.losses.push(
                    Shapr3dLossCode::SketchRowUnreadable.note("SketchSplines row lacks SplineID"),
                );
                return Ok(());
            };
            if let Some(data) = row.get_text("SplineData") {
                match ctx.parse_json_value(&data, "SketchSplines.SplineData") {
                    Ok(val) => {
                        if let Some(obj) = val.as_object() {
                            match decode_nurbs_value(obj, "controlPoints") {
                                Ok((nurbs, _, periodic)) => {
                                    if periodic {
                                        legacy.losses.push(
                                            Shapr3dLossCode::SketchPeriodicUnrolled.note(format!(
                                                "legacy periodic NURBS curve {cid} unrolled to open clamped form"
                                            )),
                                        );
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
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        legacy.losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                            "SketchSplines row {cid} SplineData unreadable: {error}"
                        )));
                        return Ok(());
                    }
                }
            }
            if let Some(mut pts) = spline_pts.remove(&cid) {
                pts.sort_by_key(|(idx, _, _)| *idx);
                if pts.len() >= 2 {
                    legacy.losses.push(Shapr3dLossCode::SketchCurveUnsupported.note(format!(
                        "legacy SketchSplines row {cid} has no SplineData NURBS payload"
                    )));
                }
            }
            Ok(())
        })?;
        scan_capped |= outcome == ScanOutcome::Capped;
    }

    // Emit shared legacy points once all curve roles have been collected.
    for (sk_key, pt_key) in shared_points {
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
    curve_sketch: &'a BTreeMap<String, String>,
    ambiguous_curves: &'a BTreeSet<String>,
    seen_curves: &'a mut BTreeSet<(String, String)>,
    seen_once: &'a mut BTreeSet<(String, String)>,
    shared_points: &'a mut BTreeSet<(String, String)>,
    point_sketch: &'a BTreeMap<String, String>,
    sketches: &'a mut BTreeMap<String, SketchAccumulator>,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
}

impl LegacyCtx<'_> {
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
        let entity_id = ids::curve_entity_id(sk_key, curve_key);
        acc.curves.insert(
            curve_key.to_owned(),
            CurveEntry {
                entity_id: entity_id.clone(),
                kind,
                start_pt,
                end_pt,
            },
        );
        self.ir.design.sketch_entities.push(SketchEntity {
            id: entity_id.clone(),
            sketch: acc.sketch_id.clone(),
            definition: EntityDefinition::Free(curve),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        });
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
            if !self.seen_once.insert(pair.clone()) {
                self.shared_points.insert(pair);
            }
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
    let (Some(sk_key), Some(pt_key)) = (
        ids::raw_value_key(&row.get("SketchID")),
        ids::raw_value_key(&row.get("PointID")),
    ) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note("StandaloneConstraintPoints row lacks SketchID or PointID"),
        );
        return Ok(());
    };
    let Some(acc) = sketches.get_mut(&sk_key) else {
        return Ok(());
    };
    let Some(data_text) = row.get_text("Data") else {
        return Ok(());
    };
    let value = match ctx.parse_json_value(&data_text, "StandaloneConstraintPoints.Data") {
        Ok(value) => value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "StandaloneConstraintPoints row {pt_key} unreadable: {error}"
            )));
            return Ok(());
        }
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
    let Some(sk_key) = ids::raw_value_key(&row.get("SketchID")) else {
        return Ok(());
    };
    let Some(acc) = sketches.get_mut(&sk_key) else {
        return Ok(());
    };
    let Some(data_text) = row.get_text("Data") else {
        return Ok(());
    };
    let value = match ctx.parse_json_value(&data_text, "Symbols.Data") {
        Ok(value) => value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "Symbols row in sketch {sk_key} unreadable: {error}"
            )));
            return Ok(());
        }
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
    let Some(sk_key) = ids::raw_value_key(&row.get("SketchID")) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note("ConstraintPointProperties row lacks SketchID"),
        );
        return Ok(());
    };
    let Some(acc) = sketches.get_mut(&sk_key) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "ConstraintPointProperties row references unknown sketch {sk_key}"
        )));
        return Ok(());
    };
    let Some(data_text) = row.get_text("Data") else {
        return Ok(());
    };
    let value = match ctx.parse_json_value(&data_text, "ConstraintPointProperties.Data") {
        Ok(value) => value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
                "ConstraintPointProperties row for sketch {sk_key} unreadable: {error}"
            )));
            return Ok(());
        }
    };

    if let Some(groups) = value.get("groups").and_then(Value::as_array) {
        for (group_idx, group) in groups.iter().enumerate() {
            let broken = group
                .get("isBroken")
                .and_then(Value::as_bool)
                .unwrap_or(false);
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
            if broken {
                if !members.is_empty() {
                    ir.design
                        .sketch_constraints
                        .push(constraints::broken_coincidence_constraint(
                            &sk_key,
                            &acc.sketch_id,
                            group_idx,
                            members,
                        ));
                    losses.push(Shapr3dLossCode::SketchConstraintNative.note(format!(
                        "broken coincidence group {group_idx} in sketch {sk_key} kept native"
                    )));
                }
                continue;
            }
            for (pair_idx, pair) in members.windows(2).enumerate() {
                ir.design
                    .sketch_constraints
                    .push(constraints::coincidence_constraint(
                        &sk_key,
                        &acc.sketch_id,
                        group_idx,
                        pair_idx,
                        pair[0].clone(),
                        pair[1].clone(),
                    ));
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
                        .push(constraints::fixed_point_constraint(
                            &sk_key,
                            &acc.sketch_id,
                            &pt_key,
                            op,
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
    let Some(sk_key) = ids::raw_value_key(&row.get("SketchID")) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note("Constraints row lacks SketchID"));
        return Ok(());
    };
    let raw_id = ids::raw_value_key(&row.get("ConstraintID"))
        .or_else(|| row.rowid().map(|id| format!("row-{id}")));
    let Some(raw_id) = raw_id else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "Constraints row in sketch {sk_key} lacks ConstraintID"
        )));
        return Ok(());
    };
    let Some(acc) = sketches.get_mut(&sk_key) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "Constraints row {raw_id} references unknown sketch {sk_key}"
        )));
        return Ok(());
    };
    if !seen_constraints.insert((sk_key.clone(), raw_id.clone())) {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "duplicate Constraints ConstraintID {raw_id} in sketch {sk_key}"
        )));
        return Ok(());
    }
    let Some(data_text) = row.get_text("Data") else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "Constraints row {raw_id} in sketch {sk_key} lacks Data"
        )));
        return Ok(());
    };
    let value = match ctx.parse_json_value(&data_text, "Constraints.Data") {
        Ok(value) => value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("Constraints row {raw_id} JSON unreadable: {error}")),
            );
            return Ok(());
        }
    };
    let broken = row_bool(row, "IsBroken").unwrap_or(false);

    match acc.with_refs(ir, |refs| {
        constraints::decode_constraint_row(refs, &raw_id, &value, broken)
    }) {
        Ok(ConstraintOutcome::Neutral(constraint)) => {
            ir.design.sketch_constraints.push(constraint);
        }
        Ok(ConstraintOutcome::Native(constraint, reason)) => {
            ir.design.sketch_constraints.push(constraint);
            losses.push(
                Shapr3dLossCode::SketchConstraintNative
                    .note(format!("constraint {raw_id} in sketch {sk_key}: {reason}")),
            );
        }
        Err(reason) => {
            losses.push(
                Shapr3dLossCode::SketchRowUnreadable
                    .note(format!("constraint {raw_id} in sketch {sk_key}: {reason}")),
            );
        }
    }
    Ok(())
}

fn read_cg_plane(row: &Row<'_, '_>, out: &mut Vec<Feature>, losses: &mut Vec<LossNote>) {
    let Some(key) = ids::raw_value_key(&row.get("GeometryID")) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note("ConstructionGeometryPlanes row lacks GeometryID"),
        );
        return;
    };
    let (Some(ox), Some(oy), Some(oz), Some(nx), Some(ny), Some(nz)) = (
        row_f64(row, "CenterXPosition").and_then(mm_from_m),
        row_f64(row, "CenterYPosition").and_then(mm_from_m),
        row_f64(row, "CenterZPosition").and_then(mm_from_m),
        row_f64(row, "NormalXValue"),
        row_f64(row, "NormalYValue"),
        row_f64(row, "NormalZValue"),
    ) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "ConstructionGeometryPlanes row {key} has invalid origin or normal"
        )));
        return;
    };
    let (Some(origin), Some(normal)) = (
        FinitePoint3::new(Point3::new(ox, oy, oz)),
        UnitVector3::normalized(Vector3::new(nx, ny, nz)),
    ) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "ConstructionGeometryPlanes row {key} has degenerate normal"
        )));
        return;
    };
    let x_axis = match (
        row_f64(row, "ReferenceXValue"),
        row_f64(row, "ReferenceYValue"),
        row_f64(row, "ReferenceZValue"),
    ) {
        (Some(rx), Some(ry), Some(rz)) => normal
            .perpendicular_direction(Vector3::new(rx, ry, rz))
            .unwrap_or_else(|| normal.derived_reference()),
        _ => normal.derived_reference(),
    };
    let mut source_settings: NativeOptions = BTreeMap::new();
    if let Some(size_mm) = row_f64(row, "Size")
        .and_then(mm_from_m)
        .and_then(Length::new)
    {
        source_settings.insert(
            cadmpeg_ir::codec_name!("shapr3d:display_size"),
            NativeOption::Length(Dimension::Literal(size_mm)),
        );
    }
    if row_bool(row, "IsHidden").unwrap_or(false) {
        source_settings.insert(
            cadmpeg_ir::codec_name!("shapr3d:hidden"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        losses.push(
            Shapr3dLossCode::SketchVisibilityNotTransferred.note(format!(
                "construction plane {key} visibility flag (hidden) has no neutral representation"
            )),
        );
    }
    out.push(Feature {
        id: ids::datum_feature_id("cg-plane", &key),
        name: row.get_text("Name").filter(|s| !s.is_empty()),
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Datum(Box::new(Datum {
                element: DatumElement::Plane(Construction::new(
                    Vec::new(),
                    Some(PlaneValue {
                        origin,
                        normal,
                        x_axis,
                    }),
                )),
                link: None,
                native_options: BTreeMap::new(),
                source_settings,
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    });
}

fn read_cg_line(row: &Row<'_, '_>, out: &mut Vec<Feature>, losses: &mut Vec<LossNote>) {
    let Some(key) = ids::raw_value_key(&row.get("GeometryID")) else {
        losses.push(
            Shapr3dLossCode::SketchRowUnreadable
                .note("ConstructionGeometryLines row lacks GeometryID"),
        );
        return;
    };
    let (Some(ox), Some(oy), Some(oz), Some(vx), Some(vy), Some(vz)) = (
        row_f64(row, "StartXPosition").and_then(mm_from_m),
        row_f64(row, "StartYPosition").and_then(mm_from_m),
        row_f64(row, "StartZPosition").and_then(mm_from_m),
        row_f64(row, "VectorX").and_then(mm_from_m),
        row_f64(row, "VectorY").and_then(mm_from_m),
        row_f64(row, "VectorZ").and_then(mm_from_m),
    ) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "ConstructionGeometryLines row {key} has invalid origin or vector"
        )));
        return;
    };
    let vec = Vector3::new(vx, vy, vz);
    let (Some(origin), Some(direction)) = (
        FinitePoint3::new(Point3::new(ox, oy, oz)),
        UnitVector3::normalized(vec),
    ) else {
        losses.push(Shapr3dLossCode::SketchRowUnreadable.note(format!(
            "ConstructionGeometryLines row {key} has degenerate direction vector"
        )));
        return;
    };
    let mut source_settings: NativeOptions = BTreeMap::new();
    if let Some(len) = Length::new(vec.norm()) {
        source_settings.insert(
            cadmpeg_ir::codec_name!("shapr3d:display_size"),
            NativeOption::Length(Dimension::Literal(len)),
        );
    }
    if row_bool(row, "IsHidden").unwrap_or(false) {
        source_settings.insert(
            cadmpeg_ir::codec_name!("shapr3d:hidden"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        losses.push(
            Shapr3dLossCode::SketchVisibilityNotTransferred.note(format!(
                "construction axis {key} visibility flag (hidden) has no neutral representation"
            )),
        );
    }
    out.push(Feature {
        id: ids::datum_feature_id("cg-axis", &key),
        name: row.get_text("Name").filter(|s| !s.is_empty()),
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Datum(Box::new(Datum {
                element: DatumElement::Axis(Construction::new(
                    Vec::new(),
                    Some(AxisValue { origin, direction }),
                )),
                link: None,
                native_options: BTreeMap::new(),
                source_settings,
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    });
}

#[cfg(test)]
mod tests;
