// SPDX-License-Identifier: Apache-2.0
//! Lower a neutral plane construction to a `SolidCraft` `PlaneRef`.
//!
//! A plane with no inputs keeps the resolved frame as a custom plane. A
//! single whole-plane coincident or offset input stays live. An offset from
//! one planar face stays live. The face reference carries a lineage anchor
//! anchored at the face point so the datum frame matches the emitted origin.
//! The plane then follows the face. An unread offset
//! parent is recovered when the resolved frame is that offset of one principal
//! plane and the offset's number agrees. Anything else is refused. A
//! parameterized plane is never frozen into a custom frame.

use std::collections::BTreeMap;

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputReference, PlaneValue, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use serde_json::Value;

use super::lower::{Lineage, PlaneFrame};

const FRAME_AGREEMENT: f64 = 1.0e-6;

pub(super) struct LoweredPlane {
    pub plane: Value,
    pub frame: PlaneFrame,
}

#[derive(Clone, Copy)]
pub(super) struct PlaneOwnership<'a> {
    pub non_root_component: bool,
    pub body_components: &'a BTreeMap<String, u64>,
}

pub(super) fn construction_plane_ref(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    lineage: &Lineage,
    ownership: PlaneOwnership<'_>,
) -> Result<LoweredPlane, CodecError> {
    if !plane.after.is_empty() {
        return Err(refuse("has unsupported steps after its inputs"));
    }
    if plane.inputs.is_empty() {
        let resolved = plane
            .resolved
            .as_ref()
            .ok_or_else(|| refuse("is unresolved"))?;
        return Ok(LoweredPlane {
            plane: custom_plane(resolved),
            frame: frame_of(resolved),
        });
    }
    let [input] = plane.inputs.as_slice() else {
        return Err(refuse("has unsupported inputs"));
    };
    live_plane(ir, plane, input, lineage, ownership)
}

fn live_plane(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    input: &ConstructionInput,
    lineage: &Lineage,
    ownership: PlaneOwnership<'_>,
) -> Result<LoweredPlane, CodecError> {
    let Some(role) = &input.role else {
        return Err(refuse("input has no role"));
    };
    if role.subject != Subject::Whole {
        return Err(refuse("input does not constrain the whole plane"));
    }
    let base = base_plane(ir, plane, input, lineage, ownership)?;
    let reversed = input.reversed == Some(true);
    let (mut json_plane, mut frame) = match &role.relation {
        Relation::Coincident => {
            if input.value.is_some() {
                return Err(refuse("coincident input carries a value"));
            }
            let mut frame = base.frame;
            let json_plane = if reversed {
                frame.normal = neg(frame.normal);
                json!({"type": "flipped", "base": base.plane})
            } else {
                base.plane
            };
            (json_plane, frame)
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
            let signed = signed_offset(ir, length, reversed, plane.resolved.is_some())?;
            (
                json!({"type": "offset", "base": base.plane, "distance": distance}),
                PlaneFrame {
                    origin: std::array::from_fn(|axis| {
                        base.frame.origin[axis] + base.frame.normal[axis] * signed
                    }),
                    x_axis: base.frame.x_axis,
                    normal: base.frame.normal,
                },
            )
        }
        _ => return Err(refuse("has an unsupported relation")),
    };
    if let Some(resolved) = &plane.resolved {
        let resolved_frame = frame_of(resolved);
        if matches!(&role.relation, Relation::Offset) {
            let Some(ScalarDimension::Length(length)) = &input.value else {
                return Err(refuse("offset input has no length"));
            };
            let signed = signed_offset(ir, length, reversed, true)?;
            let placement = dot(
                sub(resolved_frame.origin, base.frame.origin),
                base.frame.normal,
            );
            if !placement.is_finite() || (placement - signed).abs() > FRAME_AGREEMENT {
                return Err(refuse("resolved origin is not on the emitted plane"));
            }
        }
        let along = dot(sub(resolved_frame.origin, frame.origin), frame.normal);
        if !along.is_finite() || along.abs() > FRAME_AGREEMENT {
            return Err(refuse("resolved origin is not on the emitted plane"));
        }
        let alignment = dot(resolved_frame.normal, frame.normal);
        if alignment <= -1.0 + FRAME_AGREEMENT {
            json_plane = json!({"type": "flipped", "base": json_plane});
            frame.normal = neg(frame.normal);
        } else if alignment < 1.0 - FRAME_AGREEMENT {
            return Err(refuse("resolved normal does not match the emitted plane"));
        }
    }
    Ok(LoweredPlane {
        plane: json_plane,
        frame,
    })
}

struct BasePlane {
    plane: Value,
    frame: PlaneFrame,
}

fn base_plane(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    input: &ConstructionInput,
    lineage: &Lineage,
    ownership: PlaneOwnership<'_>,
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
    let offset = matches!(
        input.role.as_ref().map(|role| &role.relation),
        Some(Relation::Offset)
    );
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
            let frame = lineage
                .datum_plane_frames
                .get(feature)
                .copied()
                .ok_or_else(|| refuse("references a datum plane with no frame"))?;
            Ok(BasePlane {
                plane: json!({"type": "construction", "feature": id}),
                frame,
            })
        }
        PickTarget::Entity(_) if offset => face_offset_base(ir, lineage, pick, ownership),
        _ => Err(refuse("does not reference a principal or datum plane")),
    }
}

fn face_offset_base(
    ir: &CadIr,
    lineage: &Lineage,
    pick: &cadmpeg_ir::design::selection::Picked,
    ownership: PlaneOwnership<'_>,
) -> Result<BasePlane, CodecError> {
    if ownership.non_root_component {
        return Err(refuse(
            "face offset datum plane in a non-root component is unsupported",
        ));
    }
    let face = super::references::resolve_face(ir, lineage, pick, None)?;
    if ownership.body_components.contains_key(&face.body) {
        return Err(refuse(
            "face offset datum plane references a body in a non-root component",
        ));
    }
    let normal =
        UnitVector3::normalized(Vector3::new(face.normal[0], face.normal[1], face.normal[2]))
            .ok_or_else(|| refuse("does not reference a principal or datum plane"))?;
    let x_axis = normal.derived_reference();
    let y_axis = UnitVector3::normalized(Vector3::from(normal).cross(Vector3::from(x_axis)))
        .ok_or_else(|| refuse("does not reference a principal or datum plane"))?;
    let origin = FinitePoint3::new(Point3::new(face.point[0], face.point[1], face.point[2]))
        .ok_or_else(|| refuse("does not reference a principal or datum plane"))?;
    let frame = FrameValue {
        origin,
        x_axis,
        y_axis,
        z_axis: normal,
    };
    let plane = super::references::face_plane_ref(&face, &frame)?;
    let x_axis = Vector3::from(x_axis);
    Ok(BasePlane {
        plane,
        frame: PlaneFrame {
            origin: face.point,
            x_axis: [x_axis.x, x_axis.y, x_axis.z],
            normal: face.normal,
        },
    })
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
    let resolved = frame_of(plane.resolved.as_ref()?);
    let origin = resolved.origin;
    let normal = resolved.normal;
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
    let (name, x_axis, normal) = match entity {
        PrincipalEntity::XyPlane => ("XY", [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        PrincipalEntity::XzPlane => ("XZ", [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        PrincipalEntity::YzPlane => ("YZ", [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        _ => return Err(refuse("does not reference a principal plane")),
    };
    Ok(BasePlane {
        plane: json!({"type": "origin", "name": name}),
        frame: PlaneFrame {
            origin: [0.0, 0.0, 0.0],
            x_axis,
            normal,
        },
    })
}

fn signed_offset(
    ir: &CadIr,
    distance: &Dimension<Length>,
    reversed: bool,
    resolved: bool,
) -> Result<f64, CodecError> {
    let Some(value) = evaluated_length(ir, distance) else {
        return Err(refuse(if resolved {
            "offset distance is unresolved"
        } else {
            "offset has no resolved frame"
        }));
    };
    if !value.is_finite() {
        return Err(refuse("has a non-finite offset"));
    }
    Ok(if reversed { -value } else { value })
}

fn frame_of(plane: &PlaneValue) -> PlaneFrame {
    let origin = plane.origin.get();
    let x_axis = cadmpeg_ir::math::Vector3::from(plane.x_axis);
    let normal = cadmpeg_ir::math::Vector3::from(plane.normal);
    PlaneFrame {
        origin: [origin.x, origin.y, origin.z],
        x_axis: [x_axis.x, x_axis.y, x_axis.z],
        normal: [normal.x, normal.y, normal.z],
    }
}

fn sub(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|axis| left[axis] - right[axis])
}

fn neg(axis: [f64; 3]) -> [f64; 3] {
    axis.map(|coordinate| -coordinate)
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
