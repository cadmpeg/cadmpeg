// SPDX-License-Identifier: Apache-2.0
//! The objects and properties that the paths of a document's formulas name.

use std::collections::HashMap;

use super::cell_content::formula::{Origin, Path};
use super::is_spreadsheet;
use crate::native::{ObjectRecord, PropertyRecord};

/// The objects of a document and their properties, by the names that a formula
/// gives them.
pub(crate) struct Names<'a> {
    /// Each object by its id.
    by_id: HashMap<&'a str, &'a ObjectRecord>,
    /// Each object by its name.
    by_name: HashMap<&'a str, &'a ObjectRecord>,
    /// Each object by its label, where no other object has the label.
    by_label: HashMap<&'a str, Option<&'a ObjectRecord>>,
    /// Each property by the id of its object and its name.
    properties: HashMap<(&'a str, &'a str), &'a PropertyRecord>,
}

/// What a path names: an object, and the components of the path from the
/// object's property on.
pub(crate) struct Named<'a, 'p> {
    pub(crate) object: &'a ObjectRecord,
    /// Empty where the path has an indexer.
    pub(crate) rest: &'p [String],
    /// The link properties that the path follows to the object, in order.
    pub(crate) links: Vec<&'a PropertyRecord>,
}

impl<'a> Names<'a> {
    pub(crate) fn new(objects: &'a [ObjectRecord], properties: &'a [PropertyRecord]) -> Self {
        let mut names = Self {
            by_id: HashMap::new(),
            by_name: HashMap::new(),
            by_label: HashMap::new(),
            properties: HashMap::new(),
        };
        for object in objects {
            names.by_id.insert(object.id().as_str(), object);
            names.by_name.insert(object.name().as_str(), object);
        }
        for property in properties {
            let owner = property.owner.as_str();
            names
                .properties
                .entry((owner, property.name.as_str()))
                .or_insert(property);
            if let (Some(label), Some(object)) = (property.label(), names.by_id.get(owner)) {
                names
                    .by_label
                    .entry(label)
                    .and_modify(|found| *found = None)
                    .or_insert(Some(object));
            }
        }
        names
    }

    pub(crate) fn object(&self, id: &str) -> Option<&'a ObjectRecord> {
        self.by_id.get(id).copied()
    }

    pub(crate) fn named(&self, name: &str) -> Option<&'a ObjectRecord> {
        self.by_name.get(name).copied()
    }

    pub(crate) fn property(&self, object: &ObjectRecord, name: &str) -> Option<&'a PropertyRecord> {
        self.properties.get(&(object.id().as_str(), name)).copied()
    }

    /// What `path` names in a formula of `own`, `None` where it names something
    /// outside the document. A path of one component, or one
    /// that starts with `.`, names a property of `own`; a longer path names a
    /// property of the object its first component names, by name and then by
    /// label. It names a property of `own` where no object has the name, or
    /// where that object has no such property and `own` has the first component
    /// as one. A component after a link names a property of the object that the
    /// link names.
    pub(crate) fn resolve<'p>(
        &self,
        own: &'a ObjectRecord,
        path: &'p Path,
    ) -> Option<Named<'a, 'p>> {
        if path.origin == Origin::Outside {
            return None;
        }
        let components = path.components.as_slice();
        let (mut object, mut rest) = match components.split_first() {
            Some((first, rest)) if path.origin != Origin::Own && !rest.is_empty() => {
                let label = path.origin == Origin::Label;
                let named = self.named(first).filter(|_| !label);
                let named = named.or_else(|| self.by_label.get(first.as_str()).copied().flatten());
                match named {
                    Some(object)
                        if label
                            || self.may_have(object, &rest[0])
                            || self.property(own, first).is_none() =>
                    {
                        (object, rest)
                    }
                    _ => (own, components),
                }
            }
            _ => (own, components),
        };
        if path.indexed {
            rest = &[];
        }
        let mut links = Vec::new();
        while let [first, tail @ ..] = rest {
            let Some((property, target)) = (!tail.is_empty())
                .then(|| self.linked(object, first))
                .flatten()
            else {
                break;
            };
            links.push(property);
            (object, rest) = (target, tail);
        }
        Some(Named {
            object,
            rest,
            links,
        })
    }

    /// Whether `object` can have the property `name`. The document does not
    /// store the cells of a sheet, the properties that a link takes from its
    /// object, and the pseudo properties of `FreeCAD` as properties.
    fn may_have(&self, object: &ObjectRecord, name: &str) -> bool {
        name.starts_with('_')
            || is_spreadsheet(&object.type_name)
            || object.type_name.starts_with("App::Link")
            || self.property(object, name).is_some()
    }

    /// The link property `name` of `object` and the other object that it names
    /// in the document.
    fn linked(
        &self,
        object: &ObjectRecord,
        name: &str,
    ) -> Option<(&'a PropertyRecord, &'a ObjectRecord)> {
        let property = self.property(object, name)?;
        let single = matches!(
            property.type_name.as_str(),
            "App::PropertyLink"
                | "App::PropertyLinkChild"
                | "App::PropertyLinkGlobal"
                | "App::PropertyLinkHidden"
                | "App::PropertyXLink"
        );
        if !single || refused(property) {
            return None;
        }
        let [Some(link)] = property.links() else {
            return None;
        };
        if link.document().is_some() || !link.subelements().is_empty() {
            return None;
        }
        let target = self.object(link.object()?)?;
        (target.id() != object.id()).then_some((property, target))
    }
}

impl<'a> Named<'a, '_> {
    /// The parameter that `find` gives for the object and the path from its
    /// property on. The flag states that the path goes on to the `Value` of
    /// the parameter, the number of a quantity in the unit that `FreeCAD`
    /// stores it in.
    pub(crate) fn parameter<P>(
        &self,
        find: impl Fn(&'a ObjectRecord, &[String]) -> Option<P>,
    ) -> Option<(P, bool)> {
        if let Some(parameter) = find(self.object, self.rest) {
            return Some((parameter, false));
        }
        let (last, rest) = self.rest.split_last()?;
        if last != "Value" {
            return None;
        }
        Some((find(self.object, rest)?, true))
    }
}

/// Whether the value of a link property is a tuple or `None`: an `XLink` that
/// stores a sub-name, or a link that stores no target.
pub(crate) fn refused(property: &PropertyRecord) -> bool {
    property.values().iter().any(|value| {
        let empty = |key: &str| value.attributes.get(key).is_some_and(String::is_empty);
        match (property.type_name.as_str(), value.tag.as_str()) {
            ("App::PropertyXLink", "XLink") => {
                empty("name")
                    || value.attributes.contains_key("sub")
                    || value.attributes.contains_key("count")
            }
            (
                "App::PropertyLink"
                | "App::PropertyLinkChild"
                | "App::PropertyLinkGlobal"
                | "App::PropertyLinkHidden",
                "Link",
            ) => empty("value"),
            _ => false,
        }
    })
}
