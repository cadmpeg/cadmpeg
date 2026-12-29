// SPDX-License-Identifier: Apache-2.0
//! The first solid feature of each `PartDesign` body.

use super::{
    bool_property, is_body, is_boolean, is_dress_up, is_pattern, is_stored_geometry_feature,
    nonempty_link,
};
use crate::native::{body_membership_property, property};
use crate::native::{LinkTarget, ObjectRecord, PropertyRecord};
use crate::type_names::is_primitive;
use cadmpeg_core::body_count::{BodyEffect, EmptyBefore};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use std::collections::HashMap;

pub(super) fn is_solid_feature(kind: &str) -> bool {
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

fn base_is_empty(properties: &[&PropertyRecord], empty: impl Fn(&LinkTarget) -> bool) -> bool {
    property(properties, "BaseFeature").is_none_or(|property| {
        property.type_name == "App::PropertyLink"
            && property
                .links()
                .iter()
                .flatten()
                .all(|link| !nonempty_link(Some(link)) || empty(link))
    })
}

pub(super) fn starting_members<'a>(
    ctx: &DecodeContext<'_>,
    objects: &'a [ObjectRecord],
    properties_by_owner: &'a HashMap<&'a str, Vec<&'a PropertyRecord>>,
) -> Result<HashMap<&'a str, bool>, CodecError> {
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
        let mut state = if base_is_empty(owned, |_| false) {
            EmptyBefore::Empty
        } else {
            EmptyBefore::NonEmpty
        };
        let mut before = None;
        for member in group
            .links()
            .iter()
            .filter_map(|link| link.as_ref()?.object())
            .filter(|member| kinds.get(member).is_some_and(|kind| is_solid_feature(kind)))
        {
            let own = properties_by_owner
                .get(member)
                .map_or(&[][..], Vec::as_slice);
            let starts = state == EmptyBefore::Empty
                && base_is_empty(own, |base| {
                    base.document().is_none() && base.object() == before
                });
            starts_body.insert(member, starts);
            let effect = if starts && bool_property(ctx, own, "Suppressed")? == Some(true) {
                BodyEffect::None
            } else {
                BodyEffect::InPlace
            };
            state = state.after(effect);
            before = Some(member);
        }
    }
    Ok(starts_body)
}
