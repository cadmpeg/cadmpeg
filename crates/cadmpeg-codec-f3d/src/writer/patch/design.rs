// SPDX-License-Identifier: Apache-2.0
//! The edits of a document's design since the decode of its source archive.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::document::{CadIr, Design};
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_lower::edits::{replay_expressions, unwritten_edits, DesignEdit};

#[derive(Debug, PartialEq)]
pub(super) enum Edit<'a> {
    ParameterExpression(&'a DesignParameter),
    ParameterValue(&'a DesignParameter),
    Configurations,
}

impl<'a> Edit<'a> {
    pub(super) fn parameter(&self) -> Option<&'a DesignParameter> {
        match *self {
            Self::ParameterExpression(parameter) | Self::ParameterValue(parameter) => {
                Some(parameter)
            }
            Self::Configurations => None,
        }
    }

    fn states(&self, other: &DesignEdit) -> bool {
        let Some((arena, record)) = other.record() else {
            return false;
        };
        match self {
            Self::ParameterExpression(parameter) => {
                arena == PARAMETERS
                    && record == parameter.id.as_str()
                    && (other.is_below(".definition") || other.is_below(".value"))
            }
            Self::ParameterValue(parameter) => {
                arena == PARAMETERS && record == parameter.id.as_str() && other.is_below(".value")
            }
            Self::Configurations => {
                arena == "configurations"
                    || arena == "scopes" && other.is_below(".active_configuration")
            }
        }
    }
}

const PARAMETERS: &str = "parameters";

pub(super) fn edits<'a>(
    before: &CadIr,
    after: &'a CadIr,
) -> Result<(Vec<Edit<'a>>, Vec<DesignEdit>), CodecError> {
    let mut edits = parameter_edits(&before.design, &after.design);
    if by_id(&before.design.configurations) != by_id(&after.design.configurations)
        || active(&before.design) != active(&after.design)
    {
        edits.push(Edit::Configurations);
    }
    let expressions = edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::ParameterExpression(parameter) => match &parameter.definition {
                ParameterDefinition::Expression(expression) => {
                    Some((parameter.id.clone(), expression.clone()))
                }
                _ => None,
            },
            Edit::ParameterValue(_) | Edit::Configurations => None,
        })
        .collect::<Vec<_>>();
    let (replayed, refused) = if expressions.is_empty() {
        (None, Vec::new())
    } else {
        let mut replayed = before.clone();
        let refused = replay_expressions(&mut replayed, expressions)?;
        (Some(replayed.design), refused)
    };
    let refused = refused
        .into_iter()
        .map(|(id, why)| DesignEdit::refused(PARAMETERS, id.as_str(), "", why.to_string()))
        .collect::<Vec<_>>();
    edits.retain(|edit| {
        edit.parameter()
            .is_none_or(|it| !leaves_out(&refused, &it.id))
    });
    let mut dropped = unwritten_edits(
        &after.design,
        &before.design,
        replayed.as_ref().unwrap_or(&before.design),
        refused,
    )?;
    dropped.retain(|edit| !edits.iter().any(|written| written.states(edit)));
    Ok((edits, dropped))
}

pub(super) fn leaves_out(dropped: &[DesignEdit], parameter: &ParameterId) -> bool {
    let whole = DesignEdit::refused(PARAMETERS, parameter.as_str(), "", "");
    dropped.iter().any(|edit| whole.is_part_of(edit))
}

pub(super) fn parameter_edits<'a>(before: &Design, after: &'a Design) -> Vec<Edit<'a>> {
    let stored = by_id(&before.parameters);
    let edited = by_id(&after.parameters);
    let mut edits = Vec::new();
    for parameter in after.parameters.iter().filter(|parameter| {
        edited
            .get(parameter.record_identity())
            .is_some_and(|first| std::ptr::eq(*first, *parameter))
    }) {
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

/// The records by identity. The first record of a repeated identity wins, as
/// in the diff.
fn by_id<T: ArenaRecord>(records: &[T]) -> BTreeMap<&str, &T> {
    records
        .iter()
        .rev()
        .map(|record| (record.record_identity(), record))
        .collect()
}

fn active(design: &Design) -> BTreeMap<&str, Option<&cadmpeg_ir::design::ids::ConfigurationId>> {
    design
        .scopes
        .iter()
        .map(|scope| (scope.record_identity(), scope.active_configuration.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests;
