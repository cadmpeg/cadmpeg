// SPDX-License-Identifier: Apache-2.0
//! 3D sketches (`JMSketch3DFeatureRecompute`) and curves by table
//! (`JMCurveByTableFeatureAssocFunc`) (`docs/formats/solidedge.md` §12.1).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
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
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{IncreasingParameterInterval, Unstated};
use cadmpeg_ir::units::FinitePoint3;

use crate::extents::{has_slot_header, named, slot, vec3_at, MM_PER_M};
use crate::features::{construction_function, feature_id, Kind, Listed};
use crate::layout::{curve_by_table_slots, jline, point_set, sketch_3d, sketch_3d_slots};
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

const SKETCH_3D_BITMAP: usize = sketch_3d::LEN;
const POINT_SET_POINTS: usize = point_set::LEN;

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

fn read_line(object: &Object<'_>) -> Option<SpatialCurve> {
    if object.bytes.get(jline::KIND) != Some(&jline::KIND_VALUE) {
        return None;
    }
    let start = vec3_at(object.bytes, jline::START)?;
    let dir = vec3_at(object.bytes, jline::DIRECTION)?;
    if (dir.norm() - 1.0).abs() > EPS_DIR_UNIT {
        return None;
    }
    let t0 = View::f64_le_at(object.bytes, jline::T0)?;
    let len = View::f64_le_at(object.bytes, jline::LENGTH)?;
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

struct ReadSketch3d {
    sketch: SpatialSketch,
    entities: Vec<SketchEntity<Spatial>>,
    unread: usize,
}

fn read_sketch_3d(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    owner_id: u32,
) -> Result<Result<ReadSketch3d, String>, CodecError> {
    let Some(header_at) = end.checked_add(sketch_3d_slots::HEADER) else {
        return Ok(Err("the 3D sketch slot offset overflows".to_owned()));
    };
    if !has_slot_header(object.bytes, header_at) {
        return Ok(Err("the 3D sketch slot header does not match".to_owned()));
    }
    let sketch_obj_id = match slot(object, end, sketch_3d_slots::SKETCH) {
        Ok(id) => id,
        Err(reason) => return Ok(Err(reason)),
    };
    let (sketch_obj, class) = match named(cluster, types, sketch_obj_id, "3D sketch") {
        Ok(pair) => pair,
        Err(reason) => return Ok(Err(reason)),
    };
    if class != SKETCH_3D_CLASS {
        return Ok(Err(format!("the 3D sketch object is of class {class}")));
    }
    let count = match View::u32_le_at(sketch_obj.bytes, sketch_3d::COUNT)
        .ok_or_else(|| "the 3D sketch has no member count".to_owned())
        .and_then(|c| {
            usize::try_from(c).map_err(|_| "the 3D sketch member count overflows".to_owned())
        }) {
        Ok(count) => count,
        Err(reason) => return Ok(Err(reason)),
    };
    let bitmap_len = count.div_ceil(8);
    let Some(ids_start) = SKETCH_3D_BITMAP.checked_add(bitmap_len) else {
        return Ok(Err("the 3D sketch member offset overflows".to_owned()));
    };
    let Some(ids_end) = count
        .checked_mul(4)
        .and_then(|bytes| ids_start.checked_add(bytes))
    else {
        return Ok(Err("the 3D sketch member list overflows".to_owned()));
    };
    if ids_end > sketch_obj.bytes.len() {
        return Ok(Err(
            "the 3D sketch member list runs past the object".to_owned()
        ));
    }
    ctx.charge_entities(1, "project Solid Edge spatial sketch")?;
    ctx.charge_entities(
        u64_from_index(count),
        "project Solid Edge spatial sketch members",
    )?;
    let sketch_id = spatial_sketch_id(sketch_obj_id);
    let mut entities = Vec::new();
    let mut unread = 0_usize;
    for index in 0..count {
        let Some(member_id) = View::u32_le_at(sketch_obj.bytes, ids_start + index * 4) else {
            return Ok(Err("a 3D sketch member identifier is missing".to_owned()));
        };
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
    Ok(Ok(ReadSketch3d {
        sketch,
        entities,
        unread,
    }))
}

fn read_curve_by_table(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Result<FeatureOperation, String>, CodecError> {
    let Some(header_at) = end.checked_add(curve_by_table_slots::POINT_SET_HEADER) else {
        return Ok(Err("the point-set slot offset overflows".to_owned()));
    };
    if !has_slot_header(object.bytes, header_at) {
        return Ok(Err("the point-set slot header does not match".to_owned()));
    }
    let set_id = match slot(object, end, curve_by_table_slots::POINT_SET) {
        Ok(id) => id,
        Err(reason) => return Ok(Err(reason)),
    };
    let (set_obj, class) = match named(cluster, types, set_id, "point set") {
        Ok(pair) => pair,
        Err(reason) => return Ok(Err(reason)),
    };
    if class != POINT_SET_CLASS {
        return Ok(Err(format!("the point-set object is of class {class}")));
    }
    let count = match View::u32_le_at(set_obj.bytes, point_set::COUNT)
        .ok_or_else(|| "the point set has no point count".to_owned())
        .and_then(|c| usize::try_from(c).map_err(|_| "the point count overflows".to_owned()))
    {
        Ok(count) => count,
        Err(reason) => return Ok(Err(reason)),
    };
    let Some(data_end) = count
        .checked_mul(24)
        .and_then(|bytes| POINT_SET_POINTS.checked_add(bytes))
    else {
        return Ok(Err("the point list overflows".to_owned()));
    };
    if count < 2 || data_end > set_obj.bytes.len() {
        return Ok(Err(
            "the point set does not hold a valid point list".to_owned()
        ));
    }
    ctx.charge_entities(
        u64_from_index(count),
        "project Solid Edge curve-by-table points",
    )?;
    let mut raw_points = Vec::with_capacity(count);
    for index in 0..count {
        let Some(pt) = vec3_at(set_obj.bytes, POINT_SET_POINTS + index * 24) else {
            return Ok(Err("a point in the table is not finite".to_owned()));
        };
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
    let points = match raw_points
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
        .collect::<Result<Vec<_>, String>>()
    {
        Ok(points) => points,
        Err(reason) => return Ok(Err(reason)),
    };
    let mut native_options = NativeOptions::new();
    if end
        .checked_add(curve_by_table_slots::CSYS_HEADER)
        .is_some_and(|at| has_slot_header(object.bytes, at))
    {
        if let Ok(csys_id) = slot(object, end, curve_by_table_slots::CSYS) {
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
    Ok(Ok(FeatureOperation::Curve(Box::new(CurveFeature {
        definition: CurveDefinition::Spline(SplineCurve {
            points,
            closed: Some(Dimension::Literal(closed)),
            support: None,
        }),
        native_options,
        source_settings: BTreeMap::new(),
    }))))
}

/// State each `JMSketch3DFeatureRecompute` as a spatial sketch and each
/// `JMCurveByTableFeatureAssocFunc` as a spline curve.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let feature_indices = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<BTreeMap<_, _>>();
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
                match read_sketch_3d(ctx, cluster, types, &object, end, entry.object)? {
                    Ok(ReadSketch3d {
                        sketch,
                        entities,
                        unread,
                    }) => {
                        let sketch_id = sketch.id.clone();
                        ir.design.spatial_sketches.push(sketch);
                        ir.design.spatial_sketch_entities.extend(entities);
                        if let Some(feature) = feature_indices
                            .get(&id)
                            .and_then(|&i| ir.design.features.get_mut(i))
                        {
                            feature.definition.operation =
                                FeatureOperation::SpatialSketch(sketch_id);
                            if unread > 0 {
                                feature.unstated = Some(Unstated::Members);
                            }
                        }
                        let detail = if unread > 0 {
                            format!("{unread} other member(s) such as point collections and constraints are unstated and could affect downstream geometry")
                        } else {
                            "other member kinds such as point collections and constraints are not read".to_owned()
                        };
                        losses.push(SolidEdgeLossCode::FeatureSpatialSketchAssumed.note(format!(
                            "feature object {:#x}: the 3D sketch states its line members only; {detail}",
                            entry.object
                        )));
                    }
                    Err(reason) => {
                        if let Some(feature) = feature_indices
                            .get(&id)
                            .and_then(|&i| ir.design.features.get_mut(i))
                        {
                            feature.unstated = Some(Unstated::Members);
                        }
                        losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                            "the 3D sketch of feature object {:#x} does not read: {reason}; the feature stays unresolved",
                            entry.object
                        )));
                    }
                }
            }
            CURVE_BY_TABLE_FUNCTION => {
                match read_curve_by_table(ctx, cluster, types, &object, end)? {
                    Ok(operation) => {
                        if let Some(feature) = feature_indices
                            .get(&id)
                            .and_then(|&i| ir.design.features.get_mut(i))
                        {
                            feature.definition.operation = operation;
                        }
                        losses.push(SolidEdgeLossCode::FeatureCurveByTableAssumed.note(format!(
                            "feature object {:#x}: the curve by table states a spline through the stored point table; parameterization, end conditions, closure tolerance and coordinate-system transform are not read and could differ",
                            entry.object
                        )));
                    }
                    Err(reason) => {
                        if let Some(feature) = feature_indices
                            .get(&id)
                            .and_then(|&i| ir.design.features.get_mut(i))
                        {
                            feature.unstated = Some(Unstated::Members);
                        }
                        losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                            "the curve by table of feature object {:#x} does not read: {reason}; the feature stays unresolved",
                            entry.object
                        )));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
