// SPDX-License-Identifier: Apache-2.0
//! The stored objects and property values of a CAM document.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::transform::Transform;

use crate::design::names::Names;
use crate::design::v11::sketches::frame_part;
use crate::native::{
    id_key, parse_finite, EntryRecord, ObjectRecord, PropertyBody, PropertyRecord, ValueRecord,
};
use crate::placement::placement_matrix_unreported;

#[derive(Clone, Copy)]
pub(super) struct Class<'a> {
    pub(super) module: &'a str,
    pub(super) name: &'a str,
}

impl Class<'_> {
    pub(super) fn qualified(self) -> String {
        if self.module.is_empty() {
            self.name.to_owned()
        } else {
            format!("{}.{}", self.module, self.name)
        }
    }
}

pub(super) fn path_type(object: &ObjectRecord) -> bool {
    object.type_name.starts_with("Path::") || object.type_name.starts_with("CAM::")
}

pub(super) fn proxy_class(proxy: &PropertyRecord) -> Option<Class<'_>> {
    if proxy.type_name != "App::PropertyPythonObject" {
        return None;
    }
    let value = proxy.sole_value(crate::property_type::PYTHON_TAG)?;
    let name = value.attributes.get("class").map(String::as_str)?;
    (!name.is_empty()).then(|| Class {
        module: value.attributes.get("module").map_or("", String::as_str),
        name,
    })
}

pub(super) struct Graph<'a> {
    pub(super) schema: crate::persistence::Vocabulary,
    pub(super) names: Names<'a>,
    properties: HashMap<&'a str, Vec<&'a PropertyRecord>>,
    entries: HashMap<&'a str, &'a EntryRecord<'a>>,
    design: HashMap<String, NativeOwner>,
    sketches: HashMap<FeatureId, SketchId>,
    frames: HashSet<FeatureId>,
}

impl<'a> Graph<'a> {
    pub(super) fn new(
        ir: &CadIr,
        schema: crate::persistence::Vocabulary,
        objects: &'a [ObjectRecord],
        properties: &'a [PropertyRecord],
        entries: &'a [EntryRecord<'a>],
    ) -> Self {
        let mut graph = Self {
            schema,
            names: Names::new(objects, properties),
            properties: crate::native::properties_by_owner(properties),
            entries: entries
                .iter()
                .rev()
                .map(|entry| (entry.name(), entry))
                .collect(),
            design: HashMap::new(),
            sketches: ir
                .design
                .features
                .iter()
                .filter_map(|feature| match &feature.definition.operation {
                    FeatureOperation::Sketch(sketch) => Some((feature.id.clone(), sketch.clone())),
                    _ => None,
                })
                .collect(),
            frames: HashSet::new(),
        };
        for container in &ir.design.containers {
            graph.design.insert(
                id_key(container.id().as_str()).to_owned(),
                NativeOwner::Container(container.id().clone()),
            );
        }
        for feature in &ir.design.features {
            graph.design.insert(
                id_key(feature.id.as_str()).to_owned(),
                NativeOwner::Feature(feature.id.clone()),
            );
        }
        for (object, unfold) in crate::design::v11::unfolds::derived(&ir.design.features) {
            graph.design.insert(
                id_key(object).to_owned(),
                NativeOwner::Feature(unfold.clone()),
            );
        }
        graph.frames = objects
            .iter()
            .filter(|object| object.type_name == "PartDesign::CoordinateSystem")
            .filter_map(|object| match graph.design(object)? {
                NativeOwner::Feature(feature) => Some(feature.clone()),
                _ => None,
            })
            .collect();
        graph
    }

    /// The typed axis or plane that `name` is of the sketch or coordinate
    /// system `owner`.
    pub(super) fn frame_part(&self, owner: Option<&NativeOwner>, name: &str) -> Option<PickTarget> {
        let Some(NativeOwner::Feature(feature)) = owner else {
            return None;
        };
        frame_part(self.sketches.get(feature), self.frames.get(feature), name)
    }

    pub(super) fn properties(&self, object: &ObjectRecord) -> &[&'a PropertyRecord] {
        self.properties
            .get(object.id().as_str())
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn design(&self, object: &ObjectRecord) -> Option<&NativeOwner> {
        self.design.get(id_key(object.id()))
    }

    pub(super) fn class(&self, object: &ObjectRecord) -> Option<Class<'a>> {
        proxy_class(self.names.property(object, "Proxy")?)
    }

    pub(super) fn path_class(&self, object: &ObjectRecord) -> Option<Class<'a>> {
        path_type(object).then(|| self.class(object)).flatten()
    }

    pub(super) fn label(&self, object: &'a ObjectRecord) -> &'a str {
        self.names
            .property(object, "Label")
            .and_then(PropertyRecord::label)
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| object.name())
    }

    pub(super) fn links(&self, object: &ObjectRecord, name: &str) -> Vec<&'a ObjectRecord> {
        self.names
            .property(object, name)
            .into_iter()
            .flat_map(PropertyRecord::links)
            .flatten()
            .filter(|target| target.document().is_none())
            .filter_map(|target| self.names.object(target.object()?))
            .collect()
    }

    pub(super) fn link(&self, object: &ObjectRecord, name: &str) -> Option<&'a ObjectRecord> {
        self.links(object, name).into_iter().next()
    }

    pub(super) fn points(&self, property: &PropertyRecord) -> Option<Vec<FinitePoint3>> {
        let points = crate::real_list::read_property_list(property, |name| {
            self.entries
                .get(name)
                .copied()
                .map(|entry| View::over_retained(entry.data()))
        })
        .ok()?;
        Some(points.into_iter().map(Into::into).collect())
    }
}

fn first_value(property: &PropertyRecord) -> Option<&ValueRecord> {
    let root = crate::property_type::property_type(&property.type_name)?.root?;
    property.unrepeated(root)
}

pub(super) fn value(property: &PropertyRecord) -> Option<&str> {
    first_value(property)?
        .attributes
        .get("value")
        .map(String::as_str)
}

pub(super) fn number(property: &PropertyRecord) -> Option<f64> {
    parse_finite(value(property)?)
}

pub(super) fn integer(property: &PropertyRecord) -> Option<i64> {
    value(property)?.parse().ok()
}

pub(super) fn flag(property: &PropertyRecord) -> Option<bool> {
    crate::native::property_bool_word(value(property)?)
}

pub(super) fn strings(property: &PropertyRecord) -> Vec<&str> {
    elements(
        property,
        crate::property_type::STRING_LIST_TAG,
        crate::property_type::STRING_TAG,
        "value",
    )
    .unwrap_or_default()
}

pub(super) fn integers(property: &PropertyRecord) -> Option<Vec<i64>> {
    elements(
        property,
        crate::property_type::INTEGER_LIST_TAG,
        crate::property_type::INTEGER_ITEM_TAG,
        "v",
    )?
    .into_iter()
    .map(|text| text.parse().ok())
    .collect()
}

fn elements<'p>(
    property: &'p PropertyRecord,
    root_tag: &str,
    tag: &str,
    attribute: &str,
) -> Option<Vec<&'p str>> {
    let (root, values) = property.values().split_first()?;
    if root.tag != root_tag {
        return None;
    }
    let count: usize = root.attributes.get("count")?.parse().ok()?;
    let items = values
        .iter()
        .filter(|value| value.tag == tag)
        .map(|value| value.attributes.get(attribute).map(String::as_str))
        .collect::<Option<Vec<_>>>()?;
    (items.len() == count).then_some(items)
}

pub(super) fn component(property: &PropertyRecord, axis: &str) -> Option<f64> {
    let index = ["x", "y", "z"].iter().position(|name| *name == axis)?;
    vector(property)?.get(index).copied()
}

pub(super) fn base(property: &PropertyRecord, axis: &str) -> Option<f64> {
    parse_finite(crate::facts::axis_text(
        first_value(property)?,
        axis,
        ["Px", "Py", "Pz"],
    )?)
}

pub(super) fn vector(property: &PropertyRecord) -> Option<[f64; 3]> {
    crate::facts::sole_vector(property).map(cadmpeg_ir::scalar::FiniteVector::get)
}

pub(super) fn point(property: &PropertyRecord) -> Option<FinitePoint3> {
    let [x, y, z] = vector(property)?;
    FinitePoint3::new(Point3::new(x, y, z))
}

pub(super) fn placement(property: &PropertyRecord) -> Option<Transform> {
    placement_matrix_unreported(property).map(crate::native::frame::FiniteFrame::transform)
}

pub(super) fn unreadable(property: &PropertyRecord) -> bool {
    matches!(property.body, PropertyBody::Unreadable(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::RetainedXml;
    use crate::property_type::PropertyFamily;
    use std::collections::BTreeMap;

    fn prop(type_name: &str, values: Vec<(&str, &[(&str, &str)])>) -> PropertyRecord {
        let values = values
            .into_iter()
            .enumerate()
            .map(|(order, (tag, attrs))| ValueRecord {
                tag: tag.to_owned(),
                order,
                attributes: attrs
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect::<BTreeMap<_, _>>(),
                text: None,
                raw_xml: String::new(),
            })
            .collect();
        PropertyRecord {
            id: "fcstd:property#test".to_owned(),
            owner: "fcstd:native:object#Op".to_owned(),
            name: "Test".to_owned(),
            type_name: type_name.to_owned(),
            family: PropertyFamily::Unknown,
            status: None,
            body: PropertyBody::Persisted {
                values,
                links: Vec::new(),
                side_entries: Vec::new(),
                dynamic: None,
            },
            order: 0,
            xml: RetainedXml::from_text(String::new(), 0).expect("xml"),
        }
    }

    #[test]
    fn source_readers_reject_wrong_value_tags() {
        let wrong_proxy = prop(
            "App::PropertyPythonObject",
            vec![("Note", &[("module", "Path"), ("class", "Op")])],
        );
        assert!(proxy_class(&wrong_proxy).is_none());

        let unknown_scalar = prop("Custom::Unknown", vec![("Note", &[("value", "abc")])]);
        assert!(value(&unknown_scalar).is_none());

        let wrong_strings = prop(
            "App::PropertyStringList",
            vec![("Other", &[("count", "1")]), ("String", &[("value", "a")])],
        );
        assert!(strings(&wrong_strings).is_empty());

        let wrong_integers = prop(
            "App::PropertyIntegerList",
            vec![("Other", &[("count", "1")]), ("I", &[("v", "1")])],
        );
        assert!(integers(&wrong_integers).is_none());
    }
}
