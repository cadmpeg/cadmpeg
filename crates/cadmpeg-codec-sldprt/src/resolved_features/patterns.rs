//! What the lane objects of patterns and mirrors store (sldprt.md §2).

mod sketch;

use std::cell::OnceCell;
use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::axes::{
    circular_pattern_axes, compact_line_reference_directions, declared_line_reference_directions,
    line_blocks, linear_pattern_display_directions, temporary_axis_reference,
    typed_linear_pattern_dimensions, without_rounding, TypedRun,
};
use super::bindings::history_metadata_ids;
use super::compact_reference_planes::CompactReferencePlaneIndex;
use super::curves::lane_sketch_plane_frames;
use super::datums::PlaneFrame;
use super::reference_geometry::explicit_reference_plane_frame;
use super::scalars::FeatureObjectNames;
use super::selections::generated_surface_identities;
use super::{is_class_token, CLASS_MARKER};
use crate::classification::{classify, native_object_class, FeatureClass, NativeClassKind};
use crate::design_read::nodes::Node;
use crate::history::literals::parse_positive_dimension_length_mm;
use crate::layout::linear_pattern_reverse_flags as reverse_flags;
use crate::records::{
    Feature, FeatureHistory, FeatureInputGeneratedSurfaceIdentity, FeatureInputLane,
};

/// How far the cosine of two parallel directions may lie from one.
const EPS_PATTERN_PARALLEL: f64 = 1e-12;

/// How far the norm of a mirror-plane `moCompRefPlane_c` unit normal may lie from one.
const EPS_MIRROR_PLANE_NORMAL: f64 = 1e-9;

/// The u16 before the u32 class index of an instance token in a class map
/// whose indices reach `0x7fff` (sldprt.md §2.2).
const LONG_TOKEN: u16 = 0x7fff;

/// End-of-header sentinel in an embedded `moCompRefPlane_c` mirror-plane block.
const MIRROR_PLANE_SENTINEL: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];

/// A direction of a linear pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PatternDirection {
    /// The direction of the line that the lane stores.
    pub(crate) line: UnitVector3,
    /// The reverse flag of the direction; `None` where the lane stores no
    /// reverse flag.
    pub(crate) reversed: Option<bool>,
    /// The start and the end of the segment of the line, in millimetres;
    /// `None` where the lane stores no line block.
    pub(crate) segment: Option<(FinitePoint3, FinitePoint3)>,
}

/// The operands that the lane objects of a pattern store, each with the
/// values that the lanes give it.
#[derive(Debug, Default)]
pub(crate) struct PatternOperands<'a> {
    /// The count and the spacing that its typed dimension objects name.
    pub(crate) run: Option<TypedRun<'a>>,
    /// The directions of its runs, in order.
    pub(crate) directions: Vec<PatternDirection>,
    pub(crate) axes: Vec<AxisValue>,
    /// The frames of its mirror plane.
    pub(crate) planes: Vec<PlaneFrame>,
    pub(crate) plane_sources: Vec<&'a Feature>,
    pub(crate) seeds: Vec<&'a Feature>,
    /// The features that the copy identities of a linear or mirror pattern
    /// name, in stream order. The design reader uses them when no copy face
    /// names a seed (DI-41).
    pub(crate) copied_seeds: Vec<&'a Feature>,
    /// The sketches of its path.
    pub(crate) paths: Vec<&'a Feature>,
    pub(crate) point_layouts: Vec<SketchPattern<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPattern<'a> {
    pub(crate) at: usize,
    pub(crate) sketch: &'a Feature,
    pub(crate) reference: FinitePoint3,
    pub(crate) stored_instances: Option<usize>,
}

/// The patterns of `histories` with what `lanes` store of each, by record id.
/// `nodes` place the planes that a mirror plane record names, and
/// `part_version` selects the line-block form (`line_blocks`).
pub(crate) fn pattern_operands<'a>(
    nodes: &[Node],
    histories: &'a [FeatureHistory],
    lanes: &'a [FeatureInputLane],
    part_version: Option<u32>,
) -> Result<HashMap<String, PatternOperands<'a>>, CodecError> {
    let metadata_ids = history_metadata_ids(histories);
    let records = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let mut patterns = HashMap::<String, PatternOperands<'a>>::new();
    for lane in lanes {
        let discovered;
        let identities = if lane.generated_surface_identities.is_empty() {
            discovered = generated_surface_identities(lane)?;
            &discovered
        } else {
            &lane.generated_surface_identities
        };
        let names = FeatureObjectNames::new(&lane.names);
        let plane_index = CompactReferencePlaneIndex::new(&lane.native_payload);
        let plane_frames = OnceCell::new();
        let mut starts = records
            .iter()
            .filter(|record| !metadata_ids.contains(record.id.as_str()))
            .filter_map(|record| {
                let offset = usize::try_from(names.of(record)?.offset).ok()?;
                Some((offset, *record))
            })
            .collect::<Vec<_>>();
        starts.sort_unstable_by_key(|(offset, _)| *offset);
        for (index, &(start, record)) in starts.iter().enumerate() {
            let class = record.input_class.as_deref().unwrap_or_default();
            let mut following = starts[index + 1..].iter();
            let mut next = following.next();
            if let Some((_, thread)) = next {
                if thread.input_class.as_deref() == Some("moDerivedCosmeticThread_c") {
                    next = following.next();
                }
            }
            let end = next.map_or(lane.native_payload.len(), |(offset, _)| *offset);
            if start >= end {
                continue;
            }
            let object = Object {
                record,
                lane,
                start,
                end,
                part_version,
            };
            if native_object_class(class) == NativeClassKind::MirrorPattern {
                let slice = &lane.native_payload[start..end];
                let embedded = mirror_plane_block(slice);
                let frame_end = embedded.map_or(slice.len(), |(_, block_end)| block_end);
                let frame = explicit_reference_plane_frame(&slice[..frame_end]);
                let pattern = patterns.entry(record.id.clone()).or_default();
                extend(&mut pattern.planes, frame.ok().flatten());
                if class == "moMirrorPattern_c" {
                    extend(
                        &mut pattern.copied_seeds,
                        object.copied_seeds(identities, &records),
                    );
                }
                let plane_frames =
                    plane_frames.get_or_init(|| lane_sketch_plane_frames(nodes, histories, lane));
                let compact = plane_index
                    .reference_source(start, end, plane_frames)
                    .and_then(|source| source.feature(plane_frames));
                let embedded = embedded.map(|(source, _)| source);
                let source = match (compact, embedded) {
                    (Some(compact), Some(embedded)) if compact != embedded => None,
                    _ => compact.or(embedded),
                };
                if let Some(source) = source {
                    let mut matching = records.iter().copied().filter(|candidate| {
                        candidate.source_value() == Some(source)
                            && classify(candidate) == Some(FeatureClass::ReferencePlane)
                    });
                    if let Some(plane) = matching.next().filter(|_| matching.next().is_none()) {
                        extend(&mut pattern.plane_sources, Some(plane));
                    }
                }
            } else if class == "moCirPattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                extend(&mut pattern.seeds, object.seeds(identities, &records));
                let axis = temporary_axis_reference(&lane.native_payload, start, end);
                let axis = axis.map(|(origin, direction)| AxisValue { origin, direction });
                extend(&mut pattern.axes, axis);
                extend(
                    &mut pattern.axes,
                    circular_pattern_axes(&lane.native_payload, start, end, object.part_version),
                );
            } else if class == "moLPattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                if pattern.run.is_none() {
                    pattern.run = typed_linear_pattern_dimensions(record, lane, start, end);
                }
                merge_directions(&mut pattern.directions, object.directions());
                extend(
                    &mut pattern.copied_seeds,
                    object.copied_seeds(identities, &records),
                );
            } else if class == "moSketchPattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                extend(
                    &mut pattern.point_layouts,
                    sketch::layouts(&object, &records),
                );
            } else if class == "moCurvePattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                let seed = index.checked_sub(1).and_then(|index| starts.get(index));
                extend(&mut pattern.seeds, seed.map(|(_, seed)| *seed));
                let path = starts
                    .get(index + 1)
                    .map(|(_, path)| *path)
                    .filter(|path| path.input_class.as_deref() == Some("moProfileFeature_c"));
                extend(&mut pattern.paths, path);
            }
        }
    }
    Ok(patterns)
}

/// Add the directions that one lane gives to those of the other lanes. Lanes
/// whose directions lie on the same lines in the same order give one set of
/// directions, whose sense and segment are unread where the lanes disagree on
/// them.
fn merge_directions(known: &mut Vec<PatternDirection>, lane: Vec<PatternDirection>) {
    let same_lines = known.len() == lane.len()
        && known
            .iter()
            .zip(&lane)
            .all(|(known, lane)| known.line == lane.line);
    if same_lines {
        for (known, lane) in known.iter_mut().zip(lane) {
            if known.reversed != lane.reversed {
                known.reversed = None;
            }
            if known.segment != lane.segment {
                known.segment = None;
            }
        }
    } else if known.is_empty() {
        *known = lane;
    } else {
        for direction in lane {
            if !known.iter().any(|known| known.line == direction.line) {
                known.push(direction);
            }
        }
    }
}

/// Add each of `values` that `known` does not hold.
fn extend<T: PartialEq>(known: &mut Vec<T>, values: impl IntoIterator<Item = T>) {
    for value in values {
        if !known.contains(&value) {
            known.push(value);
        }
    }
}

/// The source identifier of the one feature that the embedded mirror-plane
/// blocks of `payload` name, and the offset where the last of them ends.
fn mirror_plane_block(payload: &[u8]) -> Option<(u32, usize)> {
    let mut blocks = Vec::<(u32, usize)>::new();
    for m3 in memchr::memmem::find_iter(payload, &MIRROR_PLANE_SENTINEL) {
        if m3 >= 4 && payload.get(m3 - 4..m3) == Some(&MIRROR_PLANE_SENTINEL[..4]) {
            continue;
        }
        let Some(fid_offset) = m3.checked_sub(38) else {
            continue;
        };
        let Some(fid) = View::u32_le_at(payload, fid_offset) else {
            continue;
        };
        if fid == 0 || fid == u32::MAX {
            continue;
        }
        let header_ok = payload.get(fid_offset + 8..fid_offset + 10) == Some(&[0, 0][..])
            && View::u32_le_at(payload, fid_offset + 10).is_some_and(|sel| sel <= 3)
            && View::u32_le_at(payload, fid_offset + 14) == Some(1)
            && View::u32_le_at(payload, m3 - 12) == Some(0)
            && View::u32_le_at(payload, m3 - 4) == Some(0);
        if !header_ok || !has_unit_component_prefix(&payload[..fid_offset]) {
            continue;
        }
        let sentinel_len = if payload.get(m3 + 8..m3 + 12) == Some(&MIRROR_PLANE_SENTINEL[..4]) {
            12
        } else {
            8
        };
        let Some(tail) = payload.get(m3 + sentinel_len..) else {
            continue;
        };
        let Some(tail_end) = mirror_plane_tail_end(tail) else {
            continue;
        };
        blocks.push((fid, m3 + sentinel_len + tail_end));
    }
    let (source, _) = *blocks.first()?;
    if blocks.iter().any(|(other, _)| *other != source) {
        return None;
    }
    let end = blocks.iter().map(|(_, end)| *end).max()?;
    Some((source, end))
}

fn has_unit_component_prefix(prefix: &[u8]) -> bool {
    let is_zeros = |slice: Option<&[u8]>| slice.is_some_and(|bytes| bytes.iter().all(|&b| b == 0));
    let compact_or_v9 = prefix.len().checked_sub(43).is_some_and(|start| {
        prefix.get(start..start + 2) == Some(&[2, 0][..]) && is_zeros(prefix.get(start + 2..))
    });
    let config_zero = prefix.len().checked_sub(39).is_some_and(|start| {
        prefix.get(start..start + 2) == Some(&[2, 0][..]) && is_zeros(prefix.get(start + 2..))
    });
    let modern = [8usize, 12, 16, 20, 24].into_iter().any(|tail| {
        prefix
            .len()
            .checked_sub(43 + 16 + tail)
            .is_some_and(|start| {
                prefix.get(start..start + 2) == Some(&[2, 0][..])
                    && is_zeros(prefix.get(start + 2..start + 43))
                    && prefix
                        .get(start + 43..start + 43 + 16)
                        .is_some_and(|bytes| bytes.iter().all(|&b| b == 0xff))
            })
    });
    compact_or_v9 || config_zero || modern
}

fn has_mirror_plane_pad(pad: &[u8]) -> bool {
    match pad.len() {
        0 => true,
        8 | 12 => pad.iter().all(|&b| b == 0),
        16 => {
            pad.iter().all(|&b| b == 0)
                || (pad.get(..12) == Some(&[0u8; 12][..])
                    && pad.get(12..16) == Some(&[0xffu8; 4][..]))
        }
        _ => false,
    }
}

fn finite_f64s(bytes: &[u8], offset: usize, count: usize) -> bool {
    (0..count).all(|index| {
        offset
            .checked_add(index * 8)
            .and_then(|at| View::f64_le_at(bytes, at))
            .is_some_and(f64::is_finite)
    })
}

/// The offset in `tail` where a mirror-plane block that `tail` starts ends,
/// after its 21 closing zero bytes.
fn mirror_plane_tail_end(tail: &[u8]) -> Option<usize> {
    let word = View::u32_le_at(tail, 0)?;
    if word > 2 || View::u32_le_at(tail, 4).is_none() {
        return None;
    }
    [0usize, 8, 12, 16].into_iter().find_map(|pad_len| {
        let pad = tail.get(8..8 + pad_len)?;
        if !has_mirror_plane_pad(pad) {
            return None;
        }
        let body_start = 8 + pad_len;
        if !finite_f64s(tail, body_start, 10) {
            return None;
        }
        let nx = View::f64_le_at(tail, body_start + 56)?;
        let ny = View::f64_le_at(tail, body_start + 64)?;
        let nz = View::f64_le_at(tail, body_start + 72)?;
        let norm = (nx * nx + ny * ny + nz * nz).sqrt();
        if !norm.is_finite() || (norm - 1.0).abs() > EPS_MIRROR_PLANE_NORMAL {
            return None;
        }
        let transform_count = match tail.get(body_start + 80).copied() {
            Some(0) => 3usize,
            Some(1) => 12,
            _ => return None,
        };
        if !finite_f64s(tail, body_start + 81, transform_count) {
            return None;
        }
        let scale_offset = body_start + 81 + transform_count * 8;
        let end = scale_offset + 29;
        (View::f64_le_at(tail, scale_offset)
            .is_some_and(|scale| scale.to_bits() == 1.0_f64.to_bits())
            && tail.get(scale_offset + 8..end) == Some(&[0u8; 21][..]))
        .then_some(end)
    })
}

/// The object of a pattern in a lane.
struct Object<'a> {
    record: &'a Feature,
    lane: &'a FeatureInputLane,
    start: usize,
    end: usize,
    part_version: Option<u32>,
}

impl<'a> Object<'a> {
    /// The source features named by generated identities in the pattern interval.
    fn seeds(
        &self,
        identities: &[FeatureInputGeneratedSurfaceIdentity],
        records: &[&'a Feature],
    ) -> Vec<&'a Feature> {
        let Some(pattern) = self.record.source_value() else {
            return Vec::new();
        };
        let mut seeds = Vec::new();
        for identity in identities {
            let inside = usize::try_from(identity.offset)
                .is_ok_and(|offset| (self.start..self.end).contains(&offset));
            let source = |component: &crate::records::FeatureInputComponentPathEntry| {
                View::u32_le_at(component.type_signature.as_ref(), 4)
            };
            let first = identity.components.first();
            let last = identity.components.last();
            if !inside
                || first.and_then(source) != Some(pattern)
                || last.is_none_or(|last| {
                    source(last) != Some(identity.feature_source_id.value())
                        || last.local_id != Some(identity.local_identity)
                })
            {
                continue;
            }
            let mut named = records.iter().filter(|record| {
                record.parent == self.record.parent
                    && record.source_value() == Some(identity.feature_source_id.value())
            });
            let seed = named.next().filter(|_| named.next().is_none());
            extend(&mut seeds, seed.copied());
        }
        seeds.retain(|seed| seed.id != self.record.id);
        seeds
    }

    /// The seeds that the copy identities anywhere in the lane name: the
    /// second component of each identity whose first component is the
    /// pattern, when that feature precedes the pattern. A candidate that
    /// another candidate copies is taken as that candidate's seed and not as a
    /// seed of the pattern. The design reader uses this roster when no copy
    /// face names a seed (DI-41).
    fn copied_seeds(
        &self,
        identities: &[FeatureInputGeneratedSurfaceIdentity],
        records: &[&'a Feature],
    ) -> Vec<&'a Feature> {
        let Some(pattern) = self.record.source_value() else {
            return Vec::new();
        };
        let order = |record: &Feature| records.iter().position(|known| known.id == record.id);
        let Some(pattern_order) = order(self.record) else {
            return Vec::new();
        };
        let source = |component: &crate::records::FeatureInputComponentPathEntry| {
            View::u32_le_at(component.type_signature.as_ref(), 4)
        };
        let mut ordered = identities.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|identity| identity.offset);
        let copied = |owner: u32| {
            ordered.iter().filter_map(move |identity| {
                let components = &identity.components;
                let last = components.last()?;
                if components.first().and_then(source) != Some(owner)
                    || source(last) != Some(identity.feature_source_id.value())
                    || last.local_id != Some(identity.local_identity)
                {
                    return None;
                }
                components.get(1).and_then(source)
            })
        };
        let preceding = |candidate: u32| {
            let mut named = records
                .iter()
                .filter(|record| record.source_value() == Some(candidate));
            let record = named.next().filter(|_| named.next().is_none())?;
            (record.parent == self.record.parent
                && order(record).is_some_and(|at| at < pattern_order))
            .then_some(*record)
        };
        let mut candidates = Vec::<(u32, &'a Feature)>::new();
        for candidate in copied(pattern) {
            if candidates.iter().all(|(known, _)| *known != candidate) {
                candidates.extend(preceding(candidate).map(|record| (candidate, record)));
            }
        }
        candidates
            .iter()
            .filter(|(candidate, _)| {
                !candidates.iter().any(|(other, _)| {
                    other != candidate && copied(*other).any(|copy| copy == *candidate)
                })
            })
            .map(|(_, record)| *record)
            .collect()
    }

    /// The reverse flags of the flag word before the first direction's
    /// reference (sldprt.md §2.3). Where the interval declares `moLineRef_w`,
    /// the first declaration is that reference. Otherwise the reference is
    /// found by its head: the flag word must be the only one within 400 bytes
    /// before the first line block at `block` that u16 `0`, the reference's
    /// instance token, an entity class declaration or instance token, an
    /// instance token, u32 `2`, three bytes and two equal u32 values follow.
    /// An instance token can take its long form.
    fn reverse_flags(&self, block: usize) -> Option<[bool; 2]> {
        const WINDOW: usize = 400;
        let payload = &self.lane.native_payload;
        let interval = u64_from_index(self.start)..u64_from_index(self.end);
        let declaration = self
            .lane
            .classes
            .iter()
            .filter(|class| class.name == "moLineRef_w" && interval.contains(&class.offset))
            .map(|class| class.offset)
            .min();
        if let Some(declaration) = declaration {
            let word = usize::try_from(declaration)
                .ok()
                .filter(|declaration| *declaration < block)?
                .checked_sub(reverse_flags::LEN)?;
            return flag_word(payload, word);
        }
        let mut heads = (self.start..block)
            .rev()
            .take(WINDOW - 1)
            .filter_map(|word| reference_head(payload, word, block));
        let flags = heads.next()?;
        heads.next().is_none().then_some(flags)
    }

    /// The one or two directions of the linear pattern. One or two line
    /// blocks in the interval, with the reverse flags and the head of the
    /// first direction's reference before the first block, give the lines of
    /// the directions in order, their segments and their flags. Otherwise the
    /// framed line references or the display dimensions give the directions
    /// without a segment or a flag.
    fn directions(&self) -> Vec<PatternDirection> {
        let payload = &self.lane.native_payload;
        let blocks = line_blocks(payload, self.start, self.end, self.part_version);
        let flags = blocks
            .first()
            .filter(|_| blocks.len() <= 2)
            .and_then(|first| self.reverse_flags(first.start));
        if let Some(flags) = flags {
            return blocks
                .iter()
                .zip(flags)
                .map(|(block, reversed)| PatternDirection {
                    line: without_rounding(block.line.direction),
                    reversed: Some(reversed),
                    segment: Some((block.line.origin, block.line.end)),
                })
                .collect();
        }
        let interval = u64_from_index(self.start)..u64_from_index(self.end);
        let declarations = self.lane.classes.iter().filter(|class| {
            class.name == "moLineRef_w"
                && class.offset > interval.start
                && class.offset < interval.end
        });
        let mut directions = Vec::new();
        let mut excluded_handles = Vec::new();
        for class in declarations {
            let declared = declared_line_reference_directions(payload, class.offset, self.end);
            directions.extend(declared);
            if let Ok(offset) = usize::try_from(class.offset) {
                excluded_handles.extend([offset + 136, offset + 144]);
            }
        }
        directions.extend(compact_line_reference_directions(
            payload,
            self.start,
            self.end,
            &excluded_handles,
        ));
        if directions.is_empty() {
            let spacing = |name: &str| {
                let text = self.record.parameters.get(name)?;
                parse_positive_dimension_length_mm(text).map(|value| value.get() / 1000.0)
            };
            directions.extend(linear_pattern_display_directions(
                payload,
                self.start,
                self.end,
                &self.lane.names,
                [spacing("D3"), spacing("D4")],
            ));
        }
        let mut unique = Vec::<UnitVector3>::new();
        for direction in directions {
            let direction = without_rounding(direction);
            let parallel = |known: &UnitVector3| {
                (known.as_raw().dot(*direction.as_raw()).abs() - 1.0).abs() <= EPS_PATTERN_PARALLEL
            };
            if !unique.iter().any(parallel) {
                unique.push(direction);
            }
        }
        if !matches!(unique.len(), 1 | 2) {
            unique.clear();
        }
        unique
            .into_iter()
            .map(|line| PatternDirection {
                line,
                reversed: None,
                segment: None,
            })
            .collect()
    }
}

/// The reverse flags of the flag word at `word` that u16 `0` follows.
fn flag_word(payload: &[u8], word: usize) -> Option<[bool; 2]> {
    let flag = |offset: usize| match payload.get(word.checked_add(offset)?)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let fixed = payload.get(word + reverse_flags::ZERO..word + reverse_flags::LEN)?;
    let (zero, separator) = fixed.split_at(reverse_flags::ZERO_VALUE.len());
    if zero != reverse_flags::ZERO_VALUE || separator != reverse_flags::SEPARATOR_VALUE {
        return None;
    }
    Some([flag(reverse_flags::FIRST)?, flag(reverse_flags::SECOND)?])
}

/// The reverse flags of a flag word at `word` that the head of an
/// `moLineRef_w` instance follows and that ends before `block`.
fn reference_head(payload: &[u8], word: usize, block: usize) -> Option<[bool; 2]> {
    let flags = flag_word(payload, word)?;
    let token = |offset: usize| match View::u16_le_at(payload, offset)? {
        LONG_TOKEN => View::u32_le_at(payload, offset + 2)
            .is_some_and(|index| index & 0x8000_0000 != 0)
            .then_some(offset + 6),
        token => is_class_token(token).then_some(offset + 2),
    };
    let class = |offset: usize| {
        if payload.get(offset..offset + CLASS_MARKER.len()) != Some(CLASS_MARKER) {
            return None;
        }
        let length = usize::from(View::u16_le_at(payload, offset + CLASS_MARKER.len())?);
        let name = offset + CLASS_MARKER.len() + 2;
        let declared = payload.get(name..name + length)?;
        (declared.starts_with(b"mo")
            && declared
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_'))
        .then_some(name + length)
    };
    let entity = token(word + reverse_flags::LEN)?;
    let instance = class(entity).or_else(|| token(entity))?;
    let count = token(instance)?;
    if View::u32_le_at(payload, count) != Some(2) {
        return None;
    }
    let pair = count + 4 + 3;
    let value = View::u32_le_at(payload, pair)?;
    (View::u32_le_at(payload, pair + 4) == Some(value) && pair + 8 <= block).then_some(flags)
}

#[cfg(test)]
mod tests;
