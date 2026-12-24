// SPDX-License-Identifier: Apache-2.0
//! Parasolid attribute dictionary and the per-face producing-feature identity
//! it carries ([spec §5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/sldprt.md#4-typed-topology-records)).
//!
//! A partition stream declares its attribute families inline. Each family is a
//! definition record `00 50` whose identifier points to a name record `00 4f`.
//! Attribute instances `00 51` name their definition and the entity they hang
//! on. Integer payloads live in separate `00 52` list records the instance
//! references by node id.
//!
//! The `FACE_ID_2001` family binds a face to the history feature that produced
//! it. The `LAST_BODY_MODIFYING_FEATURE_ID` family binds a body to the last
//! modeling-history ordinal that wrote it. The `SWEntUnchanged` family binds a
//! face to the key of its `DisplayLists` table. Deltas streams carry no attribute
//! dictionary, so a deltas body yields no bindings.

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_parasolid::xt::attribute::{AttributeFacts, AttributeField, AttributeFieldValue};
use std::collections::{BTreeMap, HashMap};

use super::feature_source::FeatureSourceId;

/// Attribute family binding a face to its producing feature.
const FACE_ID: &str = "FACE_ID_2001";
const BODY_ID: &str = "ATOM_ID_2001";

/// Attribute family carrying a body's last native feature source identity.
const LAST_BODY_MODIFIER: &str = "LAST_BODY_MODIFYING_FEATURE_ID";

/// Attribute family carrying a face's `DisplayLists` table key.
const FACE_KEY: &str = "SWEntUnchanged";

const FACE_FIELDS: &[AttributeField] = &[
    AttributeField::Pointer,
    AttributeField::Pointer,
    AttributeField::Integer,
    AttributeField::Integer,
];
const BODY_FIELDS: &[AttributeField] = &[AttributeField::Pointer, AttributeField::Integer];
const FACE_KEY_FIELDS: &[AttributeField] = &[AttributeField::Integer];

/// Widths of a `FACE_ID_2001` list of one identity hop.
const NATIVE_FACE_ID_WIDTHS: std::ops::RangeInclusive<usize> = 4..=7;

/// Widths of a `FACE_ID_2001` list that states a feature-local face identity.
const FACE_ID_WIDTHS: std::ops::RangeInclusive<usize> = 5..=7;

/// Payload position of the producing feature's native source id.
const FACE_ID_FEATURE: usize = 1;

/// Payload position that is zero on a face-identity payload.
const FACE_ID_GUARD: usize = 3;

/// Payload position of the feature-local face identity.
const FACE_ID_LOCAL: usize = 4;

/// One face's producing-feature identity.
#[derive(Debug, Clone)]
pub(super) struct RawFaceAtom {
    /// Attribute id of the face bridge record owning the attribute.
    pub(super) face_attr: u32,
    pub(super) identity: Option<super::PersistentFaceIdentity>,
}

/// A persistent identity bound to an emitted face.
#[derive(Debug, Clone)]
pub(crate) struct FaceAtom {
    pub(crate) face: cadmpeg_ir::ids::FaceId,
    pub(crate) identity: super::PersistentFaceIdentity,
}

/// One body's last modifying history ordinal.
#[derive(Debug, Clone)]
pub(crate) struct BodyModifier {
    /// Attribute id of the body carrying the attribute.
    pub(super) body_attr: u32,
    /// Native source identity of the last modifying history feature.
    pub(crate) feature_source_id: FeatureSourceId,
    /// Emitted body identity, resolved once the graph retains its bodies.
    pub(crate) target: Option<String>,
}

/// The class name of every stated declaration, by node index; a declaration
/// that resolves no class has none.
pub(super) fn definition_table(facts: &AttributeFacts) -> HashMap<u32, Option<&str>> {
    facts
        .refused_definitions()
        .map(|xmt| (xmt, None))
        .chain(
            facts
                .classes
                .iter()
                .map(|class| (u32::from(class.xmt), Some(class.name.as_str()))),
        )
        .collect()
}

/// The owner and the first integer field of each instance of the class
/// `family` with the declared `fields`, in stream order. An instance whose
/// first integer field states no integer lane has no values.
fn family_values<'f>(
    facts: &'f AttributeFacts,
    family: &'static str,
    fields: &'static [AttributeField],
) -> impl Iterator<Item = (u32, Option<&'f [u32]>)> {
    facts.instances.iter().filter_map(move |instance| {
        let class = facts.classes.get(instance.class_index?)?;
        (class.name == family && class.field_codes == fields && instance.owner_xmt > 1)
            .then_some(())?;
        let first = fields
            .iter()
            .position(|field| *field == AttributeField::Integer)
            .filter(|_| instance.fields.len() == fields.len());
        let values = match first.and_then(|first| instance.fields.get(first)) {
            Some(AttributeFieldValue::Integer(values)) => Some(values.as_slice()),
            _ => None,
        };
        Some((instance.owner_xmt, values))
    })
}

/// Decode every `FACE_ID_2001` binding carried by one stream. A face of
/// merged faces has one binding for each of its lists.
pub(super) fn face_atoms(facts: &AttributeFacts) -> Vec<RawFaceAtom> {
    let mut out = Vec::new();
    for (face_attr, values) in family_values(facts, FACE_ID, FACE_FIELDS) {
        let Some((values, trailing_fields)) = values
            .filter(|values| FACE_ID_WIDTHS.contains(&values.len()) && values[FACE_ID_GUARD] == 0)
            .and_then(<[u32]>::split_first_chunk::<5>)
        else {
            continue;
        };
        let identity =
            FeatureSourceId::try_from(values[FACE_ID_FEATURE])
                .ok()
                .map(|feature_source_id| super::PersistentFaceIdentity {
                    feature_source_id,
                    local_id: values[FACE_ID_LOCAL],
                    trailing_fields: trailing_fields.to_vec(),
                });
        out.push(RawFaceAtom {
            face_attr,
            identity,
        });
    }
    out.sort_by_key(|atom| atom.face_attr);
    out
}

/// A complete native identity attached to one emitted topology entity.
#[derive(Debug, Clone)]
pub(crate) struct NativeIdentity<T> {
    pub(crate) target: T,
    pub(crate) values: Vec<u32>,
}

fn identity_payloads(
    facts: &AttributeFacts,
    family: &'static str,
    fields: &'static [AttributeField],
) -> Vec<(u32, Vec<u32>)> {
    unique_payloads(
        family_values(facts, family, fields)
            .filter_map(|(owner, values)| Some((owner, values?)))
            .filter(|(_, values)| matches!(values, [value] if *value != 0 && *value != u32::MAX))
            .map(|(owner, values)| (owner, values.to_vec()))
            .collect(),
    )
}

/// The `FACE_ID_2001` lists of the faces, each one identity hop, in stream
/// order. A face of merged faces carries one list for each of them.
pub(super) fn face_payloads(facts: &AttributeFacts) -> Vec<(u32, Vec<u32>)> {
    family_values(facts, FACE_ID, FACE_FIELDS)
        .filter_map(|(owner, values)| Some((owner, values?)))
        .filter(|(_, values)| {
            NATIVE_FACE_ID_WIDTHS.contains(&values.len())
                && values[FACE_ID_GUARD] == 0
                && (values.len() != 4 || values[0] == 36)
                && FeatureSourceId::try_from(values[FACE_ID_FEATURE]).is_ok()
                && values[2] != 0
                && values[2] != u32::MAX
        })
        .map(|(owner, values)| (owner, values.to_vec()))
        .collect()
}

pub(super) fn body_payloads(facts: &AttributeFacts) -> Vec<(u32, Vec<u32>)> {
    identity_payloads(facts, BODY_ID, BODY_FIELDS)
}

pub(super) fn face_keys(facts: &AttributeFacts) -> Vec<(u32, Vec<u32>)> {
    identity_payloads(facts, FACE_KEY, FACE_KEY_FIELDS)
}

/// The `FACE_ID_2001` lists of `faces` that are longer than a native list:
/// the lists whose first hop wraps the list of another face (§5), in the
/// order of `attributes`.
pub(crate) fn wrapped_face_lists(
    attributes: &[SourceAttribute],
    faces: &std::collections::HashSet<&FaceId>,
) -> Vec<NativeIdentity<FaceId>> {
    attributes
        .iter()
        .filter(|attribute| {
            attribute
                .name
                .strip_prefix(FACE_ID)
                .is_some_and(|field| field.starts_with('.'))
        })
        .filter_map(|attribute| {
            let AttributeTarget::Face(face) = &attribute.target.entity else {
                return None;
            };
            if !faces.contains(face) {
                return None;
            }
            let values = attribute
                .values
                .iter()
                .map(|value| match value {
                    Some(AttributeValue::Integer(value)) => u32::try_from(*value).ok(),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            (values.len() > *NATIVE_FACE_ID_WIDTHS.end()).then(|| NativeIdentity {
                target: face.clone(),
                values,
            })
        })
        .collect()
}

/// Each distinct payload of each owner, by owner, in the order first seen.
pub(super) fn distinct_payloads(payloads: Vec<(u32, Vec<u32>)>) -> Vec<(u32, Vec<u32>)> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<_> = payloads
        .into_iter()
        .filter(|payload| seen.insert(payload.clone()))
        .collect();
    out.sort_by_key(|(owner, _)| *owner);
    out
}

pub(super) fn unique_payloads(payloads: Vec<(u32, Vec<u32>)>) -> Vec<(u32, Vec<u32>)> {
    let mut found = HashMap::new();
    for (owner, values) in payloads {
        insert_consistent(&mut found, owner, values);
    }
    let mut out: Vec<_> = found
        .into_iter()
        .filter_map(|(owner, values)| Some((owner, values?)))
        .collect();
    out.sort_by_key(|(owner, _)| *owner);
    out
}

/// Decode every body-level last-modifier binding carried by one stream. A
/// body with an instance that states no feature, or with instances that state
/// different features, has none.
pub(super) fn body_modifiers(facts: &AttributeFacts) -> Vec<BodyModifier> {
    let mut found = BTreeMap::<u32, Option<FeatureSourceId>>::new();
    for (body_attr, values) in family_values(facts, LAST_BODY_MODIFIER, BODY_FIELDS) {
        let stated = match values {
            Some([value]) => FeatureSourceId::try_from(*value).ok(),
            _ => None,
        };
        found
            .entry(body_attr)
            .and_modify(|held| *held = held.filter(|held| Some(*held) == stated))
            .or_insert(stated);
    }
    found
        .into_iter()
        .filter_map(|(body_attr, feature_source_id)| {
            Some(BodyModifier {
                body_attr,
                feature_source_id: feature_source_id?,
                target: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
