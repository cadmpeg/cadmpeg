// SPDX-License-Identifier: Apache-2.0
//! The parameters of the flags and of the placement components that an
//! expression binds or a formula names, and that have no parameter of their
//! own yet.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::cell_content::formula::{self, Reference};
use super::cell_content::{self, CellContent};
use super::names::Names;
use super::stored::{StoredParameter, StoredValue};
use super::{design_identity_text, feature_id, is_feature_object, property};
use crate::native::{ObjectRecord, PropertyBody, PropertyRecord};

/// The value of a property, or of one component of it.
struct Component<'a> {
    source: &'a PropertyRecord,
    value: StoredValue,
    /// The value as a formula states it.
    text: String,
}

/// The component of the properties `owned` that `path` names, from the
/// property on: an `App::PropertyBool`, a dynamic scalar property, `Base.x`,
/// `.y`, and `.z` of `Placement` and `AttachmentOffset` as lengths, and
/// `Rotation.Yaw`, `.Pitch`, `.Roll`, and `.Angle` of `AttachmentOffset` as
/// angles. `FreeCAD` evaluates a rotation expression in degrees and stores the
/// axis and angle of the rotation (`PropertyGeo.cpp`).
fn component<'a>(owned: &[&'a PropertyRecord], path: &[&str]) -> Option<Component<'a>> {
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
        [_] if source.type_name == "App::PropertyBool" => {
            let value = source.sole_flag()?;
            let text = if value { "True" } else { "False" };
            (StoredValue::Boolean(value), text.to_owned())
        }
        [_] if dynamic => dynamic_component(source)?,
        ["Placement" | "AttachmentOffset", "Base", axis] => {
            let row = ["x", "y", "z"].iter().position(|name| name == axis)?;
            let value = Length::new(matrix()?[row][3])?;
            (StoredValue::Length(value), value.get().to_string())
        }
        ["AttachmentOffset", "Rotation", part] => {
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

fn dynamic_component(source: &PropertyRecord) -> Option<(StoredValue, String)> {
    match source.type_name.as_str() {
        "App::PropertyLength" | "App::PropertyDistance" => {
            let text = crate::facts::attribute(source, "Float")?;
            let value = Length::new(text.parse().ok()?)?;
            Some((StoredValue::Length(value), text.to_owned()))
        }
        "App::PropertyAngle" => {
            let text = crate::facts::attribute(source, "Float")?;
            let degrees: f64 = text.parse().ok()?;
            let value = Angle::new(degrees.to_radians())?;
            Some((StoredValue::Angle(value), text.to_owned()))
        }
        "App::PropertyFloat" | "App::PropertyFloatConstraint" | "App::PropertyPrecision" => {
            let text = crate::facts::attribute(source, "Float")?;
            let value = FiniteReal::new(text.parse().ok()?)?;
            Some((StoredValue::Real(value), text.to_owned()))
        }
        "App::PropertyInteger" | "App::PropertyIntegerConstraint" | "App::PropertyPercent" => {
            let text = crate::facts::attribute(source, "Integer")?;
            let value = text.parse::<i64>().ok()?;
            Some((StoredValue::Integer(value), text.to_owned()))
        }
        "App::PropertyString" => {
            let text = crate::facts::attribute(source, "String")?;
            Some((StoredValue::String(text.to_owned()), text.to_owned()))
        }
        _ => None,
    }
}

/// The path of a component below its object, with the `ExpressionEngine`
/// property and the expression that bind it, if any.
struct Need<'a> {
    object: &'a ObjectRecord,
    path: Vec<String>,
    binding: Option<(&'a str, &'a str)>,
}

/// What expressions bind and formulas name, in the order of the document.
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
            });
        } else {
            let known = &mut self.needs[position].binding;
            *known = known.or(binding);
        }
    }

    /// Add what each path of the formula `text` of `owner` names. A path to the
    /// `Value` of a quantity names the quantity too.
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
            let Some(named) = names
                .resolve(owner, path)
                .filter(|named| is_feature(named.object))
            else {
                continue;
            };
            if let [quantity @ .., last] = named.rest {
                if last == "Value" {
                    self.add(named.object, quantity.to_vec(), None);
                }
                self.add(named.object, named.rest.to_vec(), None);
            }
        }
    }
}

/// One parameter for each [`component`] of a feature object that its
/// `ExpressionEngine` binds, or that an expression or a cell of a feature object
/// names, unless `reads` holds it already. It is named by the path below the
/// object (`AttachmentOffset.Base.x`), owned by the object's feature, and holds
/// the stored value and the expression, which is the stored value where no
/// expression binds it.
///
/// Its place is that of its property. The model states no place for a component.
pub(super) fn append<'a>(
    reads: &mut Vec<StoredParameter>,
    objects: &'a [ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&'a PropertyRecord>>,
    names: &Names<'a>,
) -> Result<(), CodecError> {
    let owned = |object: &ObjectRecord| {
        properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice)
    };
    let is_feature = |object: &ObjectRecord| is_feature_object(object, properties_by_owner);
    let mut existing = HashSet::<(FeatureId, String)>::new();
    let mut cells = HashMap::<FeatureId, Vec<&str>>::new();
    for parameter in reads.iter() {
        let Some(owner) = parameter.owner.as_ref() else {
            continue;
        };
        existing.insert((owner.clone(), parameter.name.clone()));
        if let CellContent::Formula(text) = cell_content::read(&parameter.expression) {
            cells.entry(owner.clone()).or_default().push(text);
        }
    }
    let mut wanted = Wanted::default();
    for object in objects.iter().filter(|object| is_feature(object)) {
        if super::is_spreadsheet(&object.type_name) {
            for text in cells.get(&feature_id(object)?).into_iter().flatten() {
                wanted.add_references(object, text, names, is_feature);
            }
        }
        let Some(engine) = property(owned(object), "ExpressionEngine") else {
            continue;
        };
        for binding in engine.bindings() {
            let Some(expression) = binding.expression else {
                continue;
            };
            wanted.add(
                object,
                binding.path.split('.').map(str::to_owned).collect(),
                Some((engine.id.as_str(), expression)),
            );
            wanted.add_references(object, expression, names, is_feature);
        }
    }
    for need in wanted.needs {
        let path = need.path.iter().map(String::as_str).collect::<Vec<_>>();
        let Some(component) = component(owned(need.object), &path) else {
            continue;
        };
        let owner = feature_id(need.object)?;
        let name = path.join(".");
        if !existing.insert((owner.clone(), name.clone())) {
            continue;
        }
        let position = u32::try_from(component.source.order)
            .map_err(|_| CodecError::malformed("FreeCAD parameter ordinal overflow"))?;
        let mut properties = BTreeMap::new();
        if let Some((engine, _)) = need.binding {
            properties.insert(
                cadmpeg_core::nonblank_literal!("expression_native_ref"),
                engine.to_owned(),
            );
        }
        reads.push(StoredParameter {
            id: ParameterId::mint(design_identity_text(
                "parameter",
                need.object,
                format_args!(":{}", cadmpeg_ir::ids::IdentityKey::encode_segment(&name)),
            ))
            .map_err(CodecError::malformed)?,
            owner: Some(owner),
            position,
            name,
            expression: match need.binding {
                Some((_, expression)) => expression.to_owned(),
                None => component.text,
            },
            value: Some(component.value),
            properties,
            native_ref: Some(component.source.id.clone()),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
