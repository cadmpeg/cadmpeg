// SPDX-License-Identifier: Apache-2.0
//! The stored objects and property values of a CAM document.

use std::collections::HashMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::selection::NativeOwner;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

use crate::native::{id_key, EntryRecord, ObjectRecord, PropertyBody, PropertyRecord};
use crate::placement::placement_matrix_unreported;

/// The class of a Python proxy.
#[derive(Clone, Copy)]
pub(super) struct Class<'a> {
    pub(super) module: &'a str,
    pub(super) name: &'a str,
}

impl Class<'_> {
    /// The class with its module, which tells classes of one name apart.
    pub(super) fn qualified(self) -> String {
        if self.module.is_empty() {
            self.name.to_owned()
        } else {
            format!("{}.{}", self.module, self.name)
        }
    }
}

/// Whether the object is of a type of the CAM workbench.
pub(super) fn path_type(object: &ObjectRecord) -> bool {
    object.type_name.starts_with("Path::") || object.type_name.starts_with("CAM::")
}

/// The class that a `Proxy` names.
pub(super) fn proxy_class(proxy: &PropertyRecord) -> Option<Class<'_>> {
    proxy.values().iter().find_map(|value| {
        let name = value.attributes.get("class").map(String::as_str)?;
        (!name.is_empty()).then(|| Class {
            module: value.attributes.get("module").map_or("", String::as_str),
            name,
        })
    })
}

/// The document's objects, their properties, and the design records made of
/// them.
pub(super) struct Graph<'a> {
    objects: HashMap<&'a str, &'a ObjectRecord>,
    names: HashMap<&'a str, &'a ObjectRecord>,
    /// Each object by its label, where no other object has the label.
    labels: HashMap<&'a str, Option<&'a ObjectRecord>>,
    properties: HashMap<&'a str, Vec<&'a PropertyRecord>>,
    entries: HashMap<&'a str, &'a EntryRecord<'a>>,
    /// The feature or container of each object, by the object's key.
    design: HashMap<String, NativeOwner>,
}

impl<'a> Graph<'a> {
    pub(super) fn new(
        ir: &CadIr,
        objects: &'a [ObjectRecord],
        properties: &'a [PropertyRecord],
        entries: &'a [EntryRecord<'a>],
    ) -> Self {
        let mut graph = Self {
            objects: HashMap::new(),
            names: HashMap::new(),
            labels: HashMap::new(),
            properties: HashMap::new(),
            entries: entries
                .iter()
                .rev()
                .map(|entry| (entry.name(), entry))
                .collect(),
            design: HashMap::new(),
        };
        for property in properties {
            graph
                .properties
                .entry(property.owner.as_str())
                .or_default()
                .push(property);
        }
        for object in objects {
            graph.objects.insert(object.id(), object);
            graph.names.insert(object.name(), object);
            if let Some(label) = graph
                .property(object, "Label")
                .and_then(PropertyRecord::label)
            {
                graph
                    .labels
                    .entry(label)
                    .and_modify(|found| *found = None)
                    .or_insert(Some(object));
            }
        }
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
        graph
    }

    pub(super) fn object(&self, id: &str) -> Option<&'a ObjectRecord> {
        self.objects.get(id).copied()
    }

    pub(super) fn named(&self, name: &str) -> Option<&'a ObjectRecord> {
        self.names.get(name).copied()
    }

    pub(super) fn labelled(&self, label: &str) -> Option<&'a ObjectRecord> {
        self.labels.get(label).copied().flatten()
    }

    pub(super) fn properties(&self, object: &ObjectRecord) -> &[&'a PropertyRecord] {
        self.properties
            .get(object.id().as_str())
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn property(&self, object: &ObjectRecord, name: &str) -> Option<&'a PropertyRecord> {
        self.properties(object)
            .iter()
            .copied()
            .find(|property| property.name == name)
    }

    /// The design feature or container made of the object.
    pub(super) fn design(&self, object: &ObjectRecord) -> Option<&NativeOwner> {
        self.design.get(id_key(object.id()))
    }

    /// The class of a Python object.
    pub(super) fn class(&self, object: &ObjectRecord) -> Option<Class<'a>> {
        proxy_class(self.property(object, "Proxy")?)
    }

    /// The class of an object of a CAM type.
    pub(super) fn path_class(&self, object: &ObjectRecord) -> Option<Class<'a>> {
        path_type(object).then(|| self.class(object)).flatten()
    }

    /// The object's label, or its name where it stores no label.
    pub(super) fn label(&self, object: &'a ObjectRecord) -> &'a str {
        self.property(object, "Label")
            .and_then(PropertyRecord::label)
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| object.name())
    }

    /// The objects that a link property names.
    pub(super) fn links(&self, object: &ObjectRecord, name: &str) -> Vec<&'a ObjectRecord> {
        self.property(object, name)
            .into_iter()
            .flat_map(PropertyRecord::links)
            .flatten()
            .filter(|target| target.document().is_none())
            .filter_map(|target| self.object(target.object()?))
            .collect()
    }

    pub(super) fn link(&self, object: &ObjectRecord, name: &str) -> Option<&'a ObjectRecord> {
        self.links(object, name).into_iter().next()
    }

    /// The points of a vector list, which is a side entry of a count and
    /// three reals for each point. A list that names no entry is empty.
    pub(super) fn points(&self, property: &PropertyRecord) -> Option<Vec<FinitePoint3>> {
        let [name] = property.side_entries() else {
            return property.side_entries().is_empty().then(Vec::new);
        };
        let entry = self.entries.get(name.as_str()).copied()?;
        let mut view = View::over_retained(entry.data());
        let count = usize::try_from(view.u32_le()?).ok()?;
        view.counted(cadmpeg_core::decode::u64_from_index(count), 24)?;
        (0..count)
            .map(|_| FinitePoint3::new(Point3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?)))
            .collect()
    }
}

/// The `value` attribute of the property's value element.
pub(super) fn value(property: &PropertyRecord) -> Option<&str> {
    property
        .values()
        .first()?
        .attributes
        .get("value")
        .map(String::as_str)
}

pub(super) fn number(property: &PropertyRecord) -> Option<f64> {
    value(property)?
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite())
}

pub(super) fn integer(property: &PropertyRecord) -> Option<i64> {
    value(property)?.parse().ok()
}

pub(super) fn flag(property: &PropertyRecord) -> Option<bool> {
    crate::native::parse_bool(value(property)?)
}

/// The strings of a string list.
pub(super) fn strings(property: &PropertyRecord) -> Vec<&str> {
    elements(property, "String", "value")
}

/// The integers of an integer list.
pub(super) fn integers(property: &PropertyRecord) -> Option<Vec<i64>> {
    elements(property, "I", "v")
        .into_iter()
        .map(|text| text.parse().ok())
        .collect()
}

/// The items of the list an enumeration stores beside its index.
pub(super) fn options(property: &PropertyRecord) -> Vec<&str> {
    elements(property, "Enum", "value")
}

/// The item of the stored list that an enumeration's index selects.
pub(super) fn option(property: &PropertyRecord) -> Option<&str> {
    let index = usize::try_from(integer(property)?).ok()?;
    options(property).get(index).copied()
}

fn elements<'p>(property: &'p PropertyRecord, tag: &str, attribute: &str) -> Vec<&'p str> {
    property
        .values()
        .iter()
        .filter(|value| value.tag == tag)
        .filter_map(|value| value.attributes.get(attribute).map(String::as_str))
        .collect()
}

/// A component of a vector property, by its axis.
pub(super) fn component(property: &PropertyRecord, axis: &str) -> Option<f64> {
    let attribute = match axis {
        "x" => "valueX",
        "y" => "valueY",
        "z" => "valueZ",
        _ => return None,
    };
    coordinate(property, attribute)
}

/// A component of the base of a placement, by its axis.
pub(super) fn base(property: &PropertyRecord, axis: &str) -> Option<f64> {
    let attribute = match axis {
        "x" => "Px",
        "y" => "Py",
        "z" => "Pz",
        _ => return None,
    };
    coordinate(property, attribute)
}

fn coordinate(property: &PropertyRecord, attribute: &str) -> Option<f64> {
    property
        .values()
        .first()?
        .attributes
        .get(attribute)?
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite())
}

pub(super) fn vector(property: &PropertyRecord) -> Option<[f64; 3]> {
    Some([
        component(property, "x")?,
        component(property, "y")?,
        component(property, "z")?,
    ])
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
