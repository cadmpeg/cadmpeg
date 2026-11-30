// SPDX-License-Identifier: Apache-2.0
//! Coordinate frames and the source construction data that defines them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, FrameValue, InputReference, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::{Feature, FeatureOperation as LegacyOperation};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::UnitVector3;

use super::body::{self, construction as built, Source};
use super::{read, selections};
use crate::loss::F3dLossCode;
use crate::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
};

#[cfg(test)]
mod tests;

pub(super) fn project(feature: &Feature, losses: &mut Vec<LossNote>) -> Option<FeatureOperation> {
    let operation = feature.evaluation.definition().operation();
    let LegacyOperation::DatumCoordinateSystem { frame } = operation else {
        if matches!(operation, LegacyOperation::Native { kind, .. }
            if matches!(kind.as_str(), "JointOrigin" | "Coordinate System"))
        {
            losses.push(F3dLossCode::CoordinateSystemFrameUnresolved.note(format!(
                "feature {} retains its coordinate frame and construction in the native scope",
                feature.id
            )));
        }
        return None;
    };
    let native_options = feature
        .source_properties
        .iter()
        .filter_map(|(key, value)| {
            Some((
                CodecName::new(&cadmpeg_ir::codec_id!("f3d"), key.as_str())?,
                NativeOption::Text(Dimension::Literal(NonBlankString::new(value.clone())?)),
            ))
        })
        .collect::<NativeOptions>();
    losses.push(if native_options.is_empty() {
        F3dLossCode::CoordinateSystemConstructionDropped.note(format!(
            "feature {} transfers its solved coordinate frame without its construction references and parameter expressions",
            feature.id
        ))
    } else {
        F3dLossCode::CoordinateSystemConstructionNative.note(format!(
            "feature {} transfers its solved coordinate frame; construction references and parameter expressions retain their source meanings",
            feature.id
        ))
    });
    Some(FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Frame(Construction {
            inputs: vec![ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(Selection {
                    at: Anchor::Input,
                    picks: Picks::Unread,
                    native: None,
                })),
                value: None,
                reversed: None,
            }],
            resolved: Some(FrameValue {
                origin: frame.origin(),
                x_axis: frame.x_axis(),
                y_axis: frame.y_axis(),
                z_axis: frame.z_axis(),
            }),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved_in: BTreeMap::new(),
        }),
        link: None,
        native_options,
        source_settings: BTreeMap::default(),
    })))
}

fn datum(element: DatumElement, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options,
        source_settings: BTreeMap::default(),
    }))
}

/// A work plane: the three vertices that construct it, else the record that
/// its frame refers to, whose part in the construction is unread.
pub(super) fn plane(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let scope = source.scope;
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
        None => vec![body::input(
            match scope.work_plane_reference() {
                Some(record) => source.records([record], "the reference of the plane"),
                None => selections::unread_empty(),
            },
            None,
        )],
    };
    let resolved = super::pattern_layouts::work_plane(scope);
    if resolved.is_none() && scope.work_plane_construction().is_none() {
        return None;
    }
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
    // The axis record charges its losses where the timeline reads it.
    let axis = crate::design::feature_project::work_axes::read(ctx, source.scope, &mut Vec::new())?;
    let resolved = axis
        .origin
        .zip(axis.direction)
        .and_then(|(origin, direction)| {
            Some(AxisValue {
                origin,
                direction: UnitVector3::normalized_nonzero(direction.into())?,
            })
        });
    if resolved.is_none() && axis.inputs.is_empty() {
        return Ok(None);
    }
    Ok(Some(datum(
        DatumElement::Axis(built(axis.inputs, resolved)),
        axis.native_options,
    )))
}

/// A work point: its stored position and the references of its rule.
pub(super) fn point(
    stored: &DesignWorkPointConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    use crate::records::feature::work_geometry::DesignWorkPointRuleForm as Form;
    let [x, y, z] = stored.position.map(|value| value.get() * body::MM_PER_CM);
    let position = FinitePoint3::new(Point3::new(x, y, z))?;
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
        vec![body::input(selections::unread_empty(), None)]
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
