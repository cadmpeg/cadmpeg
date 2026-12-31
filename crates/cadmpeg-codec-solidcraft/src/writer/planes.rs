// SPDX-License-Identifier: Apache-2.0
//! Lower a neutral plane construction to a `SolidCraft` `PlaneRef`.
//!
//! A plane with no inputs keeps the resolved frame as a custom plane. A
//! single whole-plane coincident or offset input stays live. An offset from
//! one planar face stays live. The face reference carries a lineage anchor
//! anchored at the face point so the datum frame matches the emitted origin.
//! The plane then follows the face. An unread offset
//! parent is recovered when the resolved frame is that offset of one principal
//! plane and the offset's number agrees. A mirror plane that the source names
//! only by a native record, that is the frame of a sketch or one part of a
//! datum, or that belongs to another component, keeps its resolved frame, and
//! a loss reports the link. An offset plane whose parent
//! belongs to another component stays live where the parent, read in the
//! component of the plane, gives the resolved frame, and a loss reports the
//! component. Anything else is refused. A parameterized plane is never frozen
//! into a custom frame.

use std::collections::BTreeMap;

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, ConstructionKind, FrameValue, InputReference,
    PlaneValue, PostStep, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{parallel, Sense};
use serde_json::Value;

use super::lower::{Lineage, PlaneFrame};

pub(super) const FRAME_AGREEMENT: f64 = 1.0e-6;
/// The largest sine of the angle between the normal of a stored plane and that
/// of the principal plane it is an offset of.
const RECOVERED_NORMAL_SINE: f64 = 1.414_213_208_847_814_8e-3;

pub(super) fn has_native_options<K: ConstructionKind>(value: &Construction<K>) -> bool {
    value
        .mode
        .as_ref()
        .is_some_and(|mode| !mode.native_options.is_empty())
}

pub(super) fn fixed<K: ConstructionKind>(value: &Construction<K>) -> bool {
    value.inputs.is_empty()
        && value.after.is_empty()
        && value.solution.is_none()
        && !has_native_options(value)
}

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
    plane_ref(ir, plane, lineage, Some(ownership))
}

pub(super) fn mirror_plane_ref(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    lineage: &Lineage,
    mirror: &str,
) -> Result<Value, CodecError> {
    if let Some(resolved) = unlinked_plane(plane) {
        lineage.losses.borrow_mut().push(
            crate::loss::SolidcraftLossCode::WriterMirrorPlaneBaked.note(format!(
                "mirror {mirror} keeps its stored plane; the link to the source of that plane is not written"
            )),
        );
        return Ok(custom_plane(resolved));
    }
    Ok(plane_ref(ir, plane, lineage, None)?.plane)
}

fn unlinked_plane(plane: &Construction<kinds::Plane>) -> Option<&PlaneValue> {
    let [input] = plane.inputs.as_slice() else {
        return None;
    };
    let role = input.role.as_ref()?;
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return None;
    };
    let Picks::Named(picks) = &selection.picks else {
        return None;
    };
    let [pick] = picks.as_slice() else {
        return None;
    };
    let unwritable = matches!(
        pick.target,
        PickTarget::Native { .. }
            | PickTarget::SketchFrame { .. }
            | PickTarget::Datum { part: Some(_), .. }
    );
    let unlinked = (pick.context.is_some() || unwritable)
        && pick.domain.is_none()
        && selection.at == Anchor::Input;
    let coincident = role.subject == Subject::Whole
        && matches!(role.relation, Relation::Coincident)
        && input.value.is_none()
        && input.reversed != Some(true);
    (unlinked && coincident && plane.after.is_empty() && !has_native_options(plane))
        .then_some(plane.resolved.as_ref())?
}

pub(super) fn literal_flip(steps: &[PostStep]) -> Option<bool> {
    let mut flipped = false;
    for step in steps {
        match step {
            PostStep::Flip(Dimension::Literal(value)) => flipped ^= *value,
            _ => return None,
        }
    }
    Some(flipped)
}

fn plane_ref(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    lineage: &Lineage,
    ownership: Option<PlaneOwnership<'_>>,
) -> Result<LoweredPlane, CodecError> {
    if has_native_options(plane) {
        return Err(refuse("has unsupported native options"));
    }
    let after_flip = literal_flip(&plane.after)
        .ok_or_else(|| refuse("has unsupported steps after its inputs"))?;
    if plane.inputs.is_empty() {
        let resolved = plane
            .resolved
            .as_ref()
            .ok_or_else(|| refuse("is unresolved"))?;
        return Ok(LoweredPlane {
            plane: custom_plane(resolved),
            frame: PlaneFrame::from(resolved),
        });
    }
    let [input] = plane.inputs.as_slice() else {
        return Err(refuse("has unsupported inputs"));
    };
    live_plane(ir, plane, input, lineage, ownership, after_flip)
}

fn live_plane(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    input: &ConstructionInput,
    lineage: &Lineage,
    ownership: Option<PlaneOwnership<'_>>,
    after_flip: bool,
) -> Result<LoweredPlane, CodecError> {
    let Some(role) = &input.role else {
        return Err(refuse("input has no role"));
    };
    if role.subject != Subject::Whole {
        return Err(refuse("input does not constrain the whole plane"));
    }
    let reversed = input.reversed == Some(true);
    let (mut json_plane, mut frame) = match &role.relation {
        Relation::Coincident => {
            if input.value.is_some() {
                return Err(refuse("coincident input carries a value"));
            }
            let base = base_plane(ir, plane, input, lineage, ownership, None)?;
            let mut frame = base.frame;
            let json_plane = if reversed ^ after_flip {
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
            let base = base_plane(ir, plane, input, lineage, ownership, Some(signed))?;
            if let Some(resolved) = &plane.resolved {
                let placement = dot(
                    sub(PlaneFrame::from(resolved).origin, base.frame.origin),
                    base.frame.normal,
                );
                if !placement.is_finite() || (placement - signed).abs() > FRAME_AGREEMENT {
                    return Err(refuse("resolved origin is not on the emitted plane"));
                }
            }
            let mut json_plane =
                json!({"type": "offset", "base": base.plane, "distance": distance});
            let mut frame = PlaneFrame {
                origin: std::array::from_fn(|axis| {
                    base.frame.origin[axis] + base.frame.normal[axis] * signed
                }),
                x_axis: base.frame.x_axis,
                normal: base.frame.normal,
            };
            if after_flip {
                frame.normal = neg(frame.normal);
                json_plane = json!({"type": "flipped", "base": json_plane});
            }
            (json_plane, frame)
        }
        _ => return Err(refuse("has an unsupported relation")),
    };
    if let Some(resolved) = &plane.resolved {
        let resolved_frame = PlaneFrame::from(resolved);
        let along = dot(sub(resolved_frame.origin, frame.origin), frame.normal);
        if !along.is_finite() || along.abs() > FRAME_AGREEMENT {
            return Err(refuse("resolved origin is not on the emitted plane"));
        }
        let sense = UnitVector3::normalized(Vector3::from(frame.normal))
            .and_then(|emitted| parallel::directions(emitted, resolved.normal, FRAME_AGREEMENT));
        match sense {
            Some(Sense::Forward) => {}
            Some(Sense::Reversed) if !after_flip => {
                json_plane = json!({"type": "flipped", "base": json_plane});
                frame.normal = neg(frame.normal);
            }
            _ => return Err(refuse("resolved normal does not match the emitted plane")),
        }
        if !resolved_frame.agrees(&frame, FRAME_AGREEMENT) {
            let x_differs = resolved_frame
                .x_axis
                .iter()
                .zip(frame.x_axis)
                .any(|(left, right)| (left - right).abs() > FRAME_AGREEMENT);
            let origin_differs = resolved_frame
                .origin
                .iter()
                .zip(frame.origin)
                .any(|(left, right)| (left - right).abs() > FRAME_AGREEMENT);
            let what = match (x_differs, origin_differs) {
                (true, true) => "x_axis and in-plane origin",
                (true, false) => "x_axis",
                (false, true) => "in-plane origin",
                (false, false) => "frame",
            };
            lineage.losses.borrow_mut().push(
                crate::loss::SolidcraftLossCode::WriterDatumFrameAdjusted.note(format!(
                    "datum plane keeps its emitted SolidCraft frame; its resolved {what} differed"
                )),
            );
        }
    }
    Ok(LoweredPlane {
        plane: json_plane,
        frame,
    })
}

fn base_plane(
    ir: &CadIr,
    plane: &Construction<kinds::Plane>,
    input: &ConstructionInput,
    lineage: &Lineage,
    ownership: Option<PlaneOwnership<'_>>,
    offset: Option<f64>,
) -> Result<LoweredPlane, CodecError> {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return Err(refuse("does not reference a pick"));
    };
    if selection.at != Anchor::Input {
        return Err(refuse("reference is not an input pick"));
    }
    let Picks::Named(picks) = &selection.picks else {
        if !matches!(selection.picks, Picks::Unread) || selection.native.is_some() {
            return Err(refuse("reference is not a named pick"));
        }
        let entity = offset
            .and_then(|signed| recover_principal_offset(plane, signed))
            .ok_or_else(|| refuse("reference is not a named pick"))?;
        return origin_plane(entity);
    };
    let [pick] = picks.as_slice() else {
        return Err(refuse("reference is not one pick"));
    };
    let compared = offset.is_some() && plane.resolved.is_some();
    if pick.domain.is_some() || (pick.context.is_some() && !compared) {
        return Err(refuse("reference pick has unsupported fields"));
    }
    if pick.context.is_some() {
        lineage.losses.borrow_mut().push(
            crate::loss::SolidcraftLossCode::WriterPlaneComponentOmitted.note(
                "an offset plane keeps its place; the component that holds its parent plane is not written",
            ),
        );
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
            let frame = lineage
                .datum_plane_frames
                .get(feature)
                .copied()
                .ok_or_else(|| refuse("references a datum plane with no frame"))?;
            Ok(LoweredPlane {
                plane: json!({"type": "construction", "feature": id}),
                frame,
            })
        }
        PickTarget::Entity(_) if offset.is_some() => face_offset_base(
            ir,
            lineage,
            pick,
            ownership.ok_or_else(|| refuse("mirror cannot use a face offset"))?,
        ),
        _ => Err(refuse("does not reference a principal or datum plane")),
    }
}

fn face_offset_base(
    ir: &CadIr,
    lineage: &Lineage,
    pick: &cadmpeg_ir::design::selection::Picked,
    ownership: PlaneOwnership<'_>,
) -> Result<LoweredPlane, CodecError> {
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
    Ok(LoweredPlane {
        plane,
        frame: PlaneFrame {
            origin: face.point,
            x_axis: [x_axis.x, x_axis.y, x_axis.z],
            normal: face.normal,
        },
    })
}

fn recover_principal_offset(
    plane: &Construction<kinds::Plane>,
    signed: f64,
) -> Option<PrincipalEntity> {
    let resolved = plane.resolved.as_ref()?;
    let origin = resolved.origin.get();
    let (entity, sense, along) =
        PrincipalEntity::parallel_plane(origin, resolved.normal, RECOVERED_NORMAL_SINE)?;
    let normal = entity.plane_normal()?;
    let across = normal.perpendicular_part(origin.vector_from(Point3::new(0.0, 0.0, 0.0)));
    (sense == Sense::Forward
        && across.norm() < FRAME_AGREEMENT
        && (along - signed).abs() < FRAME_AGREEMENT)
        .then_some(entity)
}

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

/// The origin plane that is the principal plane `entity`, with its frame.
pub(super) fn origin_plane(entity: PrincipalEntity) -> Result<LoweredPlane, CodecError> {
    let name = match entity {
        PrincipalEntity::XyPlane => "XY",
        PrincipalEntity::XzPlane => "XZ",
        PrincipalEntity::YzPlane => "YZ",
        _ => return Err(refuse("does not reference a principal plane")),
    };
    let (origin, x_axis, normal) = crate::history::origin_plane(name)
        .ok_or_else(|| refuse("does not reference a principal plane"))?;
    Ok(LoweredPlane {
        plane: json!({"type": "origin", "name": name}),
        frame: PlaneFrame {
            origin,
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
    let Some(value) = ir.dimension_value(distance).ok().flatten().map(Length::get) else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::construction::{InputRole, SourceMode};
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{DefinitionRef, Members, PickContext, Picked, Selection};
    use cadmpeg_test_support::design;

    #[test]
    fn a_resolved_normal_tilted_beyond_the_frame_agreement_is_refused() {
        let ir = design::cube();
        let tilted = |tilt: f64| {
            let selection = design::picked(PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                container: None,
            });
            let input = ConstructionInput {
                reference: Some(InputReference::Picks(selection)),
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Offset,
                }),
                value: Some(ScalarDimension::Length(Dimension::Literal(
                    Length::new(5.0).unwrap(),
                ))),
                ..ConstructionInput::new()
            };
            let value = PlaneValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 5.0)).unwrap(),
                normal: UnitVector3::normalized(Vector3::new(0.0, tilt, 1.0)).unwrap(),
                x_axis: UnitVector3::X_AXIS,
            };
            let plane = Construction::new(vec![input], Some(value));
            mirror_plane_ref(&ir, &plane, &Lineage::default(), "Mirror")
        };
        assert_eq!(tilted(0.5e-6).unwrap()["type"], "offset");
        assert!(matches!(tilted(1.0e-3), Err(CodecError::NotImplemented(_))));
    }

    #[test]
    fn mirror_keeps_the_named_plane_and_refuses_unsupported_inputs_even_with_a_frame() {
        let ir = design::cube();
        let lineage = Lineage::default();
        let mut selection = design::picked(PickTarget::Principal {
            entity: PrincipalEntity::XyPlane,
            container: None,
        });
        selection.native = Some(vec!["group".to_owned()].try_into().unwrap());
        let mut plane = Construction {
            inputs: vec![ConstructionInput {
                reference: Some(InputReference::Picks(selection)),
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Coincident,
                }),
                ..ConstructionInput::new()
            }],
            after: vec![],
            solution: None,
            mode: Some(SourceMode {
                source_settings: [(
                    cadmpeg_ir::codec_name!("test:display"),
                    NativeOption::Bool(Dimension::Literal(true)),
                )]
                .into(),
                ..SourceMode::new(
                    cadmpeg_ir::codec_id!("test"),
                    NativeNameValue::Integers(vec![1]),
                )
            }),
            resolved: Some(PlaneValue {
                origin: design::frame(UnitVector3::Z_AXIS).origin,
                normal: UnitVector3::Z_AXIS,
                x_axis: UnitVector3::X_AXIS,
            }),
            resolved_in: BTreeMap::new(),
        };
        assert_eq!(
            mirror_plane_ref(&ir, &plane, &lineage, "Mirror").unwrap(),
            json!({"type":"origin","name":"XY"})
        );
        let mode = plane.mode.as_mut().unwrap();
        mode.native_options = std::mem::take(&mut mode.source_settings);
        assert!(mirror_plane_ref(&ir, &plane, &lineage, "Mirror").is_err());
        plane.mode = None;
        plane.inputs[0].reference = None;
        assert!(mirror_plane_ref(&ir, &plane, &lineage, "Mirror").is_err());
    }

    #[test]
    fn a_mirror_plane_named_by_a_native_record_keeps_its_stored_value() {
        let ir = design::cube();
        let lineage = Lineage::default();
        let value = PlaneValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 7.0)).unwrap(),
            normal: UnitVector3::Z_AXIS,
            x_axis: UnitVector3::X_AXIS,
        };
        let mut selection = design::picked(PickTarget::Native { within: None });
        selection.native = Some(vec!["plane-record".to_owned()].try_into().unwrap());
        let plane = Construction::new(vec![ConstructionInput::coincident(selection)], Some(value));
        assert_eq!(
            mirror_plane_ref(&ir, &plane, &lineage, "Mirror").unwrap(),
            json!({"type": "custom", "plane": {
                "origin": [0.0, 0.0, 7.0],
                "x_dir": [1.0, 0.0, 0.0],
                "y_dir": [0.0, 1.0, 0.0]
            }})
        );
        let codes = lineage
            .losses
            .borrow()
            .iter()
            .map(|loss| loss.code.to_string())
            .collect::<Vec<_>>();
        assert_eq!(codes, ["solidcraft/writer.mirror-plane-baked"]);

        let mut reversed = plane.clone();
        reversed.inputs[0].reversed = Some(true);
        let mut unresolved = plane;
        unresolved.resolved = None;
        for refused in [reversed, unresolved] {
            assert!(mirror_plane_ref(&ir, &refused, &lineage, "Mirror").is_err());
        }
    }

    #[test]
    fn a_mirror_plane_of_another_component_keeps_its_stored_value() {
        let ir = design::cube();
        let lineage = Lineage::default();
        let value = PlaneValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 7.0)).unwrap(),
            normal: UnitVector3::Z_AXIS,
            x_axis: UnitVector3::X_AXIS,
        };
        let pick = Picked {
            context: Some(PickContext::Definition(DefinitionRef::new(
                ir.design.scopes[0].definition.clone(),
            ))),
            ..Picked::new(PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                container: None,
            })
        };
        let selection = Selection::new(
            Anchor::Input,
            Picks::Named(Members::new(vec![pick]).unwrap()),
        );
        let plane = Construction::new(vec![ConstructionInput::coincident(selection)], Some(value));
        assert_eq!(
            mirror_plane_ref(&ir, &plane, &lineage, "Mirror").unwrap()["type"],
            "custom"
        );
        let losses = lineage.losses.borrow();
        assert_eq!(
            losses[0].code.to_string(),
            "solidcraft/writer.mirror-plane-baked"
        );
    }

    #[test]
    fn an_offset_plane_with_a_parent_of_another_component_stays_live_at_its_place() {
        let ir = design::cube();
        let offset_plane = |height: f64, resolved: bool| {
            let pick = Picked {
                context: Some(PickContext::Definition(DefinitionRef::new(
                    ir.design.scopes[0].definition.clone(),
                ))),
                ..Picked::new(PickTarget::Principal {
                    entity: PrincipalEntity::XyPlane,
                    container: None,
                })
            };
            let input = ConstructionInput {
                reference: Some(InputReference::Picks(Selection {
                    picks: Picks::Named(Members::new(vec![pick]).unwrap()),
                    ..design::picked(PickTarget::Native { within: None })
                })),
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Offset,
                }),
                value: Some(ScalarDimension::Length(Dimension::Literal(
                    Length::new(7.0).unwrap(),
                ))),
                ..ConstructionInput::new()
            };
            let value = PlaneValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, height)).unwrap(),
                normal: UnitVector3::Z_AXIS,
                x_axis: UnitVector3::X_AXIS,
            };
            Construction::new(vec![input], resolved.then_some(value))
        };
        let lower = |plane: &Construction<kinds::Plane>, lineage: &Lineage| {
            let ownership = PlaneOwnership {
                non_root_component: true,
                body_components: &BTreeMap::new(),
            };
            construction_plane_ref(&ir, plane, lineage, ownership).map(|lowered| lowered.plane)
        };
        let lineage = Lineage::default();
        let written = lower(&offset_plane(7.0, true), &lineage).unwrap();
        assert_eq!(written["type"], "offset");
        assert_eq!(written["base"], json!({"type": "origin", "name": "XY"}));
        let codes = lineage
            .losses
            .borrow()
            .iter()
            .map(|loss| loss.code.to_string())
            .collect::<Vec<_>>();
        assert_eq!(codes, ["solidcraft/writer.plane-component-omitted"]);
        for refused in [offset_plane(9.0, true), offset_plane(7.0, false)] {
            assert!(lower(&refused, &Lineage::default()).is_err());
        }
    }
}
