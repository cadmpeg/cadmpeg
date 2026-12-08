// SPDX-License-Identifier: Apache-2.0
//! Coordinate frames and the source construction data that defines them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    ConstructionInput, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;

use super::body::{self, construction as built, Source};
use super::{read, selections};
use crate::design::datum::{axis, position, Frame};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignJointOriginTransform, DesignParameterScope};
use crate::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
};

#[cfg(test)]
mod tests;

fn datum(element: DatumElement, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options,
        source_settings: BTreeMap::default(),
    }))
}

/// The frame of a work plane in model space.
pub(super) fn work_plane(scope: &DesignParameterScope) -> Option<PlaneValue> {
    Frame::from(scope.work_plane_transform()?).plane()
}

/// A joint origin: its solved frame and the record that constructs it, whose
/// part in the construction is unread.
pub(super) fn joint_origin(
    stored: Option<&DesignJointOriginTransform>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    let Source { feature, scope, .. } = source;
    let Some((stored, resolved)) = stored.and_then(|stored| {
        let frame = Frame::from(stored.joint_origin_transform).coordinate_system()?;
        Some((stored, frame))
    }) else {
        losses.push(F3dLossCode::CoordinateSystemFrameUnresolved.note(format!(
            "feature {feature} retains its coordinate frame and construction in the native scope"
        )));
        return None;
    };
    let members = scope.reference_members();
    let native_options = members
        .values()
        .enumerate()
        .filter_map(|(ordinal, record)| {
            Some((
                CodecName::new(
                    &cadmpeg_ir::codec_id!("f3d"),
                    &format!("reference:{ordinal}"),
                )?,
                NativeOption::Integer(Dimension::Literal(i64::from(*record))),
            ))
        })
        .collect::<NativeOptions>();
    let reference = stored.reference.as_ref().and_then(|reference| {
        let pick = source.read.pick(scope, reference.joint_origin_reference);
        selections::selection(vec![pick]).ok()
    });
    losses.push(F3dLossCode::CoordinateSystemConstructionNative.note(format!(
        "feature {feature} transfers its solved coordinate frame; construction references and parameter expressions retain their source meanings"
    )));
    let input = body::input(reference.unwrap_or_else(selections::unread), None);
    Some(datum(
        DatumElement::Frame(built(vec![input], Some(resolved))),
        native_options,
    ))
}

/// Placement `refType` of a plane offset from its parent plane.
const OFFSET_REF_TYPE: u32 = 2;

/// The offset of a work plane whose placement has `refType` 2 from its parent
/// plane: the evaluated `AlongDistance` parameter that the placement's one
/// value names, where the placement is in its checked solved form, every
/// `ExtraOffset` parameter of the plane is an evaluated zero, and the
/// placement's `extraOffset` is absent, null, or names one of them. `None` for
/// a plane with another `refType` or no unique placement; otherwise why the
/// offset is not stated, where it is not.
fn plane_offset(source: &Source<'_>) -> Option<Result<ScalarDimension, &'static str>> {
    use cadmpeg_ir::design::parameter::ParameterValue;

    let length = ValueKind::Quantity(Quantity::LENGTH);
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    if placement.fields.ref_type.value != OFFSET_REF_TYPE {
        return None;
    }
    let owned = |reference: &crate::records::placement_construction::PlacementReference,
                 role: &str| {
        let record = u32::try_from(reference.local_target()?).ok()?;
        source
            .owner(record, &length)
            .filter(|parameter| super::pattern::has_role(parameter, role))
    };
    let value = |parameter: &cadmpeg_ir::design::parameter::DesignParameter| match parameter.value {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    };
    Some((|| {
        if crate::design::decode::placement_construction::checked_solved_frame(placement).is_none()
        {
            return Err("its placement has no checked solved frame");
        }
        let [along] = placement.fields.values.members.as_slice() else {
            return Err("its placement names no single AlongDistance owner");
        };
        let distance = owned(along, "AlongDistance")
            .filter(|parameter| value(parameter).is_some())
            .ok_or("its placement value names no evaluated AlongDistance parameter of the plane")?;
        if source
            .roles("ExtraOffset", &length)
            .into_iter()
            .any(|extra| value(extra) != Some(0.0))
        {
            return Err("an ExtraOffset parameter of the plane is not an evaluated zero");
        }
        if let Some(extra) = placement
            .fields
            .extra_offset
            .as_ref()
            .filter(|extra| !extra.is_null())
        {
            owned(extra, "ExtraOffset")
                .ok_or("its extraOffset names no ExtraOffset parameter of the plane")?;
        }
        Ok(ScalarDimension::Length(Dimension::Parameter(
            distance.id.clone(),
        )))
    })())
}

/// A work plane: the three vertices that construct it, else its offset from
/// an unread parent plane, else the record that its frame refers to, whose
/// part in the construction is unread.
pub(super) fn plane(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let scope = source.scope;
    let resolved = work_plane(scope);
    if resolved.is_none() && scope.work_plane_construction().is_none() {
        return None;
    }
    let inputs = match scope.work_plane_construction() {
        Some(construction) => construction
            .inputs()
            .iter()
            .map(|vertex| {
                body::input(
                    read::record(vertex.record_index()),
                    Some((Subject::Whole, Relation::Coincident)),
                )
            })
            .collect(),
        None => match plane_offset(source) {
            Some(Ok(distance)) => {
                source.assume(
                    F3dLossCode::WorkPlaneOffsetParentUnread,
                    "the plane states its offset from its parent plane and leaves that parent unread; it takes the documented offset relation, the parent origin plus the distance along the parent normal, for every generation and parent: for a planar-face parent it assumes that a positive offset points along the face's outward normal, and for a sketch-profile parent along the normal of the profile's sketch plane, which DR-1004 keeps open",
                );
                vec![ConstructionInput {
                    value: Some(distance),
                    ..body::input(
                        selections::unread(),
                        Some((Subject::Whole, Relation::Offset)),
                    )
                }]
            }
            outcome => {
                let reference = match scope.work_plane_reference() {
                    Some(record) => source.records([record], "the reference of the plane"),
                    None => selections::unread(),
                };
                let reason = match outcome {
                    Some(Err(reason)) => format!("; its offset is not stated because {reason}"),
                    _ => String::new(),
                };
                source.assume(
                    F3dLossCode::WorkPlaneConstructionUnread,
                    format_args!(
                        "the plane states its solved frame and no relation of its construction{reason}"
                    ),
                );
                vec![body::input(reference, None)]
            }
        },
    };
    Some(datum(
        DatumElement::Plane(built(inputs, resolved)),
        NativeOptions::new(),
    ))
}

/// A work axis with the references of its one stored reading.
pub(super) fn axis(
    ctx: &DecodeContext<'_>,
    source: &mut Source<'_>,
) -> Result<Option<FeatureOperation>, CodecError> {
    let axis = axis::read(ctx, source.scope, &mut source.assumed)?;
    if axis.line.is_none() && axis.inputs.is_empty() {
        return Ok(None);
    }
    Ok(Some(datum(
        DatumElement::Axis(built(axis.inputs, axis.line)),
        axis.native_options,
    )))
}

/// A work point: its stored position and the references of its rule.
pub(super) fn point(
    stored: &DesignWorkPointConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    use crate::records::feature::work_geometry::DesignWorkPointRuleForm as Form;
    let position = position(stored)?;
    let relation = match stored.rule.form() {
        Form::CircleCenter { .. } => Some(Relation::Center),
        Form::DistanceOnEdge { .. } => Some(Relation::AtParameter),
        Form::TwoEdgeIntersection { .. }
        | Form::ThreePlaneIntersection { .. }
        | Form::Vertex { .. }
        | Form::EdgePlaneIntersection { .. } => Some(Relation::Coincident),
        Form::Native { .. } => None,
    };
    let distance = matches!(relation, Some(Relation::AtParameter))
        .then(|| source.role("PathDistance", &ValueKind::Quantity(Quantity::REAL)))
        .flatten()
        .map(|parameter| ScalarDimension::Ratio(Dimension::Parameter(parameter.id.clone())));
    let inputs = stored
        .rule
        .inputs()
        .iter()
        .map(|reference| ConstructionInput {
            value: distance.clone(),
            ..body::input(
                point_reference(reference, source),
                relation.clone().map(|relation| (Subject::Whole, relation)),
            )
        })
        .collect::<Vec<_>>();
    let inputs = if inputs.is_empty() {
        vec![body::input(selections::unread(), None)]
    } else {
        inputs
    };
    Some(datum(
        DatumElement::Points(vec![built(inputs, Some(position))]),
        NativeOptions::new(),
    ))
}

fn point_reference(reference: &DesignWorkPointInput, source: &mut Source<'_>) -> OrderedSelection {
    let record = reference.record_index();
    let pick = match reference.carrier() {
        Some(DesignWorkPointInputCarrier::WorkPlane { selection }) => source
            .read
            .scope(source.scope, selection.work_plane_scope_record_index)
            .and_then(|plane| source.read.datum(plane)),
        Some(DesignWorkPointInputCarrier::SketchPoint { selection }) => source
            .read
            .sketch_entity(&selection.point_native_id)
            .map(|target| read::named(target, record)),
        Some(
            DesignWorkPointInputCarrier::EdgeRecipe { .. }
            | DesignWorkPointInputCarrier::VertexRecipe { .. },
        )
        | None => None,
    };
    let pick = pick.unwrap_or_else(|| source.read.pick(source.scope, record));
    source.selection(vec![pick], "a reference of the point")
}
