// SPDX-License-Identifier: Apache-2.0
//! Product ownership of Body history members and their sketches.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::products::ProductDefinition;

use crate::native::{ObjectRecord, ProductNodeRecord, PropertyRecord};
use crate::product::ParentMap;

pub(super) fn assign(
    features: &mut [Feature],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    products: &[ProductNodeRecord],
    definitions: &[ProductDefinition],
) {
    let mut properties_by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        properties_by_owner
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
    }
    let parents = ParentMap::new(products, objects, &properties_by_owner);
    let sketches = objects
        .iter()
        .filter(|object| super::super::is_sketch(&object.type_name))
        .map(|object| object.id().as_str())
        .collect::<BTreeSet<_>>();
    let mut owners = HashMap::<&str, BTreeSet<&str>>::new();
    let mut members = HashMap::new();
    for body in objects
        .iter()
        .filter(|object| super::super::is_body(&object.type_name))
    {
        let owned = properties_by_owner
            .get(body.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let Some(group) = super::super::body_membership_property(owned) else {
            continue;
        };
        for member in group
            .links()
            .iter()
            .flatten()
            .filter_map(crate::native::LinkTarget::object)
            .filter(|member| parents.coordinate(member) == Some(body.id().as_str()))
        {
            members.insert(member, body.id().as_str());
            owners.entry(member).or_default().insert(body.id().as_str());
        }
    }
    for object in objects {
        let Some(&body) = members.get(object.id().as_str()) else {
            continue;
        };
        let linked = properties_by_owner
            .get(object.id().as_str())
            .into_iter()
            .flatten()
            .flat_map(|property| property.links())
            .flatten()
            .filter(|link| link.document().is_none() && link.document_attribute().is_none())
            .filter_map(crate::native::LinkTarget::object);
        for sketch in object
            .dependencies
            .iter()
            .map(String::as_str)
            .chain(linked)
            .filter(|target| sketches.contains(target))
        {
            owners.entry(sketch).or_default().insert(body);
        }
    }
    let definitions = definitions
        .iter()
        .filter_map(|definition| Some((definition.native_ref.as_ref()?.as_str(), &definition.id)))
        .collect::<HashMap<_, _>>();
    for feature in features {
        feature.component = feature
            .native_ref
            .as_ref()
            .and_then(|object| owners.get(object.as_str()))
            .filter(|owners| owners.len() == 1)
            .and_then(BTreeSet::first)
            .and_then(|owner| definitions.get(owner).copied())
            .cloned();
    }
}
