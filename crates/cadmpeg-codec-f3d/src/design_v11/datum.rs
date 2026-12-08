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

/// A work plane: the three vertices that construct it, else the record that
/// its frame refers to, whose part in the construction is unread.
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
        None => {
            source.assume(
                F3dLossCode::WorkPlaneConstructionUnread,
                "the plane states its solved frame and no relation of its construction",
            );
            vec![body::input(
                match scope.work_plane_reference() {
                    Some(record) => source.records([record], "the reference of the plane"),
                    None => selections::unread(),
                },
                None,
            )]
        }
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
