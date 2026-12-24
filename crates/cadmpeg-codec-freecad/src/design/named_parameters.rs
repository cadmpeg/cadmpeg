// SPDX-License-Identifier: Apache-2.0
//! The parameters of the stored values that a formula names and that have no
//! parameter of their own yet.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::Length;

use super::cell_content::formula::{self, Origin, Reference};
use super::cell_content::{self, CellContent};
use super::stored::{StoredParameter, StoredValue};
use super::{
    bool_property, design_identity_text, feature_id, is_datum, is_design_object, is_sketch,
    is_spreadsheet, property, ExpressionObjects,
};
use crate::native::{ObjectRecord, PropertyRecord};

/// One parameter for each stored value of a design object that a formula of
/// `reads` names and that no parameter of `reads` holds: an
/// `App::PropertyBool`, and a `Base` component of the `AttachmentOffset` of a
/// sketch or a datum. Its expression is the stored value.
pub(super) fn append(
    ctx: &DecodeContext<'_>,
    reads: &mut Vec<StoredParameter>,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<(), CodecError> {
    let mut existing = reads
        .iter()
        .filter_map(|parameter| Some((parameter.owner.clone()?, parameter.name.clone())))
        .collect::<HashSet<(FeatureId, String)>>();
    for (position, path) in named(reads, objects, properties_by_owner)? {
        let object = &objects[position];
        let owned = properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let components = path.iter().map(String::as_str).collect::<Vec<_>>();
        let Some(source) = components.first().and_then(|name| property(owned, name)) else {
            continue;
        };
        let (value, expression) = match components.as_slice() {
            [name] if source.type_name == "App::PropertyBool" => {
                let Some(value) = bool_property(ctx, owned, name)? else {
                    continue;
                };
                let text = if value { "True" } else { "False" };
                (StoredValue::Boolean(value), text.to_owned())
            }
            ["AttachmentOffset", "Base", axis @ ("x" | "y" | "z")]
                if is_sketch(&object.type_name) || is_datum(&object.type_name) =>
            {
                let row = match *axis {
                    "x" => 0,
                    "y" => 1,
                    _ => 2,
                };
                let Some(value) = crate::placement::placement_matrix_unreported(source)
                    .and_then(|matrix| Length::new(matrix.rows()[row][3]))
                else {
                    continue;
                };
                (StoredValue::Length(value), value.get().to_string())
            }
            _ => continue,
        };
        let owner = feature_id(object)?;
        let name = path.join(".");
        if !existing.insert((owner.clone(), name.clone())) {
            continue;
        }
        reads.push(StoredParameter {
            id: ParameterId::mint(design_identity_text(
                "parameter",
                object,
                format_args!(":{}", cadmpeg_ir::ids::IdentityKey::encode_segment(&name)),
            ))
            .map_err(CodecError::malformed)?,
            owner: Some(owner),
            position: u32::try_from(source.order).map_err(|_| {
                CodecError::malformed(format_args!("FreeCAD ordinal {} exceeds u32", source.order))
            })?,
            name,
            expression,
            value: Some(value),
            properties: BTreeMap::new(),
            native_ref: Some(source.id.clone()),
        });
    }
    Ok(())
}

/// The position in `objects` of the design object, and the path below it, that
/// each path of each formula of `reads` names. A path finds its object as an
/// expression's reference does: by name, then by a label that one object has,
/// and else it is a path of the formula's own object.
fn named(
    reads: &[StoredParameter],
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<BTreeSet<(usize, Vec<String>)>, CodecError> {
    let names = ExpressionObjects::new(objects, properties_by_owner);
    let mut positions = HashMap::new();
    let mut owners = HashMap::new();
    let mut sheets = HashSet::new();
    for (position, object) in objects.iter().enumerate() {
        if !is_design_object(&object.type_name) {
            continue;
        }
        let feature = feature_id(object)?;
        if is_spreadsheet(&object.type_name) {
            sheets.insert(feature.clone());
        }
        positions.insert(object.id().as_str(), position);
        owners.insert(feature, position);
    }
    let mut found = BTreeSet::new();
    for parameter in reads {
        let Some(owner) = &parameter.owner else {
            continue;
        };
        let text = if parameter
            .properties
            .keys()
            .any(|key| key.as_str() == "expression_native_ref")
        {
            parameter.expression.as_str()
        } else if sheets.contains(owner) {
            match cell_content::read(&parameter.expression) {
                CellContent::Formula(text) => text,
                CellContent::Text(_) | CellContent::Value(_) => continue,
            }
        } else {
            continue;
        };
        let Ok(node) = formula::parse(text) else {
            continue;
        };
        for reference in node.references() {
            let Reference::Path(path) = reference else {
                continue;
            };
            if path.indexed || path.origin == Origin::Outside {
                continue;
            }
            let components = path.components.as_slice();
            let other = match components.split_first() {
                Some((first, rest)) if path.origin != Origin::Own && !rest.is_empty() => {
                    let by_name = (path.origin != Origin::Label)
                        .then(|| names.names.get(first.as_str()).copied())
                        .flatten();
                    by_name
                        .or_else(|| names.labels.get(first.as_str()).copied().flatten())
                        .map(|object| (positions.get(object.id().as_str()).copied(), rest))
                }
                _ => None,
            };
            let (position, rest) =
                other.unwrap_or_else(|| (owners.get(owner).copied(), components));
            if let Some(position) = position {
                found.insert((position, rest.to_vec()));
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
