// SPDX-License-Identifier: Apache-2.0
//! Product ownership of Body history members and their sketches.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::products::ProductDefinition;

use cadmpeg_ir::report::loss::LossNote;

use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, ProductNodeRecord, PropertyRecord};
use crate::product::ParentMap;

pub(super) fn assign(
    features: &mut [Feature],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    products: &[ProductNodeRecord],
    definitions: &[ProductDefinition],
    spanned: &BTreeSet<String>,
    losses: &mut Vec<LossNote>,
) {
    let properties_by_owner = crate::native::properties_by_owner(properties);
    let parents = ParentMap::new(products, objects, &properties_by_owner);
    let sketches = objects
        .iter()
        .filter(|object| crate::type_names::is_sketch(&object.type_name))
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
        let Some(group) = crate::native::body_membership_property(owned) else {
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
    let mut candidates = HashMap::<&str, BTreeSet<&str>>::new();
    let mut sources = HashMap::<&str, BTreeSet<String>>::new();
    for object in objects {
        let Some(&body) = members.get(object.id().as_str()) else {
            continue;
        };
        for property in properties_by_owner
            .get(object.id().as_str())
            .into_iter()
            .flatten()
        {
            for sketch in property
                .links()
                .iter()
                .flatten()
                .filter(|link| link.document().is_none() && link.document_attribute().is_none())
                .filter_map(crate::native::LinkTarget::object)
                .filter(|target| sketches.contains(target))
            {
                candidates.entry(sketch).or_default().insert(body);
                if !owners.contains_key(sketch) {
                    let kind = if super::super::operand::is_sketch_carrier(&property.name) {
                        "operand"
                    } else {
                        "fallback"
                    };
                    sources.entry(sketch).or_default().insert(format!(
                        "{kind} {}.{}",
                        object.id().as_str(),
                        property.name
                    ));
                }
            }
        }
        for sketch in object
            .dependencies
            .iter()
            .map(String::as_str)
            .filter(|target| sketches.contains(target))
        {
            candidates.entry(sketch).or_default().insert(body);
            if !owners.contains_key(sketch) {
                sources
                    .entry(sketch)
                    .or_default()
                    .insert(format!("fallback {}.ObjectDeps", object.id().as_str()));
            }
        }
    }
    for sketch in sketches {
        if owners.contains_key(sketch) {
            continue;
        }
        let Some(bodies) = candidates.remove(sketch) else {
            continue;
        };
        let action = if bodies.len() == 1 {
            "inferred"
        } else {
            "withheld"
        };
        losses.push(FreecadLossCode::DesignComponentUnstated.note(format!(
            "sketch {sketch:?}: component {action}; candidate Bodies {bodies:?}; links {:?}",
            sources.get(sketch)
        )));
        owners.insert(sketch, bodies);
    }
    let definitions = definitions
        .iter()
        .filter_map(|definition| Some((definition.native_ref.as_ref()?.as_str(), &definition.id)))
        .collect::<HashMap<_, _>>();
    for feature in features {
        feature.component = (spanned.len() > 1)
            .then(|| {
                feature
                    .native_ref
                    .as_ref()
                    .and_then(|object| owners.get(object.as_str()))
                    .filter(|owners| owners.len() == 1)
                    .and_then(BTreeSet::first)
                    .and_then(|owner| definitions.get(owner).copied())
                    .filter(|id| spanned.contains(id.as_str()))
                    .cloned()
            })
            .flatten();
    }
}
