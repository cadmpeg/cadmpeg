// SPDX-License-Identifier: Apache-2.0
//! `Draft` objects that the design states outside a Body.

use std::collections::{HashMap, HashSet};

use super::{clone, property, PropertyRecord};
use crate::native::ObjectRecord;

/// Whether the design states `object` as a feature because `Draft` made it: a
/// clone, or an object with a stored shape whose class is not read. The
/// product layer states an array, and the process a resource of a CAM job.
pub(super) fn is_feature(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    clone::is_clone(object, properties) || is_unread(object, properties)
}

fn is_unread(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    matches!(
        object.type_name.as_str(),
        "Part::FeaturePython" | "Part::Part2DObjectPython"
    ) && property(properties, "Proxy").is_some_and(|proxy| class(proxy).is_some())
        && property(properties, "PathResource").is_none()
        && property(properties, "Shape").is_some_and(|shape| !shape.side_entries().is_empty())
        && !crate::product::copies::is_draft_array(object, properties)
}

/// The module in the package `draftobjects` and the class that `proxy` names.
pub(super) fn class(proxy: &PropertyRecord) -> Option<(&str, Option<&str>)> {
    if proxy.type_name != "App::PropertyPythonObject" {
        return None;
    }
    proxy.values().iter().find_map(|value| {
        let attribute = |name| value.attributes.get(name).map(String::as_str);
        let module = attribute("module")?.strip_prefix("draftobjects.")?;
        Some((module, attribute("class")))
    })
}

/// The objects of `objects` for which [`is_feature`] holds.
pub(crate) fn features<'a>(
    objects: &'a [ObjectRecord],
    properties: &[PropertyRecord],
) -> HashSet<&'a str> {
    let named = properties
        .iter()
        .filter(|property| property.name == "Proxy" && class(property).is_some())
        .map(|property| property.owner.as_str())
        .collect::<HashSet<_>>();
    if named.is_empty() {
        return HashSet::new();
    }
    let mut owned = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        if named.contains(property.owner.as_str()) {
            owned
                .entry(property.owner.as_str())
                .or_default()
                .push(property);
        }
    }
    objects
        .iter()
        .filter(|object| {
            owned
                .get(object.id().as_str())
                .is_some_and(|owned| is_feature(object, owned))
        })
        .map(|object| object.id().as_str())
        .collect()
}
