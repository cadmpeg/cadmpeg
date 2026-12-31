// SPDX-License-Identifier: Apache-2.0
//! The records beside the timeline: welds, cable routes, configuration rules,
//! the motion of an assembly, saved views, and materials.

use std::collections::BTreeSet;

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::ArenaDisposition;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::Joint;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::report::loss::LossNote;
use serde_json::{Map, Value};

use super::assembly::AssemblyPlan;
use super::expr;
use super::lower::Lineage;
use crate::loss::SolidcraftLossCode;

/// What the records name in the written document.
pub(super) struct Written<'a> {
    pub ir: &'a CadIr,
    pub lineage: &'a Lineage,
    pub assembly: &'a AssemblyPlan,
    /// The features that have a record.
    pub features: BTreeSet<&'a FeatureId>,
}

/// A record and the parts of it that the format does not state, or why the
/// format has no record.
pub(super) type Record = Result<(Value, Vec<String>), String>;

/// What the write of one arena left out.
#[derive(Default)]
pub(super) struct Left {
    parts: Vec<String>,
}

impl Left {
    /// The record of `id`, if the format has one.
    pub(super) fn keep(&mut self, id: &str, record: Record) -> Option<Value> {
        match record {
            Ok((record, parts)) => {
                if !parts.is_empty() {
                    self.parts.push(format!("{id}: {}", parts.join(", ")));
                }
                Some(record)
            }
            Err(reason) => {
                self.parts.push(format!("{id} {reason}"));
                None
            }
        }
    }

    fn close(self, code: SolidcraftLossCode, losses: &mut Vec<LossNote>) -> ArenaDisposition {
        if self.parts.is_empty() {
            return ArenaDisposition::Written;
        }
        losses.push(code.note(format!(
            "The writer leaves out what no record states: {}.",
            self.parts.join("; ")
        )));
        ArenaDisposition::Reported
    }
}

/// What became of the arenas that this module writes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Coverage {
    pub welds: ArenaDisposition,
    pub cable_routes: ArenaDisposition,
    pub configuration_rules: ArenaDisposition,
    pub motion_studies: ArenaDisposition,
    pub motion_traces: ArenaDisposition,
    pub contact_sets: ArenaDisposition,
    pub saved_views: ArenaDisposition,
    pub physical_materials: ArenaDisposition,
    pub mass_properties: ArenaDisposition,
}

fn option_value(option: &NativeOption) -> Option<Value> {
    Some(match option {
        NativeOption::Bool(Dimension::Literal(value)) => json!(value),
        NativeOption::Integer(Dimension::Literal(value)) => json!(value),
        NativeOption::Real(Dimension::Literal(value)) => json!(value.get()),
        NativeOption::Length(Dimension::Literal(value)) => json!(value.get()),
        NativeOption::Angle(Dimension::Literal(value)) => json!(value.get()),
        NativeOption::Text(Dimension::Literal(text)) => {
            let text = text.as_str();
            serde_json::from_str(text)
                .ok()
                .filter(|value: &Value| value.is_array() || value.is_object())
                .unwrap_or_else(|| json!(text))
        }
        _ => return None,
    })
}

/// The name that `option` has in a design document.
pub(super) fn own_name(option: &CodecName) -> Option<&str> {
    let (codec, name) = option.as_str().split_once(':')?;
    (codec == crate::dialect::FORMAT).then_some(name)
}

/// Writes `options` into `record`, where it does not state them. An option
/// for which `holds` is false, or that is of another format, goes to `left`.
pub(super) fn restore<'o>(
    options: impl IntoIterator<Item = (&'o CodecName, &'o NativeOption)>,
    record: &mut Value,
    holds: impl Fn(&str) -> bool,
    left: &mut Vec<String>,
) {
    let Some(record) = record.as_object_mut() else {
        return;
    };
    for (name, option) in options {
        let stated = own_name(name)
            .filter(|name| holds(name))
            .zip(option_value(option));
        let Some((key, value)) = stated else {
            left.push(format!("option {}", name.as_str()));
            continue;
        };
        match (record.get_mut(key), value) {
            (None, value) => {
                record.insert(key.to_owned(), value);
            }
            (Some(Value::Object(known)), Value::Object(rest)) => {
                for (key, value) in rest {
                    known.entry(key).or_insert(value);
                }
            }
            (Some(_), _) => left.push(format!("option {}", name.as_str())),
        }
    }
}

/// `value` where `options` name it as a literal number.
pub(super) fn number(options: &NativeOptions, name: &str) -> Option<f64> {
    options
        .iter()
        .find(|(known, _)| own_name(known) == Some(name))
        .and_then(|(_, option)| option_value(option)?.as_f64())
}

impl Written<'_> {
    pub(super) fn feature(&self, id: &FeatureId) -> Result<u64, String> {
        self.lineage
            .features
            .get(id)
            .filter(|_| self.features.contains(id))
            .copied()
            .ok_or_else(|| format!("names feature {id}, which has no record"))
    }

    pub(super) fn parameter(&self, id: &ParameterId) -> Result<&str, String> {
        self.lineage
            .parameters
            .get(id)
            .map(String::as_str)
            .ok_or_else(|| format!("names parameter {id}, which has no record"))
    }

    pub(super) fn expression(&self, expression: &Expression) -> Result<String, String> {
        let names = self
            .ir
            .design
            .parameters
            .iter()
            .filter_map(|parameter| {
                Some((
                    parameter.id.clone(),
                    parameter.name.as_ref()?.as_str().to_owned(),
                ))
            })
            .collect();
        expr::translate(expression, &self.lineage.parameters, &names, false)
            .map(|rendered| rendered.text)
    }

    /// The occurrences of `path`, outermost first.
    pub(super) fn path(&self, path: &OccurrencePath) -> Result<Vec<u64>, String> {
        path.0
            .iter()
            .map(|step| match &step.occurrence {
                StepRef::Occurrence(id) => self.assembly.occurrences.get(id).copied(),
                StepRef::Native(_) => None,
            })
            .collect::<Option<_>>()
            .ok_or_else(|| "names an occurrence that has no record".to_owned())
    }

    /// The component whose coordinates the end of `path` uses.
    pub(super) fn component(&self, path: &OccurrencePath) -> Result<u64, String> {
        let Some(last) = path.0.last() else {
            return Ok(0);
        };
        let StepRef::Occurrence(id) = &last.occurrence else {
            return Err("names an occurrence that has no record".to_owned());
        };
        self.ir
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == *id)
            .and_then(|occurrence| self.assembly.components.get(&occurrence.prototype))
            .copied()
            .ok_or_else(|| "names a component that has no record".to_owned())
    }

    /// The document has one design scope, that of its root component.
    pub(super) fn of_root(&self, scope: &ProductDefinitionId) -> Result<(), String> {
        (self.assembly.components.get(scope) == Some(&0))
            .then_some(())
            .ok_or_else(|| "belongs to a component other than the root".to_owned())
    }
}

/// Writes the records of `written`, and the joint features `couplings`, into
/// `document`. The result names the couplings that have a record.
pub(super) fn write<'f>(
    written: &Written<'_>,
    joints: &[Value],
    couplings: impl IntoIterator<Item = (&'f FeatureId, &'f Joint, bool)>,
    document: &mut Value,
    losses: &mut Vec<LossNote>,
) -> (Coverage, Vec<FeatureId>) {
    let ir = written.ir;
    let mut left = Left::default();
    super::welds::write(written, document, &mut left);
    let welds = left.close(SolidcraftLossCode::WriterWeldOmitted, losses);

    let mut left = Left::default();
    super::routes::write(written, document, &mut left);
    let cable_routes = left.close(SolidcraftLossCode::WriterCableRouteOmitted, losses);

    let mut left = Left::default();
    super::rules::write(written, document, &mut left);
    let configuration_rules =
        left.close(SolidcraftLossCode::WriterConfigurationRuleOmitted, losses);

    let mut motion = super::motion::Motion::new(written, joints);
    let mut left = Left::default();
    let links: Vec<FeatureId> = motion
        .links(couplings, &mut left)
        .into_iter()
        .cloned()
        .collect();
    left.close(SolidcraftLossCode::WriterMotionOmitted, losses);
    let mut close = |left: Left| left.close(SolidcraftLossCode::WriterMotionOmitted, losses);
    let mut left = Left::default();
    motion.studies(&mut left);
    let motion_studies = close(left);
    let mut left = Left::default();
    motion.traces(document, &mut left);
    let motion_traces = close(left);
    let mut left = Left::default();
    motion.contacts(&mut left);
    let contact_sets = close(left);
    motion.finish(document);

    let left = Left {
        parts: crate::views::write(ir, document),
    };
    let saved_views = left.close(SolidcraftLossCode::WriterViewOmitted, losses);

    let mut left = Left::default();
    materials(written, document, &mut left);
    let physical_materials = left.close(SolidcraftLossCode::WriterMaterialDataOmitted, losses);
    let mut left = Left::default();
    assignments(written, document, &mut left);
    let mass_properties = left.close(SolidcraftLossCode::WriterMaterialDataOmitted, losses);
    let coverage = Coverage {
        welds,
        cable_routes,
        configuration_rules,
        motion_studies,
        motion_traces,
        contact_sets,
        saved_views,
        physical_materials,
        mass_properties,
    };
    (coverage, links)
}

use cadmpeg_ir::physics::G_PER_CM3_TO_KG_PER_MM3;

/// Writes the materials. A material names itself in the document, so a name
/// stands once.
fn materials(written: &Written<'_>, document: &mut Value, left: &mut Left) {
    use cadmpeg_ir::physics::material_data::MaterialValue;

    let mut names = BTreeSet::new();
    let mut records = Vec::new();
    for material in &written.ir.model.physical_materials {
        let record = || -> Record {
            let name = material.name.as_deref().ok_or("has no name")?;
            let mut stated = material.data.iter().flat_map(|data| &data.properties);
            let density = material
                .density
                .or_else(|| {
                    stated.find_map(|property| match property.value {
                        MaterialValue::Density { density } => Some(density),
                        _ => None,
                    })
                })
                .ok_or("has no density")?;
            if !names.insert(name.to_lowercase()) {
                return Err("repeats the name of a material".to_owned());
            }
            let mut record =
                json!({"name": name, "density": density.get() / G_PER_CM3_TO_KG_PER_MM3});
            let mut parts = Vec::new();
            if let Some(data) = &material.data {
                let (card, unwritten) = crate::materials::card(data, name);
                record["physical_card"] = card;
                parts = unwritten;
            }
            for (part, stated) in [
                ("static friction", material.static_friction.is_some()),
                ("dynamic friction", material.dynamic_friction.is_some()),
                ("restitution", material.restitution.is_some()),
            ] {
                if stated {
                    parts.push(part.to_owned());
                }
            }
            Ok((record, parts))
        };
        let mut record = record;
        records.extend(left.keep(material.id.as_str(), record()));
    }
    if !records.is_empty() {
        document["user_materials"] = json!(records);
    }
}

/// Writes the material of each body.
fn assignments(written: &Written<'_>, document: &mut Value, left: &mut Left) {
    let holds = |document: &Value, name: &str| {
        document["user_materials"]
            .as_array()
            .is_some_and(|known| known.iter().any(|known| known["name"] == name))
    };
    let mut assigned = Map::new();
    for properties in &written.ir.model.mass_properties {
        let measured = properties.mass.is_some()
            || properties.density.is_some()
            || properties.center_of_mass.is_some()
            || properties.inertia.is_some();
        let record = || -> Record {
            let material = properties.material.as_ref().ok_or("names no material")?;
            let body = match (&properties.target.entity, &properties.target.path) {
                (PhysicsTarget::Body { body }, None) => written.lineage.body_ids.get(body),
                _ => None,
            };
            let body = body.ok_or("is of no written body")?;
            let materials = &written.ir.model.physical_materials;
            let name = materials
                .iter()
                .find(|known| known.id == *material)
                .and_then(|known| known.name.as_deref())
                .filter(|name| holds(document, name))
                .ok_or("names a material that has no record")?;
            assigned.insert(body.clone(), json!(name));
            let parts = if measured {
                vec!["measured values".to_owned()]
            } else {
                Vec::new()
            };
            Ok((Value::Null, parts))
        };
        let mut record = record;
        left.keep(properties.id.as_str(), record());
    }
    if !assigned.is_empty() {
        document["materials"] = Value::Object(assigned);
    }
}
