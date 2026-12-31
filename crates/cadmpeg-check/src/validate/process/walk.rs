// SPDX-License-Identifier: Apache-2.0
//! What one process record holds, found by writing its JSON.
//!
//! A process record nests `Choice`s, process dimensions, selections, picks,
//! and constructions through some two hundred fields. Writing the record's
//! JSON through the canonical walk reaches every one of them: a struct is
//! recognised by the name serde gives it, so a field added to a process type
//! is walked without a change here.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::fmt;

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::validate::json_walk::{walk_structs, Action, StructVisitor};
use cadmpeg_ir::design::dimension::ParamRef;
use cadmpeg_ir::design::selection::{Anchor, PickContext, Picked};
use cadmpeg_ir::hash::finite_json::CanonicalJsonError;
use cadmpeg_ir::process::state::ProcessStateOf;
use cadmpeg_ir::queries::process::{OwnerKey, ProcessRecords};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::validate) struct At(pub(super) Vec<String>);

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for segment in &self.0 {
            write!(f, "/{segment}")?;
        }
        Ok(())
    }
}

pub(super) struct ChoiceSite {
    pub(super) at: At,
    pub(super) has_value: bool,
    pub(super) parameters: Vec<String>,
}

#[derive(Default)]
pub(in crate::validate) struct Found {
    pub(super) choices: Vec<ChoiceSite>,
    pub(in crate::validate) references: Vec<(At, ParamRef)>,
    pub(super) workpieces: Vec<(At, Option<u64>)>,
    pub(super) unplaced: Vec<At>,
    pub(super) anchors: Vec<(At, Anchor)>,
    pub(super) contexts: Vec<(At, PickContext)>,
    pub(super) picks: Vec<(At, Picked)>,
}

pub(super) fn enclosing<'a, T>(rows: &'a [(At, T)]) -> impl Fn(&At) -> Option<&'a T> {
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
    pub(super) fn anchored_picks(&self) -> impl Iterator<Item = (&At, &Anchor, &Picked)> {
        let anchors = enclosing(&self.anchors);
        self.picks.iter().filter_map(move |(at, pick)| {
            let anchor = anchors(at)?;
            Some((at, anchor, pick))
        })
    }

    pub(super) fn holds_selection(&self) -> bool {
        !self.anchors.is_empty() || !self.workpieces.is_empty()
    }
}

pub(in crate::validate) struct Walked<'a> {
    pub(super) arena: &'static str,
    pub(super) id: &'a str,
    pub(super) owner: OwnerKey<'a>,
    pub(in crate::validate) found: Found,
}

pub(in crate::validate) fn walk_records<'a>(
    records: &ProcessRecords<'a>,
) -> Result<Vec<Walked<'a>>, CodecError> {
    let process = &records.ir.process;
    let mut walked = Vec::new();
    let mut push = |arena, id, owner, found: Result<Found, CanonicalJsonError>| {
        let found = found.map_err(|error| match error {
            CanonicalJsonError::Resource(error) => error,
            other => CodecError::InvalidInput(other.to_string()),
        })?;
        walked.push(Walked {
            arena,
            id,
            owner,
            found,
        });
        Ok::<(), CodecError>(())
    };
    for setup in &process.setups {
        let id = setup.id.as_str();
        push("setups", id, OwnerKey::Setup(id), walk(setup))?;
    }
    for operation in &process.operations {
        let id = operation.id.as_str();
        push("operations", id, OwnerKey::Operation(id), walk(operation))?;
    }
    for feature in &process.features {
        let id = feature.id.as_str();
        push("features", id, OwnerKey::Feature(id), walk(feature))?;
    }
    for group in &process.groups {
        let id = group.id.as_str();
        push("groups", id, OwnerKey::Group(id), walk(group))?;
    }
    for tool in &process.tools {
        let id = tool.id.as_str();
        push("tools", id, OwnerKey::Tool(id), walk(tool))?;
    }
    for preset in &process.presets {
        let id = preset.id.as_str();
        push("presets", id, OwnerKey::Preset(id), walk(preset))?;
    }
    for machine in &process.machines {
        let id = machine.id.as_str();
        push("machines", id, OwnerKey::Machine(id), walk(machine))?;
    }
    for program in &process.programs {
        let id = program.id.as_str();
        push("programs", id, OwnerKey::Program(id), walk(program))?;
    }
    for parameter in &process.parameters {
        let owner = OwnerKey::of(&parameter.owner);
        push("parameters", parameter.id.as_str(), owner, walk(parameter))?;
    }
    for toolpath in &process.toolpaths {
        let owner = OwnerKey::Operation(toolpath.operation.as_str());
        push("toolpaths", toolpath.id.as_str(), owner, walk(toolpath))?;
    }
    for state in &process.states {
        let owner = match &state.of {
            ProcessStateOf::Stock(setup) => OwnerKey::Setup(setup.as_str()),
            ProcessStateOf::After(operation) | ProcessStateOf::Removal(operation) => {
                OwnerKey::Operation(operation.as_str())
            }
        };
        push("states", state.id.as_str(), owner, walk(state))?;
    }
    Ok(walked)
}

pub(super) fn walk<T: Serialize + ?Sized>(record: &T) -> Result<Found, CanonicalJsonError> {
    let mut visitor = ProcessVisitor::default();
    walk_structs(record, false, &mut visitor)?;
    Ok(visitor.found)
}

#[derive(Default)]
struct ProcessVisitor {
    found: Found,
}

enum Capture {
    Choice,
    ParamRef,
    PickContext,
    WorkpieceSelection,
    Workpiece,
    Selection,
    Picked,
}

impl Capture {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "Choice" => Self::Choice,
            "ParamRef" => Self::ParamRef,
            "PickContext" => Self::PickContext,
            "WorkpieceSelection" => Self::WorkpieceSelection,
            "ProcessConstruction" | "ProfileGeometry" => Self::Workpiece,
            "Selection" => Self::Selection,
            "Picked" => Self::Picked,
            _ => return None,
        })
    }

    fn finish(self, at: At, mut members: Map<String, Value>, found: &mut Found) {
        match self {
            Self::Choice => found.choices.push(ChoiceSite {
                at,
                has_value: members.contains_key("value"),
                parameters: match members.remove("parameters") {
                    Some(Value::Array(items)) => items
                        .into_iter()
                        .filter_map(|item| match item {
                            Value::String(text) => Some(text),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                },
            }),
            Self::ParamRef => {
                if let Ok(reference) =
                    cadmpeg_core::serde_erase::from_json_value(&Value::Object(members))
                {
                    found.references.push((at, reference));
                }
            }
            Self::PickContext => {
                if let Ok(context) =
                    cadmpeg_core::serde_erase::from_json_value(&Value::Object(members))
                {
                    found.contexts.push((at, context));
                }
            }
            Self::Picked => {
                if let Ok(pick) = json::from_value(Value::Object(members)) {
                    found.picks.push((at, pick));
                }
            }
            Self::Selection => {
                if let Some(anchor) = members
                    .remove("at")
                    .and_then(|value| cadmpeg_core::serde_erase::from_json_value(&value).ok())
                {
                    found.anchors.push((at, anchor));
                }
            }
            Self::WorkpieceSelection | Self::Workpiece => {
                let workpiece = members.get("workpiece").and_then(Value::as_u64);
                if workpiece.is_none() && matches!(self, Self::WorkpieceSelection) {
                    found.unplaced.push(at.clone());
                }
                found.workpieces.push((at, workpiece));
            }
        }
    }
}

impl StructVisitor for ProcessVisitor {
    type Token = Capture;

    fn enter(&mut self, name: &'static str) -> Action<Self::Token> {
        match Capture::of(name) {
            Some(token) => Action::Capture {
                token,
                skip_children: false,
            },
            None => Action::Enter,
        }
    }

    fn finish(&mut self, token: Self::Token, path: Vec<String>, object: Map<String, Value>) {
        token.finish(At(path), object, &mut self.found);
    }
}

#[cfg(test)]
mod tests;
