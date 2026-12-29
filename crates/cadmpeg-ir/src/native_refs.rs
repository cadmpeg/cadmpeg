// SPDX-License-Identifier: Apache-2.0
//! The native records that the neutral records of a document name in
//! `native_ref` (§3.1, Linkage).
//!
//! The walks of a whole document read typed fields, so a decode without the
//! native store and a validation do not serialize the document. `of_record`
//! reads the serialization of one record, whose type its caller leaves open.

use std::collections::HashSet;

use crate::design::feature::{FeatureOperation, StoredOrigin};
use crate::document::{Design, Model, Process};
use crate::identity_hash::FastBuildHasher;
use crate::ids::Identity;
use crate::process::setup::{ProgramStep, Step};
use crate::schema::ArenaRecord;

mod record;

pub(crate) use record::{of_record, walk_all};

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
    let mut found = |_: &'a str, target: &'a Identity| {
        targets.insert(target.as_str());
    };
    of_model(model, &mut found);
    of_bindings(model, &mut found);
    of_design(design, &mut found);
    of_process(process, &mut |_: &'a str, target: &'a str| {
        targets.insert(target);
    });
    targets
}

/// Calls `$found` with the id and the `native_ref` of each record of the
/// arenas `$arena` of `$home`.
macro_rules! arenas {
    ($home:ident, $found:ident; $($arena:ident),* $(,)?) => {$(
        for record in &$home.$arena {
            if let Some(target) = &record.native_ref {
                $found(ArenaRecord::record_identity(record), target);
            }
        }
    )*};
}

#[doc(hidden)]
pub fn of_model<'a>(model: &'a Model, found: &mut dyn FnMut(&'a str, &'a Identity)) {
    arenas!(model, found;
        pmi,
        presentation_layers,
        product_definitions,
        occurrences,
        declared_measures,
        assets,
        drawings,
        saved_views,
    );
}

fn of_bindings<'a>(model: &'a Model, found: &mut dyn FnMut(&'a str, &'a Identity)) {
    arenas!(model, found; appearance_bindings);
}

#[doc(hidden)]
pub fn of_design<'a>(design: &'a Design, found: &mut dyn FnMut(&'a str, &'a Identity)) {
    for scope in &design.scopes {
        for target in scope
            .current
            .iter()
            .filter_map(|state| state.native_ref.as_ref())
        {
            found(scope.definition.as_str(), target);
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
            found(owner, target);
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
        welds,
        cable_routes,
        motion_studies,
        motion_traces,
        contact_sets,
        configuration_rules,
    );
}

#[doc(hidden)]
pub fn of_process<'a>(process: &'a Process, found: &mut dyn FnMut(&'a str, &'a str)) {
    let mut id_found = |owner: &'a str, target: &'a Identity| found(owner, target.as_str());
    arenas!(process, id_found; setups, operations, tools, presets, programs);
    for setup in &process.setups {
        let mut pending: Vec<&Step> = setup.steps.iter().rev().collect();
        while let Some(step) = pending.pop() {
            match step {
                Step::Function(function) => {
                    if let Some(target) = &function.native_ref {
                        id_found(setup.id.as_str(), target);
                    }
                }
                Step::Folder { steps, .. } => pending.extend(steps.iter().rev()),
                Step::Operation(_) => {}
            }
        }
    }
    for program in &process.programs {
        let mut pending: Vec<&ProgramStep> = program.steps.iter().rev().collect();
        while let Some(step) = pending.pop() {
            match step {
                ProgramStep::Function(function) => {
                    if let Some(target) = &function.native_ref {
                        id_found(program.id.as_str(), target);
                    }
                }
                ProgramStep::Group { steps, .. } => pending.extend(steps.iter().rev()),
                ProgramStep::Setup(_) | ProgramStep::Operation(_) => {}
            }
        }
    }
    for toolpath in &process.toolpaths {
        if let crate::process::toolpath::ToolpathContent::Native(record) = &toolpath.content {
            found(toolpath.id.as_str(), record.as_str());
        }
    }
}

#[cfg(test)]
mod tests;
