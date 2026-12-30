// SPDX-License-Identifier: Apache-2.0
//! The parameters of the flags and of the placement components that an
//! expression binds or a formula names, and that have no parameter of their
//! own yet.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::cell_content::formula::{self, Reference};
use super::cell_content::{self, CellContent};
use super::names::Names;
use super::stored::{StoredParameter, StoredValue};
use super::{feature_id, is_feature_object, parameter_id, ParameterPlace};
use crate::native::property;
use crate::native::{ObjectRecord, PropertyBody, PropertyRecord};

pub(super) struct Component<'a> {
    pub(super) source: &'a PropertyRecord,
    pub(super) value: StoredValue,
    pub(super) text: String,
}

pub(super) fn component<'a>(
    owned: &[&'a PropertyRecord],
    path: &[&str],
    bound: bool,
    link_label: bool,
    array: bool,
) -> Option<Component<'a>> {
    let source = property(owned, path.first()?)?;
    let matrix = || Some(crate::placement::placement_matrix_unreported(source)?.rows());
    let dynamic = matches!(
        source.body,
        PropertyBody::Persisted {
            dynamic: Some(_),
            ..
        }
    );
    let (value, text) = match path {
        [_] if source.type_name == "App::PropertyBool"
            || ((bound || link_label) && source.type_name == "App::PropertyString")
            || dynamic
            || (array
                && matches!(
                    source.type_name.as_str(),
                    "App::PropertyInteger" | "App::PropertyAngle"
                )) =>
        {
            dynamic_component(source)?
        }
        [_, axis @ ("x" | "y" | "z")]
            if matches!(
                source.type_name.as_str(),
                "App::PropertyVectorDistance" | "App::PropertyPosition" | "App::PropertyVector"
            ) =>
        {
            let text = crate::facts::axis_text(
                source.sole_value("PropertyVector")?,
                axis,
                ["valueX", "valueY", "valueZ"],
            )?;
            let number = crate::native::parse_finite(text)?;
            let value = match source.type_name.as_str() {
                "App::PropertyVectorDistance" | "App::PropertyPosition" => {
                    StoredValue::Length(Length::new(number)?)
                }
                _ => StoredValue::Real(FiniteReal::new(number)?),
            };
            (value, text.to_owned())
        }
        ["Placement" | "AttachmentOffset", "Base", axis] => {
            let row = ["x", "y", "z"].iter().position(|name| name == axis)?;
            let value = Length::new(matrix()?[row][3])?;
            (StoredValue::Length(value), value.get().to_string())
        }
        ["Placement" | "AttachmentOffset", "Rotation", part] => {
            let (yaw, pitch, roll) = crate::placement::yaw_pitch_roll(matrix()?);
            let value = Angle::new(match *part {
                "Yaw" => yaw,
                "Pitch" => pitch,
                "Roll" => roll,
                "Angle" => crate::placement::placement_axis_angle(source)?.1,
                _ => return None,
            })?;
            (
                StoredValue::Angle(value),
                value.get().to_degrees().to_string(),
            )
        }
        _ => return None,
    };
    Some(Component {
        source,
        value,
        text,
    })
}

/// Reads a numeric dynamic property from its pre-parsed values without
/// re-parsing XML (angles remain in degrees).
pub(super) fn dynamic_scalar(source: &PropertyRecord) -> Option<FiniteReal> {
    let tag = crate::property_type::property_type(&source.type_name)?.root?;
    if !matches!(tag, "Float" | "Integer") {
        return None;
    }
    let text = crate::facts::attribute(source, tag)?;
    FiniteReal::new(crate::native::parse_finite(text)?)
}

pub(super) fn dynamic_scalar_named(owned: &[&PropertyRecord], name: &str) -> Option<FiniteReal> {
    dynamic_scalar(property(owned, name)?)
}

pub(super) fn dynamic_component(source: &PropertyRecord) -> Option<(StoredValue, String)> {
    let tag = crate::property_type::property_type(&source.type_name)?.root?;
    match source.type_name.as_str() {
        "App::PropertyLength" | "App::PropertyDistance" => {
            let text = crate::facts::attribute(source, tag)?;
            let value = Length::new(crate::native::parse_finite(text)?)?;
            Some((StoredValue::Length(value), text.to_owned()))
        }
        "App::PropertyAngle" => {
            let text = crate::facts::attribute(source, tag)?;
            let degrees = crate::native::parse_finite(text)?;
            let value = Angle::new(degrees.to_radians())?;
            Some((StoredValue::Angle(value), text.to_owned()))
        }
        "App::PropertyFloat" | "App::PropertyFloatConstraint" | "App::PropertyPrecision" => {
            let text = crate::facts::attribute(source, tag)?;
            let value = FiniteReal::new(crate::native::parse_finite(text)?)?;
            Some((StoredValue::Real(value), text.to_owned()))
        }
        "App::PropertyArea" | "App::PropertyVolume" => {
            let text = crate::facts::attribute(source, tag)?;
            let value = FiniteReal::new(crate::native::parse_finite(text)?)?;
            let quantity = if source.type_name == "App::PropertyArea" {
                Quantity::of(2, 0, 0, 0)
            } else {
                Quantity::of(3, 0, 0, 0)
            };
            Some((StoredValue::Quantity { quantity, value }, text.to_owned()))
        }
        "App::PropertyInteger" | "App::PropertyIntegerConstraint" | "App::PropertyPercent" => {
            let text = crate::facts::attribute(source, tag)?;
            let value = text.parse::<i64>().ok()?;
            Some((StoredValue::Integer(value), text.to_owned()))
        }
        "App::PropertyBool" => {
            let flag = source.sole_flag()?;
            let text = if flag { "True" } else { "False" };
            Some((StoredValue::Boolean(flag), text.to_owned()))
        }
        "App::PropertyString" => {
            let text = crate::facts::attribute(source, tag)?;
            Some((StoredValue::String(text.to_owned()), text.to_owned()))
        }
        _ => None,
    }
}

struct Need<'a> {
    object: &'a ObjectRecord,
    path: Vec<String>,
    binding: Option<(&'a str, &'a str)>,
    link_label: bool,
}

#[derive(Default)]
struct Wanted<'a> {
    needs: Vec<Need<'a>>,
    positions: HashMap<(&'a str, Vec<String>), usize>,
}

impl<'a> Wanted<'a> {
    fn add(
        &mut self,
        object: &'a ObjectRecord,
        path: Vec<String>,
        binding: Option<(&'a str, &'a str)>,
        link_label: bool,
    ) {
        let next = self.needs.len();
        let position = *self
            .positions
            .entry((object.id().as_str(), path.clone()))
            .or_insert(next);
        if position == next {
            self.needs.push(Need {
                object,
                path,
                binding,
                link_label,
            });
        } else {
            let need = &mut self.needs[position];
            need.binding = need.binding.or(binding);
            need.link_label |= link_label;
        }
    }

    fn add_references(
        &mut self,
        owner: &'a ObjectRecord,
        text: &str,
        names: &Names<'a>,
        is_feature: impl Fn(&ObjectRecord) -> bool,
    ) {
        let Ok(node) = formula::parse(text) else {
            return;
        };
        for reference in node.references() {
            let Reference::Path(path) = reference else {
                continue;
            };
            let Some(named) = names.resolve(owner, path) else {
                continue;
            };
            let link_label = !named.links.is_empty()
                && matches!(named.rest, [name] if name == "Label" || name == "Label2");
            if !link_label && !is_feature(named.object) {
                continue;
            }
            if let [quantity @ .., last] = named.rest {
                if last == "Value" {
                    self.add(named.object, quantity.to_vec(), None, false);
                }
                self.add(named.object, named.rest.to_vec(), None, link_label);
            }
        }
    }
    fn collect(
        &mut self,
        sources: impl IntoIterator<Item = &'a ObjectRecord>,
        owned: impl Fn(&ObjectRecord) -> &'a [&'a PropertyRecord],
        reads: &[StoredParameter],
        names: &Names<'a>,
        is_target: impl Fn(&ObjectRecord) -> bool,
        include_bindings: bool,
    ) -> Result<(), CodecError> {
        let mut cells = HashMap::<FeatureId, Vec<&str>>::new();
        for parameter in reads {
            let Some(owner) = parameter.owner.as_ref() else {
                continue;
            };
            if let CellContent::Formula(text) = cell_content::read(&parameter.expression) {
                cells.entry(owner.clone()).or_default().push(text);
            }
        }
        for object in sources {
            if super::is_spreadsheet(&object.type_name) {
                for text in cells.get(&feature_id(object)?).into_iter().flatten() {
                    self.add_references(object, text, names, &is_target);
                }
            }
            let Some(engine) = property(owned(object), "ExpressionEngine") else {
                continue;
            };
            for binding in engine.bindings() {
                let Some(expression) = binding.expression else {
                    continue;
                };
                if include_bindings {
                    self.add(
                        object,
                        binding.path.split('.').map(str::to_owned).collect(),
                        Some((engine.id.as_str(), expression)),
                        false,
                    );
                }
                self.add_references(object, expression, names, &is_target);
            }
        }
        Ok(())
    }

    fn emit(
        self,
        out: &mut Vec<StoredParameter>,
        existing: &mut HashSet<ParameterId>,
        existing_owned: &mut HashSet<(FeatureId, String)>,
        owned: impl Fn(&ObjectRecord) -> &'a [&'a PropertyRecord],
        is_array: impl Fn(&ObjectRecord) -> bool,
        is_owned: impl Fn(&ObjectRecord) -> bool,
    ) -> Result<(), CodecError> {
        for need in self.needs {
            let path = need.path.iter().map(String::as_str).collect::<Vec<_>>();
            let Some(component) = component(
                owned(need.object),
                &path,
                need.binding.is_some(),
                need.link_label,
                is_array(need.object),
            ) else {
                continue;
            };
            let owner = is_owned(need.object)
                .then(|| feature_id(need.object))
                .transpose()?;
            let name = path.join(".");
            push_bound_parameter(
                out,
                (existing, existing_owned),
                need.object,
                owner,
                &name,
                component,
                need.binding,
            )?;
        }
        Ok(())
    }
}

pub(in crate::design) fn build_stored_parameter(
    object: &ObjectRecord,
    owner: Option<FeatureId>,
    property: &PropertyRecord,
    name: &str,
    value: Option<StoredValue>,
    expression: String,
    engine: Option<&str>,
) -> Result<StoredParameter, CodecError> {
    let position = u32::try_from(property.order).map_err(|_| {
        CodecError::malformed(format_args!(
            "FreeCAD ordinal {} exceeds u32",
            property.order
        ))
    })?;
    let mut properties = BTreeMap::new();
    if let Some(engine) = engine {
        properties.insert(
            cadmpeg_core::nonblank_literal!("expression_native_ref"),
            engine.to_owned(),
        );
    }
    Ok(StoredParameter {
        id: parameter_id(object, ParameterPlace::Property(name))?,
        owner,
        position,
        name: name.to_owned(),
        expression,
        value,
        properties,
        native_ref: Some(property.id.clone()),
    })
}

pub(in crate::design) fn push_bound_parameter(
    out: &mut Vec<StoredParameter>,
    (existing, existing_owned): (&mut HashSet<ParameterId>, &mut HashSet<(FeatureId, String)>),
    object: &ObjectRecord,
    owner: Option<FeatureId>,
    name: &str,
    component: Component<'_>,
    binding: Option<(&str, &str)>,
) -> Result<(), CodecError> {
    let id = parameter_id(object, ParameterPlace::Property(name))?;
    if !existing.insert(id) {
        return Ok(());
    }
    if let Some(ref owner_id) = owner {
        if !existing_owned.insert((owner_id.clone(), name.to_owned())) {
            return Ok(());
        }
    }
    let (engine, expression) = match binding {
        Some((engine, expression)) => (Some(engine), expression.to_owned()),
        None => (None, component.text),
    };
    out.push(build_stored_parameter(
        object,
        owner,
        component.source,
        name,
        Some(component.value),
        expression,
        engine,
    )?);
    Ok(())
}

pub(in crate::design) fn seed_existing<'a>(
    reads: impl IntoIterator<Item = &'a StoredParameter>,
) -> (HashSet<ParameterId>, HashSet<(FeatureId, String)>) {
    let mut existing = HashSet::new();
    let mut existing_owned = HashSet::new();
    for parameter in reads {
        existing.insert(parameter.id.clone());
        if let Some(owner) = parameter.owner.as_ref() {
            existing_owned.insert((owner.clone(), parameter.name.clone()));
        }
    }
    (existing, existing_owned)
}

pub(super) fn append<'a>(
    reads: &mut Vec<StoredParameter>,
    objects: &'a [ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&'a PropertyRecord>>,
    body_members: &HashMap<&str, FeatureId>,
    consumed_path_arrays: &HashSet<String>,
    names: &Names<'a>,
) -> Result<(), CodecError> {
    let owned = |object: &ObjectRecord| {
        properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice)
    };
    let is_feature = |object: &ObjectRecord| {
        is_feature_object(object, properties_by_owner, consumed_path_arrays)
    };
    let is_draft_array = |object: &ObjectRecord| {
        let owned = owned(object);
        crate::native::is_python_proxy(object, owned, &["Part::FeaturePython"], "Draft", "_Array")
            || crate::product::copies::is_draft_path_array(object, owned)
    };
    let (mut existing, mut existing_owned) = seed_existing(reads.iter());
    let mut wanted = Wanted::default();
    let is_target = |object: &ObjectRecord| is_feature(object) || is_draft_array(object);
    wanted.collect(
        objects
            .iter()
            .filter(|object| is_target(object) || body_members.contains_key(object.id().as_str())),
        owned,
        reads,
        names,
        is_target,
        true,
    )?;
    wanted.emit(
        reads,
        &mut existing,
        &mut existing_owned,
        owned,
        is_draft_array,
        |object| is_feature(object) || body_members.contains_key(object.id().as_str()),
    )
}

/// Collects parameters on `targets` referenced by spreadsheet cells in `reads`
/// or `ExpressionEngine` bindings anywhere in `objects`, deduplicating by both
/// `ParameterId` and `(owner, name)`.
pub(in crate::design) fn append_referenced<'a>(
    out: &mut Vec<StoredParameter>,
    existing: &mut HashSet<ParameterId>,
    existing_owned: &mut HashSet<(FeatureId, String)>,
    objects: &'a [ObjectRecord],
    properties: &'a [PropertyRecord],
    reads: &[StoredParameter],
    targets: &HashSet<&str>,
) -> Result<(), CodecError> {
    if targets.is_empty() {
        return Ok(());
    }
    let properties_by_owner = crate::native::properties_by_owner(properties);
    let owned = |object: &ObjectRecord| {
        properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice)
    };
    let names = Names::new(objects, properties);
    let mut wanted = Wanted::default();
    wanted.collect(
        objects,
        owned,
        reads,
        &names,
        |object| targets.contains(object.id().as_str()),
        false,
    )?;
    wanted.emit(out, existing, existing_owned, owned, |_| true, |_| true)
}

#[cfg(test)]
mod tests;
