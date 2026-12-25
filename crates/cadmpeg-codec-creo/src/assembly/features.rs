// SPDX-License-Identifier: Apache-2.0
//! Component features of a legacy ASCII assembly
//! ([spec §9.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#92-legacy-component-features)).

use super::{Member, MemberKind};
use crate::legacy::{
    self, value_index, ObjectRecord, ObjectTree, Persistence, StringPayload, StringValue,
    ValueIndex,
};

/// `feat_type_ptr.type` of a feature that places a component.
const COMPONENT_FEATURE: i32 = 1000;
/// Object that holds the component record of a feature.
const COMPONENT_DATA: &str = "dat_ptr(comp_data)";
/// Bit of `indep_attributes` that an active feature sets.
const ACTIVE: i32 = 1;

/// The component features of one legacy ASCII file, in source order.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ComponentFeatures {
    pub(crate) members: Vec<Member>,
    pub(crate) unread: Vec<UnreadComponent>,
}

/// A component feature whose record does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnreadComponent {
    /// Byte offset of the feature node.
    pub(crate) offset: usize,
    pub(crate) reason: &'static str,
}

struct Index<'a> {
    objects: ObjectTree<'a>,
    integers: ValueIndex<'a, legacy::IntegerCode>,
    reals: ValueIndex<'a, legacy::RealCode>,
    strings: ValueIndex<'a, legacy::StringCode>,
}

impl<'a> Index<'a> {
    fn build(persistence: &'a Persistence) -> Self {
        Self {
            objects: ObjectTree::new(persistence.objects.iter().filter(|object| {
                matches!(
                    object.name.as_str(),
                    "Sld_Features"
                        | "Solid"
                        | "first_feat_ptr"
                        | "next_feat_ptr"
                        | "feat_type_ptr"
                        | "place_rec_ptr"
                        | COMPONENT_DATA
                        | "model_ptr"
                )
            })),
            integers: value_index(persistence.integer_values.rows.iter().filter(|record| {
                matches!(
                    record.name.as_str(),
                    "id" | "type" | "indep_attributes" | "object_type" | "placed_flag"
                )
            })),
            reals: value_index(
                persistence
                    .real_values
                    .rows
                    .iter()
                    .filter(|record| record.name == "local_sys"),
            ),
            strings: value_index(
                persistence
                    .string_values
                    .iter()
                    .filter(|record| record.name == "name"),
            ),
        }
    }

    fn integer(&self, parent: &ObjectRecord, name: &str) -> Option<i32> {
        let record = self
            .integers
            .get(&(parent.offset, name))
            .copied()
            .flatten()?;
        record.payload.scalar().copied()
    }

    fn text(&self, parent: &ObjectRecord, name: &str) -> Option<&'a str> {
        let record = self
            .strings
            .get(&(parent.offset, name))
            .copied()
            .flatten()?;
        match &record.payload {
            StringPayload::Scalar {
                value: StringValue::Utf8 { text },
            } => Some(text.as_str()),
            _ => None,
        }
    }

    fn feature_type(&self, feature: &ObjectRecord) -> Option<i32> {
        let stated = self.objects.child(Some(feature.offset), "feat_type_ptr")?;
        self.integer(stated, "type")
    }

    /// The component that `feature` places, or the reason why it does not
    /// read.
    fn member(&self, feature: &ObjectRecord) -> Result<Member, &'static str> {
        if self.feature_type(feature) != Some(COMPONENT_FEATURE) {
            return Err("a feature of another type holds a component record");
        }
        let data = self
            .objects
            .child(Some(feature.offset), COMPONENT_DATA)
            .ok_or("the feature does not hold one component record")?;
        let model = self
            .objects
            .child(Some(data.offset), "model_ptr")
            .ok_or("the component record does not hold one model reference")?;
        let id = self
            .integer(feature, "id")
            .and_then(|id| u32::try_from(id).ok())
            .ok_or("the feature states no identifier")?;
        let kind = self
            .integer(model, "object_type")
            .and_then(|kind| u8::try_from(kind).ok())
            .map(MemberKind::from_byte)
            .ok_or("the model reference states no type")?;
        let reference = self
            .text(model, "name")
            .filter(|name| !name.trim().is_empty() && !name.chars().any(char::is_control))
            .ok_or("the model reference states no name")?;
        let frame = match self.integer(data, "placed_flag") {
            Some(1) => Some(
                self.objects
                    .child(Some(feature.offset), "place_rec_ptr")
                    .and_then(|record| {
                        self.reals
                            .get(&(record.offset, "local_sys"))
                            .copied()
                            .flatten()
                    })
                    .and_then(crate::legacy_geometry::local_system_slots)
                    .map(column_axes)
                    .ok_or("the placement record states no 4 by 3 frame")?,
            ),
            Some(_) => None,
            None => return Err("the component record states no placed_flag"),
        };
        let (name, family_name, config_name) = model_reference(reference);
        Ok(Member {
            offset: feature.offset,
            id,
            kind,
            name: name.to_owned(),
            family_name: family_name.to_owned(),
            frame,
            suppressed: self
                .integer(feature, "indep_attributes")
                .map(|attributes| attributes & ACTIVE == 0),
            config_name: config_name.map(str::to_owned),
        })
    }
}

/// Read the component features of `persistence`.
///
/// `None` means that the file holds no single feature root.
pub(crate) fn component_features(persistence: &Persistence) -> Option<ComponentFeatures> {
    let index = Index::build(persistence);
    let root = index
        .objects
        .child(None, "Sld_Features")
        .or_else(|| index.objects.child(None, "Solid"))?;
    let mut nodes = ["first_feat_ptr", "next_feat_ptr"]
        .into_iter()
        .flat_map(|name| index.objects.children(Some(root.offset), name))
        .copied()
        .collect::<Vec<_>>();
    nodes.sort_by_key(|node| node.offset);
    let mut features = ComponentFeatures::default();
    for feature in nodes {
        let holds_component = !index
            .objects
            .children(Some(feature.offset), COMPONENT_DATA)
            .is_empty();
        if !holds_component && index.feature_type(feature) != Some(COMPONENT_FEATURE) {
            continue;
        }
        match index.member(feature) {
            Ok(member) => features.members.push(member),
            Err(reason) => features.unread.push(UnreadComponent {
                offset: feature.offset,
                reason,
            }),
        }
    }
    Some(features)
}

/// The columns of a `local_sys` matrix stored by rows: the child x, y, and z
/// axes, then the origin that its last row states.
fn column_axes(slots: [f64; 12]) -> [f64; 12] {
    let [x0, y0, z0, x1, y1, z1, x2, y2, z2, o0, o1, o2] = slots;
    [x0, x1, x2, y0, y1, y2, z0, z1, z2, o0, o1, o2]
}

/// The model name, the family name, and the family-table instance of a model
/// reference: `<name>`, or `<instance><<generic>>`.
///
/// A generic that is itself an instance names no model file, so the instance
/// stays the model name.
fn model_reference(reference: &str) -> (&str, &str, Option<&str>) {
    match reference
        .strip_suffix('>')
        .and_then(|open| open.split_once('<'))
    {
        Some((instance, generic)) if !instance.is_empty() && !generic.is_empty() => {
            if generic.contains(['<', '>']) {
                (instance, generic, None)
            } else {
                (generic, generic, Some(instance))
            }
        }
        _ => (reference, reference, None),
    }
}

#[cfg(test)]
mod tests;
