// SPDX-License-Identifier: Apache-2.0
//! The native records that the neutral records of a document name in
//! `native_ref` (§3.1, Linkage).

use std::collections::HashSet;

use crate::design::feature::{FeatureOperation, StoredOrigin};
use crate::document::{Design, Model, Process};
use crate::ids::Identity;
use crate::index::FastBuildHasher;
use crate::process::setup::{ProgramStep, Step};
use crate::schema::ArenaRecord;

/// One `native_ref` of a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NativeRef<'a> {
    /// The arena of the record that holds the reference.
    pub(crate) arena: &'static str,
    /// The id of that record.
    pub(crate) owner: &'a str,
    /// The native record that it names.
    pub(crate) target: &'a Identity,
}

/// The ids of the native records that `model`, `design`, and `process` name
/// in `native_ref`. A document that omits its other native records keeps
/// these, since a `native_ref` resolves.
#[must_use]
pub fn targets<'a>(
    model: &'a Model,
    design: &'a Design,
    process: &'a Process,
) -> HashSet<&'a str, FastBuildHasher> {
    let mut targets = HashSet::default();
    let mut found = |named: NativeRef<'a>| {
        targets.insert(named.target.as_str());
    };
    of_model(model, &mut found);
    of_design(design, &mut found);
    of_process(process, &mut found);
    targets
}

/// Calls `$found` with the `native_ref` of each record of the arenas
/// `$arena` of `$home`.
macro_rules! arenas {
    ($home:ident, $found:ident; $($arena:ident),* $(,)?) => {$(
        for record in &$home.$arena {
            if let Some(target) = &record.native_ref {
                $found(NativeRef {
                    arena: stringify!($arena),
                    owner: ArenaRecord::record_identity(record),
                    target,
                });
            }
        }
    )*};
}

/// Calls `found` with each `native_ref` of `model`.
pub(crate) fn of_model<'a>(model: &'a Model, found: &mut dyn FnMut(NativeRef<'a>)) {
    arenas!(model, found;
        pmi,
        presentation_layers,
        product_definitions,
        occurrences,
        declared_measures,
        assets,
        appearance_bindings,
        drawings,
    );
}

/// Calls `found` with each `native_ref` of `design`, those of the current
/// states of a scope and of the link of a feature definition included.
pub(crate) fn of_design<'a>(design: &'a Design, found: &mut dyn FnMut(NativeRef<'a>)) {
    for scope in &design.scopes {
        for target in scope
            .current
            .iter()
            .filter_map(|state| state.native_ref.as_ref())
        {
            found(NativeRef {
                arena: "scopes",
                owner: scope.definition.as_str(),
                target,
            });
        }
    }
    for (owner, _, definition) in design.feature_definitions() {
        let link = match &definition.operation {
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => Some(&**link),
            FeatureOperation::Datum(datum) => datum.link.as_ref(),
            _ => None,
        };
        if let Some(target) = link.and_then(|link| link.native_ref.as_ref()) {
            found(NativeRef {
                arena: "features",
                owner,
                target,
            });
        }
    }
    arenas!(design, found;
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        parameters,
        spreadsheets,
        sheet_metal_rules,
        configurations,
        arrangements,
        evaluations,
    );
}

/// Calls `found` with each `native_ref` of `process`, those of the function
/// steps of a setup and of a program included.
pub(crate) fn of_process<'a>(process: &'a Process, found: &mut dyn FnMut(NativeRef<'a>)) {
    arenas!(process, found; setups, operations, tools, presets, programs);
    for setup in &process.setups {
        let mut pending: Vec<&Step> = setup.steps.iter().collect();
        while let Some(step) = pending.pop() {
            match step {
                Step::Function(function) => {
                    if let Some(target) = &function.native_ref {
                        found(NativeRef {
                            arena: "setups",
                            owner: setup.id.as_str(),
                            target,
                        });
                    }
                }
                Step::Folder { steps, .. } => pending.extend(steps),
                Step::Operation(_) => {}
            }
        }
    }
    for program in &process.programs {
        let mut pending: Vec<&ProgramStep> = program.steps.iter().collect();
        while let Some(step) = pending.pop() {
            match step {
                ProgramStep::Function(function) => {
                    if let Some(target) = &function.native_ref {
                        found(NativeRef {
                            arena: "programs",
                            owner: program.id.as_str(),
                            target,
                        });
                    }
                }
                ProgramStep::Group { steps, .. } => pending.extend(steps),
                ProgramStep::Setup(_) | ProgramStep::Operation(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
