// SPDX-License-Identifier: Apache-2.0
//! The shape that an assembly gives to a flexible part
//! (`docs/formats/sldprt.md` §11.10).
//!
//! The assembly stores no solid for such an instance. It stores each reference
//! that the part's features follow in this instance, with the geometry of its
//! new entity, and a display mesh of the instance.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use memchr::memmem;
use serde::Serialize;

use crate::framed_string::read_framed_string;

use crate::stored::NATIVE_TO_IR;

/// The native arena that holds the flexible parts.
pub(super) const ARENA: &str = "assembly_flexible_parts";
/// The class of the references that the shape of a flexible part follows.
pub(super) const REFERENCE_CLASS: &[u8] = b"moFlexiblePartExtRefData_c";
/// The prefix of a section that holds display meshes.
pub(super) const MESH_PREFIX: &str = "FaceTessellations/";
/// The section that lists the display meshes.
const MESH_DIRECTORY: &str = "Directory";
/// What stands between the configuration name and the ordinal in the name of a
/// shape that an assembly keeps.
const SHAPE_NAME_INFIX: &str = "-_flexible";
/// Marker that opens a framed string.
const STRING_MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
/// Marker that opens a class declaration.
const NEW_CLASS: [u8; 2] = [0xff, 0xff];
/// The bit of an object tag that marks a reference to a declared class.
const CLASS_REFERENCE_BIT: u16 = 0x8000;
/// The first character of the display state name that ends a component record.
const DISPLAY_STATE_LEAD: char = '<';
/// The kind word of a reference to an edge.
const EDGE_KIND: &str = "Edge";
/// The bytes before the circle of an edge.
const CIRCLE_MARK: [u8; 14] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0,
];
/// The first descriptor of a face's triangle table.
const TABLE_LEAD: [u8; 12] = [4, 0, 0, 0, 8, 0, 0, 0, 2, 0, 0, 0];

/// The most bytes and records that the search for the flexible parts of one
/// document passes over.
// resource-cap: MAX_WORK = 4
const MAX_WORK: usize = 1 << 28;

/// A circle in the coordinates of the assembly, in millimetres.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct ReferenceCircle {
    pub(super) center: FinitePoint3,
    pub(super) axis: UnitVector3,
    pub(super) radius: PositiveReal,
}

/// One reference that the part's features follow in this instance.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct ShapeReference {
    /// The source identifier of the part feature that holds the reference.
    pub(super) feature_source_id: u32,
    /// The name of that feature.
    pub(super) feature: String,
    /// The kind of the referenced entity, as the source names it.
    pub(super) entity: String,
    /// The new entity, where it is a circular edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) circle: Option<ReferenceCircle>,
}

/// The display mesh of one face, in the coordinates of the part, in
/// millimetres.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct FaceMesh {
    pub(super) vertices: Vec<FinitePoint3>,
    /// The shading normal at each vertex; empty where the source states none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) normals: Vec<FiniteVector3>,
    pub(super) triangles: Vec<[u32; 3]>,
}

/// One flexible part instance.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct FlexiblePart {
    pub(super) id: String,
    pub(super) occurrence: OccurrenceId,
    /// The name of the shape in the assembly.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) shape: Option<String>,
    /// The references, in stored order; absent where one of them is not read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) references: Option<Vec<ShapeReference>>,
    /// The display mesh of each face of the instance, in stored order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) mesh: Option<Vec<FaceMesh>>,
}

/// The sections of an assembly document that describe its flexible parts.
#[derive(Debug, Default)]
pub(super) struct Sections<'a> {
    /// The configuration manager sections that differ.
    managers: Vec<&'a [u8]>,
    /// The mesh sections by the name after [`MESH_PREFIX`], or `None` where
    /// two with one name differ.
    meshes: BTreeMap<&'a str, Option<&'a [u8]>>,
}

impl<'a> Sections<'a> {
    pub(super) fn push_manager(&mut self, payload: &'a [u8]) {
        if !self.managers.contains(&payload) {
            self.managers.push(payload);
        }
    }

    /// The configuration manager sections that differ.
    pub(super) fn managers(&self) -> &[&'a [u8]] {
        &self.managers
    }

    /// The configuration manager section, or `None` where the document holds
    /// none, or two that differ.
    fn manager(&self) -> Option<&'a [u8]> {
        sole(self.managers.iter().copied())
    }

    pub(super) fn push_mesh(&mut self, name: &'a str, payload: &'a [u8]) {
        self.meshes
            .entry(name)
            .and_modify(|first| {
                if first.is_some_and(|first| first != payload) {
                    *first = None;
                }
            })
            .or_insert(Some(payload));
    }

    /// Whether the document holds a reference of a flexible part.
    pub(super) fn hold_references(&self) -> bool {
        self.managers
            .iter()
            .any(|payload| memmem::find(payload, REFERENCE_CLASS).is_some())
    }

    /// Read what the document states about the flexible instances `instances`
    /// of its root model: the occurrence and instance name of each.
    pub(super) fn read(
        &self,
        ctx: &DecodeContext<'_>,
        instances: &[(&OccurrenceId, &str)],
    ) -> Result<Vec<FlexiblePart>, CodecError> {
        self.read_within(ctx, instances, &WorkBudget::new(MAX_WORK))
    }

    /// As [`Self::read`]. A part that `work` does not reach has no shape, no
    /// references, and no mesh.
    pub(super) fn read_within(
        &self,
        ctx: &DecodeContext<'_>,
        instances: &[(&OccurrenceId, &str)],
        work: &WorkBudget,
    ) -> Result<Vec<FlexiblePart>, CodecError> {
        if instances.is_empty() {
            return Ok(Vec::new());
        }
        let strings = match self.manager() {
            Some(payload) => framed_strings(ctx, payload)?,
            None => Vec::new(),
        };
        let directory = match self.meshes.get(MESH_DIRECTORY).copied().flatten() {
            Some(payload) => mesh_directory(ctx, payload)?.unwrap_or_default(),
            None => Vec::new(),
        };
        let entries = strings
            .len()
            .checked_add(directory.len())
            .ok_or_else(|| CodecError::malformed("SolidWorks flexible part records overflow"))?;
        let mut blocks = BTreeMap::new();
        let mut parts = Vec::new();
        for (occurrence, name) in instances {
            ctx.charge_entities(1, "read SolidWorks flexible part")?;
            let reached = work.charge_by(entries);
            let record = self
                .manager()
                .filter(|_| reached)
                .and_then(|payload| component_record(payload, &strings, name));
            let entry = sole(
                directory
                    .iter()
                    .filter(|entry| entry.instance.as_deref() == Some(*name)),
            );
            let mesh = match entry.filter(|_| reached) {
                Some(entry) => {
                    let blocks = blocks
                        .entry(entry.section.as_str())
                        .or_insert_with(|| self.blocks(&directory, &entry.section, work));
                    self.mesh(ctx, blocks, entry, work)?
                }
                None => None,
            };
            let key = occurrence
                .as_str()
                .rsplit_once('#')
                .map_or(occurrence.as_str(), |(_, key)| key);
            parts.push(FlexiblePart {
                id: format!("sldprt:assembly:flexible-part#{key}"),
                occurrence: (*occurrence).clone(),
                shape: record.as_ref().map(|record| record.shape.clone()),
                references: record.and_then(|record| record.references),
                mesh,
            });
        }
        Ok(parts)
    }

    /// Where the blocks that `directory` names start in `section`.
    fn blocks(&self, directory: &[MeshEntry], section: &str, work: &WorkBudget) -> Blocks {
        let mut blocks = Blocks::new();
        let payload = self.meshes.get(section).copied().flatten();
        let Some(payload) = payload.filter(|payload| work.charge_by(payload.len())) else {
            return blocks;
        };
        let keys = directory
            .iter()
            .filter(|entry| entry.section == section)
            .map(|entry| &entry.key)
            .collect::<BTreeSet<_>>();
        for (at, window) in payload.windows(MeshEntry::KEY_LEN).enumerate() {
            let Ok(key) = <&BlockKey>::try_from(window) else {
                continue;
            };
            if keys.contains(key) {
                blocks
                    .entry(*key)
                    .and_modify(|first| *first = None)
                    .or_insert(Some(at));
            }
        }
        blocks
    }

    /// The mesh that `entry` names, or `None` where its block is not found
    /// once or does not hold the number of faces that it states.
    fn mesh(
        &self,
        ctx: &DecodeContext<'_>,
        blocks: &Blocks,
        entry: &MeshEntry,
        work: &WorkBudget,
    ) -> Result<Option<Vec<FaceMesh>>, CodecError> {
        let Some(payload) = self.meshes.get(entry.section.as_str()).copied().flatten() else {
            return Ok(None);
        };
        let Some(start) = blocks.get(&entry.key).copied().flatten() else {
            return Ok(None);
        };
        let end = blocks
            .values()
            .flatten()
            .copied()
            .filter(|other| *other > start)
            .min()
            .unwrap_or(payload.len());
        let Some(work_units) = end.checked_sub(start) else {
            return Ok(None);
        };
        if !work.charge_by(work_units) {
            return Ok(None);
        }
        let Some(head) = start.checked_add(MeshEntry::KEY_LEN) else {
            return Ok(None);
        };
        let (Some(faces), Some(block)) = (View::u32_le_at(payload, head), payload.get(head..end))
        else {
            return Ok(None);
        };
        let mut meshes = Vec::new();
        let mut at = 0;
        while let Some(lead) = block
            .get(at..)
            .and_then(|rest| memmem::find(rest, &TABLE_LEAD))
        {
            let Some(found_at) = at.checked_add(lead) else {
                break;
            };
            at = found_at;
            let (table, next) = match crate::tessellation::face_table(ctx, block, at) {
                Ok(Some(table)) => table,
                Ok(None) => {
                    let Some(next) = at.checked_add(1) else {
                        break;
                    };
                    at = next;
                    continue;
                }
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => return Ok(None),
            };
            at = next;
            let vertices = table.vertices().into_iter().map(FinitePoint3::new);
            let normals = table.vertex_normals().into_iter().map(FiniteVector3::new);
            let (Some(vertices), Some(normals)) = (
                vertices.collect::<Option<Vec<_>>>(),
                normals.collect::<Option<Vec<_>>>(),
            ) else {
                return Ok(None);
            };
            meshes.push(FaceMesh {
                vertices,
                normals,
                triangles: table.triangles(),
            });
        }
        let whole = faces != 0 && u32::try_from(meshes.len()) == Ok(faces);
        Ok(whole.then_some(meshes))
    }
}

/// The only item, or `None` where there is none or more than one.
fn sole<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

/// One framed string, with its offsets in the section.
struct Text {
    start: usize,
    end: usize,
    value: String,
}

/// The framed strings of a section, in order. Empty strings, and text that is
/// no valid string, are left out.
fn framed_strings(ctx: &DecodeContext<'_>, payload: &[u8]) -> Result<Vec<Text>, CodecError> {
    let mut strings = Vec::new();
    let mut from = 0;
    while let Some(found) = payload
        .get(from..)
        .and_then(|rest| memmem::find(rest, &STRING_MARKER))
    {
        let Some(start) = from.checked_add(found) else {
            break;
        };
        let Some(next) = start.checked_add(1) else {
            break;
        };
        from = next;
        let mut view = View::over_retained(payload);
        if view.seek(start).is_none() {
            break;
        }
        match read_framed_string(ctx, &mut view) {
            Ok(Some(text)) => {
                from = view.position();
                if !text.value.is_empty() {
                    strings.push(Text {
                        start,
                        end: from,
                        value: text.value,
                    });
                }
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(strings)
}

/// What the configuration manager's record of one component states.
struct ComponentRecord {
    shape: String,
    references: Option<Vec<ShapeReference>>,
}

/// The record of the flexible component `name`: its instance name, then the
/// name of its configuration, then the name of its shape, up to the name of
/// its display state.
fn component_record(payload: &[u8], strings: &[Text], name: &str) -> Option<ComponentRecord> {
    let is_shape = |text: &Text| shape_configuration(&text.value).is_some();
    let named = strings
        .iter()
        .enumerate()
        .filter(|(_, text)| is_shape(text))
        .filter(|(index, shape)| {
            let mut before = strings[..*index].iter().rev();
            before.next().map(|text| text.value.as_str()) == shape_configuration(&shape.value)
                && before.next().is_some_and(|text| text.value == name)
        });
    let (index, shape) = sole(named)?;
    let after = strings.get(index.checked_add(1)?..)?;
    let end = after
        .iter()
        .position(|text| text.value.starts_with(DISPLAY_STATE_LEAD) || is_shape(text))?;
    Some(ComponentRecord {
        shape: shape.value.clone(),
        references: references(payload, after.get(..end)?, after.get(end)?.start),
    })
}

/// The configuration of the part whose shape `<configuration>-_flexible<n>`
/// names.
fn shape_configuration(shape: &str) -> Option<&str> {
    let (configuration, ordinal) = shape.rsplit_once(SHAPE_NAME_INFIX)?;
    (!ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(configuration)
}

/// The references in one component record that ends at `end`, or `None` where
/// the record states another number of them than it holds.
///
/// A reference is an object tag, the u32 source identifier of the feature, the
/// feature's name, the kind of the entity, and its description. The number of
/// references is a u16 before the tag of the first.
fn references(payload: &[u8], strings: &[Text], end: usize) -> Option<Vec<ShapeReference>> {
    let heads = strings
        .windows(3)
        .filter_map(|window| {
            let [feature, entity, description] = window else {
                return None;
            };
            let adjoining = feature.end == entity.start && entity.end == description.start;
            let tag = reference_tag(payload.get(..feature.start.checked_sub(4)?)?)?;
            adjoining.then_some((tag, feature, entity, description.end))
        })
        .collect::<Vec<_>>();
    let (first, ..) = heads.first()?;
    let count = View::u16_le_at(payload, first.checked_sub(2)?)?;
    if usize::from(count) != heads.len() {
        return None;
    }
    heads
        .iter()
        .enumerate()
        .map(|(index, (_, feature, entity, start))| {
            let end = index
                .checked_add(1)
                .and_then(|next| heads.get(next))
                .map_or(end, |(tag, ..)| *tag);
            Some(ShapeReference {
                feature_source_id: View::u32_le_at(payload, feature.start.checked_sub(4)?)?,
                feature: feature.value.clone(),
                entity: entity.value.clone(),
                circle: (entity.value == EDGE_KIND)
                    .then(|| circle(payload.get(*start..end)?))
                    .flatten(),
            })
        })
        .collect()
}

/// The offset of the object tag that ends `before`: the class declaration of
/// a flexible part's reference, or a reference to a declared class.
fn reference_tag(before: &[u8]) -> Option<usize> {
    if before.ends_with(REFERENCE_CLASS) {
        // The marker, the u16 class schema, and the u16 length of the name.
        const REFERENCE_PREFIX_LEN: usize = REFERENCE_CLASS.len() + 6;
        let start = before.len().checked_sub(REFERENCE_PREFIX_LEN)?;
        return before
            .get(start..)?
            .starts_with(&NEW_CLASS)
            .then_some(start);
    }
    let start = before.len().checked_sub(2)?;
    let tag = View::u16_le_at(before, start)?;
    (tag & CLASS_REFERENCE_BIT != 0 && tag != u16::MAX).then_some(start)
}

/// The one circle in the record of a reference: its mark, then the center,
/// the axis and the radius as seven f64 in metres, a u32 flag `0` or `1`, and
/// a zero u32 or the next object.
fn circle(record: &[u8]) -> Option<ReferenceCircle> {
    sole(memmem::find_iter(record, &CIRCLE_MARK).filter_map(|at| {
        at.checked_add(CIRCLE_MARK.len())
            .and_then(|start| circle_at(record, start))
    }))
}

fn circle_at(record: &[u8], at: usize) -> Option<ReferenceCircle> {
    let mut view = View::over_retained(record);
    view.seek(at)?;
    let mut three = || Some([view.f64_le()?, view.f64_le()?, view.f64_le()?]);
    let center = three()?.map(|metres| metres * NATIVE_TO_IR);
    let axis = three()?;
    let radius = view.f64_le()? * NATIVE_TO_IR;
    if view.u32_le()? > 1 {
        return None;
    }
    Some(ReferenceCircle {
        center: FinitePoint3::new(Point3::new(center[0], center[1], center[2]))?,
        axis: UnitVector3::new(Vector3::new(axis[0], axis[1], axis[2]))?,
        radius: PositiveReal::new(radius)?,
    })
}

/// One entry of the mesh directory.
#[derive(Debug)]
struct MeshEntry {
    /// The instance name, for an instance of the root model. An instance in a
    /// sub-assembly has none, and its block still ends the one before it.
    instance: Option<String>,
    /// The section that holds the mesh, empty where another instance of the
    /// same shape holds it.
    section: String,
    /// The ordinal and the stamp that open the block of the mesh.
    key: BlockKey,
}

/// The bytes that open the block of a mesh.
type BlockKey = [u8; MeshEntry::KEY_LEN];

/// The offset of each block that a section holds, or `None` where it holds the
/// key twice.
type Blocks = BTreeMap<BlockKey, Option<usize>>;

impl MeshEntry {
    /// The u32 ordinal and the eight stamp bytes.
    const KEY_LEN: usize = 12;
}

/// The entries of the mesh directory: a u32 `2`, a u32, the u32 number of
/// entries, then the entries. `None` where the section does not read to its
/// end.
///
/// An entry is a u32 ordinal, the instance path, five u32, eight stamp bytes,
/// the section name, the u32 ordinal of the block, and four u32.
fn mesh_directory(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Option<Vec<MeshEntry>>, CodecError> {
    let mut view = View::over_retained(payload);
    let (Some(2), Some(_), Some(count)) = (view.u32_le(), view.u32_le(), view.u32_le()) else {
        return Ok(None);
    };
    let mut entries = Vec::new();
    for _ in 0..index_from_u32(count) {
        ctx.charge_entities(1, "read SolidWorks display mesh entry")?;
        if view.u32_le().is_none() {
            return Ok(None);
        }
        let Some(path) = framed(ctx, &mut view)? else {
            return Ok(None);
        };
        if view.take(20).is_none() {
            return Ok(None);
        }
        let Some(stamp) = view.take(8) else {
            return Ok(None);
        };
        let Some(section) = framed(ctx, &mut view)? else {
            return Ok(None);
        };
        let (Some(ordinal), Some(_)) = (view.take(4), view.take(16)) else {
            return Ok(None);
        };
        let mut key = [0; MeshEntry::KEY_LEN];
        for (to, from) in key.iter_mut().zip(ordinal.iter().chain(stamp)) {
            *to = *from;
        }
        // A path with more than one segment names an instance in a
        // sub-assembly.
        let instance = if path.contains('/') {
            None
        } else {
            let Some((instance, _)) = path.rsplit_once('@') else {
                return Ok(None);
            };
            Some(instance.to_owned())
        };
        entries.push(MeshEntry {
            instance,
            section,
            key,
        });
    }
    Ok((view.position() == payload.len()).then_some(entries))
}

/// One framed string at the view, or `None` where no valid one stands there.
fn framed(ctx: &DecodeContext<'_>, view: &mut View<'_>) -> Result<Option<String>, CodecError> {
    match read_framed_string(ctx, view) {
        Ok(text) => Ok(text.map(|text| text.value)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}
