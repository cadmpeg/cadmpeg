// SPDX-License-Identifier: Apache-2.0
//! The fields whose values other stored facts show than the record of the
//! field (§5.8).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, Annotations};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::selection::{PickTarget, SelectionRule};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::Exactness;
use serde_json::Value;

use super::read;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupSelection,
};

/// The exactness of one field of a feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mark {
    pub(crate) feature: FeatureId,
    /// The path of the field in the operation of the feature.
    pub(crate) field: String,
    pub(crate) exactness: Exactness,
}

/// State `marks` in `annotations`.
pub(crate) fn annotate(annotations: &mut Annotations, marks: Vec<Mark>) -> Result<(), CodecError> {
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    for mark in marks {
        let field = format!("definition.operation.{}", mark.field);
        builder.field_exactness(&mark.feature, field, mark.exactness)?;
    }
    *annotations = builder.build();
    Ok(())
}

/// What an operation states of the entities that the groups of its scope
/// select.
#[derive(Default)]
pub(super) struct Selected {
    pub(super) marks: Vec<(String, Exactness)>,
    /// Whether the operation names members of a group whose members select
    /// more together than each on its own, and does not state that set.
    pub(super) omitted: bool,
}

/// What `operation` states of the entities that `groups` select.
pub(super) fn selected(
    operation: &FeatureOperation,
    groups: &[&DesignConstructionOperandGroup],
) -> Result<Selected, CodecError> {
    let mut walk = Walk {
        members: BTreeMap::new(),
        rule: to_value(SelectionRule::Native(read::operand_group()))
            .map_err(CodecError::malformed)?,
        stated: BTreeSet::new(),
        named: BTreeSet::new(),
        marks: Vec::new(),
    };
    for (group, selected) in groups
        .iter()
        .filter_map(|group| Some((*group, group.selected.as_ref()?)))
    {
        for member in group.members() {
            let name = read::named(PickTarget::Native { within: None }, member.value).native;
            let name = to_value(name).map_err(CodecError::malformed)?;
            walk.members
                .insert(name.to_string(), (group.record_index, selected));
        }
    }
    if walk.members.is_empty() {
        return Ok(Selected::default());
    }
    walk.visit(&to_value(operation).map_err(CodecError::malformed)?, "");
    Ok(Selected {
        omitted: walk.named.difference(&walk.stated).next().is_some(),
        marks: walk.marks,
    })
}

struct Walk<'a> {
    /// The group of each member, by its serialized name.
    members: BTreeMap<String, (u32, &'a DesignGroupSelection)>,
    /// The rule of the members of a group, serialized.
    rule: Value,
    /// The groups whose set the operation states.
    stated: BTreeSet<u32>,
    /// The groups whose members select more together, of which the operation
    /// names a member.
    named: BTreeSet<u32>,
    marks: Vec<(String, Exactness)>,
}

impl<'a> Walk<'a> {
    fn group(&self, pick: &Value) -> Option<(u32, &'a DesignGroupSelection)> {
        self.members.get(&pick.get("native")?.to_string()).copied()
    }

    fn visit(&mut self, value: &Value, path: &str) {
        if let Some((record, selected)) = self.group(value) {
            if read::selects_together(selected) {
                self.named.insert(record);
            }
            if selected.inferred && value.get("witness").is_some() {
                self.marks
                    .push((format!("{path}.witness"), Exactness::Inferred));
            }
        }
        let seed = value
            .pointer("/terms/0")
            .filter(|term| term.get("rule") == Some(&self.rule))
            .and_then(|term| self.group(term.pointer("/seeds/0")?));
        if let (Some((record, selected)), Some(_)) = (seed, value.get("resolved")) {
            let exactness = if selected.inferred {
                Exactness::Inferred
            } else {
                Exactness::Derived
            };
            self.stated.insert(record);
            self.marks.push((format!("{path}.resolved"), exactness));
        }
        let mut within = |key: &str, value: &Value| {
            let separator = if path.is_empty() { "" } else { "." };
            self.visit(value, &format!("{path}{separator}{key}"));
        };
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    within(key, value);
                }
            }
            Value::Array(items) => {
                for (index, value) in items.iter().enumerate() {
                    within(&index.to_string(), value);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
