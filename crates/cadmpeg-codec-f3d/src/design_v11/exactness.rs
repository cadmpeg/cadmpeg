// SPDX-License-Identifier: Apache-2.0
//! The fields whose values other stored facts show than the record of the
//! field (§5.8).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey, Annotations};
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::Exactness;
use serde_json::{Map, Value};

use super::read;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupSelection,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MarkOwner {
    Feature(FeatureId),
    SketchEntity(AnnotationKey),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mark {
    pub(crate) owner: MarkOwner,
    pub(crate) field: String,
    pub(crate) exactness: Exactness,
}

/// Drop the marks of `feature` on a witness or a resolution that its picks no
/// longer hold.
pub(super) fn drop_absent_pick_marks(
    feature: &Feature,
    marks: &mut Vec<Mark>,
) -> Result<(), CodecError> {
    let operation = to_value(&feature.definition.operation).map_err(CodecError::malformed)?;
    let owner = MarkOwner::Feature(feature.id.clone());
    marks.retain(|mark| {
        mark.owner != owner
            || !mark
                .field
                .split('.')
                .any(|part| matches!(part, "witness" | "resolved"))
            || operation
                .pointer(&format!("/{}", mark.field.replace('.', "/")))
                .is_some()
    });
    Ok(())
}

/// State `marks` in `annotations`, and the labels of the definitions
/// `chosen_names` that `ir` still holds as inferred.
pub(crate) fn annotate(
    ir: &cadmpeg_ir::CadIr,
    annotations: &mut Annotations,
    marks: Vec<Mark>,
    chosen_names: &BTreeSet<ProductDefinitionId>,
) -> Result<(), CodecError> {
    let stated = ir
        .design
        .sketches
        .iter()
        .map(|record| record.id.as_str())
        .chain(
            ir.design
                .sketch_entities
                .iter()
                .map(|record| record.id.as_str()),
        )
        .chain(
            ir.design
                .sketch_constraints
                .iter()
                .map(|record| record.id.as_str()),
        )
        .chain(
            ir.design
                .spatial_sketches
                .iter()
                .map(|record| record.id.as_str()),
        )
        .chain(
            ir.design
                .spatial_sketch_entities
                .iter()
                .map(|record| record.id.as_str()),
        )
        .chain(
            ir.design
                .spatial_sketch_constraints
                .iter()
                .map(|record| record.id.as_str()),
        )
        .collect::<BTreeSet<_>>();
    let omitted = annotations
        .provenance
        .iter()
        .filter(|(_, provenance)| {
            matches!(
                provenance.tag.as_deref(),
                Some("sketch" | "spatial_sketch" | "sketch_entity" | "sketch_constraint")
            )
        })
        .map(|(key, _)| key.owner().to_owned())
        .filter(|id| !stated.contains(id.as_str()))
        .collect::<BTreeSet<_>>();
    annotations.retain_entities(|id| !omitted.contains(id));
    let mut moved = Vec::new();
    for entity in &ir.design.sketch_entities {
        use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
        let prefix = match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Line { .. }) => Some("definition.value.value"),
            EntityDefinition::Defined {
                solved: Some(PlanarCurve::Line { .. }),
                ..
            } => Some("definition.value.solved.value"),
            _ => None,
        };
        if let Some(note) = annotations.exactness().get(entity.id.as_str()) {
            for end in ["start", "end"] {
                let old = format!("geometry.{end}");
                if let Some(exactness) = note.fields().get(old.as_str()) {
                    moved.push((
                        entity.id.clone(),
                        old,
                        prefix.map(|prefix| format!("{prefix}.{end}")),
                        *exactness,
                    ));
                }
            }
        }
    }
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    for parameter in &ir.design.parameters {
        if matches!(
            parameter.definition,
            ParameterDefinition::Expression(Expression::Neutral(_))
        ) {
            builder.derived(&parameter.id, "definition.value")?;
        }
    }
    for row in &ir.design.configurations {
        for (id, cell) in &row.overrides.parameters {
            if matches!(cell.expression, Some(Expression::Neutral(_))) {
                if id.as_str().contains('.') {
                    builder.derived(&row.id, "overrides.parameters")?;
                    break;
                }
                builder.derived(&row.id, &format!("overrides.parameters.{id}.expression"))?;
            }
        }
    }
    for (entity, old, new, exactness) in moved {
        builder.field_exactness(&entity, old, Exactness::ByteExact)?;
        if let Some(new) = new {
            builder.field_exactness(&entity, new, exactness)?;
        }
    }
    for definition in super::derived_context::computed_lineages(ir) {
        builder.derived(definition, "storage.document_id")?;
    }
    for definition in &ir.model.product_definitions {
        if chosen_names.contains(&definition.id) {
            builder.field_exactness(&definition.id, "label", Exactness::Inferred)?;
        }
    }
    for mark in marks {
        match mark.owner {
            MarkOwner::Feature(feature) => {
                let field = format!("definition.operation.{}", mark.field);
                builder.field_exactness(&feature, field, mark.exactness)?;
            }
            MarkOwner::SketchEntity(entity) => {
                builder.field_exactness(entity, mark.field, mark.exactness)?;
            }
        }
    }
    *annotations = builder.build();
    Ok(())
}

#[derive(Default)]
pub(super) struct Selected {
    pub(super) marks: Vec<(String, Exactness)>,
    pub(super) omitted: bool,
    pub(super) native: BTreeSet<String>,
}

pub(super) fn selected(
    operation: &FeatureOperation,
    groups: &[&DesignConstructionOperandGroup],
) -> Result<Selected, CodecError> {
    let mut walk = Walk {
        members: BTreeMap::new(),
        stated: BTreeSet::new(),
        named: BTreeSet::new(),
        native: BTreeSet::new(),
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
    let operation = to_value(operation).map_err(CodecError::malformed)?;
    walk.visit(&operation, "", false);
    Ok(Selected {
        omitted: walk.named.difference(&walk.stated).next().is_some(),
        native: walk.native,
        marks: walk.marks,
    })
}

struct Walk<'a> {
    members: BTreeMap<String, (u32, &'a DesignGroupSelection)>,
    stated: BTreeSet<u32>,
    named: BTreeSet<u32>,
    native: BTreeSet<String>,
    marks: Vec<(String, Exactness)>,
}

impl<'a> Walk<'a> {
    fn group(&self, pick: &Value) -> Option<(u32, &'a DesignGroupSelection)> {
        self.members.get(&pick.get("native")?.to_string()).copied()
    }

    fn field(path: &str) -> &str {
        let within = path.strip_prefix("value.").unwrap_or(path);
        within.split('.').next().unwrap_or(within)
    }

    fn note_native(&mut self, value: &Value, path: &str) {
        let is_native = |value: &Value| value.get("kind").is_some_and(|kind| kind == "native");
        let picked = value.get("target").is_some_and(is_native)
            && value.get("witness").is_none()
            && value.get("resolved").is_none();
        let other = !path.is_empty() && !path.ends_with(".target") && is_native(value);
        if picked || other {
            self.native.insert(Self::field(path).to_owned());
        }
        let options = value.get("native_options").and_then(Value::as_object);
        for name in options.into_iter().flat_map(Map::keys) {
            self.native.insert(name.clone());
        }
    }

    fn visit(&mut self, value: &Value, path: &str, settled: bool) {
        if !settled {
            self.note_native(value, path);
        }
        if let Some((record, selected)) = self.group(value) {
            if read::selects_together(selected) {
                self.named.insert(record);
            }
            if selected.inferred && value.get("witness").is_some() {
                self.marks
                    .push((format!("{path}.witness"), Exactness::Inferred));
            }
        }
        let result = value.get("resolved").is_some();
        // The rule of an operand group states the sets of all the groups that
        // its seeds name. Another rule goes from its first seed.
        let rule = value.pointer("/terms/0/rule/value").and_then(Value::as_str);
        let named = if rule == Some("f3d:operand_group") {
            usize::MAX
        } else {
            1
        };
        let seeds = value.pointer("/terms/0/seeds").and_then(Value::as_array);
        let groups = seeds
            .into_iter()
            .flatten()
            .take(named)
            .filter_map(|seed| self.group(seed))
            .collect::<Vec<_>>();
        if result && !groups.is_empty() {
            let inferred = groups.iter().any(|(_, selected)| selected.inferred);
            self.stated.extend(groups.iter().map(|(record, _)| *record));
            let exactness = if inferred {
                Exactness::Inferred
            } else {
                Exactness::Derived
            };
            self.marks.push((format!("{path}.resolved"), exactness));
        }
        let mut within = |key: &str, value: &Value| {
            let separator = if path.is_empty() { "" } else { "." };
            let settled = settled || (result && key == "terms");
            self.visit(value, &format!("{path}{separator}{key}"), settled);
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
