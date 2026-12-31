// SPDX-License-Identifier: Apache-2.0
//! The surface tessellation stream (§6): patch headers, vertex blocks, and
//! triangle primitives.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;

use super::attributes::AppearanceTable;
use super::{add_count, MemberResidue};
use crate::layout::{patch_header_head as patch_header, token, vertex_block_head as vertex_block};
use crate::loss::PvzLossCode;
use crate::read::{at, f32x3, record};
use crate::tlv::{self, Record};

/// Patch-header appearance value for "no appearance" (§5.3).
const NO_APPEARANCE: u32 = 0xffff_ffff;
/// Patch-header face reference value for "no exact face" (§6.2).
const NO_FACE_REF: u32 = 0xffff_ffff;
/// Offset of `face_ref` within a patch header (§6.2).
const PATCH_FACE_REF: usize = 4;
/// Offset of `flag` within a patch header (§6.2).
const PATCH_FLAG: usize = 8;
/// Vertex layout bit 0: a normal follows the position.
const LAYOUT_NORMAL: u8 = 0x01;
/// Vertex layout bit 2: a texture coordinate follows.
const LAYOUT_TEXTURE: u8 = 0x04;
const VECTOR_LEN: usize = 12;
const TEXTURE_LEN: usize = 8;
const INDEX_LEN: usize = 4;
/// Tag of the edge header that opens a line group (§6.1, §7.2); the
/// singular-use record of the exact stream (§8.13) has the same tag.
const LINE_GROUP_HEADER: u32 = token::EXACT_SINGULAR_USE;
/// Stream scope marker wrapping shaded patches (§6.5).
const TESS_STREAM_SCOPE: u32 = 0x0100_000b;
/// Stream group scope record holding one or two `u32` values (§6.5).
const TESS_GROUP_SCOPE: u32 = 0x0100_000c;
/// Patch scope record holding a finite `f32` at offset 4 (§6.5).
const TESS_PATCH_DATA: u32 = 0x0100_0017;
/// Patch scope record whose second `u32` can equal the patch ordinal (§6.5).
const TESS_PATCH_INDEX: u32 = 0x0100_0018;
const TESS_STREAM_SCOPE_LEN: usize = 0;
const TESS_GROUP_SCOPE_LENS: [usize; 2] = [4, 8];
const TESS_PATCH_DATA_LENS: [usize; 2] = [10, 22];
const TESS_PATCH_DATA_FLOAT_OFFSET: usize = 4;
const TESS_PATCH_INDEX_LEN: usize = 11;

/// Counts of documented §6.5 scope records parsed inside the surface
/// tessellation stream. Because `PVZ-15` semantics remain open, every such
/// record also stays in [`MemberResidue::surface_records`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SurfaceScopeSummary {
    pub(crate) stream_scopes: usize,
    pub(crate) group_scopes: usize,
    pub(crate) patch_data: usize,
    pub(crate) patch_indices: usize,
    pub(crate) patch_ordinal_matches: usize,
    /// `Some(true)` when a `0x0100000b`-wrapped shaded stream has only
    /// known openers/leaves and balanced terminators, `Some(false)` when
    /// terminators underflow or remain unclosed, and `None` otherwise.
    pub(crate) scopes_balanced: Option<bool>,
}

impl SurfaceScopeSummary {
    pub(crate) fn is_empty(&self) -> bool {
        self.stream_scopes == 0
            && self.group_scopes == 0
            && self.patch_data == 0
            && self.patch_indices == 0
    }

    pub(crate) fn absorb(&mut self, other: &Self) -> Result<(), CodecError> {
        add_count(&mut self.stream_scopes, other.stream_scopes)?;
        add_count(&mut self.group_scopes, other.group_scopes)?;
        add_count(&mut self.patch_data, other.patch_data)?;
        add_count(&mut self.patch_indices, other.patch_indices)?;
        add_count(&mut self.patch_ordinal_matches, other.patch_ordinal_matches)?;
        self.scopes_balanced = match (self.scopes_balanced, other.scopes_balanced) {
            (None, other) | (other, None) => other,
            (Some(a), Some(b)) => Some(a && b),
        };
        Ok(())
    }

    pub(crate) fn describe(&self) -> String {
        let mut parts = vec![
            format!("0x100000b x{}", self.stream_scopes),
            format!("0x100000c x{}", self.group_scopes),
            format!("0x1000017 x{}", self.patch_data),
        ];
        if self.patch_indices > 0 {
            parts.push(format!(
                "0x1000018 x{} ({} matching patch ordinals)",
                self.patch_indices, self.patch_ordinal_matches
            ));
        } else {
            parts.push("0x1000018 x0".to_owned());
        }
        let total = [
            self.stream_scopes,
            self.group_scopes,
            self.patch_data,
            self.patch_indices,
        ]
        .into_iter()
        .try_fold(0_usize, usize::checked_add)
        .map_or_else(|| "overflow".to_owned(), |n| n.to_string());
        let balance = match self.scopes_balanced {
            Some(true) => ", scopes balanced",
            Some(false) => ", scopes unbalanced",
            None => "",
        };
        format!(
            "{total} §6.5 scope records decoded ({}{balance})",
            parts.join(", ")
        )
    }
}

/// Tracks terminator balance for shaded-patch streams that open `0x0100000b`.
#[derive(Debug, Default)]
struct ScopeTracker {
    active: bool,
    incomplete: bool,
    underflowed: bool,
    /// Starts at 1 for the `0x01000002` stream-index record already read.
    depth: usize,
}

impl ScopeTracker {
    fn open_stream_scope(&mut self) -> Result<(), CodecError> {
        if !self.active {
            self.active = true;
            self.depth = 1;
        }
        add_count(&mut self.depth, 1)
    }

    fn open(&mut self) -> Result<(), CodecError> {
        if self.active {
            add_count(&mut self.depth, 1)?;
        }
        Ok(())
    }

    fn close(&mut self) {
        if !self.active {
            return;
        }
        if let Some(next) = self.depth.checked_sub(1) {
            self.depth = next;
        } else {
            self.underflowed = true;
        }
    }

    fn mark_incomplete(&mut self) {
        self.incomplete = true;
    }

    fn balanced(&self) -> Option<bool> {
        if !self.active || self.incomplete {
            None
        } else {
            Some(!self.underflowed && self.depth == 0)
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Mesh {
    pub(crate) appearance: Option<u32>,
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) normals: Option<Vec<[f32; 3]>>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) patches: Vec<(usize, Vec<u32>)>,
}

struct Block {
    mesh: usize,
    base: u32,
    count: u32,
}

struct Patch {
    ordinal: usize,
    appearance: Option<u32>,
    block: Option<Block>,
}

pub(crate) fn read(
    mut stream: View<'_>,
    stream_id: u32,
    appearances: &AppearanceTable,
    residue: &mut MemberResidue,
) -> Result<Vec<Mesh>, CodecError> {
    tlv::stream_index(&mut stream, stream_id)?;
    let mut meshes: Vec<Mesh> = Vec::new();
    let mut groups: BTreeMap<(Option<u32>, bool), usize> = BTreeMap::new();
    let mut patch: Option<Patch> = None;
    let mut line_group = false;
    let mut patches = 0_usize;
    let mut tracker = ScopeTracker::default();
    while let Some(record) = tlv::next(&mut stream)? {
        match record.tag {
            token::TESS_PATCH_HEADER => {
                tracker.open()?;
                patch = Some(Patch {
                    ordinal: patches,
                    appearance: patch_appearance(record, appearances, residue)?,
                    block: None,
                });
                add_count(&mut patches, 1)?;
            }
            LINE_GROUP_HEADER => {
                tracker.mark_incomplete();
                patch = None;
                line_group = true;
                residue.surface_records.count(record.tag)?;
            }
            token::TESS_VERTEX_BLOCK => {
                let Some(patch) = patch.as_mut() else {
                    if line_group {
                        residue.surface_records.count(record.tag)?;
                        continue;
                    }
                    return Err(CodecError::malformed(format_args!(
                        "vertex block at offset {} precedes every patch and line group header",
                        record.payload.start()
                    )));
                };
                tracker.open()?;
                patch.block = Some(read_vertices(
                    record.payload,
                    patch.appearance,
                    &mut meshes,
                    &mut groups,
                    residue,
                )?);
            }
            tag if tag == u32::from(token::TESS_TRIANGLE_FAN)
                || tag == u32::from(token::TESS_TRIANGLE_STRIP)
                || tag == u32::from(token::TESS_TRIANGLE_LIST) =>
            {
                let Some((ordinal, block)) = patch
                    .as_ref()
                    .and_then(|patch| Some((patch.ordinal, patch.block.as_ref()?)))
                else {
                    return Err(CodecError::malformed(format_args!(
                        "triangle primitive at offset {} precedes every vertex block",
                        record.payload.start()
                    )));
                };
                let mesh = meshes
                    .get_mut(block.mesh)
                    .ok_or_else(|| CodecError::malformed("vertex block names no mesh"))?;
                triangles(record, ordinal, block, mesh)?;
            }
            TESS_STREAM_SCOPE => {
                if record.payload.window().len() == TESS_STREAM_SCOPE_LEN {
                    tracker.open_stream_scope()?;
                    add_count(&mut residue.surface_scope.stream_scopes, 1)?;
                } else {
                    tracker.mark_incomplete();
                }
                residue.surface_records.count(record.tag)?;
            }
            TESS_GROUP_SCOPE => {
                tracker.open()?;
                if TESS_GROUP_SCOPE_LENS.contains(&record.payload.window().len()) {
                    add_count(&mut residue.surface_scope.group_scopes, 1)?;
                } else {
                    tracker.mark_incomplete();
                }
                residue.surface_records.count(record.tag)?;
            }
            TESS_PATCH_DATA => {
                tracker.open()?;
                if valid_patch_data(record.payload) {
                    add_count(&mut residue.surface_scope.patch_data, 1)?;
                } else {
                    tracker.mark_incomplete();
                }
                residue.surface_records.count(record.tag)?;
            }
            TESS_PATCH_INDEX => {
                tracker.open()?;
                if let Some(ordinal) = read_patch_index_ordinal(record.payload) {
                    add_count(&mut residue.surface_scope.patch_indices, 1)?;
                    if patch.as_ref().is_some_and(|current| {
                        usize::try_from(ordinal).ok() == Some(current.ordinal)
                    }) {
                        add_count(&mut residue.surface_scope.patch_ordinal_matches, 1)?;
                    }
                } else {
                    tracker.mark_incomplete();
                }
                residue.surface_records.count(record.tag)?;
            }
            _ if record.is_terminator() => tracker.close(),
            tag => {
                tracker.mark_incomplete();
                residue.surface_records.count(tag)?;
            }
        }
    }
    residue.surface_scope.scopes_balanced = tracker.balanced();
    Ok(meshes)
}

/// Checks whether a `0x01000017` payload matches a documented §6.5 length and
/// holds a finite `f32` at offset 4.
fn valid_patch_data(payload: View<'_>) -> bool {
    if !TESS_PATCH_DATA_LENS.contains(&payload.window().len()) {
        return false;
    }
    at(payload, TESS_PATCH_DATA_FLOAT_OFFSET)
        .ok()
        .and_then(|mut view| view.req_f32_le().ok())
        .is_some_and(f32::is_finite)
}

/// Reads the second `u32` (patch ordinal candidate) from an 11-byte
/// `0x01000018` payload (§6.5).
fn read_patch_index_ordinal(mut payload: View<'_>) -> Option<u32> {
    if payload.window().len() != TESS_PATCH_INDEX_LEN {
        return None;
    }
    let _first = payload.req_u32_le().ok()?;
    payload.req_u32_le().ok()
}

/// Reads a patch header and resolves its appearance (§6.2).
fn patch_appearance(
    record: Record<'_>,
    appearances: &AppearanceTable,
    residue: &mut MemberResidue,
) -> Result<Option<u32>, CodecError> {
    let mut payload = record.payload;
    let head = crate::read::record(&mut payload, patch_header::LEN)?;
    let index = at(head, patch_header::APPEARANCE)?.req_u32_le()?;
    let face_ref = at(head, PATCH_FACE_REF)?.req_u32_le()?;
    let flag = at(head, PATCH_FLAG)?.req_u8()?;
    let ref_count = at(head, patch_header::REF_COUNT)?.req_u32_le()?;
    let refs_len = index_from_u32(ref_count).checked_mul(INDEX_LEN);
    if refs_len != Some(payload.remaining()) {
        return Err(CodecError::malformed(format_args!(
            "patch header at offset {} declares {ref_count} references in {} bytes",
            record.payload.start(),
            payload.remaining()
        )));
    }
    if face_ref != NO_FACE_REF || flag != 0 || ref_count != 0 {
        residue.tally.add(PvzLossCode::TessellationPatchFields, 1);
    }
    if index == NO_APPEARANCE {
        return Ok(None);
    }
    let resolved = appearances.resolve(index);
    if resolved.is_none() {
        add_count(&mut residue.appearance_unresolved, 1)?;
    }
    Ok(resolved)
}

/// Reads a vertex block into the mesh of its appearance and layout (§6.3).
fn read_vertices(
    payload: View<'_>,
    appearance: Option<u32>,
    meshes: &mut Vec<Mesh>,
    groups: &mut BTreeMap<(Option<u32>, bool), usize>,
    residue: &mut MemberResidue,
) -> Result<Block, CodecError> {
    let mut view = payload;
    let head = record(&mut view, vertex_block::LEN)?;
    let layout = at(head, vertex_block::LAYOUT)?.req_u8()?;
    let count = at(head, vertex_block::VERTEX_COUNT)?.req_u32_le()?;
    if layout & !(LAYOUT_NORMAL | LAYOUT_TEXTURE) != 0 {
        return Err(CodecError::NotImplemented(format!(
            "vertex block at offset {} has undefined layout {layout:#04x}",
            payload.start()
        )));
    }
    let normals = layout & LAYOUT_NORMAL != 0;
    let texture = layout & LAYOUT_TEXTURE != 0;
    let stride = VECTOR_LEN
        .checked_add(if normals { VECTOR_LEN } else { 0 })
        .and_then(|s| s.checked_add(if texture { TEXTURE_LEN } else { 0 }))
        .ok_or_else(|| CodecError::malformed("vertex stride overflows"))?;
    let vertices = index_from_u32(count);
    if vertices.checked_mul(stride) != Some(view.remaining()) {
        return Err(CodecError::malformed(format_args!(
            "vertex block at offset {} declares {count} vertices of {stride} bytes in {} bytes",
            payload.start(),
            view.remaining()
        )));
    }
    let next = meshes.len();
    let index = *groups.entry((appearance, normals)).or_insert(next);
    if index == next {
        meshes.push(Mesh {
            appearance,
            normals: normals.then(Vec::new),
            ..Mesh::default()
        });
    }
    let mesh = meshes
        .get_mut(index)
        .ok_or_else(|| CodecError::malformed("vertex block names no mesh"))?;
    let base = u32::try_from(mesh.positions.len())
        .ok()
        .filter(|base| base.checked_add(count).is_some());
    let Some(base) = base else {
        return Err(CodecError::malformed(format_args!(
            "vertex block at offset {} overflows the 32-bit index range of its mesh",
            payload.start()
        )));
    };
    mesh.positions.reserve(vertices);
    for _ in 0..vertices {
        mesh.positions.push(f32x3(&mut view)?);
        if let Some(lane) = mesh.normals.as_mut() {
            lane.push(f32x3(&mut view)?);
        }
        if texture {
            view.req_take(TEXTURE_LEN)?;
        }
    }
    if texture {
        residue
            .tally
            .add(PvzLossCode::TessellationTextureCoordinates, vertices);
    }
    Ok(Block {
        mesh: index,
        base,
        count,
    })
}

/// Appends the triangles of one primitive record (§6.4).
fn triangles(
    record: Record<'_>,
    patch: usize,
    block: &Block,
    mesh: &mut Mesh,
) -> Result<(), CodecError> {
    let bytes = record.payload.window();
    if bytes.len() % INDEX_LEN != 0 {
        return Err(CodecError::malformed(format_args!(
            "triangle primitive at offset {} has {} bytes, not a multiple of 4",
            record.payload.start(),
            bytes.len()
        )));
    }
    let mut view = record.payload;
    let mut indexes = Vec::with_capacity(bytes.len() / INDEX_LEN);
    while !view.is_empty() {
        let index = view.req_u32_le()?;
        if index >= block.count {
            return Err(CodecError::malformed(format_args!(
                "triangle primitive at offset {} indexes vertex {index} of {}",
                record.payload.start(),
                block.count
            )));
        }
        indexes.push(block.base.checked_add(index).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "triangle primitive at offset {} overflows the 32-bit vertex index range",
                record.payload.start()
            ))
        })?);
    }
    let first = mesh.triangles.len();
    let produced: Vec<[u32; 3]> = match record.tag {
        tag if tag == u32::from(token::TESS_TRIANGLE_FAN) => indexes
            .get(1..)
            .unwrap_or_default()
            .windows(2)
            .map(|pair| [indexes[0], pair[0], pair[1]])
            .collect(),
        tag if tag == u32::from(token::TESS_TRIANGLE_STRIP) => indexes
            .windows(3)
            .enumerate()
            .map(|(k, run)| {
                if k % 2 == 0 {
                    [run[0], run[1], run[2]]
                } else {
                    [run[1], run[0], run[2]]
                }
            })
            .collect(),
        _ => {
            if indexes.len() % 3 != 0 {
                return Err(CodecError::malformed(format_args!(
                    "triangle list at offset {} holds {} indexes, not a multiple of 3",
                    record.payload.start(),
                    indexes.len()
                )));
            }
            indexes
                .chunks_exact(3)
                .map(|run| [run[0], run[1], run[2]])
                .collect()
        }
    };
    mesh.triangles.extend(produced);
    let ordinals = (first..mesh.triangles.len())
        .map(u32::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| CodecError::malformed("mesh triangle count exceeds the 32-bit range"))?;
    if ordinals.is_empty() {
        return Ok(());
    }
    match mesh.patches.last_mut() {
        Some((ordinal, members)) if *ordinal == patch => members.extend(ordinals),
        _ => mesh.patches.push((patch, ordinals)),
    }
    Ok(())
}
