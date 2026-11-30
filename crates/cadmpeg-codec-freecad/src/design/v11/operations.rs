// SPDX-License-Identifier: Apache-2.0
//! Typed design operations projected from decoded `FreeCAD` features.

mod hole;
mod pattern;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, InputReference,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NameKind, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet, FilletSize,
};
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, HoleDraft, Revolve,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LimitOffset, LoopNesting, NativeOption, SolidOutput,
    SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, PickTarget, Picked, Picks, RuleTerm, Selection,
    SelectionRule,
};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeExtent, ExtrudeStart, ExtrusionDirectionSource, LinearTermination,
};
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::revolve::{RevolveConstruction, RevolveExtent};
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection};
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation as OldOperation};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::UnitVector3;

use crate::loss::FreecadLossCode;

const PROFILE_NORMAL_PARALLEL_TOLERANCE: f64 = 1e-9;

fn face_maker_loops(maker: &cadmpeg_ir::features::sweeps::FaceMaker) -> Option<LoopNesting> {
    use cadmpeg_ir::features::sweeps::FaceMaker;
    match maker {
        FaceMaker::Simple => Some(LoopNesting::Independent),
        FaceMaker::Cheese | FaceMaker::Extrusion => Some(LoopNesting::OneLevel),
        FaceMaker::Bullseye => Some(LoopNesting::Alternate),
        FaceMaker::Other(name) if name.as_str() == "Part::FaceMakerRing" => {
            Some(LoopNesting::EveryLevel)
        }
        _ => None,
    }
}

/// The targets of a feature: the Body's own for its member, anchored `Input`,
/// and unread outside a Body.
fn targets(anchor: &Anchor) -> Option<Targets> {
    (*anchor != Anchor::Input).then(|| Targets::unread(anchor.clone()))
}

fn boolean(
    op: cadmpeg_ir::features::operation_settings::BooleanOp,
    anchor: &Anchor,
) -> Option<Boolean> {
    let apply = |op| Boolean::Apply {
        op,
        targets: targets(anchor),
    };
    match op {
        cadmpeg_ir::features::operation_settings::BooleanOp::NewBody => Some(Boolean::NewBody),
        cadmpeg_ir::features::operation_settings::BooleanOp::Join => Some(apply(BooleanOp::Join)),
        cadmpeg_ir::features::operation_settings::BooleanOp::Cut => Some(apply(BooleanOp::Cut)),
        cadmpeg_ir::features::operation_settings::BooleanOp::Intersect => {
            Some(apply(BooleanOp::Intersect))
        }
        cadmpeg_ir::features::operation_settings::BooleanOp::Unresolved => None,
    }
}

fn unread<O: MemberOrder>(native: Option<&str>, anchor: &Anchor) -> Selection<O> {
    Selection {
        at: anchor.clone(),
        picks: Picks::Unread,
        native: native.and_then(|name| vec![name.to_owned()].try_into().ok()),
    }
}

fn picked(
    target: PickTarget,
    anchor: &Anchor,
) -> Selection<cadmpeg_ir::design::selection::Ordered> {
    Selection {
        at: anchor.clone(),
        picks: Picks::Named(
            Members::new(vec![Picked {
                target,
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
            }])
            .unwrap_or_default(),
        ),
        native: None,
    }
}

fn profile(
    value: &ProfileRef,
    sketches: &[Sketch],
    anchor: &Anchor,
) -> (cadmpeg_ir::design::selection::OrderedSelection, bool) {
    match value {
        ProfileRef::Planar(PlanarProfileRef::Sketch(id))
            if sketches.iter().any(|s| s.id == *id) =>
        {
            (picked(PickTarget::Sketch(id.clone()), anchor), false)
        }
        ProfileRef::Planar(PlanarProfileRef::Feature(id)) => {
            (picked(PickTarget::FeatureResult(id.clone()), anchor), false)
        }
        ProfileRef::Planar(PlanarProfileRef::Native(name)) => (unread(Some(name), anchor), false),
        ProfileRef::Planar(PlanarProfileRef::Unresolved(_)) => (unread(None, anchor), false),
        _ => (unread(None, anchor), true),
    }
}

fn dimension<T>(
    feature: &Feature,
    parameters: &[DesignParameter],
    name: &str,
    value: T,
    number: f64,
) -> Dimension<T> {
    let parameter = parameters.iter().find(|p| {
        matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == &feature.id)
            && p.name.as_ref().is_some_and(|n| n.as_str() == name)
    });
    match parameter.and_then(|p| match p.value {
        Some(ParameterValue::Number(n)) => Some((p, n.get())),
        Some(ParameterValue::Integer(n)) => i32::try_from(n).ok().map(|n| (p, f64::from(n))),
        _ => None,
    }) {
        Some((p, n)) if n == number => Dimension::Parameter(p.id.clone()),
        Some((p, n)) if n == -number => Dimension::Negated(p.id.clone()),
        _ => Dimension::Literal(value),
    }
}

fn flag(
    feature: &Feature,
    parameters: &[DesignParameter],
    name: &str,
    value: bool,
) -> Dimension<bool> {
    parameters
        .iter()
        .find(|p| {
            matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == &feature.id)
                && p.name.as_ref().is_some_and(|n| n.as_str() == name)
                && matches!(p.value, Some(ParameterValue::Boolean(v)) if v == value)
        })
        .map_or(Dimension::Literal(value), |p| {
            Dimension::Parameter(p.id.clone())
        })
}

fn face(
    value: &FaceSelection,
    anchor: &Anchor,
) -> (cadmpeg_ir::design::selection::SetSelection, bool) {
    match value {
        FaceSelection::Native(name) => (unread(Some(name), anchor), false),
        FaceSelection::Historical { native, .. }
        | FaceSelection::HistoricalPartial { native, .. } => {
            (unread(Some(native.as_str()), anchor), true)
        }
        FaceSelection::Resolved { native, .. } => (unread(Some(native), anchor), true),
        _ => (
            unread(None, anchor),
            !matches!(value, FaceSelection::Unresolved),
        ),
    }
}

fn linear(
    value: &LinearTermination,
    feature: &Feature,
    parameters: &[DesignParameter],
    name: &str,
    anchor: &Anchor,
    dropped: &mut Vec<&'static str>,
) -> Option<Limit<Length>> {
    Some(match value {
        LinearTermination::Blind { length } => {
            let value = Length::new(length.get())?;
            Limit::Amount(dimension(feature, parameters, name, value, value.get()))
        }
        LinearTermination::ThroughAll {} => Limit::ThroughAll,
        LinearTermination::ToFirst {} => Limit::Next,
        LinearTermination::ToLast {} => Limit::Last,
        LinearTermination::ToFace {
            face: target,
            offset,
        } => {
            let (target, partial) = face(target, anchor);
            if partial {
                dropped.push("resolved termination faces");
            }
            Limit::ToGeometry {
                target,
                offset: offset.filter(|value| value.get() != 0.0).map(|value| {
                    let offset_name = if name == "Length2" {
                        "Offset2"
                    } else {
                        "Offset"
                    };
                    LimitOffset::Translated(dimension(
                        feature,
                        parameters,
                        offset_name,
                        value,
                        value.get(),
                    ))
                }),
                extend: None,
                far: None,
            }
        }
        LinearTermination::ToShape { target } => {
            let (target, partial) = face(target, anchor);
            if partial {
                dropped.push("resolved termination shape");
            }
            Limit::ToGeometry {
                target,
                offset: None,
                extend: None,
                far: None,
            }
        }
        LinearTermination::Unresolved {} => return None,
        _ => {
            dropped.push("termination");
            return None;
        }
    })
}

fn direction(
    value: &cadmpeg_ir::features::extents::ExtrudeDirection,
    profile: &ProfileRef,
    sketches: &[Sketch],
    along_normal: Option<bool>,
    anchor: &Anchor,
    source_normal: Option<Vector3>,
    dropped: &mut Vec<&'static str>,
) -> Option<ExtrudeDirection> {
    use cadmpeg_ir::features::extents::ExtrudeDirection as Old;
    match value {
        Old::Unresolved {} => None,
        Old::ProfileNormal {} => Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(false)),
        }),
        Old::ReversedProfileNormal {} => Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        }),
        Old::Explicit {
            vector,
            source: Some(ExtrusionDirectionSource::ProfileNormal {}),
        } => {
            let normal = match profile {
                ProfileRef::Planar(PlanarProfileRef::Sketch(id)) => sketches
                    .iter()
                    .find(|s| s.id == *id)
                    .and_then(|s| match &s.plane {
                        SketchPlane::Placed(frame) => frame.resolved.as_ref().map(|f| f.z_axis),
                        SketchPlane::Block => None,
                    }),
                _ => source_normal.and_then(UnitVector3::normalized),
            };
            let reverse = normal
                .or_else(|| source_normal.and_then(UnitVector3::normalized))
                .and_then(|normal| {
                    let vector = UnitVector3::normalized_nonzero((*vector).into())?;
                    let dot = Vector3::from(normal).dot(Vector3::from(vector));
                    ((dot.abs() - 1.0).abs() < PROFILE_NORMAL_PARALLEL_TOLERANCE)
                        .then_some(Dimension::Literal(dot < 0.0))
                });
            if reverse.is_none() {
                dropped.push("resolved extrusion direction");
            }
            Some(ExtrudeDirection::ProfileNormal { reversed: reverse })
        }
        Old::Explicit { vector, source } => {
            let resolved = UnitVector3::normalized_nonzero((*vector).into());
            let inputs = match source {
                Some(ExtrusionDirectionSource::Edge {
                    reference: cadmpeg_ir::features::profiles::PathRef::Native(name),
                }) => vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(unread(Some(name), anchor))),
                    value: None,
                    reversed: None,
                }],
                Some(ExtrusionDirectionSource::Edge { .. }) => {
                    dropped.push("direction reference");
                    Vec::new()
                }
                _ => Vec::new(),
            };
            resolved.map(|resolved| ExtrudeDirection::Along {
                direction: Box::new(Construction::<kinds::Direction> {
                    inputs,
                    resolved: Some(resolved),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved_in: BTreeMap::new(),
                }),
                lengths_along_normal: along_normal.map(Dimension::Literal),
            })
        }
    }
}

pub(super) struct Context<'a> {
    pub(super) parameters: &'a [DesignParameter],
    pub(super) sketches: &'a [Sketch],
    pub(super) source: &'a super::Source<'a>,
    pub(super) objects: &'a [crate::native::ObjectRecord],
    pub(super) model_features: &'a [Feature],
    pub(super) stated_features: &'a BTreeSet<cadmpeg_ir::features::FeatureId>,
    pub(super) part_edges:
        &'a BTreeMap<cadmpeg_ir::features::FeatureId, Option<Vec<crate::design::PartFilletEdge>>>,
}

pub(super) fn project(
    feature: &Feature,
    ordered: bool,
    context: &Context<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    let Context {
        parameters,
        sketches,
        source,
        objects,
        model_features,
        stated_features,
        part_edges,
    } = context;
    let value = match feature.evaluation.definition() {
        FeatureDefinition::Operation(value)
        | FeatureDefinition::PostProcess {
            operation: value, ..
        } => value,
    };
    if let OldOperation::Primitive { solid, op, .. } = value {
        return primitive(feature, solid, *op, parameters, source, ordered);
    }
    if matches!(value, OldOperation::Loft { .. }) {
        return loft(feature, value, parameters, sketches, ordered, losses);
    }
    if let OldOperation::Compound { members } = value {
        return Some(compound(
            feature,
            members,
            source,
            model_features,
            stated_features,
            losses,
        ));
    }
    if matches!(value, OldOperation::Combine { .. }) {
        return combine(feature, value, ordered, context, losses);
    }
    if matches!(value, OldOperation::Draft { .. }) {
        return draft(feature, value, parameters, source, ordered, losses);
    }
    if matches!(value, OldOperation::Hole { .. }) {
        return hole::project(feature, value, context, ordered, losses);
    }
    if matches!(value, OldOperation::Pattern { .. }) {
        return pattern::project(feature, value, context, ordered, losses);
    }
    if matches!(
        value,
        OldOperation::Fillet { .. } | OldOperation::Chamfer { .. }
    ) {
        let selections = EdgeContext {
            source,
            model_features,
            stated_features,
            part_edges: part_edges.get(&feature.id).and_then(Option::as_deref),
        };
        return dressup(feature, value, parameters, ordered, &selections, losses);
    }
    if let OldOperation::Revolve { construction, op } = value {
        return Some(revolve(
            feature,
            construction,
            *op,
            parameters,
            sketches,
            ordered,
            losses,
        ));
    }
    if !matches!(
        feature.source_tag.as_deref(),
        Some("PartDesign::Pad" | "PartDesign::Pocket" | "Part::Extrusion")
    ) {
        return None;
    }
    let OldOperation::Extrude {
        profile: old_profile,
        direction: old_direction,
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
    let mut dropped = Vec::new();
    let part_extrusion = feature.source_tag.as_deref() == Some("Part::Extrusion");
    let (first_length, second_length) = if part_extrusion {
        ("LengthFwd", "LengthRev")
    } else {
        ("Length", "Length2")
    };
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let source_normal = feature.native_ref.as_deref().and_then(|owner| {
        let properties = ["Profile", "Sketch", "Base", "Source"]
            .iter()
            .filter_map(|name| source.property(owner, name))
            .collect::<Vec<_>>();
        let (_, target) = crate::design::profile_target(&properties)?;
        objects.iter().find(|object| object.id() == target)?;
        let frame = ["Placement", "AttachmentOffset"]
            .iter()
            .filter_map(|name| source.property(target, name))
            .collect::<Vec<_>>();
        crate::design::sketch_frame(&frame).map(|(_, normal, _)| normal)
    });
    let (profile, partial) = profile(old_profile, sketches, &anchor);
    if partial {
        dropped.push("profile");
    }
    let direction = direction(
        old_direction,
        old_profile,
        sketches,
        *length_along_profile_normal,
        &anchor,
        source_normal,
        &mut dropped,
    );
    let origin = match start {
        ExtrudeStart::ProfilePlane {} => Some(ExtrudeOrigin::ProfilePlane),
        ExtrudeStart::Unresolved {} => None,
        _ => {
            dropped.push("extrusion origin");
            None
        }
    };
    let (span, first_draft, second_draft) = match extent {
        ExtrudeExtent::OneSided { side } => (
            linear(
                &side.termination,
                feature,
                parameters,
                first_length,
                &anchor,
                &mut dropped,
            )
            .map(|end| Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(end),
            }),
            side.draft,
            None,
        ),
        ExtrudeExtent::TwoSided { first, second } => (
            linear(
                &first.termination,
                feature,
                parameters,
                first_length,
                &anchor,
                &mut dropped,
            )
            .zip(linear(
                &second.termination,
                feature,
                parameters,
                second_length,
                &anchor,
                &mut dropped,
            ))
            .map(|(end, start)| Span::Between {
                start: Box::new(start),
                end: Box::new(end),
            }),
            first.draft,
            second.draft,
        ),
        ExtrudeExtent::Symmetric { side } => (
            match linear(
                &side.termination,
                feature,
                parameters,
                first_length,
                &anchor,
                &mut dropped,
            ) {
                Some(Limit::Amount(amount)) => Some(Span::Symmetric {
                    amount: Some(amount),
                    measure: Some(SymmetricMeasure::Total),
                }),
                Some(Limit::ThroughAll) => Some(Span::Between {
                    start: Box::new(Limit::ThroughAll),
                    end: Box::new(Limit::ThroughAll),
                }),
                Some(_) => {
                    dropped.push("mirrored termination");
                    None
                }
                None => None,
            },
            side.draft,
            None,
        ),
    };
    if span.is_none() && matches!(extent, ExtrudeExtent::TwoSided { .. }) {
        dropped.push("two-sided extent");
    }
    let draft_angle = |angle: cadmpeg_ir::scalar::SlopeAngle, name| {
        let value = Angle::from(angle).negated();
        dimension(feature, parameters, name, value, value.get())
    };
    let mirrored_draft = matches!(extent, ExtrudeExtent::Symmetric { .. })
        && matches!(span, Some(Span::Between { .. }));
    let draft = (first_draft.is_some() || second_draft.is_some()).then(|| ExtrudeDraft {
        end: first_draft.map(|a| draft_angle(a, "TaperAngle")),
        start: if mirrored_draft {
            first_draft.map(|a| draft_angle(a, "TaperAngle"))
        } else {
            second_draft.map(|a| {
                draft_angle(
                    a,
                    if part_extrusion {
                        "TaperAngleRev"
                    } else {
                        "TaperAngle2"
                    },
                )
            })
        },
        neutral: None,
        holes: if part_extrusion {
            inner_wire_taper.map(|mode| match mode {
                cadmpeg_ir::features::sweeps::InnerWireTaper::Inverted => HoleDraft::WithRegion,
                cadmpeg_ir::features::sweeps::InnerWireTaper::SameAsOuter => HoleDraft::WithOuter,
            })
        } else {
            Some(HoleDraft::WithOuter)
        },
    });
    let mut native_options = BTreeMap::new();
    if let Some(maker) = face_maker
        .as_ref()
        .filter(|maker| face_maker_loops(maker).is_none())
    {
        dropped.push("face maker");
        if let Some(name) = cadmpeg_core::text::NonBlankString::new(maker.as_str().to_owned()) {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:FaceMakerClass"),
                NativeOption::Text(Dimension::Literal(name)),
            );
        }
    }
    if draft.is_none() {
        if let Some(mode) = inner_wire_taper {
            let value = match mode {
                cadmpeg_ir::features::sweeps::InnerWireTaper::Inverted => 0,
                cadmpeg_ir::features::sweeps::InnerWireTaper::SameAsOuter => 1,
            };
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:InnerWireTaper"),
                NativeOption::Integer(Dimension::Literal(value)),
            );
        }
    }
    let loops = face_maker.as_ref().and_then(face_maker_loops).or_else(|| {
        if face_maker.is_some() {
            None
        } else if part_extrusion {
            Some(LoopNesting::OneLevel)
        } else {
            allow_multi_profile_faces.map(|allow| {
                if allow {
                    LoopNesting::Alternate
                } else {
                    LoopNesting::OneLevel
                }
            })
        }
    });
    let boolean = boolean(*op, &anchor);
    for operand in dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: {operand} has no complete design projection",
            feature.id
        )));
    }
    Some(FeatureOperation::Extrude(Box::new(Extrude {
        profile,
        loops,
        direction,
        origin,
        span,
        draft,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: solid.map(|v| if v { BodyForm::Solid } else { BodyForm::Sheet }),
            boolean,
        },
        native_options,
        source_settings: BTreeMap::new(),
    })))
}

fn angular(
    value: &AngularTermination,
    feature: &Feature,
    parameters: &[DesignParameter],
    name: &str,
    anchor: &Anchor,
    dropped: &mut Vec<&'static str>,
) -> Option<Limit<Angle>> {
    Some(match value {
        AngularTermination::Angle { angle } => {
            let value = Angle::new(angle.get())?;
            Limit::Amount(dimension(feature, parameters, name, value, value.get()))
        }
        AngularTermination::ThroughAll {} => Limit::ThroughAll,
        AngularTermination::ToFirst {} => Limit::Next,
        AngularTermination::ToLast {} => Limit::Last,
        AngularTermination::ToFace {
            face: target,
            offset,
        } => {
            let (target, partial) = face(target, anchor);
            if partial {
                dropped.push("resolved angular termination faces");
            }
            if offset.is_some_and(|value| value.get() != 0.0) {
                dropped.push("angular termination offset");
            }
            Limit::ToGeometry {
                target,
                offset: None,
                extend: None,
                far: None,
            }
        }
        AngularTermination::ToShape { target } => {
            let (target, partial) = face(target, anchor);
            if partial {
                dropped.push("resolved angular termination shape");
            }
            Limit::ToGeometry {
                target,
                offset: None,
                extend: None,
                far: None,
            }
        }
        AngularTermination::Unresolved {} => return None,
        _ => {
            dropped.push("angular termination");
            return None;
        }
    })
}

fn revolve(
    feature: &Feature,
    construction: &RevolveConstruction,
    op: cadmpeg_ir::features::operation_settings::BooleanOp,
    parameters: &[DesignParameter],
    sketches: &[Sketch],
    ordered: bool,
    losses: &mut Vec<LossNote>,
) -> FeatureOperation {
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut dropped = Vec::new();
    let profile = construction.profile().map_or_else(
        || unread(None, &anchor),
        |old| {
            let (selection, partial) = profile(&ProfileRef::Planar(old.clone()), sketches, &anchor);
            if partial {
                dropped.push("profile");
            }
            selection
        },
    );
    let axis = construction.axis().and_then(|axis| {
        let direction = UnitVector3::normalized_nonzero(axis.direction.into())?;
        let inputs = match &axis.reference {
            Some(cadmpeg_ir::features::profiles::PathRef::Native(name)) => {
                vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(unread(Some(name), &anchor))),
                    value: None,
                    reversed: None,
                }]
            }
            Some(_) => {
                dropped.push("revolution axis reference");
                Vec::new()
            }
            None => Vec::new(),
        };
        Some(Construction::<kinds::Axis> {
            inputs,
            resolved: Some(AxisValue {
                origin: axis.origin,
                direction,
            }),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved_in: BTreeMap::new(),
        })
    });
    let span = construction.extent().and_then(|extent| match extent {
        RevolveExtent::OneSided { termination } => angular(
            termination,
            feature,
            parameters,
            "Angle",
            &anchor,
            &mut dropped,
        )
        .map(|end| Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(end),
        }),
        RevolveExtent::TwoSided { first, second } => {
            let first = angular(first, feature, parameters, "Angle", &anchor, &mut dropped);
            let second = angular(second, feature, parameters, "Angle2", &anchor, &mut dropped);
            if first.is_none() || second.is_none() {
                dropped.push("two-sided angular extent");
            }
            first.zip(second).map(|(end, start)| Span::Between {
                start: Box::new(start),
                end: Box::new(end),
            })
        }
        RevolveExtent::Symmetric { termination } => match angular(
            termination,
            feature,
            parameters,
            "Angle",
            &anchor,
            &mut dropped,
        ) {
            Some(Limit::Amount(amount)) => Some(Span::Symmetric {
                amount: Some(amount),
                measure: Some(SymmetricMeasure::Total),
            }),
            Some(limit) => Some(Span::Between {
                start: Box::new(limit.clone()),
                end: Box::new(limit),
            }),
            None => None,
        },
    });
    let mut native_options = BTreeMap::new();
    let loops = if let Some(maker) = construction.face_maker() {
        let loops = face_maker_loops(maker);
        if loops.is_none() {
            dropped.push("face maker");
            if let Some(name) = cadmpeg_core::text::NonBlankString::new(maker.as_str().to_owned()) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("fcstd:FaceMakerClass"),
                    NativeOption::Text(Dimension::Literal(name)),
                );
            }
        }
        loops
    } else if feature.source_tag.as_deref() == Some("Part::Revolution") {
        Some(LoopNesting::OneLevel)
    } else {
        construction.allow_multi_profile_faces().map(|allow| {
            if allow {
                LoopNesting::Alternate
            } else {
                LoopNesting::OneLevel
            }
        })
    };
    if construction.fuse_order().is_some() {
        dropped.push("revolution fuse order");
    }
    for operand in dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: {operand} has no complete design projection",
            feature.id
        )));
    }
    let boolean = boolean(op, &anchor);
    FeatureOperation::Revolve(Box::new(Revolve {
        profile,
        loops,
        axis,
        span,
        fit: None,
        output: SolidOutput {
            body: construction
                .solid()
                .map(|v| if v { BodyForm::Solid } else { BodyForm::Sheet }),
            boolean,
        },
        native_options,
        source_settings: BTreeMap::new(),
    }))
}

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

struct EdgeContext<'a> {
    source: &'a super::Source<'a>,
    model_features: &'a [Feature],
    stated_features: &'a BTreeSet<cadmpeg_ir::features::FeatureId>,
    part_edges: Option<&'a [crate::design::PartFilletEdge]>,
}

fn edges<O: MemberOrder>(
    value: &EdgeSelection,
    feature: &Feature,
    anchor: &Anchor,
    context: &EdgeContext<'_>,
    dropped: &mut Vec<&'static str>,
) -> Selection<O> {
    let EdgeContext {
        source,
        model_features,
        stated_features,
        part_edges,
    } = context;
    if matches!(value, EdgeSelection::All) {
        let target = feature
            .native_ref
            .as_deref()
            .and_then(|owner| source.property(owner, "Base"))
            .and_then(|property| match property.links() {
                [Some(link)] if link.document().is_none() => link.object(),
                _ => None,
            })
            .and_then(|object| {
                model_features.iter().find(|f| {
                    f.native_ref.as_deref() == Some(object) && stated_features.contains(&f.id)
                })
            });
        if let Some(target) = target {
            let seed = Picked {
                target: PickTarget::FeatureResult(target.id.clone()),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
            };
            return Selection {
                at: anchor.clone(),
                picks: Picks::Rule {
                    terms: vec![RuleTerm {
                        rule: SelectionRule::Of {
                            kind: NameKind::Edge,
                        },
                        seeds: Members::new(vec![seed]).unwrap_or_default(),
                        propagation: None,
                    }],
                    excluded: Vec::new(),
                    resolved: None,
                },
                native: None,
            };
        }
        dropped.push("all edges of base");
        return unread(None, anchor);
    }
    let native = match value {
        EdgeSelection::Native(name) | EdgeSelection::Resolved { native: name, .. } => {
            Some(name.as_str())
        }
        EdgeSelection::Historical { native, .. }
        | EdgeSelection::HistoricalPartial { native, .. } => Some(native.as_str()),
        EdgeSelection::Generated { native, .. } => Some(native.as_str()),
        _ => None,
    };
    let property = feature
        .native_ref
        .as_deref()
        .and_then(|owner| source.property(owner, "Base"));
    let picks = property.and_then(|property| {
        let mut picks = Vec::new();
        for link in property.links() {
            let link = link.as_ref()?;
            if link.document().is_some() {
                return None;
            }
            let target = link.object()?;
            let owner = model_features.iter().find(|f| {
                f.native_ref.as_deref() == Some(target) && stated_features.contains(&f.id)
            })?;
            let names = if let Some(indices) = part_edges {
                if !link.subelements().is_empty() {
                    return None;
                }
                indices
                    .iter()
                    .map(|edge| (edge.index > 0).then(|| format!("Edge{}", edge.index)))
                    .collect::<Option<Vec<_>>>()?
            } else {
                link.subelements().to_vec()
            };
            for name in names {
                let text = cadmpeg_core::text::NonBlankString::new(name)?;
                picks.push(Picked {
                    target: PickTarget::Native {
                        within: Some(NativeOwner::Feature(owner.id.clone())),
                    },
                    context: None,
                    native: Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("fcstd"),
                        value: NativeNameValue::Text(text),
                    }),
                    domain: None,
                    witness: None,
                    resolved: None,
                });
            }
        }
        if picks.is_empty() {
            return None;
        }
        Members::new(picks).ok()
    });
    match picks {
        Some(picks) => {
            if matches!(
                value,
                EdgeSelection::Resolved { .. }
                    | EdgeSelection::Historical { .. }
                    | EdgeSelection::HistoricalPartial { .. }
                    | EdgeSelection::Generated { .. }
            ) {
                dropped.push("resolved edge identities");
            }
            let mut names = native.into_iter().map(str::to_owned).collect::<Vec<_>>();
            if part_edges.is_some() {
                if let Some(property) = feature
                    .native_ref
                    .as_deref()
                    .and_then(|owner| source.property(owner, "Edges"))
                {
                    names.push(property.id.clone());
                }
            }
            Selection {
                at: anchor.clone(),
                picks: Picks::Named(picks),
                native: names.try_into().ok(),
            }
        }
        None => {
            if !matches!(value, EdgeSelection::Unresolved) {
                dropped.push("selected edges");
            }
            unread(native, anchor)
        }
    }
}

fn dressup(
    feature: &Feature,
    operation: &OldOperation,
    parameters: &[DesignParameter],
    ordered: bool,
    context: &EdgeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut dropped = Vec::new();
    let operation =
        match operation {
            OldOperation::Fillet { groups } => FeatureOperation::Fillet(Box::new(Fillet {
                sets: groups
                    .iter()
                    .map(|group| {
                        let size =
                            match &group.radius {
                                RadiusSpec::Constant { radius } => Some(FilletSize::Radius(
                                    dimension(feature, parameters, "Radius", *radius, radius.get()),
                                )),
                                RadiusSpec::Unresolved { .. } => None,
                                _ => {
                                    dropped.push("fillet radius law");
                                    None
                                }
                            };
                        if group.tangency_weight.is_some() {
                            dropped.push("fillet tangency weight");
                        }
                        FilletSet::Edges {
                            edges: edges(&group.edges, feature, &anchor, context, &mut dropped),
                            section: FilletSection {
                                size,
                                profile: None,
                                weight: None,
                            },
                            spine: None,
                            hold: [None, None],
                        }
                    })
                    .collect(),
                controls: controls(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            OldOperation::Chamfer {
                groups,
                flip_direction,
            } => FeatureOperation::Chamfer(Box::new(Chamfer {
                sets: groups
                    .iter()
                    .map(|group| {
                        let size = match &group.spec {
                            ChamferSpec::Distance { distance } => Some(ChamferSize::Distance(
                                dimension(feature, parameters, "Size", *distance, distance.get()),
                            )),
                            ChamferSpec::TwoDistances { first, second } => {
                                Some(ChamferSize::Distances {
                                    first: Some(dimension(
                                        feature,
                                        parameters,
                                        "Size",
                                        *first,
                                        first.get(),
                                    )),
                                    second: Some(dimension(
                                        feature,
                                        parameters,
                                        "Size2",
                                        *second,
                                        second.get(),
                                    )),
                                })
                            }
                            ChamferSpec::DistanceAngle { distance, angle } => {
                                Some(ChamferSize::DistanceAngle {
                                    distance: Some(dimension(
                                        feature,
                                        parameters,
                                        "Size",
                                        *distance,
                                        distance.get(),
                                    )),
                                    angle: Some(dimension(
                                        feature,
                                        parameters,
                                        "Angle",
                                        *angle,
                                        angle.get(),
                                    )),
                                })
                            }
                            ChamferSpec::Unresolved { .. } => None,
                        };
                        ChamferSet {
                            edges: edges(&group.edges, feature, &anchor, context, &mut dropped),
                            size,
                            reference: None,
                            flip: Some(Dimension::Literal(*flip_direction)),
                            measure: None,
                        }
                    })
                    .collect(),
                controls: controls(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            _ => return None,
        };
    for operand in dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: {operand} has no complete design projection",
            feature.id
        )));
    }
    Some(operation)
}

fn compound(
    feature: &Feature,
    members: &cadmpeg_ir::features::selections::BodySelection,
    source: &super::Source<'_>,
    model_features: &[Feature],
    stated_features: &BTreeSet<cadmpeg_ir::features::FeatureId>,
    losses: &mut Vec<LossNote>,
) -> FeatureOperation {
    let native = match members {
        cadmpeg_ir::features::selections::BodySelection::Native(name) => Some(name.as_str()),
        cadmpeg_ir::features::selections::BodySelection::Resolved { native, .. } => {
            Some(native.as_str())
        }
        _ => None,
    };
    let mut incomplete = false;
    let selection = feature
        .native_ref
        .as_deref()
        .and_then(|owner| source.property(owner, "Links"))
        .and_then(|property| {
            let mut picks = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for link in property.links() {
                let Some(link) = link.as_ref() else {
                    incomplete = true;
                    continue;
                };
                if link.document().is_some() || !link.subelements().is_empty() {
                    incomplete = true;
                    continue;
                }
                let Some(object) = link.object() else {
                    incomplete = true;
                    continue;
                };
                if !seen.insert(object.to_owned()) {
                    continue;
                }
                let target = model_features.iter().find(|target| {
                    target.native_ref.as_deref() == Some(object)
                        && stated_features.contains(&target.id)
                });
                if let Some(target) = target {
                    picks.push(Picked {
                        target: PickTarget::FeatureResult(target.id.clone()),
                        context: None,
                        native: None,
                        domain: None,
                        witness: None,
                        resolved: None,
                    });
                } else if let Some(name) =
                    cadmpeg_core::text::NonBlankString::new(object.to_owned())
                {
                    incomplete = true;
                    picks.push(Picked {
                        target: PickTarget::Native { within: None },
                        context: None,
                        native: Some(NativeName {
                            codec: cadmpeg_ir::codec_id!("fcstd"),
                            value: NativeNameValue::Text(name),
                        }),
                        domain: None,
                        witness: None,
                        resolved: None,
                    });
                } else {
                    incomplete = true;
                }
            }
            if picks.is_empty() {
                return None;
            }
            Some(Selection {
                at: Anchor::Current,
                picks: Picks::Named(Members::new(picks).ok()?),
                native: native.and_then(|name| vec![name.to_owned()].try_into().ok()),
            })
        });
    if incomplete || selection.is_none() {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: compound members have no complete design projection",
            feature.id
        )));
    }
    let tools = selection.unwrap_or_else(|| unread(native, &Anchor::Current));
    FeatureOperation::Combine(Box::new(Combine {
        target: None,
        tools,
        op: Some(BooleanOp::Compound),
        tools_after: Some(ToolDisposition::Kept),
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}
fn primitive(
    feature: &Feature,
    solid: &cadmpeg_ir::features::primitives::PrimitiveSolid,
    op: cadmpeg_ir::features::operation_settings::BooleanOp,
    parameters: &[DesignParameter],
    source: &super::Source<'_>,
    ordered: bool,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::design::ops::shared::RadialDimension;
    use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
    use cadmpeg_ir::features::primitives::PrimitiveSolidKind as Shape;
    use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};

    let positive = |name: &str, value: &Length| {
        let number = PositiveLength::try_from(*value).ok()?;
        Some(dimension(feature, parameters, name, number, value.get()))
    };
    let nonnegative = |name: &str, value: &Length| {
        let number = NonNegativeLength::try_from(*value).ok()?;
        Some(dimension(feature, parameters, name, number, value.get()))
    };
    let length =
        |name: &str, value: &Length| dimension(feature, parameters, name, *value, value.get());
    let angle =
        |name: &str, value: &Angle| dimension(feature, parameters, name, *value, value.get());
    let shape = match solid.kind() {
        Shape::Box {
            length,
            width,
            height,
        } => PrimitiveShape::Box {
            size: [
                Some(positive("Length", length)?),
                Some(positive("Width", width)?),
                Some(positive("Height", height)?),
            ],
        },
        Shape::Cylinder {
            radius,
            height,
            angle: a,
        } => PrimitiveShape::Cylinder {
            radius: Some(RadialDimension::Radius(positive("Radius", radius)?)),
            height: Some(positive("Height", height)?),
            angle: Some(angle("Angle", a)),
        },
        Shape::Cone {
            radius1,
            radius2,
            height,
            angle: a,
        } => PrimitiveShape::Cone {
            radii: [
                Some(RadialDimension::Radius(nonnegative("Radius1", radius1)?)),
                Some(RadialDimension::Radius(nonnegative("Radius2", radius2)?)),
            ],
            height: Some(positive("Height", height)?),
            angle: Some(angle("Angle", a)),
        },
        Shape::Sphere {
            radius,
            latitude1,
            latitude2,
            longitude,
        } => PrimitiveShape::Sphere {
            radius: Some(RadialDimension::Radius(positive("Radius", radius)?)),
            latitudes: Some([Some(angle("Angle1", latitude1)), Some(angle("Angle2", latitude2))]),
            longitude: Some(angle("Angle3", longitude)),
        },
        Shape::Ellipsoid {
            x_radius,
            y_radius,
            z_radius,
            latitude1,
            latitude2,
            longitude,
        } => PrimitiveShape::Ellipsoid {
            radii: [
                Some(positive("Radius2", x_radius)?),
                Some(if parameters.iter().any(|p| {
                    matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == &feature.id)
                        && p.name.as_ref().is_some_and(|name| name.as_str() == "Radius3")
                        && matches!(p.value, Some(ParameterValue::Number(value)) if value.get() == 0.0)
                }) {
                    positive("Radius2", y_radius)?
                } else {
                    positive("Radius3", y_radius)?
                }),
                Some(positive("Radius1", z_radius)?),
            ],
            latitudes: Some([Some(angle("Angle1", latitude1)), Some(angle("Angle2", latitude2))]),
            longitude: Some(angle("Angle3", longitude)),
        },
        Shape::Torus {
            major_radius,
            minor_radius,
            latitude1,
            latitude2,
            longitude,
        } => PrimitiveShape::Torus {
            radii: [
                Some(RadialDimension::Radius(positive("Radius1", major_radius)?)),
                Some(RadialDimension::Radius(positive("Radius2", minor_radius)?)),
            ],
            latitudes: Some([
                Some(angle("Angle2", &latitude2.negated())),
                Some(angle("Angle1", &latitude1.negated())),
            ]),
            longitude: Some(angle("Angle3", longitude)),
        },
        Shape::Prism {
            sides,
            circumradius,
            height,
        } => PrimitiveShape::Prism {
            sides: Some(dimension(feature, parameters, "Polygon", *sides, f64::from(*sides))),
            circumradius: Some(positive("Circumradius", circumradius)?),
            height: Some(positive("Height", height)?),
        },
        Shape::Wedge {
            xmin,
            ymin,
            zmin,
            x2min,
            z2min,
            xmax,
            ymax,
            zmax,
            x2max,
            z2max,
        } => PrimitiveShape::Wedge {
            y: [Some(length("Ymin", ymin)), Some(length("Ymax", ymax))],
            base: [
                Some(length("Xmin", xmin)),
                Some(length("Xmax", xmax)),
                Some(length("Zmin", zmin)),
                Some(length("Zmax", zmax)),
            ],
            top: [
                Some(length("X2min", x2min)),
                Some(length("X2max", x2max)),
                Some(length("Z2min", z2min)),
                Some(length("Z2max", z2max)),
            ],
        },
    };
    let boolean = boolean(
        op,
        &if ordered {
            Anchor::Input
        } else {
            Anchor::Current
        },
    );
    let placement = feature
        .native_ref
        .as_deref()
        .and_then(|owner| source.placement(owner))
        .map(|frame| *frame);
    Some(FeatureOperation::Primitive(Box::new(Primitive {
        shape,
        placement,
        output: SolidOutput {
            body: Some(BodyForm::Solid),
            boolean,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}
fn loft(
    feature: &Feature,
    value: &OldOperation,
    parameters: &[DesignParameter],
    sketches: &[Sketch],
    ordered: bool,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section, SectionForm};
    use cadmpeg_ir::features::profiles::LoftSection;
    use cadmpeg_ir::features::LoftGuidance;
    let OldOperation::Loft {
        sections,
        guidance,
        op,
        closed,
        solid,
        ruled,
        linearize,
        max_degree,
        allow_multi_profile_faces,
    } = value
    else {
        return None;
    };
    if !matches!(guidance, LoftGuidance::Guides(guides) if guides.is_empty()) {
        return None;
    }
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut projected = Vec::new();
    for section in sections {
        let LoftSection::Profile(section) = section else {
            return None;
        };
        let (selection, partial) = profile(section, sketches, &anchor);
        if partial {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: loft profile has no complete design projection",
                feature.id
            )));
        }
        projected.push(Section {
            form: SectionForm::Profile(selection),
            flip: None,
            seam: None,
            condition: None,
            trim_support: None,
            spine_point: None,
        });
    }
    let boolean = boolean(*op, &anchor);
    let mut source_settings = BTreeMap::new();
    source_settings.insert(
        cadmpeg_ir::codec_name!("fcstd:Linearize"),
        NativeOption::Bool(flag(feature, parameters, "Linearize", *linearize)),
    );
    let mut native_options = BTreeMap::new();
    if let Some(allow) = allow_multi_profile_faces {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:AllowMultiFace"),
            NativeOption::Bool(flag(feature, parameters, "AllowMultiFace", *allow)),
        );
    }
    Some(FeatureOperation::Loft(Box::new(Loft {
        start: None,
        sections: projected,
        end: None,
        cross: Vec::new(),
        spine: None,
        guides: Vec::new(),
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: max_degree.map(|degree| {
                dimension(
                    feature,
                    parameters,
                    "MaxDegree",
                    degree,
                    f64::from(degree.get()),
                )
            }),
            rebuild: None,
            ruled: Some(flag(feature, parameters, "Ruled", *ruled)),
            closed: Some(flag(feature, parameters, "Closed", *closed)),
            relimit: None,
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: SolidOutput {
            body: Some(if *solid {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }),
            boolean,
        },
        native_options,
        source_settings,
    })))
}
fn combine_selection<O: MemberOrder>(
    selection: &cadmpeg_ir::features::selections::BodySelection,
    anchor: Anchor,
    context: &Context<'_>,
    dropped: &mut bool,
) -> Selection<O> {
    use cadmpeg_ir::features::selections::BodySelection;
    let native = match selection {
        BodySelection::Native(value) | BodySelection::Resolved { native: value, .. } => {
            Some(value.as_str())
        }
        BodySelection::Historical { native, .. } | BodySelection::Generated { native, .. } => {
            Some(native.as_str())
        }
        _ => None,
    };
    if !matches!(selection, BodySelection::Native(_)) {
        *dropped = true;
    }
    let Some(native) = native else {
        *dropped = true;
        return unread(None, &anchor);
    };
    let Some(links) = context.source.properties.values().find_map(|property| {
        let rest = native.strip_prefix(property.id.as_str())?;
        let links = if rest.is_empty() {
            property.links()
        } else if let Some(index) = rest.strip_prefix(":link:") {
            let index = index.parse::<usize>().ok()?;
            property.links().get(index..index.checked_add(1)?)?
        } else {
            let range = rest.strip_prefix(":links:")?;
            let (start, end) = range.split_once("..")?;
            property
                .links()
                .get(start.parse::<usize>().ok()?..end.parse::<usize>().ok()?)?
        };
        Some(links)
    }) else {
        *dropped = true;
        return unread(Some(native), &anchor);
    };
    let mut picks = Vec::new();
    let mut seen = BTreeSet::new();
    for link in links {
        let Some(link) = link.as_ref() else {
            *dropped = true;
            continue;
        };
        if link.document().is_some() || !link.subelements().is_empty() {
            *dropped = true;
            continue;
        }
        let Some(object) = link.object() else {
            *dropped = true;
            continue;
        };
        if !seen.insert(object.to_owned()) {
            *dropped = true;
            continue;
        }
        let target = context.model_features.iter().find(|target| {
            target.native_ref.as_deref() == Some(object)
                && context.stated_features.contains(&target.id)
        });
        let (target, name) = if let Some(target) = target {
            (PickTarget::FeatureResult(target.id.clone()), None)
        } else if let Some(name) = cadmpeg_core::text::NonBlankString::new(object.to_owned()) {
            *dropped = true;
            (
                PickTarget::Native { within: None },
                Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("fcstd"),
                    value: NativeNameValue::Text(name),
                }),
            )
        } else {
            *dropped = true;
            continue;
        };
        picks.push(Picked {
            target,
            context: None,
            native: name,
            domain: None,
            witness: None,
            resolved: None,
        });
    }
    if picks.is_empty() {
        *dropped = true;
        return unread(Some(native), &anchor);
    }
    let Ok(picks) = Members::new(picks) else {
        *dropped = true;
        return unread(Some(native), &anchor);
    };
    Selection {
        at: anchor,
        picks: Picks::Named(picks),
        native: vec![native.to_owned()].try_into().ok(),
    }
}

fn combine(
    feature: &Feature,
    value: &OldOperation,
    ordered: bool,
    context: &Context<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::features::operation_settings::{BooleanKind, CombineDestination};
    let OldOperation::Combine {
        operands,
        op,
        keep_tools,
        destination,
    } = value
    else {
        return None;
    };
    if *destination != CombineDestination::TargetComponent {
        return None;
    }
    let mut dropped = false;
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let peers = matches!(
        feature.source_tag.as_deref(),
        Some("Part::MultiFuse" | "Part::MultiCommon")
    );
    let target = (!peers)
        .then(|| combine_selection(operands.target(), anchor.clone(), context, &mut dropped));
    let tools = if peers {
        let selection = feature
            .native_ref
            .as_deref()
            .and_then(|owner| context.source.property(owner, "Shapes"))
            .map(|property| {
                cadmpeg_ir::features::selections::BodySelection::Native(property.id.clone())
            });
        combine_selection(
            selection.as_ref().unwrap_or(operands.tools()),
            anchor,
            context,
            &mut dropped,
        )
    } else {
        combine_selection(operands.tools(), Anchor::Current, context, &mut dropped)
    };
    if dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: boolean operands have no complete design projection",
            feature.id
        )));
    }
    Some(FeatureOperation::Combine(Box::new(Combine {
        target,
        tools,
        op: Some(match op {
            BooleanKind::Join => BooleanOp::Join,
            BooleanKind::Cut => BooleanOp::Cut,
            BooleanKind::Intersect => BooleanOp::Intersect,
        }),
        tools_after: Some(
            if feature
                .source_tag
                .as_deref()
                .is_some_and(|tag| tag.starts_with("Part::"))
                || *keep_tools
            {
                ToolDisposition::Kept
            } else {
                ToolDisposition::Consumed
            },
        ),
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}
fn draft(
    feature: &Feature,
    value: &OldOperation,
    parameters: &[DesignParameter],
    source: &super::Source<'_>,
    ordered: bool,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::design::construction::{InputRole, Relation, Subject};
    use cadmpeg_ir::design::ops::dressup::{Draft, DraftAngle, DraftSet};
    use cadmpeg_ir::features::direct_edit::DraftAnchor;
    let OldOperation::Draft {
        faces,
        anchor: old_anchor,
        angle,
        outward,
        second_side,
    } = value
    else {
        return None;
    };
    if second_side.is_some() {
        return None;
    }
    let DraftAnchor::NeutralPlane { plane, pull } = old_anchor else {
        return None;
    };
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let (faces, partial_faces) = face(faces, &anchor);
    let plane_native = match plane {
        FaceSelection::Native(value) | FaceSelection::Resolved { native: value, .. } => {
            Some(value.as_str())
        }
        FaceSelection::Historical { native, .. }
        | FaceSelection::HistoricalPartial { native, .. } => Some(native.as_str()),
        _ => None,
    };
    let partial_plane = !matches!(plane, FaceSelection::Native(_) | FaceSelection::Unresolved);
    let neutral_input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(unread(plane_native, &anchor))),
        value: None,
        reversed: None,
    };
    let neutral = Some(Construction::<kinds::Plane> {
        inputs: vec![neutral_input],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: BTreeMap::new(),
    });
    let reversed = outward.unwrap_or(false);
    let pull = {
        let direction = pull
            .as_ref()
            .and_then(|pull| UnitVector3::normalized_nonzero(pull.direction.into()))
            .map(|direction| {
                if reversed {
                    direction.reversed()
                } else {
                    direction
                }
            });
        let explicit = feature
            .native_ref
            .as_deref()
            .and_then(|owner| source.property(owner, "PullDirection"))
            .filter(|p| {
                p.links()
                    .iter()
                    .flatten()
                    .any(|link| link.object().is_some())
            });
        let reference = explicit.map_or(plane_native, |p| Some(p.id.as_str()));
        let relation = if explicit.is_some() {
            Relation::Parallel
        } else {
            Relation::Perpendicular
        };
        Some(Construction::<kinds::Direction> {
            inputs: vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation,
                }),
                reference: Some(InputReference::Picks(unread(reference, &anchor))),
                value: None,
                reversed: None,
            }],
            after: if reversed {
                vec![cadmpeg_ir::design::construction::PostStep::Flip(flag(
                    feature, parameters, "Reversed", true,
                ))]
            } else {
                Vec::new()
            },
            solution: None,
            mode: None,
            resolved: direction,
            resolved_in: BTreeMap::new(),
        })
    };
    if partial_faces || partial_plane {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: draft references have no complete design projection",
            feature.id
        )));
    }
    let native_options = BTreeMap::new();
    Some(FeatureOperation::Draft(Box::new(Draft {
        sets: vec![DraftSet {
            faces: Some(faces),
            fixed: None,
            angle: angle.map(|value| {
                let stored = if reversed {
                    cadmpeg_ir::scalar::SlopeAngle::new(-value.get()).unwrap_or(value)
                } else {
                    value
                };
                DraftAngle::One(dimension(
                    feature,
                    parameters,
                    "Angle",
                    stored,
                    stored.get(),
                ))
            }),
        }],
        pull,
        neutral,
        parting: None,
        steps: None,
        native_options,
        source_settings: BTreeMap::new(),
    })))
}
