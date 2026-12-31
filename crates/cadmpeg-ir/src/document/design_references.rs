// SPDX-License-Identifier: Apache-2.0
//! Model-class records that reference the design class, and the model
//! without those references (§2.1).

use super::{ArenaName, Model};
use crate::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use crate::declared_measures::DeclaredTarget;
use crate::drawings::Drawing;
use crate::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use crate::pmi::{PmiDefinition, PmiDimensionKind, PmiTarget};
use crate::products::RepresentationContent;
use crate::references::InstanceTarget;
use crate::schema::ArenaRecord;

/// What leaving the design class out of a document does to one model
/// record (§2.1).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Untouched,
    Kept,
    LeftOut,
}

/// Calls `$visit` with each model arena that can read the design class, and
/// with what leaving that class out does to one of its records. This is the
/// one list: a record reads the design where leaving it out changes it. An
/// arena whose records are large states that reading itself, so that none is
/// copied to find it.
macro_rules! for_each_design_ref_arena {
    ($model:ident, $visit:ident) => {{
        $visit!(
            "appearance_bindings",
            $model.appearance_bindings,
            |record| { kept_if(target(&mut record.target)) }
        );
        $visit!("attributes", $model.attributes, |record| attribute(record));
        $visit!("pmi", $model.pmi, |record| kept_if(scrub_pmi(record)));
        $visit!(
            "presentation_layers",
            $model.presentation_layers,
            |record| {
                let mut changed = false;
                record.each_item_mut(|item| changed |= target(item));
                kept_if(changed)
            }
        );
        $visit!("mass_properties", $model.mass_properties, |record| {
            kept_if(target(&mut record.target))
        });
        $visit!("rigid_bodies", $model.rigid_bodies, |record| {
            kept_if(target(&mut record.target))
        });
        $visit!("colliders", $model.colliders, |record| {
            kept_if(target(&mut record.target))
        });
        $visit!("articulations", $model.articulations, |record| {
            let held = record.joint.take().is_some();
            kept_if(target(&mut record.root) || held)
        });
        $visit!("solver_settings", $model.solver_settings, |record| solver(
            record
        ));
        $visit!(
            "tessellations",
            $model.tessellations,
            |record| kept_if(record.state.take().is_some()),
            reads record.state.is_some()
        );
        $visit!("declared_measures", $model.declared_measures, |record| {
            let state = matches!(record.target, DeclaredTarget::State(_));
            if state {
                record.target = DeclaredTarget::Unresolved;
            }
            kept_if(state)
        });
        $visit!("drawings", $model.drawings, |record| drawing(record));
        $visit!(
            "product_definitions",
            $model.product_definitions,
            |record| {
                let mut changed = false;
                for representation in record.representations.iter_mut().flatten() {
                    if let Some(RepresentationContent::Listed(listed)) = &mut representation.content
                    {
                        changed |= !listed.features.is_empty();
                        listed.features.clear();
                    }
                }
                kept_if(changed)
            }
        );
    }};
}

pub(super) fn holders(model: &Model) -> Vec<(ArenaName, Vec<&str>)> {
    let mut out = Vec::new();
    macro_rules! push_arena {
        ($name:literal, $arena:expr, |$rec:ident| $action:expr) => {
            if let Some(arena) = ArenaName::parse($name) {
                out.push((arena, reading(&$arena, |$rec| $action)));
            }
        };
        ($name:literal, $arena:expr, |$rec:ident| $action:expr, reads $read:expr) => {
            if let Some(arena) = ArenaName::parse($name) {
                let held = $arena.iter().filter(|$rec| $read);
                out.push((arena, held.map(ArenaRecord::record_identity).collect()));
            }
        };
    }
    for_each_design_ref_arena!(model, push_arena);
    out
}

/// The model without its references into the design class (§2.1): each such
/// reference is absent, and each record whose target is a design record (an
/// attribute on a configuration, a feature, a sketch, or a parameter, or a
/// solver setting on a joint) stays for the caller to leave out. Returns
/// the ids of the records it kept without a reference and the records it
/// leaves out.
pub(super) fn leave_out(model: &mut Model) -> (Vec<String>, Vec<(ArenaName, String)>) {
    let mut kept = Vec::new();
    let mut left_out = Vec::new();
    macro_rules! strip_arena {
        ($name:literal, $arena:expr, |$rec:ident| $action:expr $(, reads $read:expr)?) => {
            if let Some(arena) = ArenaName::parse($name) {
                for (id, fate) in fates(&mut $arena, |$rec| $action) {
                    match fate {
                        Fate::Untouched => {}
                        Fate::Kept => kept.push(id),
                        Fate::LeftOut => left_out.push((arena, id)),
                    }
                }
            }
        };
    }
    for_each_design_ref_arena!(model, strip_arena);
    (kept, left_out)
}

/// The ids of the records that `leave` changes, found on a copy of each.
fn reading<T: ArenaRecord + Clone>(
    records: &[T],
    mut leave: impl FnMut(&mut T) -> Fate,
) -> Vec<&str> {
    records
        .iter()
        .filter(|record| leave(&mut T::clone(record)) != Fate::Untouched)
        .map(ArenaRecord::record_identity)
        .collect()
}

fn fates<T: ArenaRecord>(
    records: &mut [T],
    mut leave: impl FnMut(&mut T) -> Fate,
) -> Vec<(String, Fate)> {
    records
        .iter_mut()
        .map(|record| {
            let fate = leave(record);
            (record.record_identity().to_owned(), fate)
        })
        .collect()
}

const fn kept_if(changed: bool) -> Fate {
    if changed {
        Fate::Kept
    } else {
        Fate::Untouched
    }
}

fn target<E>(target: &mut InstanceTarget<E>) -> bool {
    target.clear_design()
}

fn targets<E>(listed: &mut [InstanceTarget<E>]) -> bool {
    listed
        .iter_mut()
        .fold(false, |changed, listed| target(listed) | changed)
}

fn attribute(attribute: &mut SourceAttribute) -> Fate {
    if matches!(
        attribute.target.entity,
        AttributeTarget::Configuration(_)
            | AttributeTarget::Feature(_)
            | AttributeTarget::Sketch(_)
            | AttributeTarget::Parameter(_)
    ) {
        return Fate::LeftOut;
    }
    let mut changed = target(&mut attribute.target);
    for value in &mut attribute.values {
        if matches!(value, Some(AttributeValue::Parameter(_))) {
            *value = None;
            changed = true;
        }
    }
    kept_if(changed)
}

fn solver(settings: &mut SolverSettings) -> Fate {
    if matches!(settings.target.entity, SolverTarget::Joint { .. }) {
        return Fate::LeftOut;
    }
    let mut changed = target(&mut settings.target);
    for value in settings.values.values_mut() {
        if let SolverValue::Targets { targets: listed } = value {
            let before = listed.len();
            listed.retain(|listed| !matches!(listed.entity, SolverTarget::Joint { .. }));
            changed |= listed.len() != before;
            changed |= targets(listed);
        }
    }
    kept_if(changed)
}

fn drawing(drawing: &mut Drawing) -> Fate {
    let Some(shows) = drawing.shows_mut() else {
        return Fate::Untouched;
    };
    let dropped = drop_features(shows);
    let cleared = targets(shows);
    if dropped {
        drawing.unstated = Some(crate::topology::Unstated::Members);
    }
    kept_if(dropped || cleared)
}

fn scrub_pmi(annotation: &mut crate::pmi::PmiAnnotation) -> bool {
    let dropped = drop_features(&mut annotation.targets);
    let cleared = targets(&mut annotation.targets);
    let (path_dropped, definition) = scrub_pmi_definition(&mut annotation.definition);
    if dropped || path_dropped {
        annotation.unstated = Some(crate::topology::Unstated::Members);
    }
    if dropped {
        if let PmiDefinition::Dimension(dimension) = &mut annotation.definition {
            dimension.first_side = None;
        }
    }
    dropped || cleared || path_dropped || definition
}

fn drop_features(listed: &mut Vec<InstanceTarget<PmiTarget>>) -> bool {
    let before = listed.len();
    listed.retain(|target| !matches!(target.entity, PmiTarget::Feature { .. }));
    listed.len() != before
}

fn scrub_pmi_definition(definition: &mut PmiDefinition) -> (bool, bool) {
    match definition {
        PmiDefinition::DatumTarget { basis, .. } => {
            let dropped = drop_features(basis);
            (dropped, targets(basis))
        }
        PmiDefinition::GeometricTolerance { zones, .. } => {
            let mut dropped = false;
            let mut cleared = false;
            for zone in zones.iter_mut() {
                for projection in &mut zone.projections {
                    dropped |= drop_features(&mut projection.boundaries);
                    dropped |= drop_features(&mut projection.end);
                    cleared |= targets(&mut projection.boundaries);
                    cleared |= targets(&mut projection.end);
                }
            }
            (dropped, cleared)
        }
        PmiDefinition::Dimension(dimension) => match &mut dimension.dimension {
            PmiDimensionKind::CurveLength { path } => {
                let dropped = drop_features(path);
                (dropped, targets(path))
            }
            _ => (false, false),
        },
        PmiDefinition::Datum { .. }
        | PmiDefinition::DatumSystem { .. }
        | PmiDefinition::Note { .. }
        | PmiDefinition::Presentation(_) => (false, false),
    }
}
