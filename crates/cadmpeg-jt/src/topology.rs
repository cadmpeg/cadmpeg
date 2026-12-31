// SPDX-License-Identifier: Apache-2.0
//! Topological dual-mesh reconstruction for JT compressed polygon meshes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

// resource-cap: MAX_TOPOLOGY_ITEMS = 2
const MAX_TOPOLOGY_ITEMS: usize = 1_000_000;
// resource-cap: MAX_TOPOLOGY_SLOTS = 2
const MAX_TOPOLOGY_SLOTS: usize = 8_000_000;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use std::num::NonZeroUsize;

mod face_slots;
use face_slots::FaceSlots;

/// One reconstructed output polygon with paired coordinate and attribute indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Polygon {
    /// Ordered `(coordinate_index, optional_attribute_index)` corner pairs.
    pub corners: Vec<(u32, Option<u32>)>,
    /// Face-group identifier (`>= 0` for rendered polygons).
    pub group: i32,
    /// Per-polygon flags.
    pub flags: u16,
}

#[derive(Clone)]
struct Vertex {
    faces: Vec<Option<usize>>,
    group: i32,
    flags: u16,
}

#[derive(Clone)]
struct Face {
    vertices: FaceSlots,
    attribute_mask: Vec<bool>,
    attributes: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct AttributeMaskContext(u8);

impl AttributeMaskContext {
    const COMBINED: Self = Self(7);

    fn of(degree: NonZeroUsize) -> Option<Self> {
        Some(Self(match degree.get() {
            1 | 2 => 0,
            3..=9 => u8::try_from(degree.get()).ok()?.checked_sub(2)?,
            _ => Self::COMBINED.0,
        }))
    }

    fn lane(self) -> usize {
        usize::from(self.0)
    }
}

/// Decoded face attribute-mask lanes for topological dual-mesh reconstruction.
pub struct AttributeMaskLanes<'a> {
    /// Eight 30-bit attribute-mask context lanes.
    pub small: [&'a [i32]; 8],
    /// Bits 30..60 of context-7 attribute masks.
    pub context_7_next_30: &'a [i32],
    /// Bits 60..64 of context-7 attribute masks.
    pub context_7_upper_4: &'a [i32],
    /// Concatenated 32-bit mask words for faces with degree above 64.
    pub large_words: &'a [i32],
}

/// Split-face active-list offset and target-slot lanes.
#[derive(Clone, Copy)]
pub struct SplitLanes<'a> {
    /// One-based offsets from the end of the active face list.
    pub faces: &'a [i32],
    /// Target vertex slot positions on the referenced split faces.
    pub positions: &'a [i32],
}

struct Symbols<'a> {
    degrees: [&'a [i32]; 8],
    degree_pos: [usize; 8],
    valences: &'a [i32],
    groups: &'a [i32],
    flags: &'a [i32],
    split_faces: &'a [i32],
    split_positions: &'a [i32],
    attribute_masks: AttributeMaskLanes<'a>,
    attribute_mask_pos: [usize; 8],
    large_mask_pos: usize,
    vertex_pos: usize,
    split_pos: usize,
}

impl Symbols<'_> {
    fn vertex(&mut self) -> Option<(usize, i32, u16)> {
        let valence = usize::try_from(*self.valences.get(self.vertex_pos)?).ok()?;
        if valence == 0 {
            return None;
        }
        let group = *self.groups.get(self.vertex_pos)?;
        let flags = u16::try_from(*self.flags.get(self.vertex_pos)?).ok()?;
        self.vertex_pos = self.vertex_pos.checked_add(1)?;
        Some((valence, group, flags))
    }

    fn degree(&mut self, context: usize) -> Option<i32> {
        let pos = self.degree_pos.get_mut(context)?;
        let value = *self.degrees.get(context)?.get(*pos)?;
        *pos = pos.checked_add(1)?;
        Some(value)
    }

    fn split(&mut self) -> Option<(usize, usize)> {
        let face = usize::try_from(*self.split_faces.get(self.split_pos)?).ok()?;
        let position = usize::try_from(*self.split_positions.get(self.split_pos)?).ok()?;
        self.split_pos = self.split_pos.checked_add(1)?;
        (face > 0).then_some((face, position))
    }

    fn attribute_mask(
        &mut self,
        ctx: &DecodeContext<'_>,
        degree: NonZeroUsize,
    ) -> Result<Option<Vec<bool>>, CodecError> {
        let Some(context) = AttributeMaskContext::of(degree) else {
            return Ok(None);
        };
        let lane = context.lane();
        let degree = degree.get();
        if degree <= 64 {
            let position = self.attribute_mask_pos[lane];
            let Some(mask) = (|| -> Option<u64> {
                let low = u64::from(
                    u32::try_from(*self.attribute_masks.small[lane].get(position)?).ok()?,
                );
                let mask = if context == AttributeMaskContext::COMBINED {
                    let next = u64::from(
                        u32::try_from(*self.attribute_masks.context_7_next_30.get(position)?)
                            .ok()?,
                    );
                    let upper = u64::from(
                        u32::try_from(*self.attribute_masks.context_7_upper_4.get(position)?)
                            .ok()?,
                    );
                    if low >= 1_u64 << 30 || next >= 1_u64 << 30 || upper >= 1_u64 << 4 {
                        return None;
                    }
                    low | (next << 30) | (upper << 60)
                } else {
                    low
                };
                (degree == 64 || mask.checked_shr(u32::try_from(degree).ok()?)? == 0)
                    .then_some(mask)
            })() else {
                return Ok(None);
            };
            let Some(next_pos) = self.attribute_mask_pos[lane].checked_add(1) else {
                return Ok(None);
            };
            self.attribute_mask_pos[lane] = next_pos;
            let mut result = ctx.alloc_filled(degree, false, "JT face attribute mask")?;
            for (bit, target) in result.iter_mut().enumerate() {
                let Some(bit_mask) = u32::try_from(bit)
                    .ok()
                    .and_then(|shift| 1_u64.checked_shl(shift))
                else {
                    return Ok(None);
                };
                *target = mask & bit_mask != 0;
            }
            return Ok(Some(result));
        }
        let word_count = degree.div_ceil(32);
        let Some(end) = self.large_mask_pos.checked_add(word_count) else {
            return Ok(None);
        };
        let Some(words) = self
            .attribute_masks
            .large_words
            .get(self.large_mask_pos..end)
        else {
            return Ok(None);
        };
        self.large_mask_pos = end;
        if !degree.is_multiple_of(32) {
            let used = degree % 32;
            let Some(last) = words.last() else {
                return Ok(None);
            };
            let last = last.cast_unsigned();
            let Some(shifted) = u32::try_from(used)
                .ok()
                .and_then(|shift| last.checked_shr(shift))
            else {
                return Ok(None);
            };
            if shifted != 0 {
                return Ok(None);
            }
        }
        let mut mask = ctx.alloc_filled(degree, false, "JT high-degree face attribute mask")?;
        for (bit, target) in mask.iter_mut().enumerate() {
            let word = words[bit / 32].cast_unsigned();
            let Some(bit_mask) = u32::try_from(bit % 32)
                .ok()
                .and_then(|shift| 1_u32.checked_shl(shift))
            else {
                return Ok(None);
            };
            *target = word & bit_mask != 0;
        }
        Ok(Some(mask))
    }

    fn exhausted(&self) -> bool {
        self.vertex_pos == self.valences.len()
            && self.vertex_pos == self.groups.len()
            && self.vertex_pos == self.flags.len()
            && self.split_pos == self.split_faces.len()
            && self.split_pos == self.split_positions.len()
            && self
                .degree_pos
                .iter()
                .zip(self.degrees)
                .all(|(&position, lane)| position == lane.len())
            && self
                .attribute_mask_pos
                .iter()
                .zip(self.attribute_masks.small)
                .all(|(&position, lane)| position == lane.len())
            && self.attribute_mask_pos[7] == self.attribute_masks.context_7_next_30.len()
            && self.attribute_mask_pos[7] == self.attribute_masks.context_7_upper_4.len()
            && self.large_mask_pos == self.attribute_masks.large_words.len()
    }
}

struct Decoder<'a> {
    symbols: Symbols<'a>,
    vertices: Vec<Vertex>,
    faces: Vec<Face>,
    active: Vec<usize>,
    removed: Vec<bool>,
    slot_count: usize,
    attribute_count: u32,
}

impl Decoder<'_> {
    fn new_vertex(&mut self, ctx: &DecodeContext<'_>) -> Result<Option<usize>, CodecError> {
        let Some((valence, group, flags)) = self.symbols.vertex() else {
            return Ok(None);
        };
        let Some(slot_count) = self.slot_count.checked_add(valence) else {
            return Ok(None);
        };
        self.slot_count = slot_count;
        if self.slot_count > MAX_TOPOLOGY_SLOTS {
            return Ok(None);
        }
        let faces = ctx.alloc_filled(valence, None, "JT vertex face slots")?;
        let index = self.vertices.len();
        self.vertices.push(Vertex {
            faces,
            group,
            flags,
        });
        Ok(Some(index))
    }

    fn face_context(&self, vertex: usize) -> Option<usize> {
        let vertex = self.vertices.get(vertex)?;
        let (known, total) =
            vertex
                .faces
                .iter()
                .flatten()
                .try_fold((0usize, 0usize), |(known, sum), &face| {
                    Some((
                        known.checked_add(1)?,
                        sum.checked_add(self.faces.get(face)?.vertices.len())?,
                    ))
                })?;
        Some(match vertex.faces.len() {
            3 => {
                let target = known.checked_mul(6)?;
                match total.cmp(&target) {
                    std::cmp::Ordering::Less => 0,
                    std::cmp::Ordering::Equal => 1,
                    std::cmp::Ordering::Greater => 2,
                }
            }
            4 => {
                let target = known.checked_mul(4)?;
                match total.cmp(&target) {
                    std::cmp::Ordering::Less => 3,
                    std::cmp::Ordering::Equal => 4,
                    std::cmp::Ordering::Greater => 5,
                }
            }
            5 => 6,
            _ => 7,
        })
    }

    fn set_vertex_face(&mut self, vertex: usize, slot: usize, face: usize) -> Option<()> {
        let target = self.vertices.get_mut(vertex)?.faces.get_mut(slot)?;
        if target.is_some_and(|existing| existing != face) {
            return None;
        }
        *target = Some(face);
        Some(())
    }

    fn set_face_vertex(&mut self, face: usize, slot: usize, vertex: usize) -> Option<()> {
        self.faces.get_mut(face)?.vertices.fill(slot, vertex)
    }

    fn add_vertex_to_face(
        &mut self,
        vertex: usize,
        vertex_face_slot: usize,
        face: usize,
        face_slot: usize,
    ) -> Option<()> {
        let degree = self.faces.get(face)?.vertices.len();
        if degree == 0 || face_slot >= degree {
            return None;
        }
        self.set_face_vertex(face, face_slot, vertex)?;
        let valence = self.vertices.get(vertex)?.faces.len();
        let clockwise = prev_slot(face_slot, degree)?;
        let counterclockwise = next_slot(face_slot, degree)?;
        if let Some(neighbor) = self.faces[face].vertices[clockwise] {
            let shared = self
                .vertices
                .get(neighbor)?
                .faces
                .iter()
                .position(|&v| v == Some(face))?;
            let slot = next_slot(vertex_face_slot, valence)?;
            if self.vertices[vertex].faces[slot].is_none() {
                let adjacent = prev_slot(shared, self.vertices[neighbor].faces.len())?;
                if let Some(adjacent_face) = self.vertices[neighbor].faces[adjacent] {
                    self.set_vertex_face(vertex, slot, adjacent_face)?;
                }
            }
        }
        if let Some(neighbor) = self.faces[face].vertices[counterclockwise] {
            let shared = self
                .vertices
                .get(neighbor)?
                .faces
                .iter()
                .position(|&v| v == Some(face))?;
            let slot = prev_slot(vertex_face_slot, valence)?;
            if self.vertices[vertex].faces[slot].is_none() {
                let adjacent = next_slot(shared, self.vertices[neighbor].faces.len())?;
                if let Some(adjacent_face) = self.vertices[neighbor].faces[adjacent] {
                    self.set_vertex_face(vertex, slot, adjacent_face)?;
                }
            }
        }
        Some(())
    }

    fn activate_face(
        &mut self,
        ctx: &DecodeContext<'_>,
        vertex: usize,
        slot: usize,
    ) -> Result<Option<usize>, CodecError> {
        let Some(context) = self.face_context(vertex) else {
            return Ok(None);
        };
        let Some(degree) = self.symbols.degree(context) else {
            return Ok(None);
        };
        if degree != 0 {
            let Some(degree) = usize::try_from(degree).ok().and_then(NonZeroUsize::new) else {
                return Ok(None);
            };
            if degree.get() > MAX_TOPOLOGY_ITEMS {
                return Ok(None);
            }
            let Some(slot_count) = self.slot_count.checked_add(degree.get()) else {
                return Ok(None);
            };
            self.slot_count = slot_count;
            if self.slot_count > MAX_TOPOLOGY_SLOTS {
                return Ok(None);
            }
            let face = self.faces.len();
            let Some(attribute_mask) = self.symbols.attribute_mask(ctx, degree)? else {
                return Ok(None);
            };
            let Some(face_attribute_count) =
                u32::try_from(attribute_mask.iter().filter(|&&bit| bit).count()).ok()
            else {
                return Ok(None);
            };
            let Some(attribute_end) = self.attribute_count.checked_add(face_attribute_count) else {
                return Ok(None);
            };
            let attributes = (self.attribute_count..attribute_end).collect::<Vec<_>>();
            let vertices = FaceSlots::new(ctx, degree.get())?;
            self.faces.push(Face {
                vertices,
                attribute_mask,
                attributes,
            });
            self.attribute_count = attribute_end;
            self.removed.push(false);
            if self.set_vertex_face(vertex, slot, face).is_none()
                || self.set_face_vertex(face, 0, vertex).is_none()
            {
                return Ok(None);
            }
            self.active.push(face);
            return Ok(Some(face));
        }
        let Some((offset, face_slot)) = self.symbols.split() else {
            return Ok(None);
        };
        let Some(active_index) = self.active.len().checked_sub(offset) else {
            return Ok(None);
        };
        let Some(&face) = self.active.get(active_index) else {
            return Ok(None);
        };
        if self.set_vertex_face(vertex, slot, face).is_none()
            || self
                .add_vertex_to_face(vertex, slot, face, face_slot)
                .is_none()
        {
            return Ok(None);
        }
        Ok(Some(face))
    }

    fn activate_vertex(
        &mut self,
        ctx: &DecodeContext<'_>,
        face: usize,
        face_slot: usize,
    ) -> Result<Option<usize>, CodecError> {
        let Some(vertex) = self.new_vertex(ctx)? else {
            return Ok(None);
        };
        if self.set_vertex_face(vertex, 0, face).is_none()
            || self
                .add_vertex_to_face(vertex, 0, face, face_slot)
                .is_none()
        {
            return Ok(None);
        }
        Ok(Some(vertex))
    }

    fn complete_vertex(
        &mut self,
        ctx: &DecodeContext<'_>,
        vertex: usize,
        vertex_slot_on_face: usize,
    ) -> Result<Option<()>, CodecError> {
        let Some(vertex_faces) = self.vertices.get(vertex).map(|vertex| &vertex.faces) else {
            return Ok(None);
        };
        let valence = vertex_faces.len();
        let Some(&Some(mut previous_face)) = vertex_faces.first() else {
            return Ok(None);
        };
        let mut previous_slot = vertex_slot_on_face;
        let mut slot = 1usize;
        while slot < valence {
            let Some(next_face) = self.vertices[vertex].faces[slot] else {
                break;
            };
            let Some(degree) = self
                .faces
                .get(previous_face)
                .map(|face| face.vertices.len())
            else {
                return Ok(None);
            };
            let Some(prev) = prev_slot(previous_slot, degree) else {
                return Ok(None);
            };
            previous_slot = prev;
            let Some(neighbor) = self.faces[previous_face].vertices[previous_slot] else {
                break;
            };
            let Some(found) = self
                .faces
                .get(next_face)
                .and_then(|face| face.vertices.iter().position(|&v| v == Some(neighbor)))
            else {
                return Ok(None);
            };
            let next_degree = self.faces[next_face].vertices.len();
            let Some(next_slot) = prev_slot(found, next_degree) else {
                return Ok(None);
            };
            if self
                .add_vertex_to_face(vertex, slot, next_face, next_slot)
                .is_none()
            {
                return Ok(None);
            }
            previous_face = next_face;
            previous_slot = next_slot;
            let Some(advanced) = slot.checked_add(1) else {
                return Ok(None);
            };
            slot = advanced;
        }
        if slot == valence {
            return Ok(Some(()));
        }
        let first_unresolved = slot;
        let Some(first_face) = self.vertices[vertex].faces[0] else {
            return Ok(None);
        };
        previous_face = first_face;
        previous_slot = vertex_slot_on_face;
        let Some(last_slot) = valence.checked_sub(1) else {
            return Ok(None);
        };
        slot = last_slot;
        while slot >= first_unresolved {
            let Some(next_face) = self.vertices[vertex].faces[slot] else {
                break;
            };
            let Some(degree) = self
                .faces
                .get(previous_face)
                .map(|face| face.vertices.len())
            else {
                return Ok(None);
            };
            let Some(next) = next_slot(previous_slot, degree) else {
                return Ok(None);
            };
            previous_slot = next;
            let Some(neighbor) = self.faces[previous_face].vertices[previous_slot] else {
                break;
            };
            let Some(found) = self
                .faces
                .get(next_face)
                .and_then(|face| face.vertices.iter().position(|&v| v == Some(neighbor)))
            else {
                return Ok(None);
            };
            let Some(next_slot) = next_slot(found, self.faces[next_face].vertices.len()) else {
                return Ok(None);
            };
            if self
                .add_vertex_to_face(vertex, slot, next_face, next_slot)
                .is_none()
            {
                return Ok(None);
            }
            previous_face = next_face;
            previous_slot = next_slot;
            if slot == first_unresolved {
                return Ok(Some(()));
            }
            let Some(rewound) = slot.checked_sub(1) else {
                return Ok(None);
            };
            slot = rewound;
        }
        for unresolved in first_unresolved..=slot {
            if self.activate_face(ctx, vertex, unresolved)?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }

    fn next_active_face(&mut self) -> Option<usize> {
        while let Some(&face) = self.active.last() {
            let &removed = self.removed.get(face)?;
            if !removed {
                break;
            }
            self.active.pop();
        }
        let mut best: Option<usize> = None;
        let mut index = self.active.len();
        while index > 0 {
            let Some(distance) = self.active.len().checked_sub(index) else {
                return best;
            };
            if distance >= 16 {
                break;
            }
            index = index.checked_sub(1)?;
            let &face = self.active.get(index)?;
            let &removed = self.removed.get(face)?;
            if removed {
                self.active.remove(index);
            } else {
                let candidate = self.faces.get(face)?;
                let better = match best {
                    Some(current) => {
                        let current = self.faces.get(current)?;
                        candidate.vertices.empty() < current.vertices.empty()
                    }
                    None => true,
                };
                if better {
                    best = Some(face);
                }
            }
        }
        best
    }

    fn run(mut self, ctx: &DecodeContext<'_>) -> Result<Option<Vec<Polygon>>, CodecError> {
        while self.symbols.vertex_pos < self.symbols.valences.len() {
            let Some(seed) = self.new_vertex(ctx)? else {
                return Ok(None);
            };
            for slot in 0..self.vertices[seed].faces.len() {
                if self.activate_face(ctx, seed, slot)?.is_none() {
                    return Ok(None);
                }
            }
            while let Some(face) = self.next_active_face() {
                while let Some(slot) = self.faces[face].vertices.iter().position(Option::is_none) {
                    let Some(vertex) = self.activate_vertex(ctx, face, slot)? else {
                        return Ok(None);
                    };
                    if self.complete_vertex(ctx, vertex, slot)?.is_none() {
                        return Ok(None);
                    }
                }
                self.removed[face] = true;
            }
        }
        if !self.symbols.exhausted()
            || self.faces.iter().any(|face| face.vertices.empty() != 0)
            || self
                .vertices
                .iter()
                .any(|vertex| vertex.faces.iter().any(Option::is_none))
        {
            return Ok(None);
        }
        let mut polygons = Vec::new();
        for (vertex_index, vertex) in self.vertices.into_iter().enumerate() {
            let mut corners = Vec::new();
            for face_index in vertex.faces {
                let Some(face_index) = face_index else {
                    return Ok(None);
                };
                let Some(face) = self.faces.get(face_index) else {
                    return Ok(None);
                };
                let attribute = if face.attributes.is_empty() {
                    None
                } else {
                    let Some(vertex_slot) = face
                        .vertices
                        .iter()
                        .position(|&candidate| candidate == Some(vertex_index))
                    else {
                        return Ok(None);
                    };
                    let Some(mut attribute_slot) = face.attributes.len().checked_sub(1) else {
                        return Ok(None);
                    };
                    for slot in 0..=vertex_slot {
                        if face.attribute_mask[slot] {
                            let Some(next_attr) = next_slot(attribute_slot, face.attributes.len())
                            else {
                                return Ok(None);
                            };
                            attribute_slot = next_attr;
                        }
                    }
                    Some(face.attributes[attribute_slot])
                };
                let Ok(face_index) = u32::try_from(face_index) else {
                    return Ok(None);
                };
                corners.push((face_index, attribute));
            }
            polygons.push(Polygon {
                corners,
                group: vertex.group,
                flags: vertex.flags,
            });
        }
        Ok(Some(polygons))
    }
}

fn prev_slot(slot: usize, len: usize) -> Option<usize> {
    if len == 0 || slot >= len {
        return None;
    }
    slot.checked_sub(1).or_else(|| len.checked_sub(1))
}

fn next_slot(slot: usize, len: usize) -> Option<usize> {
    if len == 0 || slot >= len {
        return None;
    }
    let next = slot.checked_add(1)?;
    Some(if next == len { 0 } else { next })
}

/// Reconstructs output polygons from decoded JT topological dual-mesh symbol lanes.
pub fn decode(
    ctx: &DecodeContext<'_>,
    degrees: [&[i32]; 8],
    valences: &[i32],
    groups: &[i32],
    flags: &[i32],
    split: SplitLanes<'_>,
    attribute_masks: AttributeMaskLanes<'_>,
) -> Result<Option<Vec<Polygon>>, CodecError> {
    if valences.len() > MAX_TOPOLOGY_ITEMS
        || groups.len() != valences.len()
        || flags.len() != valences.len()
    {
        return Ok(None);
    }
    Decoder {
        symbols: Symbols {
            degrees,
            degree_pos: [0; 8],
            valences,
            groups,
            flags,
            split_faces: split.faces,
            split_positions: split.positions,
            attribute_masks,
            attribute_mask_pos: [0; 8],
            large_mask_pos: 0,
            vertex_pos: 0,
            split_pos: 0,
        },
        vertices: Vec::new(),
        faces: Vec::new(),
        active: Vec::new(),
        removed: Vec::new(),
        slot_count: 0,
        attribute_count: 0,
    }
    .run(ctx)
}

#[cfg(test)]
mod tests;
