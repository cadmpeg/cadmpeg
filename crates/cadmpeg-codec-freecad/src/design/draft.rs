// SPDX-License-Identifier: Apache-2.0
//! `Draft` objects that the design states outside a Body.

use std::collections::HashSet;

use super::{clone, PropertyRecord};
use crate::native::property;
use crate::native::ObjectRecord;

pub(super) fn is_feature(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    clone::is_clone(object, properties)
        || is_legacy_array(object, properties)
        || is_unread(object, properties)
}

pub(super) fn is_legacy_array(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    crate::native::is_python_proxy(
        object,
        properties,
        &["Part::FeaturePython"],
        "Draft",
        "_Array",
    ) && property(properties, "Shape").is_some_and(|shape| !shape.side_entries().is_empty())
        && property(properties, "Base").is_some_and(|base| {
            matches!(
                base.links(),
                [Some(link)] if link.document().is_none() && link.subelements().is_empty() && link.object().is_some()
            )
        })
}

fn is_unread(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    matches!(
        object.type_name.as_str(),
        "Part::FeaturePython" | "Part::Part2DObjectPython"
    ) && property(properties, "Proxy").is_some_and(|proxy| {
        class(proxy).is_some()
            || (object.type_name == "Part::FeaturePython" && is_arch_class(proxy))
    }) && property(properties, "PathResource").is_none()
        && property(properties, "Shape").is_some_and(|shape| !shape.side_entries().is_empty())
        && !crate::product::copies::is_draft_array(object, properties)
}

fn is_arch_class(proxy: &PropertyRecord) -> bool {
    proxy.type_name == "App::PropertyPythonObject"
        && proxy
            .sole_value(crate::property_type::PYTHON_TAG)
            .is_some_and(|value| {
                value
                    .attributes
                    .get("module")
                    .is_some_and(|module| module.starts_with("Arch"))
            })
}

pub(super) fn class(proxy: &PropertyRecord) -> Option<(&str, Option<&str>)> {
    if proxy.type_name != "App::PropertyPythonObject" {
        return None;
    }
    let value = proxy.sole_value(crate::property_type::PYTHON_TAG)?;
    let attribute = |name| value.attributes.get(name).map(String::as_str);
    let module = attribute("module")?.strip_prefix("draftobjects.")?;
    Some((module, attribute("class")))
}

pub(crate) fn features<'a>(
    objects: &'a [ObjectRecord],
    properties: &[PropertyRecord],
) -> HashSet<&'a str> {
    let named = properties
        .iter()
        .filter(|property| {
            property.name == "Proxy"
                && (class(property).is_some()
                    || is_arch_class(property)
                    || property.is_python_class("Draft", "_Array"))
        })
        .map(|property| property.owner.as_str())
        .collect::<HashSet<_>>();
    if named.is_empty() {
        return HashSet::new();
    }
    let owned = crate::native::properties_by_owner(
        properties
            .iter()
            .filter(|property| named.contains(property.owner.as_str())),
    );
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
