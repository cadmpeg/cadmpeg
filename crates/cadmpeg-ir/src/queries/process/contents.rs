// SPDX-License-Identifier: Apache-2.0
//! What one process record holds.
//!
//! A process record nests `Choice`s, process dimensions, selections, picks,
//! and constructions through some two hundred fields. The typed walk reaches
//! every one of them: a field added to a process type without a walk does not
//! compile.

use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::fmt;

use crate::design::dimension::ParamRef;
use crate::design::selection::{Anchor, PickContext, Picked};
use crate::nodes::{Held, Look, Nodes};
use crate::process::state::ProcessStateOf;
use crate::queries::process::{OwnerKey, ProcessRecords};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct At(pub Vec<String>);

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for segment in &self.0 {
            write!(f, "/{segment}")?;
        }
        Ok(())
    }
}

pub struct ChoiceSite {
    pub at: At,
    pub has_value: bool,
    pub parameters: Vec<String>,
}

#[derive(Default)]
pub struct Found {
    pub choices: Vec<ChoiceSite>,
    pub references: Vec<(At, ParamRef)>,
    pub workpieces: Vec<(At, Option<u64>)>,
    pub unplaced: Vec<At>,
    pub anchors: Vec<(At, Anchor)>,
    pub contexts: Vec<(At, PickContext)>,
    pub picks: Vec<(At, Picked)>,
}

pub fn enclosing<'a, T>(rows: &'a [(At, T)]) -> impl Fn(&At) -> Option<&'a T> {
    let by_path: HashMap<&[String], &T> = rows
        .iter()
        .map(|(at, value)| (at.0.as_slice(), value))
        .collect();
    move |at| {
        (0..at.0.len())
            .rev()
            .find_map(|end| by_path.get(&at.0[..end]).copied())
    }
}

impl Found {
    pub fn anchored_picks(&self) -> impl Iterator<Item = (&At, &Anchor, &Picked)> {
        let anchors = enclosing(&self.anchors);
        self.picks.iter().filter_map(move |(at, pick)| {
            let anchor = anchors(at)?;
            Some((at, anchor, pick))
        })
    }

    pub fn holds_selection(&self) -> bool {
        !self.anchors.is_empty() || !self.workpieces.is_empty()
    }
}

pub struct Walked<'a> {
    pub arena: &'static str,
    pub id: &'a str,
    pub owner: OwnerKey<'a>,
    pub found: Found,
}

/// What each process record holds, in arena order.
pub fn walk_records<'a>(records: &ProcessRecords<'a>) -> Vec<Walked<'a>> {
    let process = &records.ir.process;
    let mut walked = Vec::new();
    let mut push = |arena, id, owner, found| {
        walked.push(Walked {
            arena,
            id,
            owner,
            found,
        });
    };
    for setup in &process.setups {
        let id = setup.id.as_str();
        push("setups", id, OwnerKey::Setup(id), contents(setup));
    }
    for operation in &process.operations {
        let id = operation.id.as_str();
        push(
            "operations",
            id,
            OwnerKey::Operation(id),
            contents(operation),
        );
    }
    for feature in &process.features {
        let id = feature.id.as_str();
        push("features", id, OwnerKey::Feature(id), contents(feature));
    }
    for group in &process.groups {
        let id = group.id.as_str();
        push("groups", id, OwnerKey::Group(id), contents(group));
    }
    for tool in &process.tools {
        let id = tool.id.as_str();
        push("tools", id, OwnerKey::Tool(id), contents(tool));
    }
    for preset in &process.presets {
        let id = preset.id.as_str();
        push("presets", id, OwnerKey::Preset(id), contents(preset));
    }
    for machine in &process.machines {
        let id = machine.id.as_str();
        push("machines", id, OwnerKey::Machine(id), contents(machine));
    }
    for program in &process.programs {
        let id = program.id.as_str();
        push("programs", id, OwnerKey::Program(id), contents(program));
    }
    for parameter in &process.parameters {
        let owner = OwnerKey::of(&parameter.owner);
        push(
            "parameters",
            parameter.id.as_str(),
            owner,
            contents(parameter),
        );
    }
    for toolpath in &process.toolpaths {
        let owner = OwnerKey::Operation(toolpath.operation.as_str());
        push("toolpaths", toolpath.id.as_str(), owner, contents(toolpath));
    }
    for state in &process.states {
        let owner = match &state.of {
            ProcessStateOf::Stock(setup) => OwnerKey::Setup(setup.as_str()),
            ProcessStateOf::After(operation) | ProcessStateOf::Removal(operation) => {
                OwnerKey::Operation(operation.as_str())
            }
        };
        push("states", state.id.as_str(), owner, contents(state));
    }
    walked
}

/// What `record` holds.
fn contents<T: Nodes>(record: &T) -> Found {
    let mut visitor = Contents::default();
    record.look(&mut visitor);
    visitor.found
}

#[derive(Default)]
struct Contents {
    at: Vec<String>,
    found: Found,
}

impl Look for Contents {
    fn node<T: Nodes>(&mut self, record: &T) -> bool {
        let record: &dyn Any = record;
        if let Some(reference) = record.downcast_ref::<ParamRef>() {
            self.found
                .references
                .push((At(self.at.clone()), reference.clone()));
        } else if let Some(context) = record.downcast_ref::<PickContext>() {
            self.found
                .contexts
                .push((At(self.at.clone()), context.clone()));
        } else if let Some(pick) = record.downcast_ref::<Picked>() {
            self.found.picks.push((At(self.at.clone()), pick.clone()));
        } else if let Some(anchor) = record.downcast_ref::<Anchor>() {
            // An anchor is the `at` of a selection: its place is the
            // selection's.
            if let Some((_, selection)) = self.at.split_last() {
                self.found
                    .anchors
                    .push((At(selection.to_vec()), anchor.clone()));
            }
        }
        true
    }

    fn choice<C: Held, P: Nodes + Ord>(&mut self, value: &C, parameters: &BTreeSet<P>) {
        self.found.choices.push(ChoiceSite {
            at: At(self.at.clone()),
            has_value: value.held(),
            parameters: parameters
                .iter()
                .filter_map(|parameter| parameter.key().map(str::to_owned))
                .collect(),
        });
    }

    fn workpiece(&mut self, workpiece: Option<u32>, selection: bool) {
        let at = At(self.at.clone());
        if selection && workpiece.is_none() {
            self.found.unplaced.push(at.clone());
        }
        self.found.workpieces.push((at, workpiece.map(u64::from)));
    }

    fn enter(&mut self, name: &dyn fmt::Display) {
        self.at.push(name.to_string());
    }

    fn leave(&mut self) {
        self.at.pop();
    }

    fn mark(&self) -> Vec<String> {
        self.at.clone()
    }

    fn resume(&mut self, way: Vec<String>) {
        self.at = way;
    }
}

#[cfg(test)]
mod tests;
