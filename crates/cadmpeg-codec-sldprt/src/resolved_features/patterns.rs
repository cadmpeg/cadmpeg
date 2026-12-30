//! What the lane objects of patterns and mirrors store (sldprt.md §2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod sketch;

use crate::sole::sole;
use crate::stored::NATIVE_TO_IR;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::axes::{
    line_block_axes, line_blocks, line_segment, linear_pattern_display_directions,
    temporary_axis_reference, typed_linear_pattern_dimensions, without_rounding, LineBlock,
    TypedRun,
};
use super::bindings::history_metadata_ids;
use super::compact_reference_planes::CompactReferencePlaneIndex;
use super::curve_cells::identity;
use super::curves::lane_sketch_plane_frames;
use super::datums::PlaneFrame;
use super::reference_geometry::explicit_reference_plane_frame;
use super::scalars::FeatureObjects;
use super::selections::generated_surface_identities;
use crate::carchive::reader::WalkedLine;
use crate::classification::{native_object_class, FeatureClass, NativeClassKind};
use crate::declaration::declaration_at;
use crate::design_read::nodes::Node;
use crate::history::literals::parse_positive_dimension_length_mm;
use crate::layout::linear_pattern_reverse_flags as reverse_flags;
use crate::records::classify;
use crate::records::{
    Feature, FeatureHistory, FeatureInputGeneratedSurfaceIdentity, FeatureInputLane,
};
use crate::word::class_tag_at;

const EPS_PATTERN_PARALLEL: f64 = 1e-12;

const EPS_MIRROR_PLANE_NORMAL: f64 = 1e-9;

/// End-of-header sentinel in an embedded `moCompRefPlane_c` mirror-plane block.
const MIRROR_PLANE_SENTINEL: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PatternDirection {
    pub(crate) line: UnitVector3,
    pub(crate) reversed: Option<bool>,
    pub(crate) segment: Option<(FinitePoint3, FinitePoint3)>,
}

impl PatternDirection {
    pub(crate) fn of_line(line: &WalkedLine) -> Option<Self> {
        let AxisValue { origin, direction } = line.held.axis()?;
        Some(Self {
            line: direction,
            reversed: None,
            segment: line_segment(origin, direction, line.held.length),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PatternOperands<'a> {
    pub(crate) run: Option<TypedRun<'a>>,
    pub(crate) directions: Vec<PatternDirection>,
    pub(crate) axes: Vec<AxisValue>,
    pub(crate) planes: Vec<PlaneFrame>,
    pub(crate) plane_sources: Vec<&'a Feature>,
    pub(crate) seeds: Vec<&'a Feature>,
    /// The features that the copy identities of a linear or mirror pattern
    /// name, in stream order. The design reader uses them when no copy face
    /// names a seed (DI-41).
    pub(crate) copied_seeds: Vec<&'a Feature>,
    pub(crate) paths: Vec<&'a Feature>,
    pub(crate) point_layouts: Vec<SketchPattern<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPattern<'a> {
    pub(crate) at: usize,
    pub(crate) sketch: &'a Feature,
    pub(crate) reference: FinitePoint3,
    /// The u32 before the reference position.
    pub(crate) kind: u32,
}

pub(crate) fn pattern_operands<'a>(
    nodes: &[Node],
    histories: &'a [FeatureHistory],
    lanes: &'a [FeatureInputLane],
    part_version: Option<u32>,
    votes: &mut super::stream_votes::StreamVotes,
) -> Result<HashMap<String, PatternOperands<'a>>, CodecError> {
    let metadata_ids = history_metadata_ids(histories);
    let records = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let mut patterns = HashMap::<String, PatternOperands<'a>>::new();
    let mut linear_directions =
        HashMap::<String, Vec<(&'a FeatureInputLane, Vec<PatternDirection>)>>::new();
    for lane in lanes {
        let discovered;
        let identities = if lane.generated_surface_identities.is_empty() {
            discovered = generated_surface_identities(lane)?;
            &discovered
        } else {
            &lane.generated_surface_identities
        };
        let counted = records
            .iter()
            .copied()
            .filter(|record| !metadata_ids.contains(record.id.as_str()));
        let objects = FeatureObjects::among(counted, lane);
        let plane_index = CompactReferencePlaneIndex::new(&lane.native_payload);
        let plane_frames = OnceCell::new();
        for &(_, record) in objects.in_order() {
            let class = record.input_class.as_deref().unwrap_or_default();
            let mut nearest = true;
            let Some(Range { start, end }) = objects.span_until(record, |next| {
                let thread = std::mem::take(&mut nearest)
                    && next.input_class.as_deref() == Some("moDerivedCosmeticThread_c");
                !thread
            }) else {
                continue;
            };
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
                    let matching = records.iter().copied().filter(|candidate| {
                        candidate.source_value() == Some(source)
                            && classify(candidate) == Some(FeatureClass::ReferencePlane)
                    });
                    if let Some(plane) = sole(matching) {
                        extend(&mut pattern.plane_sources, Some(plane));
                    }
                }
            } else if class == "moCirPattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                extend(&mut pattern.seeds, object.seeds(identities, &records));
                let axis = temporary_axis_reference(&lane.native_payload, start, end);
                extend(&mut pattern.axes, axis);
                extend(
                    &mut pattern.axes,
                    line_block_axes(
                        &lane.native_payload,
                        start,
                        end,
                        object.part_version,
                        |block| block.terminated || block.flagged,
                    ),
                );
            } else if class == "moLPattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                if pattern.run.is_none() {
                    pattern.run = typed_linear_pattern_dimensions(record, lane, start, end);
                }
                let directions = object.directions();
                if !directions.is_empty() {
                    linear_directions
                        .entry(record.id.clone())
                        .or_default()
                        .push((lane, directions));
                }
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
                let seed = objects.before(start).last();
                extend(&mut pattern.seeds, seed.map(|(_, seed)| *seed));
                let path = objects
                    .after(start)
                    .first()
                    .map(|(_, path)| *path)
                    .filter(|path| path.input_class.as_deref() == Some("moProfileFeature_c"));
                extend(&mut pattern.paths, path);
            }
        }
    }
    for (id, readings) in linear_directions {
        let Some(pattern) = patterns.get_mut(&id) else {
            continue;
        };
        let line_readings: Vec<_> = readings
            .iter()
            .map(|(lane, dirs)| (*lane, Some(dirs.iter().map(|d| d.line).collect::<Vec<_>>())))
            .collect();
        let Some(chosen) = votes.settle(id.as_str(), &line_readings) else {
            continue;
        };
        let active = readings.iter().any(|(lane, _)| votes.is_active(lane));
        let mut chosen_dirs = readings
            .iter()
            .filter(|(lane, dirs)| {
                (!active || votes.is_active(lane))
                    && dirs.iter().map(|d| d.line).eq(chosen.iter().copied())
            })
            .map(|(_, dirs)| dirs);
        let Some(mut merged) = chosen_dirs.next().cloned() else {
            continue;
        };
        for dirs in chosen_dirs {
            for (known, dir) in merged.iter_mut().zip(dirs) {
                if known.reversed != dir.reversed {
                    known.reversed = None;
                }
                if known.segment != dir.segment {
                    known.segment = None;
                }
            }
        }
        pattern.directions = merged;
    }
    Ok(patterns)
}

fn extend<T: PartialEq>(known: &mut Vec<T>, values: impl IntoIterator<Item = T>) {
    for value in values {
        if !known.contains(&value) {
            known.push(value);
        }
    }
}

fn mirror_plane_block(payload: &[u8]) -> Option<(u32, usize)> {
    let mut blocks = Vec::<(u32, usize)>::new();
    for m3 in memchr::memmem::find_iter(payload, &MIRROR_PLANE_SENTINEL) {
        if m3.checked_sub(4).and_then(|start| payload.get(start..m3))
            == Some(&MIRROR_PLANE_SENTINEL[..4])
        {
            continue;
        }
        let Some(fid_offset) = m3.checked_sub(38) else {
            continue;
        };
        let Some(fid) = identity(payload, fid_offset) else {
            continue;
        };
        let header_ok = fid_offset
            .checked_add(8)
            .zip(fid_offset.checked_add(10))
            .and_then(|(s, e)| payload.get(s..e))
            == Some(&[0, 0][..])
            && fid_offset
                .checked_add(10)
                .and_then(|at| View::u32_le_at(payload, at))
                .is_some_and(|sel| sel <= 3)
            && fid_offset
                .checked_add(14)
                .and_then(|at| View::u32_le_at(payload, at))
                == Some(1)
            && m3
                .checked_sub(12)
                .and_then(|at| View::u32_le_at(payload, at))
                == Some(0)
            && m3
                .checked_sub(4)
                .and_then(|at| View::u32_le_at(payload, at))
                == Some(0);
        if !header_ok || !has_unit_component_prefix(&payload[..fid_offset]) {
            continue;
        }
        let sentinel_len = if m3
            .checked_add(8)
            .zip(m3.checked_add(12))
            .and_then(|(s, e)| payload.get(s..e))
            == Some(&MIRROR_PLANE_SENTINEL[..4])
        {
            12_usize
        } else {
            8_usize
        };
        let Some(tail_start) = m3.checked_add(sentinel_len) else {
            continue;
        };
        let Some(tail) = payload.get(tail_start..) else {
            continue;
        };
        let Some(tail_end) = mirror_plane_tail_end(tail) else {
            continue;
        };
        let Some(block_end) = tail_start.checked_add(tail_end) else {
            continue;
        };
        blocks.push((fid, block_end));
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
    let has_two_zero_head = |start: usize| {
        start.checked_add(2).is_some_and(|after| {
            prefix.get(start..after) == Some(&[2, 0][..]) && is_zeros(prefix.get(after..))
        })
    };
    let compact_or_v9 = prefix.len().checked_sub(43).is_some_and(has_two_zero_head);
    let config_zero = prefix.len().checked_sub(39).is_some_and(has_two_zero_head);
    let modern = [8usize, 12, 16, 20, 24].into_iter().any(|tail| {
        59_usize
            .checked_add(tail)
            .and_then(|sub| prefix.len().checked_sub(sub))
            .is_some_and(|start| {
                let s2 = start.checked_add(2);
                let s43 = start.checked_add(43);
                let s59 = start.checked_add(59);
                s2.zip(s43).zip(s59).is_some_and(|((s2, s43), s59)| {
                    prefix.get(start..s2) == Some(&[2, 0][..])
                        && is_zeros(prefix.get(s2..s43))
                        && prefix
                            .get(s43..s59)
                            .is_some_and(|bytes| bytes.iter().all(|&b| b == 0xff))
                })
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
        index
            .checked_mul(8)
            .and_then(|delta| offset.checked_add(delta))
            .and_then(|at| View::f64_le_at(bytes, at))
            .is_some_and(f64::is_finite)
    })
}

fn mirror_plane_tail_end(tail: &[u8]) -> Option<usize> {
    let word = View::u32_le_at(tail, 0)?;
    if word > 2 || View::u32_le_at(tail, 4).is_none() {
        return None;
    }
    [0usize, 8, 12, 16].into_iter().find_map(|pad_len| {
        let body_start = 8_usize.checked_add(pad_len)?;
        let pad = tail.get(8..body_start)?;
        if !has_mirror_plane_pad(pad) {
            return None;
        }
        if !finite_f64s(tail, body_start, 10) {
            return None;
        }
        let nx = View::f64_le_at(tail, body_start.checked_add(56)?)?;
        let ny = View::f64_le_at(tail, body_start.checked_add(64)?)?;
        let nz = View::f64_le_at(tail, body_start.checked_add(72)?)?;
        let norm = (nx * nx + ny * ny + nz * nz).sqrt();
        if !norm.is_finite() || (norm - 1.0).abs() > EPS_MIRROR_PLANE_NORMAL {
            return None;
        }
        let transform_count = match tail.get(body_start.checked_add(80)?).copied() {
            Some(0) => 3usize,
            Some(1) => 12,
            _ => return None,
        };
        let transforms_at = body_start.checked_add(81)?;
        if !finite_f64s(tail, transforms_at, transform_count) {
            return None;
        }
        let scale_offset = transforms_at.checked_add(transform_count.checked_mul(8)?)?;
        let end = scale_offset.checked_add(29)?;
        (View::f64_le_at(tail, scale_offset)
            .is_some_and(|scale| scale.to_bits() == 1.0_f64.to_bits())
            && tail.get(scale_offset.checked_add(8)?..end) == Some(&[0u8; 21][..]))
        .then_some(end)
    })
}

struct Object<'a> {
    record: &'a Feature,
    lane: &'a FeatureInputLane,
    start: usize,
    end: usize,
    part_version: Option<u32>,
}

impl<'a> Object<'a> {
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
            let named = records.iter().filter(|record| {
                record.parent == self.record.parent
                    && record.source_value() == Some(identity.feature_source_id.value())
            });
            let seed = sole(named);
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
            let named = records
                .iter()
                .filter(|record| record.source_value() == Some(candidate));
            let record = sole(named)?;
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
        sole(
            (self.start..block)
                .rev()
                .take(WINDOW - 1)
                .filter_map(|word| reference_head(payload, word, block)),
        )
    }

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
                    reversed: Some(reversed),
                    ..block_direction(block)
                })
                .collect();
        }
        let stated = if blocks.is_empty() {
            let spacing = |name: &str| {
                let text = self.record.parameters.get(name)?;
                parse_positive_dimension_length_mm(text).map(|value| value.get() / NATIVE_TO_IR)
            };
            linear_pattern_display_directions(
                payload,
                self.start,
                self.end,
                &self.lane.names,
                [spacing("D3"), spacing("D4")],
            )
            .into_iter()
            .map(|line| PatternDirection {
                line: without_rounding(line),
                reversed: None,
                segment: None,
            })
            .collect::<Vec<_>>()
        } else {
            blocks.iter().map(block_direction).collect()
        };
        let mut unique = Vec::<PatternDirection>::new();
        for direction in stated {
            let parallel = |known: &PatternDirection| {
                let cosine = known.line.as_raw().dot(*direction.line.as_raw());
                (cosine.abs() - 1.0).abs() <= EPS_PATTERN_PARALLEL
            };
            if !unique.iter().any(parallel) {
                unique.push(direction);
            }
        }
        if unique.len() > 2 {
            unique.clear();
        }
        unique
    }
}

fn block_direction(block: &LineBlock) -> PatternDirection {
    PatternDirection {
        line: without_rounding(block.line.direction),
        reversed: None,
        segment: Some((block.line.origin, block.line.end)),
    }
}

/// The reverse flags of the flag word at `word` that u16 `0` follows.
fn flag_word(payload: &[u8], word: usize) -> Option<[bool; 2]> {
    let bytes = payload.get(word..word.checked_add(reverse_flags::LEN)?)?;
    let sep_at = const { reverse_flags::ZERO + reverse_flags::ZERO_VALUE.len() };
    if bytes[sep_at..] != reverse_flags::SEPARATOR_VALUE {
        return None;
    }
    crate::carchive::reader::pattern_reverse_flags(bytes[..sep_at].try_into().ok()?)
}

fn reference_head(payload: &[u8], word: usize, block: usize) -> Option<[bool; 2]> {
    let flags = flag_word(payload, word)?;
    let token = |offset: usize| class_tag_at(payload, offset).map(|(_, end)| end);
    let class = |offset: usize| {
        declaration_at(payload, offset)
            .filter(|declaration| declaration.schema == 1 && declaration.name.starts_with("mo"))
            .and_then(|declaration| declaration.body())
    };
    let entity = token(word.checked_add(reverse_flags::LEN)?)?;
    let instance = class(entity).or_else(|| token(entity))?;
    let count = token(instance)?;
    if View::u32_le_at(payload, count) != Some(2) {
        return None;
    }
    let pair = count.checked_add(4)?.checked_add(3)?;
    let value = View::u32_le_at(payload, pair)?;
    let second = pair.checked_add(4)?;
    let end = pair.checked_add(8)?;
    (View::u32_le_at(payload, second) == Some(value) && end <= block).then_some(flags)
}

#[cfg(test)]
mod tests;
