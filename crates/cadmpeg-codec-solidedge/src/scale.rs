// SPDX-License-Identifier: Apache-2.0
//! Scale Body operands in the part frame.

use crate::extents::{double_slot, slot, MM_PER_M};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::layout::{scale_body, scale_body_proxy, scale_vertex_proxy};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{
    ScaleFactors, TransformBodies, TransformMode, TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::shared::Locus;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::NonZeroReal;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use std::collections::BTreeMap;

fn origin(bytes: &[u8]) -> Option<FinitePoint3> {
    let at = scale_vertex_proxy::POINT;
    FinitePoint3::new(Point3::new(
        View::f64_le_at(bytes, at)? * MM_PER_M,
        View::f64_le_at(bytes, at + 8)? * MM_PER_M,
        View::f64_le_at(bytes, at + 16)? * MM_PER_M,
    ))
}

fn frame() -> Option<FrameValue> {
    Some(FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))?,
        x_axis: UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0))?,
        y_axis: UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0))?,
        z_axis: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0))?,
    })
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    keys: &BTreeMap<u32, BodyId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for entry in listed {
        if !matches!(&entry.kind, Kind::Function(Some(name)) if name == "JMScaleBodyFunction") {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        let Some((_, end)) = function_span(&object) else {
            continue;
        };
        let factors = [scale_body::SX, scale_body::SY, scale_body::SZ].map(|offset| {
            let value = double_slot(cluster, types, &object, end, offset, "scale factor")
                .ok()
                .and_then(NonZeroReal::new)
                .map(Dimension::Literal);
            if value.is_none() {
                losses.push(SolidEdgeLossCode::ScaleFactorInvalid.note(format!(
                    "scale feature {} has an unread, non-finite or zero factor at slot {offset}",
                    entry.object
                )));
            }
            value
        });
        let center = slot(&object, end, scale_body::ORIGIN)
            .ok()
            .and_then(|id| cluster.object(id))
            .and_then(|proxy| origin(proxy.bytes))
            .map(|point| {
                Locus::Point(Box::new(Construction {
                    resolved: Some(point),
                    ..crate::construction::empty()
                }))
            });
        if center.is_none() {
            losses.push(
                SolidEdgeLossCode::ScaleOriginUnread
                    .note("scale origin proxy is absent or invalid"),
            );
        }
        let partial = center.is_none() || factors.iter().any(Option::is_none);
        let key = slot(&object, end, scale_body::BODY)
            .ok()
            .and_then(|id| cluster.object(id))
            .and_then(|proxy| View::u32_le_at(proxy.bytes, scale_body_proxy::KEY));
        let body = key.and_then(|key| keys.get(&key));
        if body.is_none() {
            losses.push(
                SolidEdgeLossCode::ScaleBodyUnread.note("scale target body key does not resolve"),
            );
        }
        let picks = if let Some(key) = key {
            Members::new(vec![Picked {
                target: PickTarget::Native { within: None },
                context: None,
                native: Some(cadmpeg_ir::design::names::NativeName {
                    codec: cadmpeg_ir::codec_id!("solidedge"),
                    value: cadmpeg_ir::design::names::NativeNameValue::Integers(vec![i64::from(
                        key,
                    )]),
                }),
                domain: None,
                witness: None,
                resolved: body.map(|body| vec![EntityRef::Body(body.clone())]),
                resolution: None,
            }])
            .map_or(Picks::Unread, Picks::Named)
        } else {
            Picks::Unread
        };
        let operation = FeatureOperation::TransformBodies(Box::new(TransformBodies {
            bodies: Selection {
                at: Anchor::Input,
                picks,
                native: None,
            },
            transformation: Transformation {
                steps: vec![TransformStep::Scale {
                    center,
                    factors: Some(ScaleFactors::PerAxis {
                        factors,
                        frame: Some(Box::new(Construction {
                            resolved: frame(),
                            ..crate::construction::empty()
                        })),
                    }),
                }],
                resolved: None,
            },
            mode: Some(TransformMode::Move),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }));
        if let Some(feature) = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == feature_id(entry.object))
        {
            feature.definition.operation = operation;
            if partial {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
        }
    }
}

#[cfg(test)]
mod tests;
