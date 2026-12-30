// SPDX-License-Identifier: Apache-2.0
//! Parser for ISO 14739-1 `FileStructureTree` (entity type `304`):
//! part definitions (`308`), product occurrences (`302`), and representation
//! items (`231`, `232`, `233`, `234`, `235`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use crate::bitstream::BitReader;
use crate::globals::PrcTransform3d;

/// Entity type identifier for `PRC_TYPE_ASM_FileStructureTree`.
pub(crate) const PRC_TYPE_ASM_FILE_STRUCTURE_TREE: u32 = 304;
/// Entity type identifier for `PRC_TYPE_ASM_ProductOccurrence`.
pub(crate) const PRC_TYPE_ASM_PRODUCT_OCCURRENCE: u32 = 302;
/// Entity type identifier for `PRC_TYPE_ASM_PartDefinition`.
pub(crate) const PRC_TYPE_ASM_PART_DEFINITION: u32 = 308;
/// Entity type identifier for `PRC_TYPE_RI_Set`.
pub(crate) const PRC_TYPE_RI_SET: u32 = 231;
/// Entity type identifier for `PRC_TYPE_RI_BrepModel`.
pub(crate) const PRC_TYPE_RI_BREP_MODEL: u32 = 232;
/// Entity type identifier for `PRC_TYPE_RI_PolyBrepModel`.
pub(crate) const PRC_TYPE_RI_POLY_BREP_MODEL: u32 = 233;
/// Entity type identifier for `PRC_TYPE_RI_PolyWire`.
pub(crate) const PRC_TYPE_RI_POLY_WIRE: u32 = 234;
/// Entity type identifier for `PRC_TYPE_RI_PointSet`.
pub(crate) const PRC_TYPE_RI_POINT_SET: u32 = 235;

/// Maximum top-level entity records parsed from one tree section.
// resource-cap: MAX_TREE_ENTITIES = 2
const MAX_TREE_ENTITIES: usize = 131_072;

/// Maximum child references stored in one part, occurrence, or `RI_Set`.
// resource-cap: MAX_TREE_CHILDREN = 2
const MAX_TREE_CHILDREN: usize = 65_536;

/// Maximum points stored inside one `PRC_TYPE_RI_PointSet`.
// resource-cap: MAX_POINT_SET_POINTS = 2
const MAX_POINT_SET_POINTS: usize = 1_048_576;

/// Parsed ISO 14739-1 `PRC_TYPE_ASM_PartDefinition` (`308`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcPartDefinition {
    pub(crate) name: Option<String>,
    pub(crate) persistent_id: Option<String>,
    pub(crate) representation_item_indices: Vec<u32>,
}

/// Parsed ISO 14739-1 `PRC_TYPE_ASM_ProductOccurrence` (`302`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcProductOccurrence {
    pub(crate) name: Option<String>,
    pub(crate) persistent_id: Option<String>,
    pub(crate) part_index: Option<u32>,
    pub(crate) prototype_index: Option<u32>,
    pub(crate) location: Option<PrcTransform3d>,
    pub(crate) location_index: Option<u32>,
    pub(crate) son_occurrence_indices: Vec<u32>,
    pub(crate) visible: Option<bool>,
}

/// Representation item payload variants decoded from `FileStructureTree`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcRepresentationItemKind {
    PolyBrepModel { tessellation_index: u32 },
    BrepModel { tessellation_index: Option<u32> },
    PolyWire { tessellation_index: u32 },
    PointSet { points: Vec<[f64; 3]> },
    Set { children: Vec<u32> },
}

/// Parsed ISO 14739-1 representation item (`231`–`235`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcRepresentationItem {
    pub(crate) name: Option<String>,
    pub(crate) style_index: Option<u32>,
    pub(crate) visible: Option<bool>,
    pub(crate) kind: PrcRepresentationItemKind,
}

/// Parsed ISO 14739-1 `FileStructureTree` (`304`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PrcTree {
    pub(crate) part_definitions: Vec<PrcPartDefinition>,
    pub(crate) product_occurrences: Vec<PrcProductOccurrence>,
    pub(crate) representation_items: Vec<PrcRepresentationItem>,
    pub(crate) unsupported_entity_count: usize,
}

/// Parses an inflated `FileStructureTree` bitstream (ISO 14739-1 `304`).
pub(crate) fn parse_tree(bytes: &[u8]) -> Result<PrcTree, CodecError> {
    let mut reader = BitReader::new(bytes);
    let entity_type = reader.read_u32()?;
    if entity_type != PRC_TYPE_ASM_FILE_STRUCTURE_TREE {
        return Err(CodecError::Malformed(format!(
            "PRC FileStructureTree starts with entity type {entity_type}, expected {PRC_TYPE_ASM_FILE_STRUCTURE_TREE}"
        )));
    }

    if reader.is_only_zero_padding() {
        return Ok(PrcTree::default());
    }

    let mut tree = PrcTree::default();
    let entity_count = bounded_count(reader.read_u32()?, MAX_TREE_ENTITIES, "tree entities")?;
    for _ in 0..entity_count {
        let tag = reader.read_u32()?;
        match tag {
            PRC_TYPE_ASM_PART_DEFINITION => {
                tree.part_definitions
                    .push(read_part_definition(&mut reader)?);
            }
            PRC_TYPE_ASM_PRODUCT_OCCURRENCE => {
                tree.product_occurrences
                    .push(read_product_occurrence(&mut reader)?);
            }
            PRC_TYPE_RI_SET => {
                tree.representation_items
                    .push(read_ri_common(&mut reader, |r| {
                        let children = read_u32_vec(r, MAX_TREE_CHILDREN, "RI_Set children")?;
                        Ok(PrcRepresentationItemKind::Set { children })
                    })?);
            }
            PRC_TYPE_RI_BREP_MODEL => {
                tree.representation_items
                    .push(read_ri_common(&mut reader, |r| {
                        let tessellation_index = r.read_optional_u32()?;
                        Ok(PrcRepresentationItemKind::BrepModel { tessellation_index })
                    })?);
            }
            PRC_TYPE_RI_POLY_BREP_MODEL => {
                tree.representation_items
                    .push(read_ri_common(&mut reader, |r| {
                        let tessellation_index = r.read_u32()?;
                        Ok(PrcRepresentationItemKind::PolyBrepModel { tessellation_index })
                    })?);
            }
            PRC_TYPE_RI_POLY_WIRE => {
                tree.representation_items
                    .push(read_ri_common(&mut reader, |r| {
                        let tessellation_index = r.read_u32()?;
                        Ok(PrcRepresentationItemKind::PolyWire { tessellation_index })
                    })?);
            }
            PRC_TYPE_RI_POINT_SET => {
                tree.representation_items
                    .push(read_ri_common(&mut reader, |r| {
                        let point_count =
                            bounded_count(r.read_u32()?, MAX_POINT_SET_POINTS, "point set points")?;
                        let mut points = Vec::with_capacity(point_count);
                        for _ in 0..point_count {
                            points.push(r.read_vec3()?);
                        }
                        Ok(PrcRepresentationItemKind::PointSet { points })
                    })?);
            }
            _ => {
                // Unknown entity type cannot be skipped safely without its layout;
                // stop decoding this section and let caller emit ProductTreePending.
                tree.unsupported_entity_count = tree
                    .unsupported_entity_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PRC unsupported tree count overflow"))?;
                break;
            }
        }
    }

    Ok(tree)
}

fn read_part_definition(reader: &mut BitReader<'_>) -> Result<PrcPartDefinition, CodecError> {
    let name = reader.read_optional_string()?;
    let persistent_id = reader.read_optional_string()?;
    let representation_item_indices =
        read_u32_vec(reader, MAX_TREE_CHILDREN, "part representation items")?;
    Ok(PrcPartDefinition {
        name,
        persistent_id,
        representation_item_indices,
    })
}

fn read_product_occurrence(reader: &mut BitReader<'_>) -> Result<PrcProductOccurrence, CodecError> {
    let name = reader.read_optional_string()?;
    let persistent_id = reader.read_optional_string()?;
    let part_index = reader.read_optional_u32()?;
    let prototype_index = reader.read_optional_u32()?;
    let location_mode = reader.read_u32()?;
    let (location, location_index) = match location_mode {
        0 => (None, None),
        1 => (Some(PrcTransform3d::read(reader)?), None),
        2 => (None, Some(reader.read_u32()?)),
        other => {
            return Err(CodecError::Malformed(format!(
                "invalid PRC occurrence location mode {other}"
            )));
        }
    };
    let son_occurrence_indices =
        read_u32_vec(reader, MAX_TREE_CHILDREN, "child product occurrences")?;
    let visible = reader.read_optional_bool()?;
    Ok(PrcProductOccurrence {
        name,
        persistent_id,
        part_index,
        prototype_index,
        location,
        location_index,
        son_occurrence_indices,
        visible,
    })
}

fn read_ri_common(
    reader: &mut BitReader<'_>,
    read_kind: impl FnOnce(&mut BitReader<'_>) -> Result<PrcRepresentationItemKind, CodecError>,
) -> Result<PrcRepresentationItem, CodecError> {
    let name = reader.read_optional_string()?;
    let style_index = reader.read_optional_u32()?;
    let visible = reader.read_optional_bool()?;
    let kind = read_kind(reader)?;
    Ok(PrcRepresentationItem {
        name,
        style_index,
        visible,
        kind,
    })
}

fn read_u32_vec(
    reader: &mut BitReader<'_>,
    limit: usize,
    label: &str,
) -> Result<Vec<u32>, CodecError> {
    let count = bounded_count(reader.read_u32()?, limit, label)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(reader.read_u32()?);
    }
    Ok(out)
}

fn bounded_count(raw: u32, limit: usize, label: &str) -> Result<usize, CodecError> {
    let count = usize::try_from(raw)
        .map_err(|_| CodecError::Malformed(format!("PRC {label} count overflows usize")))?;
    if count > limit {
        return Err(CodecError::Malformed(format!(
            "PRC declares {count} {label}, exceeding {limit}"
        )));
    }
    Ok(count)
}
