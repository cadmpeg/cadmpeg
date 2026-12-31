// SPDX-License-Identifier: Apache-2.0
//! Targets proved from the ordered construction program and the number of
//! solids that the file saves.

use std::collections::HashMap;

use cadmpeg_core::body_count::{single_body_before, BodyEffect};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{
    Heal, Kept, Pattern, PatternSeeds, SplitMode, TransformBodies, TransformMode, TransformStep,
};
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchEntity};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, ProfileRef, SheetOutput, SolidOutput, Solidify,
    Targets,
};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SldprtLossCode;

const OUTPUT: &str = "definition.operation.value.output.boolean.targets";
const RIB: &str = "definition.operation.value.boolean.targets";
const HOLE: &str = "definition.operation.value.targets";

/// States the target of each Boolean feature and hole of `features` whose
/// input is one solid. `features` are the built steps in order, and
/// `saved_solids` is the number of solids after the last of them, or `None`
/// where that number is unread, which leaves each target as it is. Returns the
/// loss notes of the targets that it states, and adds their fields to
/// `inferred`.
pub(super) fn project(
    features: &mut [Feature],
    saved_solids: Option<usize>,
    sketches: &[Sketch],
    entities: &[SketchEntity<Planar>],
    inferred: &mut Vec<(FeatureId, &'static str)>,
) -> Vec<LossNote> {
    let mut notes = Vec::new();
    if saved_solids.is_none() {
        return notes;
    }
    let effects = effects(features, |profile, nesting| {
        one_region(profile, nesting, sketches, entities)
    });
    for (feature, single) in features
        .iter_mut()
        .zip(single_body_before(&effects, saved_solids))
    {
        if !single || feature.suppressed.is_none() {
            continue;
        }
        let (targets, field) = match &mut feature.definition.operation {
            FeatureOperation::Extrude(op) => (boolean_targets(&mut op.output.boolean), OUTPUT),
            FeatureOperation::Revolve(op) => (boolean_targets(&mut op.output.boolean), OUTPUT),
            FeatureOperation::Sweep(op) => (boolean_targets(&mut op.output.boolean), OUTPUT),
            FeatureOperation::HelicalSweep(op) => (boolean_targets(&mut op.output.boolean), OUTPUT),
            FeatureOperation::Loft(op) => (boolean_targets(&mut op.output.boolean), OUTPUT),
            FeatureOperation::Rib(op) => (boolean_targets(&mut op.boolean), RIB),
            FeatureOperation::Hole(op) => (Some(&mut op.targets), HOLE),
            _ => continue,
        };
        if targets.is_some_and(resolve) {
            notes.push(
                SldprtLossCode::DesignBodyTargetAssumed
                    .note(format!(
                "{}: the target of the feature is not read. Assumed: the feature targets the one \
                 solid that the effects of the built steps and the number of solids in the file \
                 leave before it",
                feature.id
            ))
                    .with_entity(feature.id.as_str()),
            );
            inferred.push((feature.id.clone(), field));
        }
    }
    notes
}

fn boolean_targets(boolean: &mut Option<Boolean>) -> Option<&mut Option<Targets>> {
    match boolean {
        Some(Boolean::Apply { targets, .. }) => Some(targets),
        _ => None,
    }
}

/// Whether `targets` was an unread target and is every input body now.
fn resolve(targets: &mut Option<Targets>) -> bool {
    let Some(Targets::Selected(selection)) = targets else {
        return false;
    };
    if selection.at != Anchor::Input {
        return false;
    }
    let unresolved = match &selection.picks {
        Picks::Unread => true,
        Picks::Named(picks) => matches!(
            picks.as_slice(),
            [pick] if matches!(pick.target, PickTarget::Native { within: None })
                && pick.resolved.is_none()
                && pick.resolution.is_none()
        ),
        Picks::Rule { .. } => false,
    };
    if unresolved {
        *targets = Some(Targets::All);
    }
    unresolved
}

/// Whether `profile` is one region of one sketch, so that its sweep is one
/// solid.
fn one_region(
    profile: &ProfileRef,
    nesting: Option<LoopNesting>,
    sketches: &[Sketch],
    entities: &[SketchEntity<Planar>],
) -> bool {
    let Picks::Named(picks) = &profile.picks else {
        return false;
    };
    let [Picked {
        target:
            PickTarget::Sketch(id)
            | PickTarget::SketchRegion { sketch: id, .. }
            | PickTarget::SketchLoopRegion { sketch: id, .. },
        ..
    }] = picks.as_slice()
    else {
        return false;
    };
    let Some(sketch) = sketches.iter().find(|sketch| sketch.id == *id) else {
        return false;
    };
    let Ok(arrangement) = Arrangement::new(entities, id) else {
        return false;
    };
    let (Ok(regions), Ok(faces)) = (
        arrangement.taken_as_alternate(profile, sketch, nesting),
        arrangement.faces(),
    ) else {
        return false;
    };
    matches!(regions.as_slice(), [region]
        if region.iter().all(|face| faces.faces().get(*face).is_some_and(|face| !face.pinched)))
}

/// The effect of each of `features` on the number of solids. `one_region`
/// says whether a profile is one region.
fn effects(
    features: &[Feature],
    one_region: impl Fn(&ProfileRef, Option<LoopNesting>) -> bool,
) -> Vec<BodyEffect> {
    let mut built = HashMap::new();
    features
        .iter()
        .map(|feature| {
            let operation = &feature.definition.operation;
            let active = match operation {
                FeatureOperation::Extrude(op) => {
                    swept_effect(&op.output, || one_region(&op.profile, op.loops))
                }
                FeatureOperation::Revolve(op) => {
                    swept_effect(&op.output, || one_region(&op.profile, op.loops))
                }
                FeatureOperation::Pattern(pattern) if !operation.cannot_change_state() => {
                    pattern_effect(pattern, &built)
                }
                _ => operation_effect(operation),
            };
            let effect = match feature.suppressed {
                _ if active == BodyEffect::None => BodyEffect::None,
                Some(Dimension::Literal(true)) => BodyEffect::None,
                Some(Dimension::Literal(false)) => active,
                _ => BodyEffect::Unknown,
            };
            built.insert(&feature.id, effect);
            effect
        })
        .collect()
}

/// The effect of an operation that names no other feature and whose profile
/// does not decide it.
fn operation_effect(operation: &FeatureOperation) -> BodyEffect {
    if operation.cannot_change_state() {
        return BodyEffect::None;
    }
    match operation {
        FeatureOperation::Native {
            marker: Some(_), ..
        }
        | FeatureOperation::Curve(_)
        | FeatureOperation::Extend(_) => BodyEffect::None,
        FeatureOperation::Fillet(_)
        | FeatureOperation::Chamfer(_)
        | FeatureOperation::Draft(_)
        | FeatureOperation::MoveFaces(_)
        | FeatureOperation::Flex(_) => BodyEffect::InPlace,
        // Each acts on the one solid it is on, which stays, in one or more
        // pieces.
        FeatureOperation::Shell(_)
        | FeatureOperation::Hole(_)
        | FeatureOperation::Dome(_)
        | FeatureOperation::Emboss(_)
        | FeatureOperation::ReplaceFaces(_) => BodyEffect::MaySplit,
        FeatureOperation::Thread(op) => match op.spec.modeled {
            Some(Dimension::Literal(false)) => BodyEffect::None,
            _ => BodyEffect::MaySplit,
        },
        FeatureOperation::DeleteFaces(op) => match op.heal {
            Some(Heal::Extend | Heal::Fill { .. }) => BodyEffect::MaySplit,
            _ => BodyEffect::Unknown,
        },
        FeatureOperation::Sweep(op) => output_effect(&op.output),
        FeatureOperation::HelicalSweep(op) => output_effect(&op.output),
        FeatureOperation::Loft(op) => output_effect(&op.output),
        FeatureOperation::Primitive(op) => output_effect(&op.output),
        FeatureOperation::ImplicitSweep(op) => output_effect(&op.output),
        FeatureOperation::Rib(op) => boolean_effect(op.boolean.as_ref()),
        FeatureOperation::Thicken(op) => boolean_effect(op.boolean.as_ref()),
        FeatureOperation::Patch(op) => sheet_effect(&op.output),
        FeatureOperation::Knit(op) => sheet_effect(&op.output),
        FeatureOperation::TransformBodies(op) => transform_effect(op),
        FeatureOperation::Combine(_) | FeatureOperation::DeleteBodies(_) => {
            BodyEffect::MayMergeOrRemove
        }
        FeatureOperation::Split(op) => match &op.mode {
            SplitMode::ByTools {
                kept: Some(Kept::All { .. }),
                ..
            } => BodyEffect::MaySplit,
            _ => BodyEffect::Unknown,
        },
        FeatureOperation::SheetMetal(op) => sheet_metal_effect(&op.kind),
        FeatureOperation::Unresolved { family, .. } => family_effect(*family),
        _ => BodyEffect::Unknown,
    }
}

/// The effect that every operation of `family` has.
fn family_effect(family: OperationFamily) -> BodyEffect {
    match family {
        OperationFamily::Curve | OperationFamily::Extend => BodyEffect::None,
        OperationFamily::Fillet
        | OperationFamily::Chamfer
        | OperationFamily::Draft
        | OperationFamily::MoveFaces
        | OperationFamily::Flex => BodyEffect::InPlace,
        OperationFamily::Shell
        | OperationFamily::Hole
        | OperationFamily::Dome
        | OperationFamily::Emboss
        | OperationFamily::Thread
        | OperationFamily::ReplaceFaces => BodyEffect::MaySplit,
        OperationFamily::Combine | OperationFamily::DeleteBodies => BodyEffect::MayMergeOrRemove,
        _ => BodyEffect::Unknown,
    }
}

/// The effect of a sweep of a profile, which `one_region` says is one region.
fn swept_effect(output: &SolidOutput, one_region: impl FnOnce() -> bool) -> BodyEffect {
    match output_effect(output) {
        BodyEffect::AddSome if one_region() => BodyEffect::Add,
        effect => effect,
    }
}

fn output_effect(output: &SolidOutput) -> BodyEffect {
    match (&output.body, &output.boolean) {
        (Some(BodyForm::Solid | BodyForm::Thin(_)), boolean) => boolean_effect(boolean.as_ref()),
        (Some(BodyForm::Sheet), Some(Boolean::NewBody)) => BodyEffect::None,
        (Some(BodyForm::Sheet), _) => BodyEffect::Unknown,
        // The form of the result is unread, but only a solid cuts.
        (
            None,
            Some(Boolean::Apply {
                op: BooleanOp::Cut, ..
            }),
        ) => BodyEffect::MaySplit,
        (None, _) => BodyEffect::Unknown,
    }
}

/// The effect of a solid result. The number of solids that a new body adds
/// is the number of regions of its profile.
fn boolean_effect(boolean: Option<&Boolean>) -> BodyEffect {
    match boolean {
        Some(Boolean::NewBody) => BodyEffect::AddSome,
        Some(Boolean::Apply {
            op: BooleanOp::Cut, ..
        }) => BodyEffect::MaySplit,
        Some(Boolean::Apply { .. }) => BodyEffect::MayMergeOrRemove,
        None => BodyEffect::Unknown,
    }
}

fn sheet_effect(output: &SheetOutput) -> BodyEffect {
    match (&output.solid, &output.boolean) {
        (Some(Solidify::Sheet), Some(Boolean::NewBody)) => BodyEffect::None,
        _ => BodyEffect::Unknown,
    }
}

fn transform_effect(op: &TransformBodies) -> BodyEffect {
    let scales = !op.transformation.steps.is_empty()
        && op
            .transformation
            .steps
            .iter()
            .all(|step| matches!(step, TransformStep::Scale { .. }));
    match op.mode {
        Some(TransformMode::Move) => BodyEffect::InPlace,
        None if scales => BodyEffect::InPlace,
        _ => BodyEffect::Unknown,
    }
}

/// A wall or a flange that states no edge it bends from can be a body of its
/// own or join bodies, and the operation states no Boolean.
fn sheet_metal_effect(kind: &SheetMetalKind) -> BodyEffect {
    match kind {
        SheetMetalKind::ApplyRule { .. } | SheetMetalKind::FlatPattern { .. } => BodyEffect::None,
        SheetMetalKind::Flange(_)
        | SheetMetalKind::Hem(_)
        | SheetMetalKind::ContourFlange { edges: Some(_), .. }
        | SheetMetalKind::Bend { .. }
        | SheetMetalKind::BreakCorner { .. }
        | SheetMetalKind::CornerSeam { .. }
        | SheetMetalKind::ExtendWall { .. }
        | SheetMetalKind::Unfold { .. }
        | SheetMetalKind::Refold { .. } => BodyEffect::InPlace,
        SheetMetalKind::Rip(_)
        | SheetMetalKind::ExtrudedHole { .. }
        | SheetMetalKind::Stamp { .. } => BodyEffect::MaySplit,
        _ => BodyEffect::Unknown,
    }
}

/// The effect of a pattern or a mirror: that of its seed features, whose
/// effects `built` holds.
fn pattern_effect(pattern: &Pattern, built: &HashMap<&FeatureId, BodyEffect>) -> BodyEffect {
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        return BodyEffect::Unknown;
    };
    let Picks::Named(picks) = &features.picks else {
        return BodyEffect::Unknown;
    };
    let mut effect = BodyEffect::MaySplit;
    for pick in picks.as_slice() {
        let PickTarget::FeatureResult(seed) = &pick.target else {
            return BodyEffect::Unknown;
        };
        match built.get(seed) {
            Some(BodyEffect::InPlace | BodyEffect::MaySplit) => {}
            Some(BodyEffect::MayMergeOrRemove) => effect = BodyEffect::MayMergeOrRemove,
            _ => return BodyEffect::Unknown,
        }
    }
    effect
}

#[cfg(test)]
mod tests;
