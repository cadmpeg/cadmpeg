// SPDX-License-Identifier: Apache-2.0
//! Model-class records that reference the design class, and the model
//! without those references (§2.1).

use super::{ArenaName, Model};
use crate::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use crate::declared_measures::DeclaredTarget;
use crate::physics::solver::{SolverTarget, SolverValue};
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

macro_rules! for_each_design_ref_arena {
    ($mode:ident, $model:ident, $record:ident, $visit:ident) => {{
        $visit!("appearance_bindings", $model.appearance_bindings, |$record| {
            $mode!(@target $record.target)
        });
        $visit!("attributes", $model.attributes, |$record| {
            $mode!(@attribute $record)
        });
        $visit!("pmi", $model.pmi, |$record| {
            $mode!(@pmi $record)
        });
        $visit!("presentation_layers", $model.presentation_layers, |$record| {
            $mode!(@layer $record)
        });
        $visit!("mass_properties", $model.mass_properties, |$record| {
            $mode!(@target $record.target)
        });
        $visit!("rigid_bodies", $model.rigid_bodies, |$record| {
            $mode!(@target $record.target)
        });
        $visit!("colliders", $model.colliders, |$record| {
            $mode!(@target $record.target)
        });
        $visit!("articulations", $model.articulations, |$record| {
            $mode!(@target $record.root)
        });
        $visit!("solver_settings", $model.solver_settings, |$record| {
            $mode!(@solver $record)
        });
        $visit!("tessellations", $model.tessellations, |$record| {
            $mode!(@tessellation $record)
        });
        $visit!("declared_measures", $model.declared_measures, |$record| {
            $mode!(@declared_measure $record)
        });
        $visit!("drawings", $model.drawings, |$record| {
            $mode!(@drawing $record)
        });
        $visit!("product_definitions", $model.product_definitions, |$record| {
            $mode!(@product_definition $record)
        });
    }};
}

macro_rules! check_mode {
    (@target $t:expr) => { $t.reads_design() };
    (@attribute $r:expr) => { attribute_reads_design($r) };
    (@pmi $r:expr) => {
        $r.targets.iter().any(pmi_target_reads_design)
            || pmi_definition_reads_design(&$r.definition)
    };
    (@layer $r:expr) => { $r.items.iter().any(InstanceTarget::reads_design) };
    (@solver $r:expr) => {
        solver_target_reads_design(&$r.target)
            || $r.values.values().any(|value| {
                matches!(value, SolverValue::Targets { targets }
                    if targets.iter().any(solver_target_reads_design))
            })
    };
    (@tessellation $r:expr) => { $r.state.is_some() };
    (@declared_measure $r:expr) => { matches!($r.target, DeclaredTarget::State(_)) };
    (@drawing $r:expr) => { $r.shows().iter().any(pmi_target_reads_design) };
    (@product_definition $r:expr) => {
        $r.representations
            .iter()
            .flatten()
            .filter_map(|representation| representation.content.as_ref())
            .any(|content| {
                matches!(content, RepresentationContent::Listed(listed)
                    if !listed.features.is_empty())
            })
    };
}

macro_rules! strip_mode {
    (@target $t:expr) => {
        kept_if(target(&mut $t))
    };
    (@attribute $r:expr) => {
        attribute($r)
    };
    (@pmi $r:expr) => {
        kept_if(scrub_pmi($r))
    };
    (@layer $r:expr) => {{
        let mut changed = false;
        $r.each_item_mut(|item| changed |= target(item));
        kept_if(changed)
    }};
    (@solver $r:expr) => {{
        if matches!($r.target.entity, SolverTarget::Joint { .. }) {
            Fate::LeftOut
        } else {
            let mut changed = target(&mut $r.target);
            for value in $r.values.values_mut() {
                if let SolverValue::Targets { targets: listed } = value {
                    let before = listed.len();
                    listed.retain(|listed| !matches!(listed.entity, SolverTarget::Joint { .. }));
                    changed |= listed.len() != before;
                    changed |= targets(listed);
                }
            }
            kept_if(changed)
        }
    }};
    (@tessellation $r:expr) => {
        kept_if($r.state.take().is_some())
    };
    (@declared_measure $r:expr) => {{
        let state = matches!($r.target, DeclaredTarget::State(_));
        if state {
            $r.target = DeclaredTarget::Unresolved;
        }
        kept_if(state)
    }};
    (@drawing $r:expr) => {{
        match $r.shows_mut() {
            None => Fate::Untouched,
            Some(shows) => {
                let dropped = drop_features(shows);
                let cleared = targets(shows);
                if dropped {
                    $r.unstated = Some(crate::topology::Unstated::Members);
                }
                kept_if(dropped || cleared)
            }
        }
    }};
    (@product_definition $r:expr) => {{
        let mut changed = false;
        for representation in $r.representations.iter_mut().flatten() {
            if let Some(RepresentationContent::Listed(listed)) = &mut representation.content {
                changed |= !listed.features.is_empty();
                listed.features.clear();
            }
        }
        kept_if(changed)
    }};
}

pub(super) fn holders(model: &Model) -> Vec<(ArenaName, Vec<&str>)> {
    let mut out = Vec::new();
    macro_rules! push_arena {
        ($name:literal, $arena:expr, |$rec:ident| $pred:expr) => {
            if let Some(arena) = ArenaName::parse($name) {
                out.push((arena, reading(&$arena, |$rec| $pred)));
            }
        };
    }
    for_each_design_ref_arena!(check_mode, model, record, push_arena);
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
        ($name:literal, $arena:expr, |$rec:ident| $action:expr) => {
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
    for_each_design_ref_arena!(strip_mode, model, record, strip_arena);
    (kept, left_out)
}

fn reading<T: ArenaRecord>(records: &[T], reads: impl Fn(&T) -> bool) -> Vec<&str> {
    records
        .iter()
        .filter(|record| reads(*record))
        .map(ArenaRecord::record_identity)
        .collect()
}

fn solver_target_reads_design(target: &InstanceTarget<SolverTarget>) -> bool {
    target.reads_design() || matches!(target.entity, SolverTarget::Joint { .. })
}

fn attribute_reads_design(attribute: &SourceAttribute) -> bool {
    attribute.target.reads_design()
        || matches!(
            attribute.target.entity,
            AttributeTarget::Configuration(_)
                | AttributeTarget::Feature(_)
                | AttributeTarget::Sketch(_)
                | AttributeTarget::Parameter(_)
        )
        || attribute
            .values
            .iter()
            .flatten()
            .any(|value| matches!(value, AttributeValue::Parameter(_)))
}

fn pmi_target_reads_design(target: &InstanceTarget<PmiTarget>) -> bool {
    target.reads_design() || matches!(target.entity, PmiTarget::Feature { .. })
}

fn pmi_definition_reads_design(definition: &PmiDefinition) -> bool {
    match definition {
        PmiDefinition::DatumTarget { basis, .. } => basis.iter().any(pmi_target_reads_design),
        PmiDefinition::GeometricTolerance { zones, .. } => zones
            .iter()
            .flat_map(|zone| &zone.projections)
            .flat_map(crate::pmi::zones::ToleranceProjection::targets)
            .any(pmi_target_reads_design),
        PmiDefinition::Dimension(dimension) => match &dimension.dimension {
            PmiDimensionKind::CurveLength { path } => path.iter().any(pmi_target_reads_design),
            _ => false,
        },
        PmiDefinition::Datum { .. }
        | PmiDefinition::DatumSystem { .. }
        | PmiDefinition::Note { .. }
        | PmiDefinition::Presentation(_) => false,
    }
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
    let mut changed = target.state.take().is_some();
    for step in target.path.iter_mut().flat_map(|path| path.0.iter_mut()) {
        if matches!(
            step.configuration,
            Some(crate::design::refs::ConfigurationRef::Local(_))
        ) {
            step.configuration = None;
            changed = true;
        }
    }
    changed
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
