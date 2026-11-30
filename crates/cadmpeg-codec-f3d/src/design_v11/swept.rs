// SPDX-License-Identifier: Apache-2.0
//! Swept feature operands in the v11 design layer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputReference, InputRole, PlaneValue, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, HoleDraft,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, SolidOutput, Targets,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks};
use cadmpeg_ir::features::extents::{
    ExtrudeDirection as OldDirection, ExtrudeExtent, ExtrudeStart, LinearTermination,
};
use cadmpeg_ir::features::operation_settings::BooleanOp as OldBoolean;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::{FeatureId, FeatureOperation as OldOperation};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, SlopeAngle};
use cadmpeg_ir::topology::Unstated;

use super::selections;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;

pub(super) fn project<'s>(
    features: &mut [Feature],
    model: &cadmpeg_ir::document::Model,
    sketches: &super::sketch::Sketches,
    parameters: &[&DesignParameter],
    scopes: &'s [DesignParameterScope],
    profile: &dyn Fn(&'s DesignParameterScope) -> Option<OrderedSelection>,
    losses: &mut Vec<LossNote>,
) {
    let mut legacy = BTreeMap::new();
    for feature in &model.features {
        legacy
            .entry(&feature.id)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(feature));
    }
    let feature_ids = features
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
    let mut legacy_parameters =
        BTreeMap::<&FeatureId, Vec<&cadmpeg_ir::features::parameters::DesignParameter>>::new();
    for parameter in &model.parameters {
        if let Some(owner) = &parameter.owner {
            legacy_parameters.entry(owner).or_default().push(parameter);
        }
    }
    let mut owned_parameters = BTreeMap::<&FeatureId, Vec<&DesignParameter>>::new();
    for parameter in parameters {
        if let Some(ParameterOwner::Feature(owner)) = &parameter.owner {
            owned_parameters.entry(owner).or_default().push(parameter);
        }
    }
    let mut scoped = BTreeMap::new();
    for scope in scopes {
        scoped
            .entry(scope.id.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(scope));
    }
    let first = first_features(model);
    for feature in features {
        let Some(Some(source)) = legacy.get(&feature.id) else {
            continue;
        };
        let operation = source.evaluation.definition().operation();
        let legacy_parameters = legacy_parameters
            .get(&feature.id)
            .map_or(&[][..], Vec::as_slice);
        let parameters = owned_parameters
            .get(&feature.id)
            .map_or(&[][..], Vec::as_slice);
        let scope = source
            .native_ref
            .as_deref()
            .and_then(|id| scoped.get(id).copied().flatten());
        let projected = if let Some((mut value, omitted, mut unread)) = extrude(
            operation,
            &feature.id,
            model,
            &feature_ids,
            legacy_parameters,
            parameters,
            scope,
        ) {
            if !selections::stated(&value.profile, sketches, &feature_ids) {
                unread.push(PROFILE);
                value.profile = selections::unread_empty();
            }
            Some((FeatureOperation::Extrude(Box::new(value)), omitted, unread))
        } else {
            super::revolve::project(
                operation,
                &feature.id,
                model,
                sketches,
                &feature_ids,
                (legacy_parameters, parameters),
                scope,
            )
            .map(|(value, omitted, unread)| {
                (FeatureOperation::Revolve(Box::new(value)), omitted, unread)
            })
        };
        let Some((mut operation, omitted, mut unread)) = projected else {
            continue;
        };
        let stored = match &mut operation {
            FeatureOperation::Extrude(extrude) => Some((
                &mut extrude.profile,
                &mut extrude.output,
                &mut extrude.source_settings,
            )),
            FeatureOperation::Revolve(revolve) => Some((
                &mut revolve.profile,
                &mut revolve.output,
                &mut revolve.source_settings,
            )),
            _ => None,
        };
        if let Some((section, output, settings)) = stored {
            stored_profile(section, scope, profile, &mut unread);
            if first.contains(&feature.id) {
                first_solid(output, settings);
            }
        }
        if !omitted.is_empty() {
            feature.unstated = Some(Unstated::Members);
        }
        for reason in unread.iter().chain(&omitted) {
            losses.push(F3dLossCode::FeatureSweptDesignOperandOmitted.note(format!(
                "feature {}: the design operation does not state {reason}.",
                feature.id
            )));
        }
        feature.definition.operation = operation;
    }
}

pub(super) const PROFILE: &str = "the profile selection";

/// State a profile that has no pick by the operand records of its scope.
fn stored_profile<'s>(
    profile: &mut OrderedSelection,
    scope: Option<&'s DesignParameterScope>,
    stored: &dyn Fn(&'s DesignParameterScope) -> Option<OrderedSelection>,
    unread: &mut Vec<&'static str>,
) {
    if !matches!(profile.picks, Picks::Unread) {
        return;
    }
    if let Some(stored) = scope.and_then(stored) {
        *profile = stored;
        unread.retain(|operand| *operand != PROFILE);
    }
}

/// The features whose one input state the source holds and is empty.
pub(super) fn first_features(model: &cadmpeg_ir::document::Model) -> BTreeSet<&FeatureId> {
    let mut empty_inputs = BTreeMap::new();
    for input in &model.feature_input_topologies {
        let empty = input.native_ref.is_some()
            && input.bodies.is_empty()
            && input.faces.is_empty()
            && input.edges.is_empty()
            && input.vertices.is_empty();
        empty_inputs
            .entry(&input.input_of)
            .and_modify(|value| *value = false)
            .or_insert(empty);
    }
    empty_inputs
        .into_iter()
        .filter_map(|(feature, empty)| empty.then_some(feature))
        .collect()
}

/// A join of a solid with the empty state makes a new body.
pub(super) fn first_solid(
    output: &mut SolidOutput,
    settings: &mut cadmpeg_ir::design::options::NativeOptions,
) {
    if output.body == Some(BodyForm::Solid)
        && matches!(
            output.boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Join,
                ..
            })
        )
    {
        output.boolean = Some(Boolean::NewBody);
        settings.insert(
            cadmpeg_ir::codec_name!("f3d:operation"),
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!("join"))),
        );
    }
}

pub(super) fn output(op: OldBoolean, solid: Option<bool>) -> SolidOutput {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(Targets::unread(Anchor::Input)),
    };
    SolidOutput {
        body: solid.map(|solid| {
            if solid {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }
        }),
        boolean: match op {
            OldBoolean::NewBody => Some(Boolean::NewBody),
            OldBoolean::Join => Some(apply(BooleanOp::Join)),
            OldBoolean::Cut => Some(apply(BooleanOp::Cut)),
            OldBoolean::Intersect => Some(apply(BooleanOp::Intersect)),
            OldBoolean::Unresolved => None,
        },
    }
}

fn binding(
    value: Length,
    feature: &FeatureId,
    roles: &[&str],
    parameters: &[&DesignParameter],
) -> Option<Dimension<Length>> {
    const EPS_PARAMETER_MATCH: f64 = 1e-9;
    let mut candidates = parameters.iter().filter_map(|parameter| {
        if parameter.owner.as_ref() != Some(&ParameterOwner::Feature(feature.clone())) {
            return None;
        }
        let role = parameter
            .source_settings
            .get(&cadmpeg_ir::codec_name!("f3d:role"))?;
        let NativeOption::Text(Dimension::Literal(role)) = role else {
            return None;
        };
        if !roles.contains(&role.as_str()) {
            return None;
        }
        let Some(ParameterValue::Number(number)) = &parameter.value else {
            return None;
        };
        if parameter.kind
            != Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                cadmpeg_ir::design::units::Quantity::LENGTH,
            ))
        {
            return None;
        }
        let source = number.get();
        let tolerance = EPS_PARAMETER_MATCH * (1.0_f64.max(source.abs()).max(value.get().abs()));
        if (source - value.get()).abs() <= tolerance {
            Some(Dimension::Parameter(parameter.id.clone()))
        } else if (source + value.get()).abs() <= tolerance {
            Some(Dimension::Negated(parameter.id.clone()))
        } else {
            None
        }
    });
    match (candidates.next(), candidates.next()) {
        (Some(bound), None) => Some(bound),
        _ => None,
    }
}

fn amount(
    value: Length,
    feature: &FeatureId,
    roles: &[&str],
    parameters: &[&DesignParameter],
) -> Dimension<Length> {
    binding(value, feature, roles, parameters).unwrap_or(Dimension::Literal(value))
}

fn linear(
    value: &LinearTermination,
    feature: &FeatureId,
    roles: &[&str],
    parameters: &[&DesignParameter],
    faces: &mut impl FnMut(&FaceSelection) -> cadmpeg_ir::design::selection::SetSelection,
) -> Limit<Length> {
    match value {
        LinearTermination::Blind { length } => Length::new(length.get())
            .map_or(Limit::Unread, |length| {
                Limit::Amount(amount(length, feature, roles, parameters))
            }),
        LinearTermination::ThroughAll {} => Limit::ThroughAll,
        LinearTermination::ToFirst {} => Limit::Next,
        LinearTermination::ToLast {} => Limit::Last,
        LinearTermination::ToFace { face, offset }
            if offset.is_none_or(|value| value.get() == 0.0) =>
        {
            Limit::ToGeometry {
                target: faces(face),
                offset: None,
                extend: None,
                far: None,
            }
        }
        LinearTermination::ToShape { target } => Limit::ToGeometry {
            target: faces(target),
            offset: None,
            extend: None,
            far: None,
        },
        LinearTermination::ToPlane {
            plane,
            native,
            source,
        } => plane_construction(*plane, native.as_str(), *source)
            .map_or(Limit::Unread, Limit::ToPlane),
        LinearTermination::Unresolved {}
        | LinearTermination::ThroughNext {}
        | LinearTermination::ToFace { .. }
        | LinearTermination::ToVertex { .. }
        | LinearTermination::OffsetFromFace { .. } => Limit::Unread,
    }
}

pub(super) fn plane_construction(
    plane: cadmpeg_ir::features::geometry::FeatureSupportPlaneFrame,
    native: &str,
    source: Option<cadmpeg_ir::features::extents::PlaneTargetSource>,
) -> Option<Construction<cadmpeg_ir::design::construction::kinds::Plane>> {
    let mode = source.map(|source| cadmpeg_ir::design::construction::SourceMode {
        codec: cadmpeg_ir::codec_id!("f3d"),
        method: cadmpeg_ir::design::names::NativeNameValue::Text(match source {
            cadmpeg_ir::features::extents::PlaneTargetSource::WorkPlane => {
                cadmpeg_core::nonblank_literal!("work_plane")
            }
            cadmpeg_ir::features::extents::PlaneTargetSource::WorkPoint => {
                cadmpeg_core::nonblank_literal!("work_point")
            }
            cadmpeg_ir::features::extents::PlaneTargetSource::FaceSurface => {
                cadmpeg_core::nonblank_literal!("face_surface")
            }
        }),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    });
    Some(Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(
                selections::unread(Some(native)).ok()?,
            )),
            value: None,
            reversed: None,
        }],
        resolved: Some(PlaneValue {
            origin: plane.origin(),
            normal: cadmpeg_ir::units::UnitVector3::normalized_nonzero(plane.normal().into())?,
            x_axis: cadmpeg_ir::units::UnitVector3::normalized_nonzero(plane.u_axis().into())?,
        }),
        after: Vec::new(),
        solution: None,
        mode,
        resolved_in: BTreeMap::new(),
    })
}

fn span(
    value: &ExtrudeExtent,
    feature: &FeatureId,
    parameters: &[&DesignParameter],
    faces: &mut impl FnMut(&FaceSelection) -> cadmpeg_ir::design::selection::SetSelection,
) -> Option<Span<Length>> {
    match value {
        ExtrudeExtent::OneSided { side } => Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(linear(
                &side.termination,
                feature,
                &["AlongDistance", "AgainstDistance"],
                parameters,
                faces,
            )),
        }),
        ExtrudeExtent::TwoSided { first, second } => Some(Span::Between {
            start: Box::new(linear(
                &second.termination,
                feature,
                &["AgainstDistance"],
                parameters,
                faces,
            )),
            end: Box::new(linear(
                &first.termination,
                feature,
                &["AlongDistance"],
                parameters,
                faces,
            )),
        }),
        ExtrudeExtent::Symmetric { side } => {
            match linear(
                &side.termination,
                feature,
                &["AlongDistance"],
                parameters,
                faces,
            ) {
                Limit::Amount(amount) => {
                    let amount = match &side.termination {
                        LinearTermination::Blind { length }
                            if matches!(amount, Dimension::Literal(_)) =>
                        {
                            let each = Length::new(length.get() / 2.0)?;
                            binding(each, feature, &["AlongDistance"], parameters)?
                        }
                        _ => amount,
                    };
                    Some(Span::Symmetric {
                        amount: Some(amount),
                        measure: None,
                    })
                }
                Limit::ThroughAll => Some(Span::Between {
                    start: Box::new(Limit::ThroughAll),
                    end: Box::new(Limit::ThroughAll),
                }),
                _ => None,
            }
        }
    }
}

fn span_binds(span: &Span<Length>, id: &cadmpeg_ir::features::ParameterId) -> bool {
    let dimension = |dimension: &Dimension<Length>| matches!(dimension, Dimension::Parameter(bound) | Dimension::Negated(bound) if bound == id);
    let limit = |limit: &Limit<Length>| matches!(limit, Limit::Amount(value) if dimension(value));
    match span {
        Span::Between { start, end } => limit(start) || limit(end),
        Span::Symmetric { amount, .. } => amount.as_ref().is_some_and(dimension),
    }
}

fn fixed_symmetric_span(
    extent: &ExtrudeExtent,
    scope: Option<&DesignParameterScope>,
) -> Option<Span<Length>> {
    const MM_PER_CM: f64 = 10.0;
    const EPS_FIXED_DISTANCE_MATCH: f64 = 1e-9;
    use crate::records::feature::fixed_parameters::DesignFixedExtrudeDistance;
    let ExtrudeExtent::Symmetric { side } = extent else {
        return None;
    };
    let LinearTermination::Blind { length } = &side.termination else {
        return None;
    };
    let fixed = scope?.fixed_extrude_parameters()?.along_distance.as_ref()?;
    let source = match fixed {
        DesignFixedExtrudeDistance::FixedScalar(value) => value.value.get(),
        DesignFixedExtrudeDistance::DistanceConstruction(value) => value.value.get(),
    }
    .abs()
        * MM_PER_CM;
    if (source - length.get()).abs() > EPS_FIXED_DISTANCE_MATCH
        && (2.0 * source - length.get()).abs() > EPS_FIXED_DISTANCE_MATCH
    {
        return None;
    }
    Some(Span::Symmetric {
        amount: Some(Dimension::Literal(Length::new(source)?)),
        measure: None,
    })
}

fn same_side_span(
    start: &ExtrudeStart,
    extent: &ExtrudeExtent,
    direction: &OldDirection,
    parameters: &[&DesignParameter],
) -> Option<Span<Length>> {
    const EPS_SAME_SIDE_MATCH: f64 = 1e-9;
    let ExtrudeStart::OffsetProfilePlane { offset } = start else {
        return None;
    };
    let ExtrudeExtent::OneSided { side } = extent else {
        return None;
    };
    let LinearTermination::Blind { length } = &side.termination else {
        return None;
    };
    let reversed = match direction {
        OldDirection::ProfileNormal {} => false,
        OldDirection::ReversedProfileNormal {} => true,
        _ => return None,
    };
    let parameter = |role| {
        let mut found = parameters.iter().filter_map(|parameter| {
            let NativeOption::Text(Dimension::Literal(name)) = parameter
                .source_settings
                .get(&cadmpeg_ir::codec_name!("f3d:role"))?
            else {
                return None;
            };
            if name.as_str() != role
                || parameter.kind
                    != Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                        cadmpeg_ir::design::units::Quantity::LENGTH,
                    ))
            {
                return None;
            }
            let Some(ParameterValue::Number(value)) = &parameter.value else {
                return None;
            };
            Some((*parameter, value.get()))
        });
        match (found.next(), found.next()) {
            (Some(value), None) => Some(value),
            _ => None,
        }
    };
    let (along, a) = parameter("AlongDistance")?;
    let (against, b) = parameter("AgainstDistance")?;
    if a == 0.0 || b == 0.0 || (a < 0.0) == (b < 0.0) {
        return None;
    }
    let (near, far, near_id, far_id, near_negated, far_negated) = if a.abs() < b.abs() {
        (a, -b, &along.id, &against.id, !reversed, !reversed)
    } else {
        (-b, a, &against.id, &along.id, reversed, reversed)
    };
    if (near - offset.get()).abs() > EPS_SAME_SIDE_MATCH
        || ((far - near).abs() - length.get()).abs() > EPS_SAME_SIDE_MATCH
        || (far < 0.0) != reversed
    {
        return None;
    }
    let dimension = |id: &cadmpeg_ir::features::ParameterId, negate| {
        if negate {
            Dimension::Negated(id.clone())
        } else {
            Dimension::Parameter(id.clone())
        }
    };
    Some(Span::Between {
        start: Box::new(Limit::Amount(dimension(near_id, near_negated))),
        end: Box::new(Limit::Amount(dimension(far_id, far_negated))),
    })
}

fn taper(
    value: SlopeAngle,
    role: &str,
    negate: bool,
    parameters: &[&DesignParameter],
    legacy: &[&cadmpeg_ir::features::parameters::DesignParameter],
    omitted: &mut Vec<&'static str>,
) -> Option<Dimension<Angle>> {
    const EPS_TAPER_PARAMETER_MATCH: f64 = 1e-12;
    let value = Angle::new(value.get())?;
    let mut matches = parameters.iter().filter(|parameter| {
        parameter.kind == Some(cadmpeg_ir::design::units::ValueKind::Quantity(cadmpeg_ir::design::units::Quantity::ANGLE))
            && matches!(parameter.source_settings.get(&cadmpeg_ir::codec_name!("f3d:role")), Some(NativeOption::Text(Dimension::Literal(name))) if name.as_str() == role)
            && matches!(&parameter.value, Some(ParameterValue::Number(number)) if (number.get() - value.get()).abs() <= EPS_TAPER_PARAMETER_MATCH)
    });
    let binding = match (matches.next(), matches.next()) {
        (Some(parameter), None) => Some(if negate {
            Dimension::Negated(parameter.id.clone())
        } else {
            Dimension::Parameter(parameter.id.clone())
        }),
        _ => None,
    };
    if binding.is_none()
        && legacy.iter().any(|parameter| {
            parameter
                .properties
                .iter()
                .any(|(name, kind)| name.as_str() == "source_kind" && kind == role)
        })
    {
        omitted.push("the taper parameter binding");
    }
    binding.or_else(|| {
        Some(Dimension::Literal(Angle::new(if negate {
            -value.get()
        } else {
            value.get()
        })?))
    })
}

fn extrude(
    value: &OldOperation,
    feature: &FeatureId,
    model: &cadmpeg_ir::document::Model,
    features: &BTreeSet<FeatureId>,
    legacy_parameters: &[&cadmpeg_ir::features::parameters::DesignParameter],
    parameters: &[&DesignParameter],
    scope: Option<&DesignParameterScope>,
) -> Option<(Extrude, Vec<&'static str>, Vec<&'static str>)> {
    let OldOperation::Extrude {
        profile,
        direction: source_direction,
        start,
        extent,
        op,
        solid,
        face_maker,
        inner_wire_taper,
        length_along_profile_normal,
        allow_multi_profile_faces,
    } = value
    else {
        return None;
    };
    let mut omitted = Vec::new();
    let mut unread = Vec::new();
    let historical = profile
        .planar()
        .and_then(|profile| selections::historical_profile(profile, model, feature));
    let profile = match historical {
        Some((selection, lost)) => {
            if lost {
                unread.push(PROFILE);
            }
            selection
        }
        None => match profile.planar() {
            Some(profile) => {
                match selections::planar(profile, &model.sketches, &model.sketch_entities) {
                    Ok(selection) => selection,
                    Err(_) => {
                        unread.push("the regions of the profile selection");
                        selections::native_profile(profile, scope)
                            .unwrap_or_else(|_| selections::unread_empty())
                    }
                }
            }
            None => {
                unread.push(PROFILE);
                selections::unread_empty()
            }
        },
    };
    let direction = match source_direction {
        OldDirection::ProfileNormal {} => Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(false)),
        }),
        OldDirection::ReversedProfileNormal {} => Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        }),
        OldDirection::Unresolved {} => {
            omitted.push("the unresolved direction");
            None
        }
        OldDirection::Explicit { .. } => {
            omitted.push("the explicit direction");
            None
        }
    };
    let source_start = scope
        .and_then(crate::records::feature::scope::DesignParameterScope::extrude_prologue)
        .map(crate::records::feature::extrude::DesignExtrudePrologue::start);
    let derived_start = matches!(start, ExtrudeStart::OffsetProfilePlane { .. })
        && source_start.is_none_or(|start| {
            matches!(
                start,
                crate::records::feature::extrude::DesignExtrudeStart::ProfilePlane
            )
        });
    let recovered_span = (derived_start && source_start.is_some())
        .then(|| same_side_span(start, extent, source_direction, parameters))
        .flatten();
    if derived_start && recovered_span.is_none() {
        omitted.push("the original same-side distance operands");
    }
    let origin = match start {
        ExtrudeStart::ProfilePlane {} => Some(ExtrudeOrigin::ProfilePlane),
        ExtrudeStart::Unresolved {} => {
            omitted.push("the unresolved start condition");
            None
        }
        ExtrudeStart::OffsetProfilePlane { .. } if recovered_span.is_some() => {
            Some(ExtrudeOrigin::ProfilePlane)
        }
        ExtrudeStart::OffsetProfilePlane { offset } => match &direction {
            Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            }) => {
                let distance = Length::new(if *reversed {
                    -offset.get()
                } else {
                    offset.get()
                })?;
                Some(ExtrudeOrigin::Offset(if derived_start {
                    Dimension::Literal(distance)
                } else {
                    amount(distance, feature, &["ProfileOffset"], parameters)
                }))
            }
            _ => {
                omitted.push("the start offset");
                None
            }
        },
        ExtrudeStart::FromPlane {
            plane,
            native,
            source,
        } => {
            let result =
                plane_construction(*plane, native.as_str(), *source).map(ExtrudeOrigin::Plane);
            if result.is_none() {
                omitted.push("the start plane");
            }
            result
        }
        ExtrudeStart::FromFace { face, offset }
            if offset.is_none_or(|value| value.get() == 0.0) =>
        {
            let (faces, lost) = selections::faces(face, model, feature, features);
            if lost {
                unread.push("the start faces");
            }
            Some(ExtrudeOrigin::Faces {
                faces,
                offset: None,
            })
        }
        ExtrudeStart::FromFace { .. } => {
            omitted.push("the start condition");
            None
        }
    };
    // A same-side extrusion may be reduced to a distance between two
    // parameterized limits. Its computed distance is not either parameter.
    let span_parameters = if derived_start { &[][..] } else { parameters };
    let span = recovered_span
        .or_else(|| {
            span(extent, feature, span_parameters, &mut |face| {
                let (selection, lost) = selections::faces(face, model, feature, features);
                if lost {
                    unread.push("the target faces");
                }
                selection
            })
        })
        .or_else(|| fixed_symmetric_span(extent, scope));
    if span.is_none() {
        omitted.push("the extent");
    }
    if matches!(&span, Some(Span::Between { start, end })
        if [start, end].iter().any(|limit| matches!(***limit, Limit::Unread)))
    {
        unread.push("a limit of the extent");
    }
    if legacy_parameters.iter().any(|parameter| {
        parameter.properties.iter().any(|(name, value)| {
            name.as_str() == "source_kind"
                && matches!(value.as_str(), "AlongDistance" | "AgainstDistance")
        }) && !span
            .as_ref()
            .is_some_and(|span| span_binds(span, &parameter.id))
    }) {
        omitted.push("the distance parameter binding");
    }
    if matches!(start, ExtrudeStart::OffsetProfilePlane { .. })
        && legacy_parameters.iter().any(|parameter| {
            parameter
                .properties
                .iter()
                .any(|(name, value)| name.as_str() == "source_kind" && value == "ProfileOffset")
                && !matches!(&origin, Some(ExtrudeOrigin::Offset(Dimension::Parameter(id) | Dimension::Negated(id))) if *id == parameter.id)
        })
    {
        omitted.push("the start offset parameter binding");
    }
    let (first_draft, second_draft) = match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => (side.draft, None),
        ExtrudeExtent::TwoSided { first, second } => (first.draft, second.draft),
    };
    let mut native_options = BTreeMap::new();
    let target = |side: &cadmpeg_ir::features::extents::ExtrudeSide| {
        matches!(
            side.termination,
            LinearTermination::ToFace { .. } | LinearTermination::ToShape { .. }
        )
    };
    let needs_word = match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => target(side),
        ExtrudeExtent::TwoSided { first, second } => target(first) || target(second),
    };
    if needs_word {
        use crate::records::feature::extrude::DesignExtrudePrologue;
        let word = scope
            .and_then(crate::records::feature::scope::DesignParameterScope::extrude_prologue)
            .and_then(|prologue| match prologue {
                DesignExtrudePrologue::ReferenceAware {
                    direction_face_extend_values,
                    ..
                }
                | DesignExtrudePrologue::ShiftedReferenceAware {
                    direction_face_extend_values,
                    ..
                }
                | DesignExtrudePrologue::LegacyShifted {
                    direction_face_extend_values,
                    ..
                } => Some(direction_face_extend_values[1]),
                DesignExtrudePrologue::LegacyDistance { .. } => None,
            });
        if let Some(word) = word {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:extent_word"),
                NativeOption::Integer(Dimension::Literal(i64::from(word))),
            );
        } else {
            omitted.push("the target extent choice");
        }
    }
    let draft = if first_draft.is_some() || second_draft.is_some() {
        if matches!(op, OldBoolean::NewBody | OldBoolean::Join)
            && matches!(start, ExtrudeStart::ProfilePlane {})
        {
            Some(ExtrudeDraft {
                end: first_draft.and_then(|angle| {
                    taper(
                        angle,
                        "TaperAngle",
                        true,
                        parameters,
                        legacy_parameters,
                        &mut omitted,
                    )
                }),
                start: second_draft.and_then(|angle| {
                    taper(
                        angle,
                        "Side2TaperAngle",
                        true,
                        parameters,
                        legacy_parameters,
                        &mut omitted,
                    )
                }),
                neutral: Some(DraftNeutral::Origin),
                holes: Some(HoleDraft::WithRegion),
            })
        } else if matches!(op, OldBoolean::Cut) {
            for (angle, role, key) in [
                (
                    first_draft,
                    "TaperAngle",
                    cadmpeg_ir::codec_name!("f3d:TaperAngle"),
                ),
                (
                    second_draft,
                    "Side2TaperAngle",
                    cadmpeg_ir::codec_name!("f3d:Side2TaperAngle"),
                ),
            ] {
                if let Some(angle) = angle.and_then(|angle| {
                    taper(
                        angle,
                        role,
                        false,
                        parameters,
                        legacy_parameters,
                        &mut omitted,
                    )
                }) {
                    native_options.insert(key, NativeOption::Angle(angle));
                }
            }
            None
        } else {
            omitted.push("the taper");
            None
        }
    } else {
        None
    };
    if face_maker.is_some() {
        omitted.push("the face maker");
    }
    if inner_wire_taper.is_some() {
        omitted.push("the inner-wire taper");
    }
    if length_along_profile_normal.is_some() {
        omitted.push("the normal-length control");
    }
    if allow_multi_profile_faces.is_some() {
        omitted.push("the multiple-profile control");
    }
    Some((
        Extrude {
            profile,
            loops: None,
            direction,
            origin,
            span,
            draft,
            fit: None,
            outside: None,
            sheet_cut: None,
            output: output(*op, *solid),
            native_options,
            source_settings: BTreeMap::new(),
        },
        omitted,
        unread,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::features::extents::ExtrudeSide;
    use cadmpeg_ir::features::selections::DistinctMembers;
    use cadmpeg_ir::scalar::{FiniteReal, NonZeroLength};

    fn parameter(feature: &FeatureId, role: &str, value: f64) -> DesignParameter {
        DesignParameter {
            id: cadmpeg_ir::features::ParameterId::mint("f3d:model:parameter#test").unwrap(),
            scope: cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#test").unwrap(),
            owner: Some(ParameterOwner::Feature(feature.clone())),
            position: None,
            name: None,
            kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
            unit: None,
            definition: ParameterDefinition::Unset,
            value: Some(ParameterValue::Number(FiniteReal::new(value).unwrap())),
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::from([(
                cadmpeg_ir::codec_name!("f3d:role"),
                NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(role).unwrap(),
                )),
            )]),
            native_ref: None,
        }
    }

    fn side(length: f64) -> ExtrudeSide {
        ExtrudeSide {
            termination: LinearTermination::Blind {
                length: NonZeroLength::new(length).unwrap(),
            },
            draft: None,
        }
    }

    fn test_faces(face: &FaceSelection) -> cadmpeg_ir::design::selection::SetSelection {
        selections::faces(
            face,
            &cadmpeg_ir::document::Model::default(),
            &FeatureId::mint("f3d:model:feature#test").unwrap(),
            &BTreeSet::new(),
        )
        .0
    }

    #[test]
    fn extrude_target_and_start_faces_keep_the_other_operands() {
        use crate::records::feature::extrude::{
            DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
        };
        use crate::records::feature::scope::{
            DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
        };
        use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily};
        use cadmpeg_ir::features::evaluation::{
            FeatureEvaluation, FeatureInputTopology, HistoricalFaceGeometry, HistoricalFaceSurface,
        };
        use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
        use cadmpeg_ir::features::{
            Feature as LegacyFeature, FeatureContent, FeatureDefinition as LegacyDefinition,
        };

        let id = FeatureId::mint("f3d:model:feature#test").unwrap();
        let state =
            cadmpeg_ir::ids::FeatureInputTopologyId::mint("f3d:history-input:state#test").unwrap();
        let face_id =
            cadmpeg_ir::ids::HistoricalFaceId::mint("f3d:history-input:face#test").unwrap();
        let historical = FaceSelection::historical(
            state.clone(),
            vec![face_id.clone()],
            "f3d:selection#historical".into(),
        )
        .unwrap();
        let resolved = FaceSelection::Resolved {
            faces: vec![cadmpeg_ir::ids::FaceId::mint("f3d:model:face#test").unwrap()],
            native: "f3d:selection#resolved".into(),
        };
        let scope_id = "f3d:model:scope#test";
        let scope = DesignParameterScope::empty(
            scope_id,
            DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(DesignExtrudePrologue::ReferenceAware {
                    reference: None,
                    operation: DesignExtrudeOperation::NewBody,
                    operation_offset: 0,
                    direction_face_extend_values: [0, 2],
                    side_extent_discriminators: [0, 0],
                    side_extent_discriminator_offsets: [0, 0],
                    first_side_target_ordinal: None,
                    distance_tail: None,
                    opaque_distance_word: None,
                    extent: DesignExtrudeExtent::OneSidedToFace,
                    direction_face_extend_offsets: [0, 0],
                    direction_reversed: false,
                    direction_reversed_offset: 0,
                    solid_operation: true,
                    solid_operation_offset: 0,
                    start: DesignExtrudeStart::ProfilePlane,
                    start_offset: 0,
                }),
                ..Default::default()
            })),
            1,
        );
        let mut model = cadmpeg_ir::document::Model::default();
        model.feature_input_topologies.push(FeatureInputTopology {
            id: state,
            input_of: id.clone(),
            bodies: DistinctMembers::default(),
            faces: vec![face_id.clone()].try_into().unwrap(),
            edges: DistinctMembers::default(),
            vertices: DistinctMembers::default(),
            edge_geometry: vec![],
            face_owners: vec![],
            face_geometry: vec![HistoricalFaceGeometry {
                face: face_id,
                surface: HistoricalFaceSurface::Cylinder(
                    cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                        5.0,
                    )
                    .unwrap(),
                ),
                reversed: false,
            }],
            body_writers: vec![],
            native_ref: None,
        });
        for (target, start, expected_losses) in [
            (historical.clone(), ExtrudeStart::ProfilePlane {}, 0),
            (
                resolved.clone(),
                ExtrudeStart::FromFace {
                    face: resolved.clone(),
                    offset: None,
                },
                2,
            ),
        ] {
            let operation = OldOperation::Extrude {
                profile: ProfileRef::Planar(PlanarProfileRef::Native("f3d:profile#test".into())),
                direction: OldDirection::ProfileNormal {},
                start,
                extent: ExtrudeExtent::TwoSided {
                    first: ExtrudeSide {
                        termination: LinearTermination::ToFace {
                            face: target,
                            offset: None,
                        },
                        draft: None,
                    },
                    second: side(3.0),
                },
                op: OldBoolean::NewBody,
                solid: Some(true),
                face_maker: None,
                inner_wire_taper: None,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            };
            model.features = vec![LegacyFeature {
                product_definition: None,
                id: id.clone(),
                ordinal: 0,
                name: None,
                suppressed: None,
                dependencies: DistinctMembers::default(),
                source_properties: BTreeMap::new(),
                source_tag: None,
                source_text: None,
                source_content: FeatureContent::default(),
                evaluation: FeatureEvaluation::from_definition(LegacyDefinition::Operation(
                    operation,
                )),
                native_ref: Some(scope_id.into()),
            }];
            let mut features = vec![Feature {
                unstated: None,
                id: id.clone(),
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                native_ref: None,
            }];
            let mut losses = Vec::new();
            project(
                &mut features,
                &model,
                &super::super::sketch::Sketches::default(),
                &[],
                std::slice::from_ref(&scope),
                &|_| None,
                &mut losses,
            );
            let FeatureOperation::Extrude(value) = &features[0].definition.operation else {
                panic!("expected extrude")
            };
            let Some(Span::Between { start, end }) = &value.span else {
                panic!("expected two-sided span")
            };
            assert_eq!(
                **start,
                Limit::Amount(Dimension::Literal(Length::new(3.0).unwrap()))
            );
            let Limit::ToGeometry { target, .. } = end.as_ref() else {
                panic!("expected target")
            };
            if expected_losses == 0 {
                assert!(
                    matches!(&target.picks, Picks::Named(picks) if picks.as_slice()[0].witness.is_some())
                );
            } else {
                assert!(matches!(target.picks, Picks::Unread));
                assert!(matches!(value.origin, Some(ExtrudeOrigin::Faces { .. })));
            }
            assert_eq!(losses.len(), expected_losses);
            assert!(losses.iter().all(|loss| loss
                .code
                .to_string()
                .contains("feature.swept-design-operand-omitted")));
        }
    }

    #[test]
    fn two_sided_span_keeps_both_distances_positive() {
        let feature = FeatureId::mint("f3d:model:feature#test").unwrap();
        let extent = ExtrudeExtent::TwoSided {
            first: side(8.0),
            second: side(3.0),
        };
        let Some(Span::Between { start, end }) = span(&extent, &feature, &[], &mut test_faces)
        else {
            panic!("expected a span")
        };
        assert_eq!(
            *start,
            Limit::Amount(Dimension::Literal(Length::new(3.0).unwrap()))
        );
        assert_eq!(
            *end,
            Limit::Amount(Dimension::Literal(Length::new(8.0).unwrap()))
        );
    }

    #[test]
    fn target_limit_keeps_the_native_selection() {
        let feature = FeatureId::mint("f3d:model:feature#test").unwrap();
        let termination = LinearTermination::ToFace {
            face: FaceSelection::Native("f3d:selection#face".into()),
            offset: None,
        };
        let Limit::ToGeometry {
            target,
            offset,
            extend,
            far,
        } = linear(&termination, &feature, &[], &[], &mut test_faces)
        else {
            panic!("expected a target limit")
        };
        assert!(matches!(
            target.picks,
            cadmpeg_ir::design::selection::Picks::Unread
        ));
        assert_eq!(
            target.native.as_ref().unwrap().as_slice(),
            &["f3d:selection#face"]
        );
        assert!(offset.is_none() && extend.is_none() && far.is_none());
    }

    #[test]
    fn signed_parameter_drives_positive_travel() {
        let feature = FeatureId::mint("f3d:model:feature#test").unwrap();
        let parameter = parameter(&feature, "AlongDistance", -8.0);
        let extent = ExtrudeExtent::OneSided { side: side(8.0) };
        let Some(Span::Between { end, .. }) =
            span(&extent, &feature, &[&parameter], &mut test_faces)
        else {
            panic!("expected a span")
        };
        assert_eq!(*end, Limit::Amount(Dimension::Negated(parameter.id)));
    }

    #[test]
    fn same_side_limits_keep_both_source_parameters() {
        let feature = FeatureId::mint("f3d:model:feature#test").unwrap();
        let along = parameter(&feature, "AlongDistance", 3.0);
        let mut against = parameter(&feature, "AgainstDistance", -8.0);
        against.id = cadmpeg_ir::features::ParameterId::mint("f3d:model:parameter#other").unwrap();
        let start = ExtrudeStart::OffsetProfilePlane {
            offset: Length::new(3.0).unwrap(),
        };
        let extent = ExtrudeExtent::OneSided { side: side(5.0) };
        assert_eq!(
            same_side_span(
                &start,
                &extent,
                &OldDirection::ProfileNormal {},
                &[&along, &against]
            ),
            Some(Span::Between {
                start: Box::new(Limit::Amount(Dimension::Negated(along.id))),
                end: Box::new(Limit::Amount(Dimension::Negated(against.id))),
            })
        );
    }

    #[test]
    fn symmetric_parameter_keeps_unstated_measure() {
        let feature = FeatureId::mint("f3d:model:feature#test").unwrap();
        let parameter = parameter(&feature, "AlongDistance", 3.0);
        let extent = ExtrudeExtent::Symmetric { side: side(6.0) };
        assert_eq!(
            span(&extent, &feature, &[&parameter], &mut test_faces),
            Some(Span::Symmetric {
                amount: Some(Dimension::Parameter(parameter.id)),
                measure: None,
            })
        );
    }

    #[test]
    fn added_material_taper_negates_the_bound_parameter() {
        let feature = FeatureId::mint("f3d:model:feature#test").unwrap();
        let mut parameter = parameter(&feature, "TaperAngle", 0.2);
        parameter.kind = Some(ValueKind::Quantity(Quantity::ANGLE));
        let mut omitted = Vec::new();
        assert_eq!(
            taper(
                SlopeAngle::new(0.2).unwrap(),
                "TaperAngle",
                true,
                &[&parameter],
                &[],
                &mut omitted
            ),
            Some(Dimension::Negated(parameter.id))
        );
        assert!(omitted.is_empty());
    }

    #[test]
    fn feature_projection_states_the_section_and_extent() {
        use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily};
        use cadmpeg_ir::features::evaluation::{FeatureEvaluation, FeatureInputTopology};
        use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
        use cadmpeg_ir::features::{
            Feature as LegacyFeature, FeatureContent, FeatureDefinition as LegacyDefinition,
        };

        let id = FeatureId::mint("f3d:model:feature#test").unwrap();
        let source = LegacyFeature {
            product_definition: None,
            id: id.clone(),
            ordinal: 0,
            name: None,
            suppressed: None,
            dependencies: DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: FeatureContent::default(),
            evaluation: FeatureEvaluation::from_definition(LegacyDefinition::Operation(
                OldOperation::Extrude {
                    profile: ProfileRef::Planar(PlanarProfileRef::Native(
                        "f3d:profile#test".into(),
                    )),
                    direction: OldDirection::ProfileNormal {},
                    start: ExtrudeStart::ProfilePlane {},
                    extent: ExtrudeExtent::OneSided { side: side(8.0) },
                    op: OldBoolean::NewBody,
                    solid: Some(true),
                    face_maker: None,
                    inner_wire_taper: None,
                    length_along_profile_normal: None,
                    allow_multi_profile_faces: None,
                },
            )),
            native_ref: None,
        };
        let mut model = cadmpeg_ir::document::Model::default();
        model.features.push(source);
        let mut features = vec![Feature {
            unstated: None,
            id,
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        }];
        let mut losses = Vec::new();
        project(
            &mut features,
            &model,
            &super::super::sketch::Sketches::default(),
            &[],
            &[],
            &|_| None,
            &mut losses,
        );
        let FeatureOperation::Extrude(extrude) = &features[0].definition.operation else {
            panic!("expected a typed extrusion")
        };
        assert!(matches!(extrude.profile.picks, Picks::Unread));
        assert_eq!(
            extrude.profile.native.as_ref().unwrap().as_slice(),
            &["f3d:profile#test"]
        );
        assert_eq!(
            extrude.span,
            Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(Dimension::Literal(Length::new(8.0).unwrap()))),
            })
        );
        assert!(losses.is_empty());
        let mut definition = model.features[0].evaluation.definition().clone();
        let LegacyDefinition::Operation(OldOperation::Extrude { op, .. }) = &mut definition else {
            panic!("extrude")
        };
        *op = OldBoolean::Join;
        model.features[0].evaluation.set_definition(definition);
        let input = FeatureInputTopology {
            id: cadmpeg_ir::ids::FeatureInputTopologyId::mint("f3d:history-input:state#empty")
                .unwrap(),
            input_of: features[0].id.clone(),
            bodies: DistinctMembers::default(),
            faces: DistinctMembers::default(),
            edges: DistinctMembers::default(),
            vertices: DistinctMembers::default(),
            edge_geometry: Vec::new(),
            face_owners: Vec::new(),
            face_geometry: Vec::new(),
            body_writers: Vec::new(),
            native_ref: Some("f3d:history:state#empty".into()),
        };
        model.feature_input_topologies.push(input.clone());
        project(
            &mut features,
            &model,
            &super::super::sketch::Sketches::default(),
            &[],
            &[],
            &|_| None,
            &mut Vec::new(),
        );
        let FeatureOperation::Extrude(extrude) = &features[0].definition.operation else {
            panic!("extrude")
        };
        assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
        assert_eq!(
            extrude
                .source_settings
                .get(&cadmpeg_ir::codec_name!("f3d:operation")),
            Some(&NativeOption::Text(Dimension::Literal(
                cadmpeg_core::nonblank_literal!("join")
            )))
        );
        model.feature_input_topologies.push(input);
        project(
            &mut features,
            &model,
            &super::super::sketch::Sketches::default(),
            &[],
            &[],
            &|_| None,
            &mut Vec::new(),
        );
        let FeatureOperation::Extrude(extrude) = &features[0].definition.operation else {
            panic!("extrude")
        };
        assert!(matches!(
            extrude.output.boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Join,
                ..
            })
        ));
    }

    #[test]
    fn unread_boolean_targets_are_not_implicit_body_targets() {
        use cadmpeg_ir::design::selection::Selection;

        for operation in [OldBoolean::Join, OldBoolean::Cut, OldBoolean::Intersect] {
            let result = output(operation, Some(true));
            assert!(matches!(
                result.boolean,
                Some(Boolean::Apply {
                    targets: Some(Targets::Selected(Selection {
                        picks: Picks::Unread,
                        ..
                    })),
                    ..
                })
            ));
        }
    }
}
