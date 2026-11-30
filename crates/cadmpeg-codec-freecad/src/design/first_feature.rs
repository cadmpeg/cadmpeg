// SPDX-License-Identifier: Apache-2.0
//! The first solid feature of each `PartDesign` body.

use super::{
    body_membership_property, is_body, is_boolean, is_dress_up, is_pattern, is_primitive,
    is_stored_geometry_feature, nonempty_link, property,
};
use crate::native::{ObjectRecord, PropertyRecord};
use std::collections::HashMap;

fn is_solid_feature(kind: &str) -> bool {
    let Some(name) = kind.strip_prefix("PartDesign::") else {
        return false;
    };
    is_primitive(kind)
        || is_stored_geometry_feature(kind)
        || is_boolean(kind)
        || is_dress_up(kind)
        || is_pattern(kind)
        || name == "FeatureBase"
        || name.starts_with("Additive")
        || name.starts_with("Subtractive")
        || matches!(
            name,
            "Pad" | "Pocket" | "Revolution" | "Groove" | "Loft" | "Pipe" | "Hole"
        )
}

fn link_is_empty(properties: &[&PropertyRecord], name: &str) -> bool {
    property(properties, name).is_none_or(|property| {
        property.type_name == "App::PropertyLink"
            && property
                .links()
                .iter()
                .all(|link| !nonempty_link(link.as_ref()))
    })
}

/// Whether each solid member is the first solid of an empty body.
pub(super) fn starting_members<'a>(
    objects: &'a [ObjectRecord],
    properties_by_owner: &'a HashMap<&'a str, Vec<&'a PropertyRecord>>,
) -> HashMap<&'a str, bool> {
    let kinds = objects
        .iter()
        .map(|object| (object.id().as_str(), object.type_name.as_str()))
        .collect::<HashMap<_, _>>();
    let mut starts_body = HashMap::new();
    for body in objects.iter().filter(|object| is_body(&object.type_name)) {
        let owned = properties_by_owner
            .get(body.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let Some(group) = body_membership_property(owned) else {
            continue;
        };
        for (index, member) in group
            .links()
            .iter()
            .filter_map(|link| link.as_ref()?.object())
            .filter(|member| kinds.get(member).is_some_and(|kind| is_solid_feature(kind)))
            .enumerate()
        {
            let own = properties_by_owner
                .get(member)
                .map_or(&[][..], Vec::as_slice);
            starts_body.insert(
                member,
                index == 0
                    && link_is_empty(owned, "BaseFeature")
                    && link_is_empty(own, "BaseFeature"),
            );
        }
    }
    starts_body
}
