// SPDX-License-Identifier: Apache-2.0
//! 3D sketches (`JMSketch3DFeatureRecompute`) and curves by table
//! (`JMCurveByTableFeatureAssocFunc`) (`docs/formats/solidedge.md` §12.1).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, EntityDefinition, SketchEntity, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature, SplineCurve, SplinePoint};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{IncreasingParameterInterval, Unstated};
use cadmpeg_ir::units::FinitePoint3;

use crate::extents::{named, slot, MM_PER_M};
use crate::features::{construction_function, feature_id, Kind, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};

/// The construction function name of a 3D sketch.
pub(crate) const SKETCH_3D_FUNCTION: &str = "JMSketch3DFeatureRecompute";
/// The construction function name of a curve defined by a point table.
pub(crate) const CURVE_BY_TABLE_FUNCTION: &str = "JMCurveByTableFeatureAssocFunc";

const SKETCH_3D_CLASS: &str = "CLSID_JMSketch3D";
const LINE_CLASS: &str = "CLSID_JLine";
const POINT_SET_CLASS: &str = "CLSID_JPointSet";
const CSYS_CLASS: &str = "CLSID_JMCoordinateSystem";

const SKETCH_3D_HEADER: usize = 88;
const SKETCH_3D_SLOT: usize = 96;
const POINT_SET_HEADER: usize = 60;
const POINT_SET_SLOT: usize = 68;
const CSYS_HEADER: usize = 88;
const CSYS_SLOT: usize = 96;

const SKETCH_3D_COUNT: usize = 20;
const SKETCH_3D_BITMAP: usize = 24;

const LINE_KIND: usize = 8;
const LINE_KIND_VALUE: u8 = 3;
const LINE_START: usize = 9;
const LINE_DIR: usize = 33;
const LINE_T0: usize = 57;
const LINE_LEN: usize = 65;

const POINT_SET_COUNT: usize = 408;
const POINT_SET_POINTS: usize = 412;

const EPS_DIR_UNIT: f64 = 1e-6;
const EPS_CLOSED_MM: f64 = 1e-6;

fn spatial_sketch_id(object: u32) -> SpatialSketchId {
    SpatialSketchId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "spatial_sketch"),
        object,
    )
}

fn spatial_entity_id(object: u32) -> SpatialSketchEntityId {
    SpatialSketchEntityId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "spatial_sketch_entity"),
        object,
    )
}

fn has_one_slot(object: &Object<'_>, end: usize, header: usize) -> bool {
    slot(object, end, header) == Ok(0x10) && slot(object, end, header + 4) == Ok(0x8000_0000)
}

fn vector(bytes: &[u8], at: usize) -> Option<Vector3> {
    let x = View::f64_le_at(bytes, at)?;
    let y = View::f64_le_at(bytes, at.checked_add(8)?)?;
    let z = View::f64_le_at(bytes, at.checked_add(16)?)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Vector3::new(x, y, z))
}

fn read_line(object: &Object<'_>) -> Option<SpatialCurve> {
    if object.bytes.get(LINE_KIND) != Some(&LINE_KIND_VALUE) {
        return None;
    }
    let start = vector(object.bytes, LINE_START)?;
    let dir = vector(object.bytes, LINE_DIR)?;
    if (dir.norm() - 1.0).abs() > EPS_DIR_UNIT {
        return None;
    }
    let t0 = View::f64_le_at(object.bytes, LINE_T0)?;
    let len = View::f64_le_at(object.bytes, LINE_LEN)?;
    if !t0.is_finite() || !len.is_finite() || len <= 0.0 {
        return None;
    }
    let line = LineCurve::try_new(
        Point3::new(start.x * MM_PER_M, start.y * MM_PER_M, start.z * MM_PER_M),
        dir,
    )
    .ok()?;
    let range = IncreasingParameterInterval::new([t0 * MM_PER_M, (t0 + len) * MM_PER_M])?;
    Some(SpatialCurve::Bounded(BoundedCurve {
        carrier: InlineCurve::Line(line),
        range: Some(range),
    }))
}

fn read_sketch_3d(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    owner_id: u32,
) -> Result<(SpatialSketch, Vec<SketchEntity<Spatial>>, usize), String> {
    if !has_one_slot(object, end, SKETCH_3D_HEADER) {
        return Err("the 3D sketch slot header does not match".to_owned());
    }
    let sketch_obj_id = slot(object, end, SKETCH_3D_SLOT)?;
    let (sketch_obj, class) = named(cluster, types, sketch_obj_id, "3D sketch")?;
    if class != SKETCH_3D_CLASS {
        return Err(format!("the 3D sketch object is of class {class}"));
    }
    let count = usize::try_from(
        View::u32_le_at(sketch_obj.bytes, SKETCH_3D_COUNT)
            .ok_or_else(|| "the 3D sketch has no member count".to_owned())?,
    )
    .map_err(|_| "the 3D sketch member count overflows".to_owned())?;
    let bitmap_len = count.div_ceil(8);
    let ids_start = SKETCH_3D_BITMAP
        .checked_add(bitmap_len)
        .ok_or_else(|| "the 3D sketch member offset overflows".to_owned())?;
    let ids_end = count
        .checked_mul(4)
        .and_then(|bytes| ids_start.checked_add(bytes))
        .ok_or_else(|| "the 3D sketch member list overflows".to_owned())?;
    if ids_end > sketch_obj.bytes.len() {
        return Err("the 3D sketch member list runs past the object".to_owned());
    }
    let sketch_id = spatial_sketch_id(sketch_obj_id);
    let mut entities = Vec::new();
    let mut unread = 0_usize;
    for index in 0..count {
        let member_id = View::u32_le_at(sketch_obj.bytes, ids_start + index * 4)
            .ok_or_else(|| "a 3D sketch member identifier is missing".to_owned())?;
        let Some((member, member_class)) =
            named(cluster, types, member_id, "3D sketch member").ok()
        else {
            unread += 1;
            continue;
        };
        if member_class == LINE_CLASS {
            if let Some(curve) = read_line(&member) {
                entities.push(SketchEntity::<Spatial> {
                    id: spatial_entity_id(member_id),
                    sketch: sketch_id.clone(),
                    definition: EntityDefinition::Free(curve),
                    roles: Vec::new(),
                    construction: None,
                    centerline: None,
                    native: None,
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                    native_ref: None,
                });
                continue;
            }
        }
        unread += 1;
    }
    let sketch = SpatialSketch {
        id: sketch_id,
        owner: feature_id(owner_id),
        name: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    };
    Ok((sketch, entities, unread))
}

fn read_curve_by_table(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<FeatureOperation, String> {
    if !has_one_slot(object, end, POINT_SET_HEADER) {
        return Err("the point-set slot header does not match".to_owned());
    }
    let set_id = slot(object, end, POINT_SET_SLOT)?;
    let (set_obj, class) = named(cluster, types, set_id, "point set")?;
    if class != POINT_SET_CLASS {
        return Err(format!("the point-set object is of class {class}"));
    }
    let count = usize::try_from(
        View::u32_le_at(set_obj.bytes, POINT_SET_COUNT)
            .ok_or_else(|| "the point set has no point count".to_owned())?,
    )
    .map_err(|_| "the point count overflows".to_owned())?;
    let data_end = count
        .checked_mul(24)
        .and_then(|bytes| POINT_SET_POINTS.checked_add(bytes))
        .ok_or_else(|| "the point list overflows".to_owned())?;
    if count < 2 || data_end > set_obj.bytes.len() {
        return Err("the point set does not hold a valid point list".to_owned());
    }
    let mut raw_points = Vec::with_capacity(count);
    for index in 0..count {
        let pt = vector(set_obj.bytes, POINT_SET_POINTS + index * 24)
            .ok_or_else(|| "a point in the table is not finite".to_owned())?;
        raw_points.push(Point3::new(
            pt.x * MM_PER_M,
            pt.y * MM_PER_M,
            pt.z * MM_PER_M,
        ));
    }
    let closed = if count >= 4 {
        let first = raw_points[0];
        let last = raw_points[count - 1];
        let dx = last.x - first.x;
        let dy = last.y - first.y;
        let dz = last.z - first.z;
        (dx * dx + dy * dy + dz * dz).sqrt() <= EPS_CLOSED_MM
    } else {
        false
    };
    if closed {
        raw_points.pop();
    }
    let points = raw_points
        .into_iter()
        .map(|point| {
            let resolved = FinitePoint3::new(point)
                .ok_or_else(|| "a point in the table is not finite".to_owned())?;
            Ok(SplinePoint {
                point: Construction::<kinds::Point> {
                    resolved: Some(resolved),
                    ..Construction::default()
                },
                tangent: None,
                tension: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut native_options = NativeOptions::new();
    if has_one_slot(object, end, CSYS_HEADER) {
        if let Ok(csys_id) = slot(object, end, CSYS_SLOT) {
            if named(cluster, types, csys_id, "coordinate system")
                .is_ok_and(|(_, cls)| cls == CSYS_CLASS)
            {
                if let Some(key) = CodecName::new(
                    &cadmpeg_ir::codec_id!("solidedge"),
                    "coordinate-system-object",
                ) {
                    native_options.insert(
                        key,
                        NativeOption::Integer(Dimension::Literal(i64::from(csys_id))),
                    );
                }
            }
        }
    }
    Ok(FeatureOperation::Curve(Box::new(CurveFeature {
        definition: CurveDefinition::Spline(SplineCurve {
            points,
            closed: Some(Dimension::Literal(closed)),
            support: None,
        }),
        native_options,
        source_settings: BTreeMap::new(),
    })))
}

/// State each `JMSketch3DFeatureRecompute` as a spatial sketch and each
/// `JMCurveByTableFeatureAssocFunc` as a spline curve.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for entry in listed {
        let Kind::Construction(Some(function)) = &entry.kind else {
            continue;
        };
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        let Some((_, end)) = construction_function(object.bytes) else {
            continue;
        };
        let id = feature_id(entry.object);
        match function.as_str() {
            SKETCH_3D_FUNCTION => {
                match read_sketch_3d(cluster, types, &object, end, entry.object) {
                    Ok((sketch, entities, unread)) => {
                        let sketch_id = sketch.id.clone();
                        ir.design.spatial_sketches.push(sketch);
                        ir.design.spatial_sketch_entities.extend(entities);
                        if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                            feature.definition.operation =
                                FeatureOperation::SpatialSketch(sketch_id);
                            if unread > 0 {
                                feature.unstated = Some(Unstated::Members);
                            }
                        }
                        losses.push(SolidEdgeLossCode::FeatureSpatialSketchAssumed.note(format!(
                            "feature object {:#x}: the 3D sketch states its line members only; {unread} other member(s) such as point collections and constraints are unstated and could affect downstream geometry",
                            entry.object
                        )));
                    }
                    Err(reason) => {
                        if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                            feature.unstated = Some(Unstated::Members);
                        }
                        losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                            "the 3D sketch of feature object {:#x} does not read: {reason}; the feature stays unresolved",
                            entry.object
                        )));
                    }
                }
            }
            CURVE_BY_TABLE_FUNCTION => match read_curve_by_table(cluster, types, &object, end) {
                Ok(operation) => {
                    if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                        feature.definition.operation = operation;
                    }
                    losses.push(SolidEdgeLossCode::FeatureCurveByTableAssumed.note(format!(
                        "feature object {:#x}: the curve-by-table point set uses the layout of one example design and states a spline through the points; parameterization, end conditions, closure tolerance and coordinate-system transform could differ",
                        entry.object
                    )));
                }
                Err(reason) => {
                    if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                        feature.unstated = Some(Unstated::Members);
                    }
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "the curve by table of feature object {:#x} does not read: {reason}; the feature stays unresolved",
                        entry.object
                    )));
                }
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
