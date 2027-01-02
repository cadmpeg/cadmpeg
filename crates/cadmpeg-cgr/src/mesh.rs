// SPDX-License-Identifier: Apache-2.0
//! One `3DRep` span: its point table, shading normals, trim packets, face
//! colours and edge polylines.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{
    bounded_len, index_from_u32, u64_from_index, DecodeContext, View, WorkBudget,
};
use cadmpeg_core::CodecError;

use crate::points::{compressed_rows, parse_count};
use crate::tree::marker;
use crate::trim::{handle_width, read_handle, trim_sequence, TrimPacket};

/// Bytes from the node marker of a span to its representation kind.
const SPAN_HEADER: usize = 32;
/// The kind of a representation that holds tessellated faces.
const SURFACE_KIND: [u8; 5] = [0xff, 0xff, 0x02, 0x00, 0x01];
/// A second kind of representation that holds tessellated faces without
/// trailing edge blocks.
const ALT_SURFACE_KIND: [u8; 5] = [0xff, 0xff, 0x00, 0x00, 0x01];
/// The kind of a representation that holds only edges.
const WIRE_KIND: [u8; 5] = [0xff, 0xff, 0x02, 0x00, 0x00];
/// The magic of an exact surface node.
const EXACT_MAGIC: [u8; 4] = [0xa5, 0xd4, 0x68, 0x53];
/// The record kinds of a trim packet.
const PACKET_KINDS: std::ops::RangeInclusive<u8> = 0x40..=0x4f;
/// A packed trim packet and its optional stored face normal.
type PackedPacket = (TrimPacket, Option<[f64; 3]>);

/// The triangles of one face of the representation.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// Triangles as point-table rows.
    pub triangles: Vec<[u32; 3]>,
    /// Optional stored face normal (`kind & 8`).
    pub normal: Option<[f64; 3]>,
    /// The face's colour as red, green, blue, alpha.
    pub color: Option<[u8; 4]>,
}

/// One edge polyline.
#[derive(Debug, Clone, PartialEq)]
pub enum Polyline {
    /// Point-table rows.
    Rows(Vec<u32>),
    /// Points that the edge stores itself.
    Points(Vec<[f32; 3]>),
}

/// The content of one representation span.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    /// The point table.
    pub positions: Vec<[f32; 3]>,
    /// Shading normals of the first `normals.len()` points.
    pub normals: Vec<[f32; 3]>,
    /// Faces in packet order.
    pub faces: Vec<Face>,
    /// Edges in stream order.
    pub edges: Vec<Polyline>,
    /// The stored tessellation deflection.
    pub sag: Option<f32>,
    /// Values per point that precede the coordinates and have no established
    /// meaning.
    pub attributes: usize,
    /// Whether stored normals could not be decoded.
    pub normals_unread: bool,
    /// Whether the faces could not be joined to their colours.
    pub colors_unread: bool,
    /// Bytes of an edge section that could not be decoded.
    pub edges_unread: usize,
    /// Bytes of exact surface data that follow the tessellation.
    pub exact_bytes: usize,
}

/// A span that yields no mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread {
    /// What stopped the reader.
    pub reason: UnreadReason,
    /// Offset in the stream of the structure that was not read.
    pub offset: usize,
    /// Bytes from `offset` to the end of the span.
    pub bytes: usize,
}

/// Why a span yields no mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnreadReason {
    /// The span has no representation header.
    Header,
    /// The representation kind has no established layout.
    Kind([u8; 5]),
    /// The point table is inconsistent or uses an unknown mode.
    PointTable,
    /// An earlier packed-index span was not read to its end, so the position
    /// in the bit stream is unknown.
    Desynchronized,
    /// The packet chain does not follow the point table.
    Chain,
    /// A trim packet is inconsistent.
    Trim,
    /// A wire-only representation is inconsistent.
    Wire,
}

impl std::fmt::Display for UnreadReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Header => f.write_str("no representation header"),
            Self::Kind(kind) => {
                f.write_str("unknown representation kind")?;
                kind.iter().try_for_each(|byte| write!(f, " {byte:02x}"))
            }
            Self::PointTable => f.write_str("inconsistent point table"),
            Self::Desynchronized => f.write_str("unknown position in the packed index stream"),
            Self::Chain => f.write_str("no packet chain after the point table"),
            Self::Trim => f.write_str("inconsistent trim packet"),
            Self::Wire => f.write_str("inconsistent wire representation"),
        }
    }
}

/// The bit stream that holds the indices of packed representations. One stream
/// runs through all spans of a container: four-byte words, low bit first, that
/// are fetched from the reading position when more bits are necessary.
#[derive(Debug, Clone, Default)]
pub struct Packed {
    bits: u64,
    held: u32,
    lost: bool,
}

impl Packed {
    /// Marks the position in the stream as unknown.
    pub fn lose(&mut self) {
        self.lost = true;
    }

    /// The next `width` bits, `width` in `1..=32`.
    fn value(&mut self, bytes: &[u8], at: &mut usize, width: u32) -> Option<u32> {
        if width == 0 || width > 32 {
            return None;
        }
        if width > self.held {
            let word = View::u32_le_at(bytes, *at)?;
            *at = at.checked_add(4)?;
            self.bits |= u64::from(word).checked_shl(self.held)?;
            self.held = self.held.checked_add(32)?;
        }
        let mask = 1_u64.checked_shl(width)?.checked_sub(1)?;
        let value = u32::try_from(self.bits & mask).ok()?;
        self.bits = self.bits.checked_shr(width)?;
        self.held = self.held.checked_sub(width)?;
        Some(value)
    }
}

/// Decodes the span `stream[body]`. `packed` is the bit stream of a container
/// that packs its indices.
pub fn decode(
    ctx: &DecodeContext<'_>,
    stream: &[u8],
    body: std::ops::Range<usize>,
    packed: Option<&mut Packed>,
    work: &WorkBudget,
) -> Result<Result<Mesh, Unread>, CodecError> {
    let end = body.end;
    let bytes = stream.get(..end).unwrap_or(stream);
    let unread = |reason, offset: usize| {
        let mut bytes = 0;
        if let Some(left) = end.checked_sub(offset) {
            bytes = left;
        }
        Unread {
            reason,
            offset,
            bytes,
        }
    };
    let Some(header) = marker(bytes, body.start, 10) else {
        return Ok(Err(unread(UnreadReason::Header, body.start)));
    };
    let Some(at) = header.checked_add(SPAN_HEADER) else {
        return Ok(Err(unread(UnreadReason::Header, header)));
    };
    let Some(kind): Option<[u8; 5]> = at
        .checked_add(5)
        .and_then(|end| bytes.get(at..end))
        .and_then(|kind| kind.try_into().ok())
    else {
        return Ok(Err(unread(UnreadReason::Header, header)));
    };
    let Some(start_at) = at.checked_add(5) else {
        return Ok(Err(unread(UnreadReason::Header, header)));
    };
    let mut reader = Reader {
        ctx,
        bytes,
        at: start_at,
        packed,
        work,
    };
    match kind {
        SURFACE_KIND => {
            if reader.packed.as_ref().is_some_and(|packed| packed.lost) {
                return Ok(Err(unread(UnreadReason::Desynchronized, at)));
            }
            let mesh = reader.surface()?;
            // Faces and edge rows come from the bit stream. A part of them
            // that stays unread leaves the stream at an unknown position.
            let complete = mesh
                .as_ref()
                .is_ok_and(|mesh| !mesh.colors_unread && mesh.edges_unread == 0);
            if let Some(packed) = reader.packed {
                if !complete {
                    packed.lose();
                }
            }
            Ok(mesh.map_err(|(reason, offset)| unread(reason, offset)))
        }
        ALT_SURFACE_KIND if reader.packed.is_none() => Ok(reader
            .alt_surface()?
            .map_err(|(reason, offset)| unread(reason, offset))),
        WIRE_KIND => Ok(reader.wire()?.ok_or(unread(UnreadReason::Wire, at))),
        _ => Ok(Err(unread(UnreadReason::Kind(kind), at))),
    }
}

struct Reader<'a, 'b, 'c, 'p> {
    ctx: &'b DecodeContext<'c>,
    bytes: &'a [u8],
    at: usize,
    packed: Option<&'p mut Packed>,
    work: &'a WorkBudget,
}

enum NormalBlock {
    Known(Vec<[f32; 3]>),
    Unknown,
    Invalid,
}

impl<'a> Reader<'a, '_, '_, '_> {
    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at = self.at.checked_add(1)?;
        Some(byte)
    }

    fn count(&mut self) -> Option<usize> {
        parse_count(self.bytes, &mut self.at)
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(length)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn f32(&mut self) -> Option<f32> {
        let value = View::f32_le_at(self.bytes, self.at)?;
        self.at = self.at.checked_add(4)?;
        value.is_finite().then_some(value)
    }

    /// A count of items of at least `item` bytes that the rest can hold.
    fn counted(&mut self, item: usize) -> Option<usize> {
        let count = self.count()?;
        let remaining = self.bytes.len().checked_sub(self.at)?;
        bounded_len(u64::try_from(count).ok()?, item, remaining)?;
        self.work.charge_by(count).then_some(count)
    }

    fn points(&mut self, count: usize) -> Option<Vec<[f32; 3]>> {
        let mut points = Vec::new();
        for _ in 0..count {
            points.push([self.f32()?, self.f32()?, self.f32()?]);
        }
        Some(points)
    }

    fn retain_items(
        &self,
        count: usize,
        item_bytes: u64,
        purpose: &'static str,
    ) -> Result<(), CodecError> {
        let bytes = u64_from_index(count)
            .checked_mul(item_bytes)
            .ok_or_else(|| CodecError::malformed("CGR mesh allocation overflows u64"))?;
        self.ctx.retain_bytes(bytes, purpose)
    }

    fn packed_bits_available(&self) -> Option<u64> {
        let held = u64::from(self.packed.as_ref()?.held);
        let rest_words = u64_from_index(self.bytes.len().checked_sub(self.at)? / 4);
        held.checked_add(rest_words.checked_mul(32)?)
    }

    fn surface(&mut self) -> Result<Result<Mesh, (UnreadReason, usize)>, CodecError> {
        let mut mesh = Mesh::default();
        let secondary = match self.point_table(&mut mesh)? {
            Ok(secondary) => secondary,
            Err(err) => return Ok(Err(err)),
        };
        let entries = mesh.positions.len();
        if !self.at_chain() {
            let start = self.at;
            match self.normals(secondary)? {
                NormalBlock::Known(normals) => mesh.normals = normals,
                NormalBlock::Unknown => mesh.normals_unread = true,
                NormalBlock::Invalid => return Ok(Err((UnreadReason::Chain, start))),
            }
        }
        if !self.at_chain() {
            return Ok(Err((UnreadReason::Chain, self.at)));
        }
        let chain = self.at;
        mesh.sag = View::f32_le_at(self.bytes, chain).filter(|sag| sag.is_finite() && *sag >= 0.0);
        // sag, one zero byte, the chain form and `02 0a`.
        let Some(after_chain) = chain.checked_add(8) else {
            return Ok(Err((UnreadReason::Chain, chain)));
        };
        self.at = after_chain;
        let Some(packets) = self.counted(2) else {
            return Ok(Err((UnreadReason::Chain, chain)));
        };
        let Some(faces) = self.faces(packets, entries)? else {
            return Ok(Err((UnreadReason::Trim, self.at)));
        };
        mesh.faces = faces;
        self.face_colors(&mut mesh);
        self.edge_section(&mut mesh, entries)?;
        Ok(Ok(mesh))
    }

    /// Reads the point table and returns its secondary count.
    fn point_table(
        &mut self,
        mesh: &mut Mesh,
    ) -> Result<Result<usize, (UnreadReason, usize)>, CodecError> {
        let start = self.at;
        let failed = (UnreadReason::PointTable, start);
        let Some(count) = self.count() else {
            return Ok(Err(failed));
        };
        let Some(secondary) = self.count() else {
            return Ok(Err(failed));
        };
        if !self.work.charge_by(count) || secondary > count {
            return Ok(Err(failed));
        }
        let Some(tag) = self.take(3) else {
            return Ok(Err(failed));
        };
        match tag {
            [1, 0, 1] => {
                let Some(attrs) = self.byte() else {
                    return Ok(Err(failed));
                };
                mesh.attributes = usize::from(attrs);
                let Some(skipped) = count
                    .checked_mul(mesh.attributes)
                    .and_then(|values| values.checked_mul(4))
                else {
                    return Ok(Err(failed));
                };
                if self.take(skipped).is_none() {
                    return Ok(Err(failed));
                }
            }
            [0, 0, 0] => {}
            _ => return Ok(Err(failed)),
        }
        // A packed representation stores the mode as one bit of its stream.
        let mode = match &mut self.packed {
            Some(packed) => packed
                .value(self.bytes, &mut self.at, 1)
                .and_then(|mode| u8::try_from(mode).ok()),
            None => self.byte(),
        };
        let Some(mode) = mode else {
            return Ok(Err(failed));
        };
        let positions = match mode {
            0 => {
                let fits = self
                    .at
                    .checked_add(count.div_ceil(4))
                    .is_some_and(|end| end <= self.bytes.len());
                if !fits {
                    return Ok(Err(failed));
                }
                self.retain_items(count, 12, "retain CGR visualization points")?;
                compressed_rows(self.bytes, &mut self.at, count, parse_count, self.work)
            }
            1 => {
                let fits = count
                    .checked_mul(12)
                    .zip(self.bytes.len().checked_sub(self.at))
                    .is_some_and(|(need, remaining)| need <= remaining);
                if !fits {
                    return Ok(Err(failed));
                }
                self.retain_items(count, 12, "retain CGR visualization points")?;
                self.points(count)
            }
            _ => None,
        };
        let Some(positions) = positions else {
            return Ok(Err(failed));
        };
        mesh.positions = positions;
        Ok(Ok(secondary))
    }

    /// Whether the packet chain head starts at the current position.
    fn at_chain(&self) -> bool {
        let head = self
            .at
            .checked_add(4)
            .zip(self.at.checked_add(8))
            .and_then(|(from, to)| self.bytes.get(from..to));
        matches!(head, Some([0, _, 0x02, 0x0a]))
    }

    /// The normal block: words, then one code nibble for each normal.
    fn normals(&mut self, count: usize) -> Result<NormalBlock, CodecError> {
        Ok(self.read_normals(count)?.unwrap_or(NormalBlock::Invalid))
    }

    fn read_normals(&mut self, count: usize) -> Result<Option<NormalBlock>, CodecError> {
        let Some(words) = self.counted(2) else {
            return Ok(None);
        };
        let Some(word_bytes) = words.checked_mul(2) else {
            return Ok(None);
        };
        let Some(raw_words) = self.take(word_bytes) else {
            return Ok(None);
        };
        let mut values = raw_words.chunks_exact(2).map(|pair| {
            let mut bytes = [0u8; 2];
            bytes.copy_from_slice(pair);
            // endian-exception: reconstructed-scalar
            f32::from(i16::from_le_bytes(bytes)) / 32767.0
        });
        let mut words_left = words;
        let Some(codes_end) = self.at.checked_add(count.div_ceil(2)) else {
            return Ok(None);
        };
        let Some(codes) = self.bytes.get(self.at..codes_end) else {
            return Ok(None);
        };
        self.at = codes_end;
        self.retain_items(count, 12, "retain CGR visualization normals")?;
        let mut normals = Vec::new();
        let mut known = true;
        for index in 0..count {
            let Some(&byte) = codes.get(index / 2) else {
                return Ok(None);
            };
            let code = if index % 2 == 0 {
                byte & 0x0f
            } else {
                byte >> 4
            };
            let sign: f32 = if code & 1 == 0 { 1.0 } else { -1.0 };
            let axis = usize::from(code / 2);
            let normal = match code {
                0..=5 => {
                    let (Some(first), Some(second)) = (values.next(), values.next()) else {
                        return Ok(None);
                    };
                    let Some(next_left) = words_left.checked_sub(2) else {
                        return Ok(None);
                    };
                    words_left = next_left;
                    let rest = sign * (1.0 - first * first - second * second).max(0.0).sqrt();
                    match axis {
                        0 => [rest, first, second],
                        1 => [first, rest, second],
                        _ => [first, second, rest],
                    }
                }
                6..=11 => {
                    let mut normal = [0.0; 3];
                    let Some(slot) = axis.checked_sub(3).and_then(|i| normal.get_mut(i)) else {
                        return Ok(None);
                    };
                    *slot = sign;
                    normal
                }
                _ => {
                    known = false;
                    [0.0; 3]
                }
            };
            normals.push(normal);
        }
        // An unknown code may consume words, so the count check then proves
        // nothing.
        if !known {
            Ok(Some(NormalBlock::Unknown))
        } else if words_left == 0 {
            Ok(Some(NormalBlock::Known(normals)))
        } else {
            Ok(None)
        }
    }

    /// The triangles of `packets` trim packets.
    fn faces(&mut self, packets: usize, entries: usize) -> Result<Option<Vec<Face>>, CodecError> {
        let face = |packet: TrimPacket, normal: Option<[f64; 3]>| Face {
            triangles: packet.into_triangles(),
            normal,
            color: None,
        };
        if self.packed.is_none() {
            let Some((records, end)) =
                trim_sequence(self.bytes, self.at, packets, entries, self.work)
            else {
                return Ok(None);
            };
            let Some(tri_count) = records.iter().try_fold(0_usize, |acc, record| {
                let packet = &record.packet;
                let tris = packet.independent_count().checked_add(
                    packet
                        .strip_lengths()
                        .iter()
                        .chain(packet.fan_lengths())
                        .try_fold(0_usize, |s, &len| {
                            let mut added = 0_usize;
                            if let Some(n) = len.checked_sub(2) {
                                added = n;
                            }
                            s.checked_add(added)
                        })?,
                )?;
                acc.checked_add(tris)
            }) else {
                return Ok(None);
            };
            self.retain_items(tri_count, 12, "retain CGR visualization triangles")?;
            self.at = end;
            return Ok(Some(
                records
                    .into_iter()
                    .map(|record| {
                        let normal = record
                            .frame_vector
                            .map(cadmpeg_ir::scalar::FiniteVector::get);
                        face(record.packet, normal)
                    })
                    .collect(),
            ));
        }
        let mut faces = Vec::new();
        for _ in 0..packets {
            let Some((packet, normal)) = self.packed_packet(entries)? else {
                return Ok(None);
            };
            faces.push(face(packet, normal));
        }
        Ok(Some(faces))
    }

    /// `01 <kind>`, the counts that the kind selects, `ff u32le(h)` and an
    /// optional face normal in bytes; then the strip and fan lengths and the
    /// `h` table rows from the bit stream.
    fn packed_packet(&mut self, entries: usize) -> Result<Option<PackedPacket>, CodecError> {
        if self.byte() != Some(1) {
            return Ok(None);
        }
        let Some(kind) = self.byte().filter(|kind| PACKET_KINDS.contains(kind)) else {
            return Ok(None);
        };
        let mut counts = [0; 3];
        for (bit, count) in counts.iter_mut().enumerate() {
            if kind & (1 << bit) != 0 {
                let Some(value) = self.count() else {
                    return Ok(None);
                };
                *count = value;
            }
        }
        let [independent, strips, fans] = counts;
        if self.byte() != Some(0xff) {
            return Ok(None);
        }
        let Some(raw_handles) = View::u32_le_at(self.bytes, self.at) else {
            return Ok(None);
        };
        let handles = index_from_u32(raw_handles);
        let Some(after_handles) = self.at.checked_add(4) else {
            return Ok(None);
        };
        self.at = after_handles;
        let face_normal = if kind & 8 != 0 {
            let Some(raw) = self.take(12) else {
                return Ok(None);
            };
            match (
                View::f32_le_at(raw, 0),
                View::f32_le_at(raw, 4),
                View::f32_le_at(raw, 8),
            ) {
                (Some(x), Some(y), Some(z)) if x.is_finite() && y.is_finite() && z.is_finite() => {
                    Some([f64::from(x), f64::from(y), f64::from(z)])
                }
                _ => None,
            }
        } else {
            None
        };
        let Some(width) = usize::BITS
            .checked_sub(entries.leading_zeros())
            .map(|w| w.max(1))
        else {
            return Ok(None);
        };
        let Some(avail_bits) = self.packed_bits_available() else {
            return Ok(None);
        };
        let Some(prim_count) = strips.checked_add(fans) else {
            return Ok(None);
        };
        let Some(total_values) = prim_count.checked_add(handles) else {
            return Ok(None);
        };
        let needed_bits = u64_from_index(total_values).checked_mul(u64::from(width));
        if needed_bits.is_none_or(|need| need > avail_bits)
            || prim_count > handles
            || !self
                .work
                .charge_by(handles.checked_add(1).unwrap_or(handles))
        {
            return Ok(None);
        }
        self.retain_items(prim_count, 8, "retain CGR packed primitive lengths")?;
        let mut strip_lengths = Vec::new();
        let mut fan_lengths = Vec::new();
        let Some(mut expected) = independent.checked_mul(3) else {
            return Ok(None);
        };
        let mut tri_count = independent;
        for index in 0..prim_count {
            let Some(raw_len) = self.index(entries) else {
                return Ok(None);
            };
            let Ok(length) = usize::try_from(raw_len) else {
                return Ok(None);
            };
            let Some(next_expected) = expected.checked_add(length) else {
                return Ok(None);
            };
            expected = next_expected;
            let mut added_tris = 0_usize;
            if let Some(n) = length.checked_sub(2) {
                added_tris = n;
            }
            let Some(next_tris) = tri_count.checked_add(added_tris) else {
                return Ok(None);
            };
            tri_count = next_tris;
            if index < strips {
                strip_lengths.push(length);
            } else {
                fan_lengths.push(length);
            }
        }
        if expected != handles {
            return Ok(None);
        }
        self.retain_items(handles, 4, "retain CGR packed handles")?;
        let mut rows = Vec::new();
        for _ in 0..handles {
            let Some(row) = self.row(entries) else {
                return Ok(None);
            };
            rows.push(row);
        }
        self.retain_items(tri_count, 12, "retain CGR visualization triangles")?;
        Ok(
            TrimPacket::from_lanes(independent, strip_lengths, fan_lengths, rows)
                .map(|packet| (packet, face_normal)),
        )
    }

    /// The next value of the bit stream, as wide as the size of a table of
    /// `entries` rows.
    fn index(&mut self, entries: usize) -> Option<u32> {
        let width = usize::BITS.checked_sub(entries.leading_zeros())?.max(1);
        self.packed.as_mut()?.value(self.bytes, &mut self.at, width)
    }

    /// A row of a table of `entries` rows.
    fn row(&mut self, entries: usize) -> Option<u32> {
        let row = match self.packed {
            Some(_) => self.index(entries)?,
            None => {
                let width = handle_width(entries);
                let row = read_handle(self.bytes, self.at, width)?;
                self.at = self.at.checked_add(width)?;
                row
            }
        };
        usize::try_from(row)
            .is_ok_and(|row| row < entries)
            .then_some(row)
    }

    /// One eight-byte record per packet: a flag, `04 04 ff`, then alpha, red,
    /// green and blue.
    fn face_colors(&mut self, mesh: &mut Mesh) {
        for face in &mut mesh.faces {
            let record = self
                .at
                .checked_add(8)
                .and_then(|end| self.bytes.get(self.at..end));
            let Some(&[_, 0x04, 0x04, 0xff, alpha, red, green, blue]) = record else {
                mesh.colors_unread = true;
                return;
            };
            face.color = Some([red, green, blue, alpha]);
            let Some(next) = self.at.checked_add(8) else {
                mesh.colors_unread = true;
                return;
            };
            self.at = next;
        }
    }

    fn edge_section(&mut self, mesh: &mut Mesh, entries: usize) -> Result<(), CodecError> {
        let start = self.at;
        let rest = self.bytes.get(start..).unwrap_or(&[]);
        if mesh.colors_unread || rest.first() != Some(&0x01) {
            mesh.edges_unread = rest.len();
            return Ok(());
        }
        if self.tail_blocks(mesh, entries)?.is_none() {
            mesh.edges.clear();
            mesh.edges_unread = rest.len();
            return Ok(());
        }
        let tail = self.bytes.get(self.at..).unwrap_or(&[]);
        if let Some(at) = cadmpeg_core::bytes::find(tail, &EXACT_MAGIC) {
            let mut exact = 0;
            if let Some(left) = tail.len().checked_sub(at) {
                exact = left;
            }
            mesh.exact_bytes = exact;
        }
        Ok(())
    }

    /// Reads one or more trailing blocks (`01 <sub> count ...`) separated by
    /// `10 <14|24> 04 ff ff 00 00 00`. A separator followed by `00` or
    /// `ff u32le` ends the span. Sub-blocks `00`, `01` and `02` store edge
    /// polylines (whose `02` rows come from the packed bit stream when active);
    /// sub-block `06` stores `05 08 01 f32[3]` point rows.
    fn tail_blocks(&mut self, mesh: &mut Mesh, entries: usize) -> Result<Option<()>, CodecError> {
        loop {
            if self.byte() != Some(0x01) {
                return Ok(None);
            }
            match self.byte() {
                Some(0x00..=0x02) => {
                    if self.edge_block(mesh, entries)?.is_none() {
                        return Ok(None);
                    }
                }
                Some(0x06) => {
                    if self.point_row_block().is_none() {
                        return Ok(None);
                    }
                }
                _ => return Ok(None),
            }
            let Some(rest) = self.bytes.get(self.at..) else {
                return Ok(None);
            };
            if matches!(
                rest,
                [0x10, 0x14 | 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, ..]
            ) {
                if self.take(8).is_none() {
                    return Ok(None);
                }
                match self.byte() {
                    Some(0x00) => {
                        return Ok(if self.packed.is_some() {
                            (self.at == self.bytes.len()).then_some(())
                        } else {
                            Some(())
                        });
                    }
                    Some(0xff) => {
                        if self.take(4).is_none() {
                            return Ok(None);
                        }
                        return Ok(if self.packed.is_some() {
                            (self.at == self.bytes.len()).then_some(())
                        } else {
                            Some(())
                        });
                    }
                    Some(0x01) => {
                        // Next iteration reads the `01` block prefix.
                        let Some(prev) = self.at.checked_sub(1) else {
                            return Ok(None);
                        };
                        self.at = prev;
                    }
                    _ => return Ok(None),
                }
            } else if self.packed.is_none() {
                return Ok(Some(()));
            } else {
                return Ok(None);
            }
        }
    }

    /// `count(n)`, then `n` edges of rows or of points.
    fn edge_block(&mut self, mesh: &mut Mesh, entries: usize) -> Result<Option<()>, CodecError> {
        let Some(edges) = self.counted(2) else {
            return Ok(None);
        };
        for _ in 0..edges {
            match self.byte() {
                Some(2) => {
                    let Some(length) = self.count() else {
                        return Ok(None);
                    };
                    let fits = if self.packed.is_some() {
                        let Some(width) = usize::BITS
                            .checked_sub(entries.leading_zeros())
                            .map(|w| w.max(1))
                        else {
                            return Ok(None);
                        };
                        let Some(avail_bits) = self.packed_bits_available() else {
                            return Ok(None);
                        };
                        u64_from_index(length)
                            .checked_mul(u64::from(width))
                            .is_some_and(|need| need <= avail_bits)
                    } else {
                        let Some(remaining) = self.bytes.len().checked_sub(self.at) else {
                            return Ok(None);
                        };
                        u64::try_from(length).ok().is_some_and(|len| {
                            bounded_len(len, handle_width(entries), remaining).is_some()
                        })
                    };
                    if !fits || !self.work.charge_by(length) {
                        return Ok(None);
                    }
                    self.retain_items(length, 4, "retain CGR edge rows")?;
                    let mut rows = Vec::new();
                    for _ in 0..length {
                        let Some(row) = self.row(entries) else {
                            return Ok(None);
                        };
                        rows.push(row);
                    }
                    mesh.edges.push(Polyline::Rows(rows));
                }
                Some(3) => {
                    let Some(length) = self.counted(12) else {
                        return Ok(None);
                    };
                    if self.byte() != Some(1) {
                        return Ok(None);
                    }
                    self.retain_items(length, 12, "retain CGR edge points")?;
                    let Some(points) = self.points(length) else {
                        return Ok(None);
                    };
                    mesh.edges.push(Polyline::Points(points));
                }
                _ => return Ok(None),
            }
        }
        Ok(Some(()))
    }

    /// `count(n)`, then `n` point rows of `05 08 01 f32[3]`.
    fn point_row_block(&mut self) -> Option<()> {
        let count = self.counted(15)?;
        for _ in 0..count {
            (self.take(3)? == [0x05, 0x08, 0x01]).then_some(())?;
            for _ in 0..3 {
                self.f32()?;
            }
        }
        Some(())
    }

    /// A wire-only representation: a deflection, point sections, edges,
    /// per-edge attribute records and a one-byte or `ff u32le` trailer.
    fn wire(&mut self) -> Result<Option<Mesh>, CodecError> {
        let Some(sag) = self.f32().filter(|sag| *sag >= 0.0) else {
            return Ok(None);
        };
        let mut mesh = Mesh {
            sag: Some(sag),
            ..Mesh::default()
        };
        if self.byte() != Some(0x00) {
            return Ok(None);
        }
        match self.byte() {
            Some(3) => {
                if self.take(2) != Some(&[0x01, 0x03][..])
                    || self.wire_points([0x05, 0x05, 0x01]).is_none()
                    || self.take(8) != Some(&[0x00, 0x04, 0x04, 0xf9, 0xff, 0x00, 0x00, 0x00][..])
                {
                    return Ok(None);
                }
            }
            Some(2) => {}
            _ => return Ok(None),
        }
        if self.take(2) != Some(&[0x01, 0x04][..])
            || self.wire_points([0x05, 0x08, 0x01]).is_none()
            || self.take(8) != Some(&[0x00, 0x04, 0x04, 0xf8, 0xff, 0x00, 0x00, 0x00][..])
            || self.take(2) != Some(&[0x02, 0x08][..])
        {
            return Ok(None);
        }
        let Some(edges) = self.counted(2) else {
            return Ok(None);
        };
        for _ in 0..edges {
            if self.byte() != Some(3) {
                return Ok(None);
            }
            let Some(length) = self.counted(12) else {
                return Ok(None);
            };
            if self.byte() != Some(1) {
                return Ok(None);
            }
            self.retain_items(length, 12, "retain CGR wire points")?;
            let Some(points) = self.points(length) else {
                return Ok(None);
            };
            mesh.edges.push(Polyline::Points(points));
        }
        let Some(attr_bytes) = edges.checked_mul(8) else {
            return Ok(None);
        };
        let Some(attrs) = self.take(attr_bytes) else {
            return Ok(None);
        };
        for record in attrs.chunks_exact(8) {
            if !matches!(record, [0x00, _, _, 0xff, ..]) {
                return Ok(None);
            }
        }
        let advance = match self.bytes.get(self.at..) {
            Some([_]) => 1,
            Some([0xff, _, _, _, _]) => 5,
            _ => return Ok(None),
        };
        let Some(next) = self.at.checked_add(advance) else {
            return Ok(None);
        };
        self.at = next;
        Ok(Some(mesh))
    }

    fn wire_points(&mut self, tag: [u8; 3]) -> Option<()> {
        let rows = self.counted(15)?;
        for _ in 0..rows {
            (self.take(3)? == tag.as_slice()).then_some(())?;
            self.f32()?;
            self.f32()?;
            self.f32()?;
        }
        Some(())
    }

    /// A surface representation with kind `ff ff 00 00 01`: no shading-normal
    /// block, per-face eight-byte colour or default (`04 04 f8 ff 00 00 00`)
    /// records, and a `00` or `ff u32le` trailer with no edge blocks.
    fn alt_surface(&mut self) -> Result<Result<Mesh, (UnreadReason, usize)>, CodecError> {
        let mut mesh = Mesh::default();
        let secondary = match self.point_table(&mut mesh)? {
            Ok(secondary) => secondary,
            Err(err) => return Ok(Err(err)),
        };
        if secondary != 0 || !self.at_chain() {
            return Ok(Err((UnreadReason::Chain, self.at)));
        }
        let entries = mesh.positions.len();
        let chain = self.at;
        mesh.sag = View::f32_le_at(self.bytes, chain).filter(|sag| sag.is_finite() && *sag >= 0.0);
        // sag, one zero byte, the chain form and `02 0a`.
        let Some(after_chain) = chain.checked_add(8) else {
            return Ok(Err((UnreadReason::Chain, chain)));
        };
        self.at = after_chain;
        let Some(packets) = self.counted(2) else {
            return Ok(Err((UnreadReason::Chain, chain)));
        };
        let Some(faces) = self.faces(packets, entries)? else {
            return Ok(Err((UnreadReason::Trim, self.at)));
        };
        mesh.faces = faces;
        for face in &mut mesh.faces {
            match self.take(8) {
                Some(&[_, 0x04, 0x04, 0xff, alpha, red, green, blue]) => {
                    face.color = Some([red, green, blue, alpha]);
                }
                Some(&[_, 0x04, 0x04, 0xf8, 0xff, 0x00, 0x00, 0x00]) => {}
                _ => {
                    mesh.colors_unread = true;
                    break;
                }
            }
        }
        if !mesh.colors_unread {
            let advance = match self.bytes.get(self.at..) {
                Some([0x00]) => Some(1),
                Some([0xff, _, _, _, _]) => Some(5),
                _ => None,
            };
            if let Some(advance) = advance {
                let Some(next) = self.at.checked_add(advance) else {
                    return Ok(Err((UnreadReason::Chain, self.at)));
                };
                self.at = next;
            } else if let Some(unread) = self.bytes.len().checked_sub(self.at) {
                mesh.edges_unread = unread;
            }
        }
        Ok(Ok(mesh))
    }
}
