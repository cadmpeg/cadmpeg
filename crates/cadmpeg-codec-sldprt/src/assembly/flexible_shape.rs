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
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use memchr::memmem;
use serde::Serialize;

use crate::brep::stored_face::{stored_faces, StoredFace};
use crate::declaration::declaration_at;
use crate::framed_string::read_framed_string;
use crate::layout::mfc_new_class_header as header;
use crate::stored::{millimetres, NATIVE_TO_IR};
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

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
/// The class of the object that names the document a component is placed in.
/// The object comes after the instance name in the record that declares it.
const DOCUMENT_CLASS: &[u8] = b"moExtObject_c";
/// The bit of an object tag that marks a reference to a declared class.
const CLASS_REFERENCE_BIT: u16 = 0x8000;
/// The first character of the display state name that ends a component record.
const DISPLAY_STATE_LEAD: char = '<';
/// The kind word of a reference to an edge.
const EDGE_KIND: &str = "Edge";
/// The kind word of a reference to a face.
const FACE_KIND: &str = "Face";
/// The bytes before the circle of an edge.
const CIRCLE_MARK: [u8; 14] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0,
];
/// The i32 `-1` before a straight edge.
const LINE_MARK: [u8; 4] = [0xff; 4];
/// The first descriptor of a face's triangle table.
const TABLE_LEAD: [u8; 12] = [4, 0, 0, 0, 8, 0, 0, 0, 2, 0, 0, 0];

/// The most bytes and records that the search for the flexible parts of one
/// document passes over. The scan for the geometry of their references has a
/// budget of its own, of the same size.
// resource-cap: MAX_WORK = 4
const MAX_WORK: usize = 1 << 28;

/// A circle in the coordinates of the assembly, in millimetres.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct ReferenceCircle {
    pub(super) center: FinitePoint3,
    pub(super) axis: UnitVector3,
    pub(super) radius: PositiveReal,
}

/// A straight edge in the coordinates of the assembly, in millimetres.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct ReferenceLine {
    pub(super) start: FinitePoint3,
    pub(super) end: FinitePoint3,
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
    /// The new entity, where it is a straight edge. A reference to a face can
    /// state the edge that a sketch point on the face lies on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) line: Option<ReferenceLine>,
    /// The plane of the new entity, where it is a flat face, in the
    /// coordinates of the assembly, in millimetres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) plane: Option<PlaneSurface>,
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

/// The components that have a shape of the assembly, as the configuration
/// manager names them.
#[derive(Debug, Default)]
pub(super) struct ShapedInstances {
    pub(super) names: BTreeSet<String>,
    /// Whether a shape stands in a record whose instance name is not read.
    pub(super) unnamed: bool,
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

    /// The components whose record in a configuration manager names a shape of
    /// the assembly.
    pub(super) fn shaped_instances(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<ShapedInstances, CodecError> {
        let mut shaped = ShapedInstances::default();
        if !self.hold_references() {
            return Ok(shaped);
        }
        for payload in &self.managers {
            let strings = framed_strings(ctx, payload)?;
            for (index, text) in strings.iter().enumerate() {
                if shape_configuration(&text.value).is_none() {
                    continue;
                }
                match shaped_instance(payload, &strings, index) {
                    Some(name) => {
                        shaped.names.insert(name.to_owned());
                    }
                    None => shaped.unnamed = true,
                }
            }
        }
        Ok(shaped)
    }

    /// Read what the document states about the flexible instances `instances`
    /// of its root model: the occurrence and instance name of each.
    pub(super) fn read(
        &self,
        ctx: &DecodeContext<'_>,
        instances: &[(&OccurrenceId, &str)],
    ) -> Result<Vec<FlexiblePart>, CodecError> {
        self.read_within(
            ctx,
            instances,
            &WorkBudget::new(MAX_WORK),
            &WorkBudget::new(MAX_WORK),
        )
    }

    /// As [`Self::read`]. A part that `work` does not reach has no shape, no
    /// references, and no mesh. One whose record `scan` does not reach has no
    /// references, and keeps its shape and its mesh.
    pub(super) fn read_within(
        &self,
        ctx: &DecodeContext<'_>,
        instances: &[(&OccurrenceId, &str)],
        work: &WorkBudget,
        scan: &WorkBudget,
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
            let record = match self.manager().filter(|_| reached) {
                Some(payload) => component_record(ctx, payload, &strings, name, scan)?,
                None => None,
            };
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

/// The strings of one component record after the name of its shape.
struct ComponentStrings<'a> {
    shape: &'a Text,
    after: &'a [Text],
    /// Where the references end.
    end: usize,
    follower: Follower,
}

/// What stands behind the geometry of a reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Follower {
    /// The object tag of the next reference.
    Reference,
    /// The name of the display state, or the next component record.
    Name,
    /// The rest of the section, which nothing parts from the last reference.
    Section,
}

/// The record of the flexible component `name`, or `None` where the section
/// holds none, or more than one. A record that `scan` does not reach has no
/// references.
fn component_record(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    strings: &[Text],
    name: &str,
    scan: &WorkBudget,
) -> Result<Option<ComponentRecord>, CodecError> {
    let Some(record) = component_strings(payload, strings, name) else {
        return Ok(None);
    };
    let reached = record
        .end
        .checked_sub(record.shape.end)
        .is_some_and(|length| scan.charge_by(length));
    let references = if reached {
        references(ctx, payload, &record)?
    } else {
        None
    };
    Ok(Some(ComponentRecord {
        shape: record.shape.value.clone(),
        references,
    }))
}

/// The strings of the flexible component `name`: its instance name, then the
/// name of its configuration, then the name of its shape, up to the name of
/// its display state. The last record of the section can lack that name, and
/// then runs to the end of the section.
fn component_strings<'a>(
    payload: &[u8],
    strings: &'a [Text],
    name: &str,
) -> Option<ComponentStrings<'a>> {
    let is_shape = |text: &Text| shape_configuration(&text.value).is_some();
    let named = strings
        .iter()
        .enumerate()
        .filter(|(index, _)| shaped_instance(payload, strings, *index) == Some(name));
    let (index, shape) = sole(named)?;
    let after = strings.get(index.checked_add(1)?..)?;
    let closing = after
        .iter()
        .enumerate()
        .find(|(_, text)| text.value.starts_with(DISPLAY_STATE_LEAD) || is_shape(text));
    Some(match closing {
        Some((count, text)) => ComponentStrings {
            shape,
            after: after.get(..count)?,
            end: text.start,
            follower: Follower::Name,
        },
        None => ComponentStrings {
            shape,
            after,
            end: payload.len(),
            follower: Follower::Section,
        },
    })
}

/// The instance name of the component whose record names a shape at `index`:
/// the instance name and the name of the part's configuration come directly
/// before it. The record that declares the class [`DOCUMENT_CLASS`] has the
/// name of the document between the two.
fn shaped_instance<'a>(payload: &[u8], strings: &'a [Text], index: usize) -> Option<&'a str> {
    let configuration = shape_configuration(&strings.get(index)?.value)?;
    let mut before = strings.get(..index)?.iter().rev();
    (before.next()?.value == configuration).then_some(())?;
    let nearest = before.next()?;
    let declares = |text: &&Text| {
        payload
            .get(text.end..nearest.start)
            .is_some_and(|between| memmem::find(between, DOCUMENT_CLASS).is_some())
    };
    let name = before.next().filter(declares).unwrap_or(nearest);
    Some(name.value.as_str())
}

/// The configuration of the part whose shape `<configuration>-_flexible<n>`
/// names.
fn shape_configuration(shape: &str) -> Option<&str> {
    let (configuration, ordinal) = shape.rsplit_once(SHAPE_NAME_INFIX)?;
    (!ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(configuration)
}

/// The head of one reference.
struct ReferenceHead<'a> {
    /// The offset of the object tag.
    tag: usize,
    feature_source_id: u32,
    feature: &'a str,
    entity: &'a str,
    /// The offset after the description of the entity.
    end: usize,
}

/// The heads of the references among `strings`, or `None` where the record
/// states another number of them than it holds.
///
/// A reference is an object tag, the u32 source identifier of the feature, the
/// feature's name, the kind of the entity, and its description. The number of
/// references is a u16 before the tag of the first.
fn reference_heads<'a>(payload: &[u8], strings: &'a [Text]) -> Option<Vec<ReferenceHead<'a>>> {
    let heads = strings
        .windows(3)
        .filter_map(|window| {
            let [feature, entity, description] = window else {
                return None;
            };
            if feature.end != entity.start || entity.end != description.start {
                return None;
            }
            let source_id_at = feature.start.checked_sub(4)?;
            Some(ReferenceHead {
                tag: reference_tag(payload.get(..source_id_at)?)?,
                feature_source_id: View::u32_le_at(payload, source_id_at)?,
                feature: &feature.value,
                entity: &entity.value,
                end: description.end,
            })
        })
        .collect::<Vec<_>>();
    let count = View::u16_le_at(payload, heads.first()?.tag.checked_sub(2)?)?;
    (usize::from(count) == heads.len()).then_some(heads)
}

/// The references in one component record, or `None` where one of them is not
/// found.
fn references(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    record: &ComponentStrings<'_>,
) -> Result<Option<Vec<ShapeReference>>, CodecError> {
    let Some(heads) = reference_heads(payload, record.after) else {
        return Ok(None);
    };
    let mut references = Vec::new();
    for (index, head) in heads.iter().enumerate() {
        let next = index.checked_add(1).and_then(|next| heads.get(next));
        let (end, follower) = next.map_or((record.end, record.follower), |next| {
            (next.tag, Follower::Reference)
        });
        let geometry = match payload.get(head.end..end) {
            Some(bytes) => Geometry::read(ctx, bytes, head.entity, follower)?,
            None => Geometry::default(),
        };
        references.push(ShapeReference {
            feature_source_id: head.feature_source_id,
            feature: head.feature.to_owned(),
            entity: head.entity.to_owned(),
            circle: geometry.circle,
            line: geometry.line,
            plane: geometry.plane,
        });
    }
    Ok(Some(references))
}

/// The geometry that a reference states for its new entity.
#[derive(Default)]
struct Geometry {
    circle: Option<ReferenceCircle>,
    line: Option<ReferenceLine>,
    plane: Option<PlaneSurface>,
}

/// One geometry block in the record of a reference.
enum Held<'a> {
    Circle(ReferenceCircle),
    Line(ReferenceLine),
    Face(StoredFace<'a>),
}

impl Geometry {
    /// The geometry in `record`, the bytes after the head of a reference to an
    /// entity of the kind `entity`.
    ///
    /// Where the record runs to the end of the section, its geometry has to be
    /// the only block there: another can belong to what follows the reference.
    fn read(
        ctx: &DecodeContext<'_>,
        record: &[u8],
        entity: &str,
        follower: Follower,
    ) -> Result<Self, CodecError> {
        let is_edge = entity == EDGE_KIND;
        if !is_edge && entity != FACE_KIND {
            return Ok(Self::default());
        }
        let circles = circles(record).map(Held::Circle);
        let lines = lines(record, follower).map(Held::Line);
        let faces = stored_faces(record).map(Held::Face);
        let held = if follower == Follower::Section {
            [sole(circles.chain(lines).chain(faces)), None]
        } else if is_edge {
            [sole(circles.chain(lines)), None]
        } else {
            [sole(lines), sole(faces)]
        };
        let mut geometry = Self::default();
        for block in held.into_iter().flatten() {
            match block {
                Held::Circle(circle) if is_edge => geometry.circle = Some(circle),
                Held::Line(line) => geometry.line = Some(line),
                Held::Face(face) if !is_edge => geometry.plane = face.plane(ctx)?,
                Held::Circle(_) | Held::Face(_) => {}
            }
        }
        Ok(geometry)
    }
}

/// The offset of the object tag that ends `before`: the class declaration of
/// a flexible part's reference, or a reference to a declared class.
fn reference_tag(before: &[u8]) -> Option<usize> {
    if before.ends_with(REFERENCE_CLASS) {
        let head = header::LEN.checked_add(REFERENCE_CLASS.len())?;
        let start = before.len().checked_sub(head)?;
        return declaration_at(before, start)
            .filter(|declaration| declaration.name.as_bytes() == REFERENCE_CLASS)
            .map(|declaration| declaration.offset);
    }
    let start = before.len().checked_sub(2)?;
    let tag = View::u16_le_at(before, start)?;
    (tag & CLASS_REFERENCE_BIT != 0 && tag != u16::MAX).then_some(start)
}

/// The circles in the record of a reference: a mark, then the center, the axis
/// and the radius as seven f64 in metres, a u32 flag `0` or `1`, and a zero u32
/// or the next object.
fn circles(record: &[u8]) -> impl Iterator<Item = ReferenceCircle> + '_ {
    memmem::find_iter(record, &CIRCLE_MARK).filter_map(move |at| {
        at.checked_add(CIRCLE_MARK.len())
            .and_then(|start| circle_at(record, start))
    })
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

/// The straight edges in the record of a reference: an i32 `-1`, the two ends of
/// the parameter range, a point and a unit direction as eight f64, and a zero
/// u32, or one zero byte where the next reference follows at once.
///
/// The range can itself start with `ff` bytes, so each offset is a candidate.
fn lines(record: &[u8], follower: Follower) -> impl Iterator<Item = ReferenceLine> + '_ {
    record
        .windows(LINE_MARK.len())
        .enumerate()
        .filter(|(_, mark)| *mark == LINE_MARK)
        .filter_map(move |(at, _)| {
            let start = at.checked_add(LINE_MARK.len())?;
            (!is_in_circle_mark(record, start)).then(|| line_at(record, start, follower))?
        })
}

/// Whether the range that starts at `at` is the end of a circle's mark. The
/// axis and the radius of that circle can then look like a unit direction.
fn is_in_circle_mark(record: &[u8], at: usize) -> bool {
    at.checked_add(size_of::<f64>()).is_some_and(|start| {
        record
            .get(..start)
            .is_some_and(|before| before.ends_with(&CIRCLE_MARK))
            && circle_at(record, start).is_some()
    })
}

fn line_at(record: &[u8], at: usize, follower: Follower) -> Option<ReferenceLine> {
    let mut view = View::over_retained(record);
    view.seek(at)?;
    let range = [view.f64_le()?, view.f64_le()?];
    let point = [view.f64_le()?, view.f64_le()?, view.f64_le()?];
    let direction = [view.f64_le()?, view.f64_le()?, view.f64_le()?];
    UnitVector3::new(Vector3::from(direction))?;
    let tail = if follower == Follower::Reference && view.remaining() == 1 {
        u32::from(view.u8()?)
    } else {
        view.u32_le()?
    };
    if tail != 0 || range[0] == range[1] {
        return None;
    }
    // The parameter is the length from the point along the direction.
    let end = |parameter: f64| {
        let [x, y, z] = point;
        let [along_x, along_y, along_z] = direction;
        millimetres([
            x + parameter * along_x,
            y + parameter * along_y,
            z + parameter * along_z,
        ])
    };
    Some(ReferenceLine {
        start: end(range[0])?,
        end: end(range[1])?,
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
