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

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::xt::emitted::attribute::{self as shared, NATIVE_FACE_ID_WIDTHS};
use std::collections::HashMap;

use super::feature_source::FeatureSourceId;

/// Attribute family binding a face to its producing feature.
const FACE_ID: &str = "FACE_ID_2001";
const BODY_ID: &str = "ATOM_ID_2001";

/// Attribute family carrying a body's last native feature source identity.
const LAST_BODY_MODIFIER: &str = "LAST_BODY_MODIFYING_FEATURE_ID";

/// Attribute family carrying a face's `DisplayLists` table key.
const FACE_KEY: &str = "SWEntUnchanged";

const FACE_FIELDS: &[u8] = &[9, 9, 1, 1];
const BODY_FIELDS: &[u8] = &[9, 1];
const FACE_KEY_FIELDS: &[u8] = &[1];

/// Widths of an `FACE_ID_2001` payload list.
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

/// The attribute definitions, integer lists, and attribute instances of one
/// stream.
pub(crate) struct Records(shared::Records);

impl Records {
    /// Scan a stream body for its attribute records.
    pub(crate) fn scan(buf: &[u8]) -> Self {
        Self(shared::Records::scan(buf))
    }

    /// The attribute records of a node sequence.
    pub(crate) fn from_nodes(records: &PrimaryRecords<'_>) -> Option<Self> {
        shared::Records::from_nodes(records).map(Self)
    }

    /// The definition records of the stream.
    fn definitions(&self) -> &HashMap<u32, Option<shared::NamedDefinition>> {
        &self.0.definitions
    }

    /// The instances of `family` among the supported definitions.
    fn instances_of<'r>(
        &'r self,
        supported: &'r HashMap<u32, &'static str>,
        family: &'static str,
    ) -> impl Iterator<Item = &'r shared::Instance> + 'r {
        self.0.instances_of(supported, family)
    }

    /// The attribute instances in stream order.
    #[cfg(test)]
    pub(crate) fn instances(&self) -> &[shared::Instance] {
        &self.0.instances
    }

    /// The integer list named by the first integer field of `instance`.
    fn payload<'r>(&'r self, instance: &shared::Instance, fields: &[u8]) -> Option<&'r [u32]> {
        self.0.payload(instance, fields)
    }
}

/// Stream-local attribute definitions with unique names or withheld conflicts.
type DefinitionTable = HashMap<u32, Option<String>>;

fn consistent_insert<T: PartialEq>(found: &mut HashMap<u32, Option<T>>, node: u32, value: T) {
    match found.entry(node) {
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(Some(value));
        }
        std::collections::hash_map::Entry::Occupied(mut entry) => {
            if entry
                .get()
                .as_ref()
                .is_some_and(|previous| previous != &value)
            {
                *entry.get_mut() = None;
            }
        }
    }
}

/// Resolve the stream-local attribute-definition table.
pub(super) fn definition_table(records: &Records) -> DefinitionTable {
    records
        .definitions()
        .iter()
        .map(|(node, family)| (*node, family.as_ref().map(|family| family.name.clone())))
        .collect()
}

/// Map definition-record node ids to the two supported native attribute
/// families whose payload consumers are implemented here.
fn supported_definitions(records: &Records) -> HashMap<u32, &'static str> {
    let mut supported = HashMap::new();
    for (node, family) in records.definitions() {
        let Some(family) = family else {
            continue;
        };
        let family = match family.name.as_str() {
            FACE_ID if family.fields == FACE_FIELDS => FACE_ID,
            LAST_BODY_MODIFIER if family.fields == BODY_FIELDS => LAST_BODY_MODIFIER,
            BODY_ID if family.fields == BODY_FIELDS => BODY_ID,
            FACE_KEY if family.fields == FACE_KEY_FIELDS => FACE_KEY,
            _ => continue,
        };
        supported.insert(*node, family);
    }
    supported
}

/// The first integer field's supported persistent face payload.
struct FacePayload<'a> {
    values: &'a [u32; 5],
    trailing_fields: &'a [u32],
}

fn face_payload<'a>(records: &'a Records, instance: &shared::Instance) -> Option<FacePayload<'a>> {
    records
        .payload(instance, FACE_FIELDS)
        .filter(|values| {
            FACE_ID_WIDTHS.contains(&values.len()) && values.get(FACE_ID_GUARD) == Some(&0)
        })
        .and_then(|values| values.split_first_chunk::<5>())
        .map(|(values, trailing_fields)| FacePayload {
            values,
            trailing_fields,
        })
}

/// Decode every `FACE_ID_2001` binding carried by one stream. A face of
/// merged faces has one binding for each of its lists.
pub(super) fn face_atoms(records: &Records) -> Vec<RawFaceAtom> {
    let supported = supported_definitions(records);
    let mut out = Vec::new();
    for instance in records.instances_of(&supported, FACE_ID) {
        let face_attr = instance.owner;
        if face_attr <= 1 {
            continue;
        }
        let Some(FacePayload {
            values,
            trailing_fields,
        }) = face_payload(records, instance)
        else {
            continue;
        };
        let identity = if let Ok(feature_source_id) =
            super::feature_source::FeatureSourceId::try_from(values[FACE_ID_FEATURE])
        {
            Some(super::PersistentFaceIdentity {
                feature_source_id,
                local_id: values[FACE_ID_LOCAL],
                trailing_fields: trailing_fields.to_vec(),
            })
        } else {
            None
        };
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
    records: &Records,
    family: &'static str,
    fields: &[u8],
) -> Vec<(u32, Vec<u32>)> {
    let supported = supported_definitions(records);
    let mut found = HashMap::<u32, Option<Vec<u32>>>::new();
    for instance in records.instances_of(&supported, family) {
        let owner = instance.owner;
        if owner <= 1 {
            continue;
        }
        let Some(values) = records.payload(instance, fields) else {
            continue;
        };
        if values.len() == 1 && values[0] != 0 && values[0] != u32::MAX {
            consistent_insert(&mut found, owner, values.to_vec());
        }
    }
    let mut out: Vec<_> = found
        .into_iter()
        .filter_map(|(owner, values)| Some((owner, values?)))
        .collect();
    out.sort_by_key(|(owner, _)| *owner);
    out
}

/// The `FACE_ID_2001` lists of the faces, each one identity hop, in stream
/// order. A face of merged faces carries one list for each of them.
pub(super) fn face_payloads(records: &Records) -> Vec<(u32, Vec<u32>)> {
    let supported = supported_definitions(records);
    let mut out = Vec::new();
    for instance in records.instances_of(&supported, FACE_ID) {
        let owner = instance.owner;
        if owner <= 1 {
            continue;
        }
        if let Some(values) = records.payload(instance, FACE_FIELDS).filter(|values| {
            NATIVE_FACE_ID_WIDTHS.contains(&values.len())
                && values.get(FACE_ID_GUARD) == Some(&0)
                && (values.len() != 4 || values[0] == 36)
                && FeatureSourceId::try_from(values[FACE_ID_FEATURE]).is_ok()
                && values[2] != 0
                && values[2] != u32::MAX
        }) {
            out.push((owner, values.to_vec()));
        }
    }
    out
}

pub(super) fn body_payloads(records: &Records) -> Vec<(u32, Vec<u32>)> {
    identity_payloads(records, BODY_ID, BODY_FIELDS)
}

pub(super) fn face_keys(records: &Records) -> Vec<(u32, Vec<u32>)> {
    identity_payloads(records, FACE_KEY, FACE_KEY_FIELDS)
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
        consistent_insert(&mut found, owner, values);
    }
    let mut out: Vec<_> = found
        .into_iter()
        .filter_map(|(owner, values)| Some((owner, values?)))
        .collect();
    out.sort_by_key(|(owner, _)| *owner);
    out
}

/// Decode every body-level last-modifier binding carried by one stream.
pub(super) fn body_modifiers(records: &Records) -> Vec<BodyModifier> {
    let supported = supported_definitions(records);
    let mut found = HashMap::<u32, Option<BodyModifier>>::new();
    for instance in records.instances_of(&supported, LAST_BODY_MODIFIER) {
        let body_attr = instance.owner;
        if body_attr <= 1 {
            continue;
        }
        let Some(feature_source_id) = records
            .payload(instance, BODY_FIELDS)
            .filter(|values| values.len() == 1)
            .and_then(|values| FeatureSourceId::try_from(values[0]).ok())
        else {
            found.insert(body_attr, None);
            continue;
        };
        let modifier = BodyModifier {
            body_attr,
            feature_source_id,
            target: None,
        };
        match found.get_mut(&body_attr) {
            Some(slot)
                if slot.as_ref().is_some_and(|previous| {
                    previous.feature_source_id != modifier.feature_source_id
                }) =>
            {
                *slot = None;
            }
            Some(None) => {}
            Some(Some(_)) => {}
            None => {
                found.insert(body_attr, Some(modifier));
            }
        }
    }
    let mut out: Vec<_> = found.into_values().flatten().collect();
    out.sort_by_key(|modifier| modifier.body_attr);
    out
}

/// The generated attribute layouts must match the shared parser constants.
const _: () = {
    assert!(
        crate::layout::attribute_definition_short_refs::LEN
            == shared::attribute_definition_short_refs::LEN
    );
    assert!(
        crate::layout::attribute_definition_short_refs::FIELD_COUNT
            == shared::attribute_definition_short_refs::FIELD_COUNT
    );
    assert!(
        crate::layout::attribute_definition_short_refs::NODE_INDEX
            == shared::attribute_definition_short_refs::NODE_INDEX
    );
    assert!(
        crate::layout::attribute_definition_short_refs::NEXT_DEFINITION
            == shared::attribute_definition_short_refs::NEXT_DEFINITION
    );
    assert!(
        crate::layout::attribute_definition_short_refs::IDENTIFIER
            == shared::attribute_definition_short_refs::IDENTIFIER
    );
    assert!(
        crate::layout::attribute_definition_short_refs::ACTIONS
            == shared::attribute_definition_short_refs::ACTIONS
    );
    assert!(
        crate::layout::attribute_definition_short_refs::FIELD_NAMES
            == shared::attribute_definition_short_refs::FIELD_NAMES
    );
    assert!(
        crate::layout::attribute_definition_short_refs::LEGAL_OWNERS
            == shared::attribute_definition_short_refs::LEGAL_OWNERS
    );
};

const _: () = {
    assert!(
        crate::layout::attribute_instance_00_51::ZERO_SELECTOR
            == shared::attribute_instance_00_51::ZERO_SELECTOR
    );
    assert!(
        crate::layout::attribute_instance_00_51::DEFINITION_NODE_ID
            == shared::attribute_instance_00_51::DEFINITION_NODE_ID
    );
    assert!(
        crate::layout::attribute_instance_00_51::OWNER_ATTRIBUTE_ID
            == shared::attribute_instance_00_51::OWNER_ATTRIBUTE_ID
    );
};

const _: () = {
    assert!(
        crate::layout::attribute_short_references::LEN == shared::attribute_short_references::LEN
    );
    assert!(
        crate::layout::attribute_short_references::VALUE_COUNT
            == shared::attribute_short_references::VALUE_COUNT
    );
    assert!(
        crate::layout::attribute_short_references::NODE_INDEX
            == shared::attribute_short_references::NODE_INDEX
    );
    assert!(
        crate::layout::attribute_short_references::SEQUENCE
            == shared::attribute_short_references::SEQUENCE
    );
    assert!(
        crate::layout::attribute_short_references::OWNER
            == shared::attribute_short_references::OWNER
    );
};

#[cfg(test)]
mod tests;
