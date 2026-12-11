// SPDX-License-Identifier: Apache-2.0
//! Lower a neutral plane construction to a `SolidCraft` `PlaneRef`.
//!
//! A plane with no inputs keeps the resolved frame as a custom plane. A
//! single whole-plane coincident or offset input stays live. An unread offset
//! parent is recovered when the resolved frame is that offset of one principal
//! plane and the offset's number agrees. Anything else is refused: a
//! parameterized plane is never frozen into that custom frame.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, PlaneValue, Relation, ScalarDimension,
    Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::Length;
use serde_json::Value;

use super::lower::Lineage;

const FRAME_AGREEMENT: f64 = 1.0e-6;

pub(super) struct LoweredPlane {
    pub plane: Value,
    pub origin: [f64; 3],
    pub normal: [f64; 3],
}

pub(super) fn construction_plane_ref(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    lineage: &Lineage,
) -> Result<LoweredPlane, CodecError> {
    if !plane.after.is_empty() {
        return Err(refuse("has unsupported steps after its inputs"));
    }
    if plane.inputs.is_empty() {
        let resolved = plane
            .resolved
            .as_ref()
            .ok_or_else(|| refuse("is unresolved"))?;
        let (origin, normal) = frame_of(resolved);
        return Ok(LoweredPlane {
            plane: custom_plane(resolved),
            origin,
            normal,
        });
    }
    let [input] = plane.inputs.as_slice() else {
        return Err(refuse("has unsupported inputs"));
    };
    live_plane(ir, plane, input, lineage)
}

fn live_plane(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    input: &ConstructionInput,
    lineage: &Lineage,
) -> Result<LoweredPlane, CodecError> {
    let Some(role) = &input.role else {
        return Err(refuse("input has no role"));
    };
    if role.subject != Subject::Whole {
        return Err(refuse("input does not constrain the whole plane"));
    }
    let base = base_plane(ir, plane, input, lineage)?;
    let reversed = input.reversed == Some(true);
    let (json_plane, offset) = match &role.relation {
        Relation::Coincident => {
            if input.value.is_some() {
                return Err(refuse("coincident input carries a value"));
            }
            let json_plane = if reversed {
                json!({"type": "flipped", "base": base.plane})
            } else {
                base.plane
            };
            (json_plane, None)
        }
        Relation::Offset => {
            let Some(ScalarDimension::Length(length)) = &input.value else {
                return Err(refuse("offset input has no length"));
            };
            let mut distance =
                super::expr::dimension(Some(length), &lineage.parameters, Length::get, " mm")?;
            if reversed {
                distance = format!("-({distance})");
            }
            let offset = if plane.resolved.is_none() {
                Some(literal_offset(length, reversed)?)
            } else {
                None
            };
            (
                json!({"type": "offset", "base": base.plane, "distance": distance}),
                offset,
            )
        }
        _ => return Err(refuse("has an unsupported relation")),
    };
    let (origin, normal) = if let Some(resolved) = &plane.resolved {
        frame_of(resolved)
    } else if let Some(distance) = offset {
        if !distance.is_finite() {
            return Err(refuse("has a non-finite offset"));
        }
        (
            std::array::from_fn(|axis| base.origin[axis] + base.normal[axis] * distance),
            base.normal,
        )
    } else {
        let normal = if reversed {
            base.normal.map(|coordinate| -coordinate)
        } else {
            base.normal
        };
        (base.origin, normal)
    };
    Ok(LoweredPlane {
        plane: json_plane,
        origin,
        normal,
    })
}

struct BasePlane {
    plane: Value,
    origin: [f64; 3],
    normal: [f64; 3],
}

fn base_plane(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    input: &ConstructionInput,
    lineage: &Lineage,
) -> Result<BasePlane, CodecError> {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return Err(refuse("does not reference a pick"));
    };
    if selection.at != Anchor::Input || selection.native.is_some() {
        return Err(refuse("reference is not an input pick"));
    }
    let Picks::Named(picks) = &selection.picks else {
        let Some(entity) = recover_principal_offset(ir, plane, input) else {
            return Err(refuse("reference is not a named pick"));
        };
        return origin_plane(entity);
    };
    let [pick] = picks.as_slice() else {
        return Err(refuse("reference is not one pick"));
    };
    if pick.context.is_some() || pick.domain.is_some() {
        return Err(refuse("reference pick has unsupported fields"));
    }
    match &pick.target {
        PickTarget::Principal {
            entity,
            container: None,
        } => origin_plane(*entity),
        PickTarget::Datum {
            feature,
            part: None,
        } => {
            let id = lineage
                .datum_planes
                .get(feature)
                .copied()
                .ok_or_else(|| refuse("references a datum plane that has not been written"))?;
            let (origin, normal) = lineage
                .datum_plane_frames
                .get(feature)
                .copied()
                .ok_or_else(|| refuse("references a datum plane with no frame"))?;
            Ok(BasePlane {
                plane: json!({"type": "construction", "feature": id}),
                origin,
                normal,
            })
        }
        _ => Err(refuse("does not reference a principal or datum plane")),
    }
}

fn recover_principal_offset(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    input: &ConstructionInput,
) -> Option<PrincipalEntity> {
    if !matches!(input.role.as_ref(), Some(role) if matches!(&role.relation, Relation::Offset))
        || !matches!(&input.reference, Some(InputReference::Picks(selection)) if matches!(selection.picks, Picks::Unread))
    {
        return None;
    }
    let (origin, normal) = frame_of(plane.resolved.as_ref()?);
    let ScalarDimension::Length(distance) = input.value.as_ref()? else {
        return None;
    };
    let value = evaluated_length(ir, distance)?;
    if !value.is_finite() {
        return None;
    }
    let signed = if input.reversed == Some(true) {
        -value
    } else {
        value
    };
    [
        (PrincipalEntity::XyPlane, [0.0, 0.0, 1.0]),
        (PrincipalEntity::XzPlane, [0.0, 1.0, 0.0]),
        (PrincipalEntity::YzPlane, [1.0, 0.0, 0.0]),
    ]
    .into_iter()
    .find(|(_, axis)| {
        let alignment = dot(normal, *axis);
        let along = dot(origin, *axis);
        let off = origin
            .iter()
            .zip(*axis)
            .map(|(coordinate, component)| coordinate - component * along)
            .map(|residual| residual * residual)
            .sum::<f64>()
            .sqrt();
        alignment > 1.0 - FRAME_AGREEMENT
            && off < FRAME_AGREEMENT
            && (along - signed).abs() < FRAME_AGREEMENT
    })
    .map(|(entity, _)| entity)
}

fn evaluated_length(ir: &CadIr, distance: &Dimension<Length>) -> Option<f64> {
    match distance {
        Dimension::Literal(length) => Some(length.get()),
        Dimension::Parameter(id) => ir
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .and_then(|parameter| match parameter.value.as_ref() {
                Some(ParameterValue::Number(number)) => Some(number.get()),
                _ => None,
            }),
        Dimension::Negated(_) => None,
    }
}

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

fn origin_plane(entity: PrincipalEntity) -> Result<BasePlane, CodecError> {
    let (name, normal) = match entity {
        PrincipalEntity::XyPlane => ("XY", [0.0, 0.0, 1.0]),
        PrincipalEntity::XzPlane => ("XZ", [0.0, 1.0, 0.0]),
        PrincipalEntity::YzPlane => ("YZ", [1.0, 0.0, 0.0]),
        _ => return Err(refuse("does not reference a principal plane")),
    };
    Ok(BasePlane {
        plane: json!({"type": "origin", "name": name}),
        origin: [0.0, 0.0, 0.0],
        normal,
    })
}

fn literal_offset(distance: &Dimension<Length>, reversed: bool) -> Result<f64, CodecError> {
    let Dimension::Literal(length) = distance else {
        return Err(refuse("offset has no resolved frame"));
    };
    let distance = length.get();
    Ok(if reversed { -distance } else { distance })
}

fn frame_of(plane: &PlaneValue) -> ([f64; 3], [f64; 3]) {
    let origin = plane.origin.get();
    let normal = cadmpeg_ir::math::Vector3::from(plane.normal);
    (
        [origin.x, origin.y, origin.z],
        [normal.x, normal.y, normal.z],
    )
}

fn custom_plane(plane: &PlaneValue) -> Value {
    let origin = plane.origin.get();
    let x = cadmpeg_ir::math::Vector3::from(plane.x_axis);
    let normal = cadmpeg_ir::math::Vector3::from(plane.normal);
    let y = normal.cross(x);
    json!({
        "type": "custom",
        "plane": {
            "origin": [origin.x, origin.y, origin.z],
            "x_dir": [x.x, x.y, x.z],
            "y_dir": [y.x, y.y, y.z]
        }
    })
}

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft datum plane {message}"))
}
