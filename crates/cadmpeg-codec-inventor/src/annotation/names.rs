// SPDX-License-Identifier: Apache-2.0
//! Name records and the generated-name attributes of the active body.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::feature::naming_attribute::NamingAttribute;
use crate::layout::{
    pm_dc_blend_name_tail as blend_tail, pm_dc_generated_name_tail as generated_tail,
    pm_dc_hole_name_tail as hole_tail,
};
use crate::reader::Cursor;

pub(super) const SWEEP_NAME: [u8; 16] = [
    0xa5, 0xc2, 0x45, 0x06, 0x28, 0x46, 0xbb, 0xe6, 0x1d, 0xa9, 0xed, 0xa1, 0x20, 0x72, 0xce, 0x35,
];
pub(super) const GENERATED_NAME: [u8; 16] = [
    0x20, 0x5f, 0xa9, 0x56, 0xd1, 0x11, 0xaf, 0x49, 0x00, 0x08, 0x87, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(super) const HOLE_NAME: [u8; 16] = [
    0x7a, 0x26, 0x0e, 0xae, 0xd2, 0x11, 0x71, 0x5d, 0x60, 0x00, 0x7e, 0xb7, 0x12, 0x69, 0xf1, 0xb0,
];
pub(super) const BLEND_NAME: [u8; 16] = [
    0x98, 0x41, 0x5d, 0x8e, 0xc3, 0x41, 0xc7, 0xa5, 0xad, 0xc5, 0xf9, 0x90, 0x46, 0x05, 0x79, 0xa4,
];
pub(super) const FLANGE_NAME: [u8; 16] = [
    0x34, 0x1b, 0x89, 0x6f, 0xc6, 0x49, 0xba, 0xfd, 0x4a, 0xae, 0xcf, 0x8e, 0xec, 0x12, 0x08, 0x97,
];
pub(super) const BOUNDARY_PATCH_NAME: [u8; 16] = [
    0xb8, 0x18, 0x70, 0x16, 0x57, 0x49, 0x7c, 0x26, 0x5e, 0xf1, 0x27, 0xa0, 0xf9, 0x77, 0xa4, 0x71,
];
pub(super) const LOFT_NAME: [u8; 16] = [
    0x9c, 0x66, 0x7d, 0x35, 0xd1, 0x11, 0xb0, 0x49, 0x00, 0x08, 0x87, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(super) const EDGE_NAME: [u8; 16] = [
    0xa6, 0xe0, 0x32, 0xbf, 0xd1, 0x11, 0x46, 0x4a, 0x00, 0x08, 0x88, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(super) const EDGE_SKETCH_NAME: [u8; 16] = [
    0x1c, 0x28, 0xb4, 0x9b, 0x02, 0x48, 0x2c, 0xa8, 0x27, 0x8b, 0x50, 0x98, 0xfe, 0xd7, 0x2e, 0xa8,
];
pub(super) const EDGE_SKETCH_NAME_ALT: [u8; 16] = [
    0x18, 0x0d, 0x36, 0xf4, 0xd1, 0x11, 0x42, 0x4a, 0x00, 0x08, 0x88, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
const GENERATED_FORM: u32 = 5;
const EDGE_FORM: u32 = 1;
const NAME_SIGNATURE: u32 = 0x3000_0002;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct GeneratedName {
    pub(super) family: NameFamily,
    pub(super) pairs: Vec<(i64, i64)>,
    pub(super) tail: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameFamily {
    Generated,
    Hole,
    Blend,
    Flange,
    BoundaryPatch,
    Loft,
}

const BOUNDARY_PATCH_FACE_TAIL: [u8; 21] = [0; 21];
const BOUNDARY_PATCH_FACE_ATTRIBUTE: [i64; 6] = [0; 6];
/// The least bytes of one loft section: five u32 values.
const LOFT_SECTION_LEN: usize = 20;

impl NameFamily {
    pub(super) fn of(type_id: [u8; 16]) -> Option<Self> {
        match type_id {
            SWEEP_NAME | GENERATED_NAME => Some(Self::Generated),
            HOLE_NAME => Some(Self::Hole),
            BLEND_NAME => Some(Self::Blend),
            FLANGE_NAME => Some(Self::Flange),
            BOUNDARY_PATCH_NAME => Some(Self::BoundaryPatch),
            LOFT_NAME => Some(Self::Loft),
            _ => None,
        }
    }

    fn attribute(family: &str) -> Option<Self> {
        match family {
            "NMx_Generated_Brep_tag"
            | "NMx_Sweep_Generated_Brep_tag"
            | "INV_NMX_GEN_TAG"
            | "INV_NMX_SWEEPGENERATED_TAG" => Some(Self::Generated),
            "NMx_Hole_Brep_tag" | "INV_NMX_HOLE_TAG" => Some(Self::Hole),
            "NMx_blend_tag" | "INV_NMX_BLEND_TAG" => Some(Self::Blend),
            "NMx_flange_tag" => Some(Self::Flange),
            "NMx_BPatch_Tag" | "INV_NMX_BPATCH_TAG" => Some(Self::BoundaryPatch),
            "NMx_Loft_Surface_Brep_tag" | "INV_NMX_ORDERED_GEN_TAG" => Some(Self::Loft),
            _ => None,
        }
    }

    pub(super) fn record_tail(self, tail: &[u8]) -> Option<Vec<i64>> {
        let word = |offset: usize| View::u32_le_at(tail, offset).map(i64::from);
        let byte = |offset: usize| tail.get(offset).copied().map(i64::from);
        match self {
            Self::Generated => {
                (View::u32_le_at(tail, generated_tail::LEAD)? == generated_tail::LEAD_VALUE)
                    .then_some(())?;
                Some(vec![
                    word(generated_tail::ASSOCIATIVE_ID)?,
                    word(generated_tail::SECOND)?,
                    word(generated_tail::ROLE)?,
                ])
            }
            Self::Hole => {
                (View::u32_le_at(tail, hole_tail::LEAD)? == hole_tail::LEAD_VALUE).then_some(())?;
                Some(vec![
                    word(hole_tail::FIRST)?,
                    i64::from(View::u16_le_at(tail, hole_tail::ROLE)?),
                ])
            }
            Self::Blend => {
                (View::u32_le_at(tail, blend_tail::LEAD)? == blend_tail::LEAD_VALUE)
                    .then_some(())?;
                Some(vec![
                    byte(blend_tail::FIRST)?,
                    byte(blend_tail::SECOND)?,
                    word(blend_tail::THIRD)?,
                ])
            }
            Self::Flange => flange_tail(tail).ok(),
            Self::BoundaryPatch => {
                (tail == BOUNDARY_PATCH_FACE_TAIL).then(|| BOUNDARY_PATCH_FACE_ATTRIBUTE.to_vec())
            }
            Self::Loft => loft_tail(tail).ok(),
        }
    }

    pub(super) fn attribute_tail(self, tail: &[i64]) -> Option<Vec<i64>> {
        match (self, tail) {
            (Self::Generated, [associative, second, role, ..]) => {
                Some(vec![*associative, *second, *role])
            }
            (Self::Hole, [first, role, ..]) => Some(vec![*first, *role]),
            (Self::Blend, [first, second, third, ..]) => Some(vec![*first, *second, *third]),
            (Self::Flange | Self::BoundaryPatch | Self::Loft, _) => Some(tail.to_vec()),
            _ => None,
        }
    }
}

fn name_tail_lead(cursor: &mut Cursor<'_>) -> Result<(), CodecError> {
    if cursor.u32("name tail lead")? == 0 {
        Ok(())
    } else {
        Err(CodecError::malformed("Inventor name tail lead is not 0"))
    }
}

fn flange_tail(tail: &[u8]) -> Result<Vec<i64>, CodecError> {
    let mut cursor = Cursor::new(View::over_retained(tail));
    name_tail_lead(&mut cursor)?;
    let parts = cursor.array::<3>("flange name parts")?;
    let [id, fifth, sixth, word] = cursor.u32_array("flange name values")?;
    cursor.finish("flange name")?;
    Ok(parts
        .into_iter()
        .map(i64::from)
        .chain([id, sixth, fifth, word].map(i64::from))
        .collect())
}

fn loft_tail(tail: &[u8]) -> Result<Vec<i64>, CodecError> {
    let mut cursor = Cursor::new(View::over_retained(tail));
    name_tail_lead(&mut cursor)?;
    let (count, _) = cursor.list_head(
        2,
        LOFT_SECTION_LEN,
        "loft name sections",
        Cursor::u32_array::<2>,
    )?;
    let mut values = vec![i64::try_from(count)
        .map_err(|_| CodecError::malformed("Inventor loft name count is too large"))?];
    for _ in 0..count {
        let [first, second, rest @ ..] = cursor.u32_array::<5>("loft name section")?;
        values.extend([second, first].map(i64::from));
        values.extend(rest.map(i64::from));
    }
    cursor.finish("loft name")?;
    Ok(values)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum EntityKind {
    Face,
    Edge,
}

pub(super) struct AttributeName<'m> {
    pub(super) kind: EntityKind,
    pub(super) entity: &'m str,
    pub(super) family: NameFamily,
    pub(super) tail: Vec<i64>,
}

/// A line in model space, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Axis {
    pub(super) origin: Point3,
    pub(super) span: Vector3,
}

use crate::units::{EPS_COARSE, EPS_EXACT};

#[derive(Default)]
pub(super) struct BodyNames<'m> {
    pub(super) bodies: Vec<&'m BodyId>,
    pub(super) by_pairs: HashMap<Vec<(i64, i64)>, Vec<AttributeName<'m>>>,
    pub(super) face_edges: HashMap<&'m str, HashSet<&'m str>>,
    pub(super) cylinders: HashMap<&'m str, Axis>,
}

impl<'m> BodyNames<'m> {
    pub(super) fn new(ir: &'m cadmpeg_ir::CadIr) -> Self {
        let mut names = Self::default();
        for attribute in &ir.model.attributes {
            let (kind, entity) = match &attribute.target.entity {
                AttributeTarget::Face(face) => (EntityKind::Face, face.as_str()),
                AttributeTarget::Edge(edge) => (EntityKind::Edge, edge.as_str()),
                _ => continue,
            };
            let named = NamingAttribute::of_attribute(attribute).and_then(|naming| {
                Some((
                    NameFamily::attribute(naming.family)?,
                    naming.pairs()?,
                    naming.tail()?,
                ))
            });
            let Some((family, pairs, tail)) = named else {
                continue;
            };
            names
                .by_pairs
                .entry(pairs)
                .or_default()
                .push(AttributeName {
                    kind,
                    entity,
                    family,
                    tail,
                });
        }
        let records = TopologyRecords::new(&ir.geometry);
        for coedge in &ir.geometry.coedges {
            if let Some(face) = records
                .loops(coedge.owner_loop.as_str())
                .map(|entry| entry.face.as_str())
            {
                names
                    .face_edges
                    .entry(face)
                    .or_default()
                    .insert(coedge.edge.as_str());
            }
        }
        for face in &ir.geometry.faces {
            if let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = records
                .surfaces(face.surface.as_str())
                .map(|surface| &surface.geometry)
                .and_then(|geometry| geometry.solved())
            {
                names.cylinders.insert(
                    face.id.as_str(),
                    Axis {
                        origin: cylinder.origin().get(),
                        span: *cylinder.frame().axis().as_raw(),
                    },
                );
            }
        }
        names.bodies = ir.geometry.bodies.iter().map(|body| &body.id).collect();
        names
    }

    /// The entities that carry an attribute of the name, in identity order.
    pub(super) fn matches(&self, name: &GeneratedName, kind: EntityKind) -> Vec<&'m str> {
        let Some(expected) = name.family.record_tail(&name.tail) else {
            return Vec::new();
        };
        let mut found = self
            .by_pairs
            .get(&name.pairs)
            .into_iter()
            .flatten()
            .filter(|candidate| {
                candidate.kind == kind
                    && candidate.family == name.family
                    && name.family.attribute_tail(&candidate.tail).as_ref() == Some(&expected)
            })
            .map(|candidate| candidate.entity)
            .collect::<Vec<_>>();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The edges that bound a face of `first` and another face of `second`.
    pub(super) fn shared_edges(&self, first: &[&str], second: &[&str]) -> HashSet<&'m str> {
        let mut shared = HashSet::new();
        for face in first {
            for other in second.iter().filter(|other| *other != face) {
                if let (Some(near), Some(far)) =
                    (self.face_edges.get(face), self.face_edges.get(other))
                {
                    shared.extend(near.intersection(far));
                }
            }
        }
        shared
    }

    pub(super) fn bounds(&self, face: &str, edges: &HashSet<&str>) -> bool {
        self.face_edges
            .get(face)
            .is_some_and(|bounding| !bounding.is_disjoint(edges))
    }

    /// Whether the face lies on a cylinder about the line of `axis`.
    pub(super) fn coaxial(&self, face: &str, axis: &Axis) -> bool {
        let length = axis.span.norm();
        self.cylinders.get(face).is_some_and(|cylinder| {
            length > 0.0
                && axis.span.cross(cylinder.span).norm() <= EPS_EXACT * length
                && axis
                    .origin
                    .vector_from(cylinder.origin)
                    .cross(cylinder.span)
                    .norm()
                    <= EPS_COARSE
        })
    }
}

pub(super) fn sole<T>(items: impl IntoIterator<Item = T>) -> Option<T> {
    let mut items = items.into_iter();
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

fn name_prefix(cursor: &mut Cursor<'_>, form: u32) -> Result<(), CodecError> {
    cursor.u32("name header value")?;
    cursor.u16("name header id")?;
    if cursor.u32("name form")? != form {
        return Err(CodecError::malformed("Inventor name form differs"));
    }
    if cursor.u32("name signature")? != NAME_SIGNATURE {
        return Err(CodecError::malformed("Inventor name signature differs"));
    }
    if cursor.u32_array::<6>("name zero values")? != [0; 6] {
        return Err(CodecError::malformed("Inventor name zero values differ"));
    }
    cursor.u32("name class value")?;
    if cursor.u32("name zero value")? != 0 {
        return Err(CodecError::malformed("Inventor name zero value differs"));
    }
    Ok(())
}

fn pair_list(cursor: &mut Cursor<'_>) -> Result<Vec<(i64, i64)>, CodecError> {
    let (count, _) = cursor.list_head(2, 8, "name list", Cursor::u32_array::<2>)?;
    let mut pairs = Vec::new();
    for _ in 0..count {
        let source = cursor.u32("name source")?;
        let value = cursor.i32("name value")?;
        pairs.push((i64::from(source), i64::from(value)));
    }
    Ok(pairs)
}

pub(super) fn generated_name(
    family: NameFamily,
    payload: View<'_>,
) -> Result<GeneratedName, CodecError> {
    let mut cursor = Cursor::new(payload);
    name_prefix(&mut cursor, GENERATED_FORM)?;
    let pairs = pair_list(&mut cursor)?;
    if pairs.is_empty() {
        return Err(CodecError::malformed("Inventor name has no pairs"));
    }
    if pairs.last().map(|pair| pair.1) != Some(-1) {
        return Err(CodecError::malformed(
            "Inventor name ends in a name value other than -1",
        ));
    }
    Ok(GeneratedName {
        family,
        pairs,
        tail: cursor.view.unread().to_vec(),
    })
}

struct EdgeNameLabels {
    label: &'static str,
    leading: &'static str,
    flag: &'static str,
    near_count: &'static str,
    near_context: &'static str,
    near_key: &'static str,
    near_role: &'static str,
}

const EDGE_NAME_LABELS: EdgeNameLabels = EdgeNameLabels {
    label: "edge-name",
    leading: "edge-name leading pairs",
    flag: "edge-name flag",
    near_count: "edge-name near count",
    near_context: "edge-name near context",
    near_key: "edge-name near key",
    near_role: "edge-name near role",
};

const EDGE_SKETCH_NAME_LABELS: EdgeNameLabels = EdgeNameLabels {
    label: "edge-sketch-name",
    leading: "edge-sketch-name leading pairs",
    flag: "edge-sketch-name flag",
    near_count: "edge-sketch-name near count",
    near_context: "edge-sketch-name near context",
    near_key: "edge-sketch-name near key",
    near_role: "edge-sketch-name near role",
};

fn edge_name_prefix<'a>(
    payload: View<'a>,
    labels: &EdgeNameLabels,
) -> Result<(Cursor<'a>, Vec<(i64, i64)>), CodecError> {
    let mut cursor = Cursor::new(payload);
    name_prefix(&mut cursor, EDGE_FORM)?;
    cursor.u32_array::<4>(labels.leading)?;
    cursor.u8(labels.flag)?;
    let makers = pair_list(&mut cursor)?;
    let near = usize::try_from(cursor.u32(labels.near_count)?).map_err(|_| {
        CodecError::malformed(format!("Inventor {} near count is too large", labels.label))
    })?;
    if near
        .checked_mul(9)
        .is_none_or(|bytes| bytes > cursor.remaining())
    {
        return Err(CodecError::malformed(format!(
            "Inventor {} near count exceeds the record",
            labels.label
        )));
    }
    for _ in 0..near {
        cursor.reference(labels.near_context)?;
        cursor.u32(labels.near_key)?;
        cursor.u8(labels.near_role)?;
    }
    Ok((cursor, makers))
}

pub(super) fn edge_name(payload: View<'_>) -> Result<Option<[u32; 2]>, CodecError> {
    let (mut cursor, _) = edge_name_prefix(payload, &EDGE_NAME_LABELS)?;
    if cursor.u32("edge-name face count")? != 2 {
        return Ok(None);
    }
    let mut faces = [0; 2];
    for face in &mut faces {
        cursor.reference("edge-name face context")?;
        *face = cursor.u32("edge-name face key")?;
    }
    cursor.finish("edge name")?;
    Ok(Some(faces))
}

pub(super) struct EdgeSketchName {
    pub(super) makers: Vec<(i64, i64)>,
    pub(super) entity: u32,
    pub(super) kind: u32,
}

impl EdgeSketchName {
    pub(super) fn generated(&self) -> GeneratedName {
        let mut tail = Vec::new();
        tail.extend_from_slice(&0u32.to_le_bytes());
        tail.extend_from_slice(&0u32.to_le_bytes());
        tail.extend_from_slice(&self.entity.to_le_bytes());
        tail.extend_from_slice(&self.kind.to_le_bytes());
        GeneratedName {
            family: NameFamily::Generated,
            pairs: self.makers.clone(),
            tail,
        }
    }
}

pub(super) fn edge_sketch_name(payload: View<'_>) -> Result<EdgeSketchName, CodecError> {
    let (mut cursor, makers) = edge_name_prefix(payload, &EDGE_SKETCH_NAME_LABELS)?;
    pair_list(&mut cursor)?;
    cursor.reference("edge-sketch-name context")?;
    cursor.u32("edge-sketch-name word")?;
    cursor.u32("edge-sketch-name zero word")?;
    let entity = cursor.u32("edge-sketch-name entity")?;
    let kind = cursor.u32("edge-sketch-name kind")?;
    Ok(EdgeSketchName {
        makers,
        entity,
        kind,
    })
}
