// SPDX-License-Identifier: Apache-2.0
//! The objects and properties that the paths of a document's formulas name.

use std::collections::HashMap;

use super::cell_content::formula::{Origin, Path};
use super::is_spreadsheet;
use crate::native::{ObjectRecord, PropertyRecord};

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

pub(crate) struct Named<'a, 'p> {
    pub(crate) object: &'a ObjectRecord,
    pub(crate) rest: &'p [String],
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

    fn may_have(&self, object: &ObjectRecord, name: &str) -> bool {
        name.starts_with('_')
            || is_spreadsheet(&object.type_name)
            || object.type_name.starts_with("App::Link")
            || self.property(object, name).is_some()
    }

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
