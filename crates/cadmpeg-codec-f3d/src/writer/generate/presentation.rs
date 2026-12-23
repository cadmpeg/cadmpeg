// SPDX-License-Identifier: Apache-2.0
//! Shared Design type registration and browser-node identities for generated output.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use sha2::{Digest, Sha256};

use crate::design::body::{
    BODY_MAP_CARRIER_BASE_TYPE_GUID, BODY_MAP_CARRIER_TYPE_GUID, BODY_MAP_CARRIER_TYPE_VERSION,
};
use crate::native::F3dNative;
use crate::records::entity_header::{SegmentType, DESIGN_MODULE_BODY, DESIGN_MODULE_FUSION};
use crate::records::presentation::{
    BROWSER_NODE_BASE_TYPE_GUID, BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION,
};

use super::attributes::{source_less_body_key, AttributeIndex};

/// Base type of every sketch-curve class (`f3d.md` §3.1).
const SKETCH_CURVE_BASE_TYPE_GUID: &str = "9FF71F46-205F-484B-A2B5-A245D0D8FE33";
const SKETCH_CURVE_BASE_PARENT_TYPE_GUID: &str = "8E9D588C-28EF-43C4-B9A6-AA5430A68D4B";
const SKETCH_CURVE_BASE_TYPE_VERSION: u32 = 9;
const DESIGN_MODULE_GEOMETRY: &str = "Geometry";

/// A type GUID as a type-table row stores it: hexadecimal digits and
/// hyphens, 36 to 38 characters (f3d.md §3.1 type tables store the base GUID
/// `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` in 37).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::writer::generate) struct GeneratedGuidText(String);

impl GeneratedGuidText {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for GeneratedGuidText {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if (36..=38).contains(&value.len())
            && value.starts_with(|character: char| character.is_ascii_hexdigit())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        {
            Ok(Self(value))
        } else {
            Err(format!(
                "Design type GUID {value:?} is not hexadecimal digits and hyphens"
            ))
        }
    }
}

/// One row of the type table: a type GUID, its base type, its version and
/// its add-in. A root type has no base and an empty add-in.
#[derive(Debug, Clone, Copy)]
pub(in crate::writer::generate) struct TypeRow {
    pub(super) guid: &'static str,
    pub(super) base: Option<&'static str>,
    pub(super) version: u32,
    pub(super) module: &'static str,
}

/// One type-table row after generated record types have been registered.
pub(in crate::writer::generate) struct GeneratedDesignType {
    pub(super) type_guid: GeneratedGuidText,
    pub(super) base_type_guid: Option<GeneratedGuidText>,
    pub(super) version: u32,
    pub(super) module: String,
    pub(super) entity_ids: Vec<u64>,
}

impl TryFrom<&SegmentType> for GeneratedDesignType {
    type Error = CodecError;
    fn try_from(value: &SegmentType) -> Result<Self, Self::Error> {
        Ok(Self {
            type_guid: value
                .type_guid
                .as_str()
                .to_owned()
                .try_into()
                .map_err(CodecError::NotImplemented)?,
            base_type_guid: value
                .base_type_guid
                .value()
                .map(|guid| GeneratedGuidText::try_from(guid.as_str().to_owned()))
                .transpose()
                .map_err(CodecError::NotImplemented)?,
            version: value.version,
            module: value.module.clone(),
            entity_ids: value.entities.values().copied().collect(),
        })
    }
}

/// One generated browser node joined to a body-map entity suffix.
pub(super) struct GeneratedBrowserNode {
    pub(super) body: cadmpeg_ir::ids::BodyId,
    pub(super) entity_suffix: u64,
    pub(super) node_guid: String,
    pub(super) record_index: u32,
    pub(super) visible: bool,
}

/// A nonempty ordered map from ASM body keys to Design entity suffixes.
pub(super) struct GeneratedBodyMapEntries(BTreeMap<u64, u64>);

impl GeneratedBodyMapEntries {
    fn new(entries: BTreeMap<u64, u64>) -> Option<Self> {
        (!entries.is_empty()).then_some(Self(entries))
    }

    /// The ordered body-map entries.
    pub(super) fn as_map(&self) -> &BTreeMap<u64, u64> {
        &self.0
    }
}

/// A generated body map and its registered identity.
pub(in crate::writer::generate) struct GeneratedBodyMap {
    pub(super) entries: GeneratedBodyMapEntries,
    pub(super) record_index: u32,
    pub(super) class_tag: crate::records::references::DesignClassTag,
}

/// Generated browser nodes and their registered class.
pub(in crate::writer::generate) struct GeneratedBrowserNodes {
    pub(super) nodes: Vec<GeneratedBrowserNode>,
    pub(super) class_tag: crate::records::references::DesignClassTag,
}

/// Which bodies the body map and the browser nodes list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BodySelection {
    /// The bodies whose visibility the document states.
    Stated,
    /// Every body; an unstated visibility is written as shown, Fusion's
    /// default.
    Every,
}

/// The common registry consumed by both generated Design streams.
pub(super) struct GeneratedDesignRegistry {
    pub(super) types: Vec<GeneratedDesignType>,
    pub(super) body_map: Option<GeneratedBodyMap>,
    pub(super) browser_nodes: Option<GeneratedBrowserNodes>,
    pub(super) guessed_visible: Vec<String>,
    used_record_indices: BTreeSet<u32>,
    next_record_index: u32,
}

impl GeneratedDesignRegistry {
    pub(super) fn new(
        target: &CadIr,
        native: &F3dNative,
        attributes: &AttributeIndex<'_>,
        selection: BodySelection,
    ) -> Result<Self, CodecError> {
        let visibility_by_body = native
            .body_visibilities
            .iter()
            .map(|visibility| (visibility.body.as_str(), visibility))
            .collect::<BTreeMap<_, _>>();
        let mut body_map = BTreeMap::new();
        let mut suffixes = BTreeSet::new();
        let mut pending = Vec::new();
        let mut guessed_visible = Vec::new();

        let mut keys = Vec::with_capacity(target.geometry.bodies.len());
        for body in &target.geometry.bodies {
            keys.push(source_less_body_key(attributes, body)?);
        }
        let stored_keys = keys
            .iter()
            .filter_map(|key| u64::try_from(*key).ok())
            .collect::<BTreeSet<_>>();
        for ((ordinal, body), key) in (0_u64..).zip(&target.geometry.bodies).zip(keys) {
            let metadata = visibility_by_body.get(body.id.as_str()).copied();
            let stated = body
                .visible
                .or_else(|| metadata.map(|metadata| metadata.visible));
            let visible = match (stated, selection) {
                (Some(visible), _) => visible,
                (None, BodySelection::Every) => {
                    guessed_visible.push(body.id.to_string());
                    true
                }
                (None, BodySelection::Stated) => continue,
            };
            // A body that stores no ASM body key is selected by its ordinal
            // among the written bodies (f3d.md §3.1).
            let asm_body_key = match u64::try_from(key) {
                Ok(key) => key,
                Err(_) if !stored_keys.contains(&ordinal) => ordinal,
                Err(_) => {
                    return Err(CodecError::NotImplemented(format!(
                        "source-less F3D body {} stores no ASM body key, and another body stores its ordinal {ordinal} as its key",
                        body.id
                    )))
                }
            };
            let entity_suffix = metadata.map_or(asm_body_key, |metadata| metadata.entity_suffix);
            if body_map.insert(asm_body_key, entity_suffix).is_some() {
                return Err(CodecError::malformed(format_args!(
                    "multiple source-less F3D bodies use ASM body key {asm_body_key}"
                )));
            }
            if !suffixes.insert(entity_suffix) {
                return Err(CodecError::malformed(format_args!(
                    "multiple source-less F3D bodies use Design entity {entity_suffix}"
                )));
            }
            pending.push((entity_suffix, &body.id, visible));
        }

        let mut used_record_indices = native
            .design_types
            .iter()
            .flat_map(|design_type| design_type.entities.values().copied())
            .filter_map(|entity| u32::try_from(entity).ok())
            .collect::<BTreeSet<_>>();
        used_record_indices.extend(
            native
                .design_record_headers
                .iter()
                .map(|header| header.record_index),
        );
        used_record_indices.extend(
            native
                .design_entity_headers
                .iter()
                .filter_map(|header| u32::try_from(header.entity_id.suffix()).ok()),
        );
        used_record_indices.extend(
            body_map
                .values()
                .filter_map(|entity_suffix| u32::try_from(*entity_suffix).ok()),
        );
        let mut next_record_index = if body_map.is_empty() && pending.is_empty() {
            0
        } else {
            used_record_indices
                .last()
                .copied()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| {
                    CodecError::NotImplemented("F3D Design record index space is full".into())
                })?
        };

        let body_map = GeneratedBodyMapEntries::new(body_map)
            .map(|entries| {
                let record_index =
                    allocate_record_index(&mut used_record_indices, &mut next_record_index)?;
                Ok::<_, CodecError>((entries, record_index))
            })
            .transpose()?;
        pending.sort_by_key(|(entity_suffix, _, _)| *entity_suffix);
        let mut browser_nodes = Vec::new();
        for (entity_suffix, body_id, visible) in pending {
            let record_index =
                allocate_record_index(&mut used_record_indices, &mut next_record_index)?;
            browser_nodes.push(GeneratedBrowserNode {
                body: body_id.clone(),
                entity_suffix,
                node_guid: deterministic_guid("browser-node", body_id.as_str()),
                record_index,
                visible,
            });
        }

        let mut types = native
            .design_types
            .iter()
            .map(GeneratedDesignType::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        let body_map = body_map
            .map(|(entries, record_index)| {
                let type_index = register_generated_type(
                    &mut types,
                    TypeRow {
                        guid: BODY_MAP_CARRIER_TYPE_GUID,
                        base: Some(BODY_MAP_CARRIER_BASE_TYPE_GUID),
                        version: BODY_MAP_CARRIER_TYPE_VERSION,
                        module: DESIGN_MODULE_BODY,
                    },
                    vec![u64::from(record_index)],
                )?;
                Ok::<_, CodecError>(GeneratedBodyMap {
                    entries,
                    record_index,
                    class_tag: dynamic_class_tag(type_index)?,
                })
            })
            .transpose()?;
        let browser_nodes = (!browser_nodes.is_empty())
            .then(|| {
                let type_index = register_generated_type(
                    &mut types,
                    TypeRow {
                        guid: BROWSER_NODE_TYPE_GUID,
                        base: Some(BROWSER_NODE_BASE_TYPE_GUID),
                        version: BROWSER_NODE_TYPE_VERSION,
                        module: DESIGN_MODULE_FUSION,
                    },
                    browser_nodes
                        .iter()
                        .map(|node| u64::from(node.record_index))
                        .collect(),
                )?;
                Ok::<_, CodecError>(GeneratedBrowserNodes {
                    nodes: browser_nodes,
                    class_tag: dynamic_class_tag(type_index)?,
                })
            })
            .transpose()?;

        if native.sketch_curve_identities.iter().any(|curve| {
            curve.construction.is_some()
                && matches!(
                    curve.geometry,
                    Some(
                        crate::records::sketch_geometry::SketchCurveGeometry::Line { .. }
                            | crate::records::sketch_geometry::SketchCurveGeometry::Arc { .. }
                    )
                )
        }) && !types.iter().any(|row| {
            row.module == DESIGN_MODULE_GEOMETRY
                && row
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(SKETCH_CURVE_BASE_TYPE_GUID)
        }) {
            register_generated_type(
                &mut types,
                TypeRow {
                    guid: SKETCH_CURVE_BASE_TYPE_GUID,
                    base: Some(SKETCH_CURVE_BASE_PARENT_TYPE_GUID),
                    version: SKETCH_CURVE_BASE_TYPE_VERSION,
                    module: DESIGN_MODULE_GEOMETRY,
                },
                Vec::new(),
            )?;
        }

        Ok(Self {
            types,
            body_map,
            browser_nodes,
            guessed_visible,
            used_record_indices,
            next_record_index,
        })
    }

    /// A registry of `types` alone, with no body map or browser node.
    pub(super) fn from_types(types: Vec<GeneratedDesignType>) -> Self {
        let used_record_indices = types
            .iter()
            .flat_map(|row| &row.entity_ids)
            .filter_map(|&index| u32::try_from(index).ok())
            .collect::<BTreeSet<_>>();
        let next_record_index = used_record_indices.last().copied().unwrap_or(0);
        Self {
            types,
            body_map: None,
            browser_nodes: None,
            guessed_visible: Vec::new(),
            used_record_indices,
            next_record_index,
        }
    }

    /// The version of the segment's sketch-curve base type, when registered uniquely.
    pub(super) fn sketch_curve_base_version(&self) -> Option<u32> {
        let mut rows = self.types.iter().filter(|row| {
            row.module == DESIGN_MODULE_GEOMETRY
                && row
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(SKETCH_CURVE_BASE_TYPE_GUID)
        });
        let version = rows.next()?.version;
        rows.next().is_none().then_some(version)
    }

    /// A record index no record of the stream uses. Index `0` is never
    /// allocated: a reference to it is the null reference.
    pub(super) fn allocate(&mut self) -> Result<u32, CodecError> {
        self.next_record_index = self.next_record_index.max(1);
        allocate_record_index(&mut self.used_record_indices, &mut self.next_record_index)
    }

    /// The first of `count` consecutive record indices no record uses.
    pub(super) fn allocate_run(&mut self, count: u32) -> Result<u32, CodecError> {
        let full = || CodecError::NotImplemented("F3D Design record index space is full".into());
        let mut start = self.next_record_index.max(1);
        loop {
            let end = start.checked_add(count).ok_or_else(full)?;
            match (start..end).find(|index| self.used_record_indices.contains(index)) {
                Some(used) => start = used.checked_add(1).ok_or_else(full)?,
                None => {
                    self.used_record_indices.extend(start..end);
                    self.next_record_index = end;
                    return Ok(start);
                }
            }
        }
    }

    /// Register `entity_ids` under the type `row` and return the type's
    /// class tag, `256` plus its row.
    pub(super) fn register(
        &mut self,
        row: TypeRow,
        entity_ids: &[u32],
    ) -> Result<crate::records::references::DesignClassTag, CodecError> {
        let ordinal = register_generated_type(
            &mut self.types,
            row,
            entity_ids.iter().copied().map(u64::from).collect(),
        )?;
        dynamic_class_tag(ordinal)
    }

    /// Register `entity_id` in place of `source` under the registered type
    /// that lists `source`, and return the type's class tag; `None` when no
    /// type lists it or that type's GUID is `unless`.
    pub(super) fn register_in_place_of(
        &mut self,
        source: u32,
        entity_id: u32,
        unless: &str,
    ) -> Result<Option<crate::records::references::DesignClassTag>, CodecError> {
        let source = u64::from(source);
        let Some(ordinal) = self.types.iter().position(|design_type| {
            design_type.entity_ids.contains(&source)
                && !design_type.type_guid.as_str().eq_ignore_ascii_case(unless)
        }) else {
            return Ok(None);
        };
        let entity_ids = &mut self.types[ordinal].entity_ids;
        entity_ids.retain(|entity| *entity != source);
        entity_ids.push(u64::from(entity_id));
        entity_ids.sort_unstable();
        entity_ids.dedup();
        dynamic_class_tag(ordinal).map(Some)
    }
}

fn allocate_record_index(used: &mut BTreeSet<u32>, next: &mut u32) -> Result<u32, CodecError> {
    while used.contains(next) {
        *next = next.checked_add(1).ok_or_else(|| {
            CodecError::NotImplemented("F3D Design record index space is full".into())
        })?;
    }
    let allocated = *next;
    used.insert(allocated);
    *next = next.checked_add(1).ok_or_else(|| {
        CodecError::NotImplemented("F3D Design record index space is full".into())
    })?;
    Ok(allocated)
}

fn register_generated_type(
    types: &mut Vec<GeneratedDesignType>,
    row: TypeRow,
    mut entity_ids: Vec<u64>,
) -> Result<usize, CodecError> {
    let TypeRow {
        guid: type_guid,
        base: base_type_guid,
        version,
        module,
    } = row;
    let matches = types
        .iter()
        .enumerate()
        .filter(|(_, design_type)| {
            design_type
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(type_guid)
        })
        .map(|(ordinal, _)| ordinal)
        .collect::<Vec<_>>();
    let ordinal = match matches.as_slice() {
        [] => {
            types.push(GeneratedDesignType {
                type_guid: type_guid
                    .to_owned()
                    .try_into()
                    .map_err(CodecError::Malformed)?,
                base_type_guid: base_type_guid
                    .map(|base| GeneratedGuidText::try_from(base.to_owned()))
                    .transpose()
                    .map_err(CodecError::Malformed)?,
                version,
                module: module.to_owned(),
                entity_ids: Vec::new(),
            });
            types.len() - 1
        }
        [ordinal] => *ordinal,
        _ => {
            return Err(CodecError::malformed(format_args!(
                "F3D Design type registry repeats built-in type {type_guid}"
            )));
        }
    };
    let design_type = &mut types[ordinal];
    if design_type.version != version
        || design_type.module != module
        || match (&design_type.base_type_guid, base_type_guid) {
            (Some(registered), Some(base)) => !registered.as_str().eq_ignore_ascii_case(base),
            (None, None) => false,
            (Some(_), None) | (None, Some(_)) => true,
        }
    {
        return Err(CodecError::malformed(format_args!(
            "F3D Design type {type_guid} conflicts with its built-in registration"
        )));
    }
    entity_ids.sort_unstable();
    entity_ids.dedup();
    design_type.entity_ids = entity_ids;
    Ok(ordinal)
}

pub(super) fn dynamic_class_tag(
    type_ordinal: usize,
) -> Result<crate::records::references::DesignClassTag, CodecError> {
    let tag = u32::try_from(type_ordinal)
        .ok()
        .and_then(|ordinal| ordinal.checked_add(256))
        .filter(|tag| *tag <= 999)
        .ok_or_else(|| {
            CodecError::NotImplemented(
                "source-less F3D Design type registry exceeds three-digit class tags".into(),
            )
        })?;
    crate::records::references::DesignClassTag::try_from(tag.to_string())
        .map_err(|error| CodecError::malformed(format_args!("generated Design type: {error}")))
}

/// Build an RFC 9562 version-8 UUID from a domain-separated stable identity.
pub(super) fn deterministic_guid(domain: &str, identity: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cadmpeg:f3d:generated-design:v1\0");
    digest.update(domain.as_bytes());
    digest.update(b"\0");
    digest.update(identity.as_bytes());
    let digest = digest.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

#[cfg(test)]
mod tests {
    use super::{deterministic_guid, GeneratedDesignRegistry};

    #[test]
    fn generated_type_rejects_relaxed_noncanonical_guid() {
        let mut source = body_map_type(vec![1]);
        source.set_type_guid(
            "____________________________________"
                .to_owned()
                .try_into()
                .unwrap(),
        );
        assert!(super::GeneratedDesignType::try_from(&source).is_err());
        source = body_map_type(vec![1]);
        source.set_base_type_guid(crate::records::entity_header::BaseTypeGuid::Guid {
            value: "____________________________________"
                .to_owned()
                .try_into()
                .unwrap(),
            offset: 0,
        });
        assert!(super::GeneratedDesignType::try_from(&source).is_err());
    }

    fn body_map_type(entity_ids: Vec<u64>) -> crate::records::entity_header::SegmentType {
        crate::records::entity_header::SegmentType::try_new(
            "f3d:generated/MetaStream.dat:design-type#0".into(),
            crate::records::entity_header::SegmentTypeData {
                byte_offset: 0,
                type_guid: crate::design::body::BODY_MAP_CARRIER_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .expect("type GUID"),
                type_guid_offset: 0,
                base_type_guid: crate::records::entity_header::BaseTypeGuid::Guid {
                    value: crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID
                        .to_owned()
                        .try_into()
                        .expect("base GUID"),
                    offset: 0,
                },
                version: crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
                version_offset: 0,
                module: crate::records::entity_header::DESIGN_MODULE_BODY.into(),
                entities: crate::records::identity::ReferenceRun::located(
                    entity_ids
                        .into_iter()
                        .map(|value| crate::records::identity::Located { value, offset: 0 })
                        .collect(),
                ),
            },
        )
        .unwrap()
    }

    fn browser_node_type(entity_ids: Vec<u64>) -> crate::records::entity_header::SegmentType {
        crate::records::entity_header::SegmentType::try_new(
            "f3d:generated/MetaStream.dat:design-type#0".into(),
            crate::records::entity_header::SegmentTypeData {
                byte_offset: 0,
                type_guid: crate::records::presentation::BROWSER_NODE_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .expect("type GUID"),
                type_guid_offset: 0,
                base_type_guid: crate::records::entity_header::BaseTypeGuid::Guid {
                    value: crate::records::presentation::BROWSER_NODE_BASE_TYPE_GUID
                        .to_owned()
                        .try_into()
                        .expect("base GUID"),
                    offset: 0,
                },
                version: crate::records::presentation::BROWSER_NODE_TYPE_VERSION,
                version_offset: 0,
                module: crate::records::entity_header::DESIGN_MODULE_FUSION.into(),
                entities: crate::records::identity::ReferenceRun::located(
                    entity_ids
                        .into_iter()
                        .map(|value| crate::records::identity::Located { value, offset: 0 })
                        .collect(),
                ),
            },
        )
        .unwrap()
    }

    fn node_guids_for_order(reverse: bool) -> std::collections::BTreeMap<u64, String> {
        let mut target = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let mut first = target.geometry.bodies[0].clone();
        first.id = cadmpeg_ir::ids::BodyId::mint("test:model:body#synthetic:stable-body:a")
            .expect("identity grammar");
        first.visible = Some(false);
        let mut second = first.clone();
        second.id = cadmpeg_ir::ids::BodyId::mint("test:model:body#synthetic:stable-body:b")
            .expect("identity grammar");
        second.visible = Some(true);
        target.geometry.bodies = if reverse {
            vec![second.clone(), first.clone()]
        } else {
            vec![first.clone(), second.clone()]
        };

        let native = crate::native::F3dNative {
            body_native_keys: vec![
                cadmpeg_asm::brep::records::BodyNativeKey {
                    source_namespace:
                        cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                            cadmpeg_asm::asm_format!("generated"),
                        ),
                    body: first.id.clone(),
                    record_index: 1,
                    body_ordinal: 0,
                    source_brep: None,
                    asm_body_key: Some(11),
                },
                cadmpeg_asm::brep::records::BodyNativeKey {
                    source_namespace:
                        cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                            cadmpeg_asm::asm_format!("generated"),
                        ),
                    body: second.id.clone(),
                    record_index: 2,
                    body_ordinal: 1,
                    source_brep: None,
                    asm_body_key: Some(22),
                },
            ],
            body_visibilities: vec![
                crate::records::bodies::BodyVisibility::try_from(
                    crate::records::bodies::BodyVisibilityWire {
                        id: "f3d:generated:body-visibility#11".into(),
                        body: first.id,
                        stream: "generated/Design1/BulkStream.dat".into(),
                        byte_offset: 0,
                        asm_body_key_offset: 0,
                        asm_body_key: 11,
                        entity_suffix: 101,
                        browser_node_entity: 102,
                        visible: false,
                        display: None,
                    },
                )
                .unwrap(),
                crate::records::bodies::BodyVisibility::try_from(
                    crate::records::bodies::BodyVisibilityWire {
                        id: "f3d:generated:body-visibility#22".into(),
                        body: second.id,
                        stream: "generated/Design1/BulkStream.dat".into(),
                        byte_offset: 0,
                        asm_body_key_offset: 0,
                        asm_body_key: 22,
                        entity_suffix: 202,
                        browser_node_entity: 203,
                        visible: true,
                        display: None,
                    },
                )
                .unwrap(),
            ],
            ..Default::default()
        };
        let attributes = super::AttributeIndex::new(&target, &native);
        GeneratedDesignRegistry::new(&target, &native, &attributes, super::BodySelection::Stated)
            .expect("generated Design registry")
            .browser_nodes
            .into_iter()
            .flat_map(|group| group.nodes)
            .map(|node| (node.entity_suffix, node.node_guid))
            .collect()
    }

    #[test]
    fn generated_guid_is_stable_domain_separated_uuid_v8() {
        let first = deterministic_guid("browser-node", "body:stable");
        assert_eq!(first, deterministic_guid("browser-node", "body:stable"));
        assert_ne!(
            first,
            deterministic_guid("physical-material", "body:stable")
        );
        assert_eq!(first.len(), 36);
        assert_eq!(first.as_bytes()[14], b'8');
        assert!(matches!(first.as_bytes()[19], b'8' | b'9' | b'A' | b'B'));
        assert!(crate::bytes::is_guid_relaxed(&first));
    }

    #[test]
    fn browser_node_guid_does_not_depend_on_neutral_body_order() {
        assert_eq!(node_guids_for_order(false), node_guids_for_order(true));
    }

    #[test]
    fn generated_presentation_records_do_not_alias_their_body_entity() {
        let mut target = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        target.geometry.bodies[0].visible = Some(true);
        let native = crate::native::F3dNative::default();
        let attributes = super::AttributeIndex::new(&target, &native);
        let registry = GeneratedDesignRegistry::new(
            &target,
            &native,
            &attributes,
            super::BodySelection::Stated,
        )
        .expect("generated Design registry");
        let Some(super::GeneratedBrowserNodes { nodes, .. }) = &registry.browser_nodes else {
            panic!("generated browser nodes")
        };
        let [node] = nodes.as_slice() else {
            panic!("one visible body must generate one browser node")
        };
        let Some(body_map) = &registry.body_map else {
            panic!("one visible body must generate one body map")
        };
        let body_map = body_map.record_index;
        assert_ne!(u64::from(node.record_index), node.entity_suffix);
        assert_ne!(u64::from(body_map), node.entity_suffix);
        assert_ne!(body_map, node.record_index);
    }

    #[test]
    fn generated_body_map_replaces_stale_type_membership() {
        let mut target = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        target.geometry.bodies[0].visible = Some(true);
        let native = crate::native::F3dNative {
            design_types: vec![body_map_type(vec![17])],
            ..Default::default()
        };
        let attributes = super::AttributeIndex::new(&target, &native);
        let registry = GeneratedDesignRegistry::new(
            &target,
            &native,
            &attributes,
            super::BodySelection::Stated,
        )
        .expect("generated Design registry");
        let Some(body_map) = &registry.body_map else {
            panic!("generated body map")
        };
        let record_index = body_map.record_index;
        let body_map_type = registry
            .types
            .iter()
            .find(|design_type| {
                design_type
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(crate::design::body::BODY_MAP_CARRIER_TYPE_GUID)
            })
            .expect("body-map type registration");
        assert_eq!(body_map_type.entity_ids, [u64::from(record_index)]);
        assert!(!body_map_type.entity_ids.contains(&17));
    }

    #[test]
    fn generated_browser_nodes_replace_stale_type_membership() {
        let mut target = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        target.geometry.bodies[0].visible = Some(true);
        let native = crate::native::F3dNative {
            design_types: vec![browser_node_type(vec![17])],
            ..Default::default()
        };
        let attributes = super::AttributeIndex::new(&target, &native);
        let registry = GeneratedDesignRegistry::new(
            &target,
            &native,
            &attributes,
            super::BodySelection::Stated,
        )
        .expect("generated Design registry");
        let Some(super::GeneratedBrowserNodes { nodes, .. }) = &registry.browser_nodes else {
            panic!("generated browser nodes")
        };
        let [node] = nodes.as_slice() else {
            panic!("one visible body must generate one browser node")
        };
        let node_type = registry
            .types
            .iter()
            .find(|design_type| {
                design_type
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(crate::records::presentation::BROWSER_NODE_TYPE_GUID)
            })
            .expect("browser-node type registration");
        assert_eq!(node_type.entity_ids, [u64::from(node.record_index)]);
        assert!(!node_type.entity_ids.contains(&17));
    }

    #[test]
    fn full_record_index_space_is_irrelevant_without_generated_nodes() {
        let target = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let native = crate::native::F3dNative {
            design_types: vec![browser_node_type(vec![u64::from(u32::MAX)])],
            ..Default::default()
        };
        let attributes = super::AttributeIndex::new(&target, &native);
        let registry = GeneratedDesignRegistry::new(
            &target,
            &native,
            &attributes,
            super::BodySelection::Stated,
        )
        .expect("no browser-node allocation is needed");
        assert!(registry.browser_nodes.is_none());
    }
}
