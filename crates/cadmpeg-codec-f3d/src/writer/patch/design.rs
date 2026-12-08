// SPDX-License-Identifier: Apache-2.0
//! The edits of a document's design since the decode of its source archive.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::edit_dropped;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::document::{CadIr, Design};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::schema::{ArenaRecord, EntityKind};
use serde::Serialize;
use serde_json::{Map, Value};

/// An edit of the design that the patch writes.
#[derive(Debug, PartialEq)]
pub(super) enum Edit<'a> {
    /// The expression text of the parameter's record.
    ParameterExpression(&'a DesignParameter),
    /// The cached value of the parameter's record.
    ParameterValue(&'a DesignParameter),
    /// The rows, the cells and the active row of the configuration tables.
    Configurations,
}

impl<'a> Edit<'a> {
    /// The parameter whose record the edit writes.
    pub(super) fn parameter(&self) -> Option<&'a DesignParameter> {
        match *self {
            Self::ParameterExpression(parameter) | Self::ParameterValue(parameter) => {
                Some(parameter)
            }
            Self::Configurations => None,
        }
    }
}

/// A record of the design whose edit no [`Edit`] states.
#[derive(Debug, PartialEq)]
pub(crate) struct Dropped {
    kind: EntityKind,
    /// The record, and the field that the edit changes.
    path: String,
}

impl std::fmt::Display for Dropped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.path)
    }
}

/// `export:edit.dropped` for each record of `dropped`.
pub(crate) fn dropped_losses(dropped: &[Dropped]) -> impl Iterator<Item = LossNote> + '_ {
    dropped
        .chunk_by(|left, right| left.kind == right.kind)
        .filter_map(|records| {
            edit_dropped(
                records.first()?.kind,
                "F3D",
                "keeps these fields as the source archive stores them, and holds no byte patch for their edits",
                records.iter().map(ToString::to_string),
            )
        })
}

/// The edits of the design of `after` since `before`, the decode of its
/// source archive, and the records whose edits no [`Edit`] states.
pub(super) fn edits<'a>(
    before: &CadIr,
    after: &'a CadIr,
) -> Result<(Vec<Edit<'a>>, Vec<Dropped>), CodecError> {
    let mut edits = parameter_edits(&before.design, &after.design);
    if by_id(&before.design.configurations) != by_id(&after.design.configurations)
        || active(&before.design) != active(&after.design)
    {
        edits.push(Edit::Configurations);
    }
    let mut dropped = unstated(&before.design, &after.design, &before.design)?;
    if !dropped.is_empty() {
        dropped = unstated(&before.design, &after.design, &derived(before, &edits))?;
    }
    Ok((edits, dropped))
}

/// The edits of the parameters of `after` since `before`.
pub(super) fn parameter_edits<'a>(before: &Design, after: &'a Design) -> Vec<Edit<'a>> {
    let stored = by_id(&before.parameters);
    let mut edits = Vec::new();
    for parameter in &after.parameters {
        let Some(before) = stored.get(parameter.record_identity()) else {
            continue;
        };
        if before.definition != parameter.definition {
            edits.push(Edit::ParameterExpression(parameter));
        }
        if parameter.value.is_some() && before.value != parameter.value {
            edits.push(Edit::ParameterValue(parameter));
        }
    }
    edits
}

/// The design of `before` with the caches and the states that the
/// expressions of `edits` derive.
fn derived(before: &CadIr, edits: &[Edit<'_>]) -> Design {
    let mut replay = before.clone();
    if let Ok(mut editor) = replay.edit(&Strictness::default()) {
        for edit in edits {
            let Edit::ParameterExpression(parameter) = edit else {
                continue;
            };
            if let ParameterDefinition::Expression(expression) = &parameter.definition {
                // An expression the editor refuses derives nothing.
                drop(editor.set_parameter_expression(&parameter.id, expression.clone()));
            }
        }
    }
    replay.design
}

/// The fields of the records of `after` that are neither as `before` nor as
/// `derived` states them, and that no [`Edit`] states.
fn unstated(before: &Design, after: &Design, derived: &Design) -> Result<Vec<Dropped>, CodecError> {
    let Design {
        scopes: _,
        containers: _,
        features: _,
        sketches: _,
        sketch_entities: _,
        sketch_constraints: _,
        spatial_sketches: _,
        spatial_sketch_entities: _,
        spatial_sketch_constraints: _,
        parameters: _,
        spreadsheets: _,
        sheet_metal_rules: _,
        programs: _,
        configurations: _,
        arrangements: _,
        publications: _,
        evaluations: _,
        names: _,
    } = after;
    let mut out = Vec::new();
    macro_rules! compare {
        ($arena:ident, $written:expr) => {
            unstated_fields(
                stringify!($arena),
                [&before.$arena, &after.$arena, &derived.$arena],
                $written,
                &mut out,
            )?
        };
    }
    compare!(scopes, |scope| {
        scope.active_configuration = None;
        for state in &mut scope.current {
            state.status = EvaluationStatus::Current;
        }
    });
    compare!(containers, |_| {});
    compare!(features, |_| {});
    compare!(sketches, |sketch| sketch.solve.status =
        EvaluationStatus::Current);
    compare!(sketch_entities, |_| {});
    compare!(sketch_constraints, |_| {});
    compare!(spatial_sketches, |sketch| sketch.solve.status =
        EvaluationStatus::Current);
    compare!(spatial_sketch_entities, |_| {});
    compare!(spatial_sketch_constraints, |_| {});
    compare!(parameters, |parameter| {
        parameter.definition = ParameterDefinition::Unset;
        parameter.value = None;
    });
    // No record stores the absence of a cached value.
    let [stored, replayed] = [before, derived].map(|design| by_id(&design.parameters));
    for parameter in after.parameters.iter().filter(|it| it.value.is_none()) {
        let id = parameter.record_identity();
        let cached = |records: &BTreeMap<&str, &DesignParameter>| {
            records.get(id).is_some_and(|record| {
                record.value.is_some() && record.definition == parameter.definition
            })
        };
        if cached(&stored) && cached(&replayed) {
            out.push(Dropped {
                kind: EntityKind::DesignParameter,
                path: format!("design.parameters[{id}].value"),
            });
        }
    }
    compare!(spreadsheets, |_| {});
    compare!(sheet_metal_rules, |_| {});
    compare!(programs, |_| {});
    compare!(arrangements, |_| {});
    compare!(publications, |_| {});
    compare!(evaluations, |evaluation| evaluation.status =
        EvaluationStatus::Current);
    if after.names != before.names && after.names != derived.names {
        out.push(Dropped {
            kind: EntityKind::DesignScope,
            path: "design.names".to_owned(),
        });
    }
    Ok(out)
}

/// [`unstated`] for the records of `arena`. `written` clears the fields that
/// an [`Edit`] states, and the status, which an edit derives.
fn unstated_fields<T: ArenaRecord + Clone + PartialEq + Serialize>(
    arena: &str,
    records: [&[T]; 3],
    written: impl Fn(&mut T),
    out: &mut Vec<Dropped>,
) -> Result<(), CodecError> {
    let [before, after, derived] = records.map(by_id);
    let fields = |record: Option<&&T>| -> Result<Map<String, Value>, CodecError> {
        let Some(record) = record else {
            return Ok(Map::new());
        };
        let mut record = (*record).clone();
        written(&mut record);
        match cadmpeg_core::serde_erase::to_json_value(&record) {
            Ok(Value::Object(fields)) => Ok(fields),
            Ok(_) => Err(CodecError::malformed("a design record is no JSON object")),
            Err(error) => Err(CodecError::malformed(format!(
                "a design record has no JSON form: {error}"
            ))),
        }
    };
    let mut drop = |path: String| {
        out.push(Dropped {
            kind: T::KIND,
            path,
        });
    };
    for id in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let [old, new, replayed] = [&before, &after, &derived].map(|records| records.get(id));
        if new == old || new == replayed {
            continue;
        }
        if new.is_none() || old.is_none() {
            drop(format!("design.{arena}[{id}]"));
            continue;
        }
        let [old, new, replayed] = [fields(old)?, fields(new)?, fields(replayed)?];
        for field in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
            let stated = new.get(field);
            if stated != old.get(field) && stated != replayed.get(field) {
                drop(format!("design.{arena}[{id}].{field}"));
            }
        }
    }
    Ok(())
}

fn by_id<T: ArenaRecord>(records: &[T]) -> BTreeMap<&str, &T> {
    records
        .iter()
        .map(|record| (record.record_identity(), record))
        .collect()
}

/// The active configuration of each scope.
fn active(design: &Design) -> BTreeMap<&str, Option<&cadmpeg_ir::design::ids::ConfigurationId>> {
    design
        .scopes
        .iter()
        .map(|scope| (scope.record_identity(), scope.active_configuration.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests;
