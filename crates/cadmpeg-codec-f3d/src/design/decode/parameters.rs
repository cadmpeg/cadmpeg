// SPDX-License-Identifier: Apache-2.0
//! Parse Design parameter, owner, and companion frames.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::named_records::NamedRecords;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::zeros_in;

use crate::container::ContainerScan;
use crate::design::decode::body::decode_stream;
use crate::design::decode::dimension_frames::CompanionBounds;
use crate::design::decode::operands::face_sources::OperandHeaderIndex;
use crate::design::decode::scopes::sheet_metal_rule::rule_values;
use crate::design::decode::text::design_record_id;
use crate::layout::design_parameter_comment_discriminated_prefix as comment_prefix;
use crate::layout::design_parameter_comment_expression_trailer as comment_trailer;
use crate::layout::design_parameter_compact_null_owner_prefix as null_owner;
use crate::layout::design_parameter_compact_owned_expression_trailer as compact_trailer;
use crate::layout::design_parameter_discriminated_expression_trailer as nine_trailer;
use crate::layout::design_parameter_discriminated_prefix as prefix;
use crate::layout::design_parameter_discriminated_text_expression_trailer as ten_trailer;
use crate::layout::design_parameter_legacy_287_prefix as legacy_287;
use crate::layout::design_parameter_owner_legacy_68 as legacy_owner_68;
use crate::layout::design_parameter_owner_legacy_88 as legacy_owner_88;
use crate::layout::design_parameter_owner_prefix as owner_prefix;
use crate::layout::design_parameter_tail as parameter_tail;
use crate::layout::design_parameter_typed_compact_owned_prefix as typed;
use crate::layout::design_parameter_typed_legacy_owned_prefix as typed_legacy;
use crate::layout::design_parameter_wide_expression_trailer as wide_trailer;
use crate::layout::indexed_companion_record_prefix as companion_prefix;
use crate::layout::indexed_design_record_header as indexed_header;
use crate::layout::typed_reference_companion_prefix as typed_companion;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::ids::{self, native_stream};
use cadmpeg_f3d_native::records::{
    decal::DesignRecordHeader,
    entity_header::DesignEntityHeader,
    feature::scope::DesignParameterScope,
    parameters::{
        DesignParameter, DesignParameterCompanion, DesignParameterKind, DesignParameterOwner,
    },
    recipes::ConstructionRecipe,
};
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::{BTreeMap, HashMap, HashSet};

macro_rules! parameter_text {
    ($payload:expr, $at:expr, $bounds:expr) => {
        lp_utf16_bounded($payload, $at, $bounds)?
    };
}

pub(crate) fn decode_recipes(scan: &ContainerScan) -> Result<Vec<ConstructionRecipe>, CodecError> {
    let mut out = Vec::new();
    super::decode_design_bulk_streams(scan, |_, name, bytes| decode_stream(bytes, name, &mut out))?;
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnparsedParameterRecords {
    pub(crate) stream: String,
    pub(crate) frames: Vec<std::ops::Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamParameterCount {
    pub(crate) stream: String,
    pub(crate) count: usize,
}

#[derive(Debug, Default)]
pub(crate) struct DecodedParameters {
    pub(crate) parameters: Vec<DesignParameter>,
    pub(crate) unparsed: Vec<UnparsedParameterRecords>,
    pub(crate) trailer_flags: Vec<StreamParameterCount>,
    /// Per-stream counts of decoded parameters whose nine-byte or ten-byte
    /// expression trailer sets the driven flag.
    pub(crate) driven_flags: Vec<StreamParameterCount>,
    pub(crate) null_owners: Vec<StreamParameterCount>,
    pub(crate) header_flags: Vec<StreamParameterCount>,
}

pub(crate) fn decode_parameters(scan: &ContainerScan) -> Result<DecodedParameters, CodecError> {
    let mut out = Vec::new();
    let mut unparsed = Vec::new();
    let mut trailer_flags = Vec::new();
    let mut driven_flags = Vec::new();
    let mut null_owners = Vec::new();
    let mut header_flags = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let offsets = scan.design_record_offsets(&entry.name)?;
        let meta = super::meta::metadata_for_bulk_stream(scan, &entry.name)?;
        let primary = crate::metastream::primary_header_offsets(
            meta.as_ref().map_or(&[], |meta| meta.records.as_slice()),
        );
        let tail_targets = parameter_tail_targets(scan, &entry.name)?;
        let mut position = 0usize;
        let mut emitted_record_indices = HashSet::new();
        let mut unparsed_frames = Vec::new();
        let mut trailer_flag_count = 0usize;
        let mut driven_flag_count = 0usize;
        let mut unowned = Vec::new();
        let mut header_flagged = Vec::new();
        while let Some(at) = offsets.next_offset(position) {
            let end = at
                .checked_add(11)
                .and_then(|pos| offsets.next_offset(pos))
                .unwrap_or(bytes.len());
            let frame = &bytes[at..end];
            let grammar = parse_design_parameter(frame)?;
            let refused = grammar.is_some() && tail_targets.refuses(frame);
            if let Some(parsed) = grammar.filter(|_| !refused) {
                // The primary index names the live sibling. A header-shaped
                // run at another offset is payload. An entity that index does
                // not name keeps the earliest run.
                if offsets.live_offset(&primary, parsed.record_index) != Some(at)
                    || emitted_record_indices.contains(&parsed.record_index)
                {
                    position = end;
                    continue;
                }

                let record_index = parsed.record_index;
                let trailer_flags = parsed.trailer_flags;
                let compact_null_owner = parsed.compact_null_owner;
                let header_flag = parsed.header_flag;
                match locate_design_parameter(parsed, &entry.name, at) {
                    Some(mut parameter) => {
                        emitted_record_indices.insert(record_index);
                        let detached = trailer_flags.detached
                            && parameter.kind() != DesignParameterKind::User
                            && parameter
                                .owner_record_index()
                                .is_none_or(|owner| tail_targets.registers_no(owner));
                        if detached {
                            parameter.mark_detached();
                        }
                        out.push(parameter);
                        if trailer_flags.uninterpreted || (trailer_flags.detached && !detached) {
                            trailer_flag_count =
                                trailer_flag_count.checked_add(1).ok_or_else(|| {
                                    CodecError::malformed("f3d trailer flag count overflows usize")
                                })?;
                        }
                        if trailer_flags.assumed_driven {
                            driven_flag_count =
                                driven_flag_count.checked_add(1).ok_or_else(|| {
                                    CodecError::malformed("f3d driven flag count overflows usize")
                                })?;
                        }
                        if compact_null_owner && !detached {
                            unowned.push(record_index);
                        }
                        if header_flag {
                            header_flagged.push(record_index);
                        }
                    }
                    None => unparsed_frames.push(at..end),
                }
                position = end;
            } else {
                if is_typed_parameter_frame(frame)
                    || tail_targets.marks_parameter_frame(frame)
                    || (refused && !tail_targets.collections.is_empty())
                {
                    unparsed_frames.push(at..end);
                }
                let Some(next) = at.checked_add(1) else {
                    break;
                };
                position = next;
            }
        }
        if !header_flagged.is_empty() {
            let held = rule_thickness_parameters(scan, &entry.name, bytes)?;
            header_flagged.retain(|record| !held.contains(record));
            unowned.retain(|record| !held.contains(record));
        }
        if !unparsed_frames.is_empty() {
            unparsed.push(UnparsedParameterRecords {
                stream: entry.name.clone(),
                frames: unparsed_frames,
            });
        }
        if trailer_flag_count != 0 {
            trailer_flags.push(StreamParameterCount {
                stream: entry.name.clone(),
                count: trailer_flag_count,
            });
        }
        if driven_flag_count != 0 {
            driven_flags.push(StreamParameterCount {
                stream: entry.name.clone(),
                count: driven_flag_count,
            });
        }
        if !unowned.is_empty() {
            null_owners.push(StreamParameterCount {
                stream: entry.name.clone(),
                count: unowned.len(),
            });
        }
        if !header_flagged.is_empty() {
            header_flags.push(StreamParameterCount {
                stream: entry.name.clone(),
                count: header_flagged.len(),
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(DecodedParameters {
        parameters: out,
        unparsed,
        trailer_flags,
        driven_flags,
        null_owners,
        header_flags,
    })
}

fn rule_thickness_parameters(
    scan: &ContainerScan,
    stream: &str,
    bytes: &[u8],
) -> Result<HashSet<u32>, CodecError> {
    let Some(meta) = super::meta::metadata_for_bulk_stream(scan, stream)? else {
        return Ok(HashSet::new());
    };
    let types = super::meta::StreamTypes::of(&meta.types);
    let records = scan.design_record_offsets(stream)?;
    Ok(types
        .iter()
        .filter_map(|(index, _)| {
            let index = u32::try_from(index).ok()?;
            rule_values(bytes, &records, &types, index).map(|rule| rule.thickness_parameter)
        })
        .collect())
}

pub(in crate::design) struct ParsedDesignParameter {
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
    source_ordinal: u32,
    source_kind: String,
    document: Option<bool>,
    owner_record_index: Option<u32>,
    family_discriminator:
        Option<cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator>,
    discriminator_offset: u64,
    expression: String,
    expression_offset: FrameRelative,
    source_kind_offset: FrameRelative,
    unit: Option<ParsedParameterUnit>,
    name: String,
    name_offset: FrameRelative,
    evaluated_value: f64,
    evaluated_value_offset: FrameRelative,
    comment: Option<ParsedParameterUnit>,
    flags: cadmpeg_f3d_native::records::parameters::DesignParameterFlags,
    text_value: Option<ParsedParameterUnit>,
    trailer_flags: TrailerFlagNotes,
    compact_null_owner: bool,
    /// The header flag at offset 21 of the discriminated form.
    header_flag: bool,
}

#[derive(Clone, Copy, Default)]
struct TrailerFlagNotes {
    /// Whether the expression trailer sets a flag the decoder does not
    /// interpret: a compact opaque or third flag, or a flag byte of a
    /// nine-byte, ten-byte or wide trailer that the `uninterpreted` field of
    /// `DiscriminatedTrailer` or `WideTrailerFlags` names.
    uninterpreted: bool,
    detached: bool,
    /// Whether the driven flag of a nine-byte or ten-byte trailer is set.
    assumed_driven: bool,
}

struct ParsedParameterUnit {
    value: String,
    offset: FrameRelative,
}

impl ParsedDesignParameter {
    pub(in crate::design) fn into_record(
        self,
        stream: &str,
        frame_start: u64,
    ) -> Option<DesignParameter> {
        let family_discriminator = match self.family_discriminator {
            Some(value) => Some(cadmpeg_f3d_native::records::identity::Located {
                value,
                offset: FrameRelative(i128::from(self.discriminator_offset))
                    .absolute(frame_start)?,
            }),
            None => None,
        };
        let unit = match self.unit {
            Some(unit) => Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: unit.value,
                offset: unit.offset.absolute(frame_start)?,
            }),
            None => None,
        };
        let comment = match self.comment {
            Some(comment) => Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: comment.value,
                offset: comment.offset.absolute(frame_start)?,
            }),
            None => None,
        };
        let text_value = match self.text_value {
            Some(text) => Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: text.value,
                offset: text.offset.absolute(frame_start)?,
            }),
            None => None,
        };
        cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
            cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
                id: ids::native_design_parameter_id(stream, frame_start),
                byte_offset: frame_start,
                class_tag: self.class_tag,
                record_index: self.record_index,
                source_ordinal: self.source_ordinal,
                source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::from_document_flag(
                    self.source_kind,
                    self.owner_record_index,
                    family_discriminator,
                    self.document,
                )
                .ok()?,
                expression: self.expression,
                expression_offset: self.expression_offset.absolute(frame_start)?,
                source_kind_offset: self.source_kind_offset.absolute(frame_start)?,
                unit,
                name: self.name,
                name_offset: self.name_offset.absolute(frame_start)?,
                evaluated_value: self.evaluated_value,
                evaluated_value_offset: self.evaluated_value_offset.absolute(frame_start)?,
            },
        )
        .ok()?
        .with_flags(self.flags)
        .ok()?
        .with_comment(comment)
        .ok()?
        .with_text_value(text_value)
        .ok()
    }
}

const WIDE_DISCRIMINATED_SHIFT: usize = 4;

#[cfg(test)]
pub(crate) fn parse_design_parameter_record(payload: &[u8]) -> Option<DesignParameter> {
    parse_design_parameter(payload)
        .unwrap()?
        .into_record(TEST_PARAMETER_STREAM, 0)
}

pub(crate) fn decode_parameter_frame(
    frame: &[u8],
    stream: &str,
    at: usize,
) -> Result<Option<DesignParameter>, CodecError> {
    Ok(parse_design_parameter(frame)?
        .and_then(|parsed| locate_design_parameter(parsed, stream, at)))
}

#[cfg(test)]
const TEST_PARAMETER_STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

fn locate_design_parameter(
    parsed: ParsedDesignParameter,
    stream: &str,
    at: usize,
) -> Option<DesignParameter> {
    parsed.into_record(stream, u64::try_from(at).ok()?)
}

pub(in crate::design) fn parse_design_parameter(
    payload: &[u8],
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    let parsed = (|| {
        if View::u32_le_at(payload, 0) != Some(3)
            || payload.get(prefix::ZERO_RUN_10..prefix::HEADER_FLAG) != Some(&[0; 10])
        {
            return None;
        }
        let header_flag = trailer_flag(payload, prefix::HEADER_FLAG)?;
        let raw_tag = payload.get(4..7)?;
        if !raw_tag.iter().all(u8::is_ascii_graphic) {
            return None;
        }
        let class_tag = cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            std::str::from_utf8(raw_tag).ok()?.to_owned(),
        )
        .ok()?;
        let record_index = View::u32_le_at(payload, 7)?;
        if typed_parameter_tail_start(payload).is_some() {
            return match parse_typed_design_parameter(payload, class_tag, record_index) {
                Ok(value) => value.map(Ok),
                Err(error) => Some(Err(error)),
            };
        }
        if class_tag.as_str() == "287" {
            match parse_legacy_287_design_parameter(payload, class_tag.clone(), record_index) {
                Ok(Some(value)) => return Some(Ok(value)),
                Err(error) => return Some(Err(error)),
                Ok(None) => {}
            }
        }
        let compact_owned = payload.get(11..26) == Some(&[0; 15])
            && payload.get(30) == Some(&1)
            && payload.get(35..41) == Some(&[0; 6]);
        let discriminated = !compact_owned && payload.get(30) == Some(&0);
        let header = if compact_owned || discriminated {
            let read = |shift, trailer| {
                parse_header_form(
                    payload,
                    class_tag.clone(),
                    record_index,
                    discriminated || shift == WIDE_DISCRIMINATED_SHIFT,
                    shift,
                    trailer,
                )
            };
            read(0, DiscriminatedTrailerLength::Nine)
                .or_else(|| {
                    discriminated
                        .then(|| read(0, DiscriminatedTrailerLength::Ten))
                        .flatten()
                })
                .or_else(|| {
                    wide_discriminated_parameter(payload)
                        .then(|| {
                            read(WIDE_DISCRIMINATED_SHIFT, DiscriminatedTrailerLength::Nine)
                                .or_else(|| {
                                    read(WIDE_DISCRIMINATED_SHIFT, DiscriminatedTrailerLength::Ten)
                                })
                        })
                        .flatten()
                })
        } else {
            match parse_legacy_design_parameter(payload, class_tag.clone(), record_index) {
                Ok(value) => value.map(Ok),
                Err(error) => Some(Err(error)),
            }
        };
        header
            .or_else(|| {
                parse_comment_discriminated_parameter(payload, class_tag.clone(), record_index)
            })
            .or_else(|| {
                match parse_legacy_287_design_parameter(payload, class_tag.clone(), record_index) {
                    Ok(value) => value.map(Ok),
                    Err(error) => Some(Err(error)),
                }
            })
            .or_else(|| {
                match parse_compact_null_owner_design_parameter(payload, class_tag, record_index) {
                    Ok(value) => value.map(Ok),
                    Err(error) => Some(Err(error)),
                }
            })
            .map(|parsed| {
                parsed.map(|parameter| ParsedDesignParameter {
                    header_flag,
                    ..parameter
                })
            })
    })();
    parsed.transpose()
}

#[derive(Clone, Copy)]
enum DiscriminatedTrailerLength {
    Nine,
    Ten,
}

/// The position of the driven flag among the five flag bytes of the
/// nine-byte and ten-byte expression trailers (f3d-open-items.md DR-144).
pub(crate) const DRIVEN_FLAG: usize = 1;
const DETACHED_FLAG: usize = 3;

#[derive(Clone, Copy)]
struct DiscriminatedTrailer {
    len: usize,
    text: bool,
    record: cadmpeg_f3d_native::records::parameters::DesignParameterFlags,
    notes: TrailerFlagNotes,
    document: bool,
}

fn discriminated_trailer(
    bytes: &[u8],
    length: DiscriminatedTrailerLength,
) -> Option<DiscriminatedTrailer> {
    let (len, text, zero_run, flags, document) = match length {
        DiscriminatedTrailerLength::Nine => (
            nine_trailer::LEN,
            None,
            nine_trailer::ZERO_RUN_4,
            nine_trailer::FLAGS,
            nine_trailer::DOCUMENT,
        ),
        DiscriminatedTrailerLength::Ten => (
            ten_trailer::LEN,
            Some(ten_trailer::TEXT),
            ten_trailer::ZERO_RUN_4,
            ten_trailer::FLAGS,
            ten_trailer::DOCUMENT,
        ),
    };
    if bytes.get(zero_run..flags) != Some(&[0; 4][..]) {
        return None;
    }
    let driven_at = flags.checked_add(DRIVEN_FLAG)?;
    let mut uninterpreted = false;
    let detached_at = flags.checked_add(DETACHED_FLAG)?;
    for at in (flags..document).filter(|at| ![driven_at, detached_at].contains(at)) {
        uninterpreted |= trailer_flag(bytes, at)?;
    }
    let detached = trailer_flag(bytes, detached_at)?;
    let driven = trailer_flag(bytes, driven_at)?;
    let document = trailer_flag(bytes, document)?;
    Some(DiscriminatedTrailer {
        len,
        text: match text {
            Some(at) => trailer_flag(bytes, at)?,
            None => false,
        },
        record: cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
            driven: driven && !document,
            ..Default::default()
        },
        notes: TrailerFlagNotes {
            uninterpreted: uninterpreted || (driven && document),
            detached,
            assumed_driven: driven && !document,
        },
        document,
    })
}

fn trailer_flag(bytes: &[u8], at: usize) -> Option<bool> {
    match bytes.get(at)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct WideTrailerFlags {
    record: cadmpeg_f3d_native::records::parameters::DesignParameterFlags,
    text: bool,
    /// The first flag byte (f3d-open-items.md DR-144) and the detached flag.
    notes: TrailerFlagNotes,
    document: bool,
}

fn wide_expression_trailer_flags(bytes: &[u8]) -> Option<WideTrailerFlags> {
    if bytes.get(wide_trailer::ZERO_RUN_4..wide_trailer::FIRST_FLAG) != Some(&[0; 4][..])
        || bytes.get(wide_trailer::RESERVED_7) != Some(&wide_trailer::RESERVED_7_VALUE)
    {
        return None;
    }
    Some(WideTrailerFlags {
        record: cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
            driven: trailer_flag(bytes, wide_trailer::DRIVEN)?,
            favorite: trailer_flag(bytes, wide_trailer::FAVORITE)?,
            ..Default::default()
        },
        text: trailer_flag(bytes, wide_trailer::TEXT)?,
        notes: TrailerFlagNotes {
            uninterpreted: trailer_flag(bytes, wide_trailer::FIRST_FLAG)?,
            detached: trailer_flag(bytes, wide_trailer::DETACHED_FLAG)?,
            assumed_driven: false,
        },
        document: trailer_flag(bytes, wide_trailer::DOCUMENT)?,
    })
}

fn compact_owned_trailer_flags(trailer: &[u8]) -> Option<(bool, TrailerFlagNotes)> {
    if trailer.len() != compact_trailer::LEN || trailer.get(compact_trailer::ZERO) != Some(&0) {
        return None;
    }
    let opaque = trailer_flag(trailer, compact_trailer::OPAQUE_FLAG)?;
    let third = trailer_flag(trailer, compact_trailer::THIRD_FLAG)?;
    Some((
        trailer_flag(trailer, compact_trailer::DRIVEN)?,
        TrailerFlagNotes {
            uninterpreted: opaque || third,
            detached: trailer_flag(trailer, compact_trailer::DETACHED_FLAG)?,
            assumed_driven: false,
        },
    ))
}

/// Parse the discriminated or ordinary compact owned form. `shift` counts the
/// further zero bytes before the discriminator of the wide discriminated form,
/// and `trailer` selects the expression trailer of a discriminated frame
/// without the wide expression trailer.
fn parse_header_form(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
    discriminated: bool,
    shift: usize,
    trailer: DiscriminatedTrailerLength,
) -> Option<Result<ParsedDesignParameter, CodecError>> {
    let discriminator_at = prefix::FAMILY_DISCRIMINATOR.checked_add(shift)?;
    let comment = if discriminated {
        Some(parameter_comment(payload, shift)?)
    } else {
        None
    };
    let field_shift = match comment.as_ref() {
        Some((_, end)) => end.checked_sub(prefix::LEN)?,
        None => shift,
    };
    let (family_discriminator, source_ordinal, owner_record_index, expression_at) = if discriminated
    {
        let discriminator = u64::from(View::u32_le_at(payload, discriminator_at)?);
        let discriminator =
            cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::try_from(
                discriminator,
            )
            .ok()?;
        let owner = match payload.get(35_usize.checked_add(field_shift)?)? {
            0 => (None, 36_usize.checked_add(field_shift)?),
            1 if payload
                .get(40_usize.checked_add(field_shift)?..46_usize.checked_add(field_shift)?)
                == Some(&[0; 6]) =>
            {
                (
                    Some(View::u32_le_at(
                        payload,
                        36_usize.checked_add(field_shift)?,
                    )?),
                    46_usize.checked_add(field_shift)?,
                )
            }
            _ => return None,
        };
        (
            Some(discriminator),
            View::u32_le_at(payload, 31_usize.checked_add(field_shift)?)?,
            owner.0,
            owner.1,
        )
    } else {
        (
            None,
            View::u32_le_at(payload, 26)?,
            Some(View::u32_le_at(payload, 31)?),
            41,
        )
    };
    let (expression, expression_end) = parameter_text!(payload, expression_at, 1..=256);
    let expression_trailer = payload.get(expression_end..)?;
    let wide_flags = (shift == WIDE_DISCRIMINATED_SHIFT
        && family_discriminator.is_some_and(|value| matches!(value.code(), 0 | 2 | 4 | 5 | 6)))
    .then(|| wide_expression_trailer_flags(expression_trailer))
    .flatten()
    .filter(|wide| !wide.document || owner_record_index.is_none());
    let extended_kind = if wide_flags.is_some() {
        expression_end
            .checked_add(wide_trailer::LEN)
            .and_then(|at| lp_utf16_bounded(payload, at, 1..=256))
    } else {
        None
    };
    let wide_flags = wide_flags.filter(|_| extended_kind.is_some());
    let flagged = if discriminated && wide_flags.is_none() {
        Some(discriminated_trailer(expression_trailer, trailer)?)
    } else {
        None
    };
    let compact_flags = if discriminated {
        None
    } else {
        Some(compact_owned_trailer_flags(
            expression_trailer.get(..compact_trailer::LEN)?,
        )?)
    };
    let source_kind_at = expression_end.checked_add(match (flagged, compact_flags) {
        (Some(flagged), _) => flagged.len,
        (None, Some(_)) => compact_trailer::LEN,
        (None, None) => wide_trailer::LEN,
    })?;
    let (source_kind, source_kind_end) = match extended_kind {
        Some(value) => value,
        None => parameter_text!(payload, source_kind_at, 1..=256),
    };
    let (document_flag, text) = match (wide_flags, flagged) {
        (Some(wide), _) => (wide.document, wide.text),
        (None, Some(flagged)) => (flagged.document, flagged.text),
        (None, None) => (false, false),
    };
    if discriminated && document_flag && owner_record_index.is_some() {
        return None;
    }
    let flags = match (wide_flags, compact_flags) {
        (Some(wide), _) => wide.record,
        (None, Some((driven, _))) => {
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
                driven,
                ..Default::default()
            }
        }
        (None, None) => flagged.map_or_else(
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags::default,
            |flagged| flagged.record,
        ),
    };
    let (text_value, first_at) = if discriminated {
        lp_utf16_bounded(payload, source_kind_end, 0..=4096)?
    } else {
        (String::new(), source_kind_end)
    };
    if !text && !text_value.is_empty() {
        return None;
    }
    let (unit, name, name_at, name_end) = if View::u32_le_at(payload, first_at) == Some(0) {
        let name_at = first_at.checked_add(4)?;
        let (name, name_end) = parameter_text!(payload, name_at, 0..=256);
        (None, name, name_at, name_end)
    } else {
        let (first, first_end) = parameter_text!(payload, first_at, 1..=256);
        let second_field = lp_utf16_bounded(payload, first_end, 0..=256).filter(|(_, end)| {
            end.checked_add(8)
                .and_then(|at| payload.get(at..))
                .is_some_and(is_parameter_tail)
        });
        if let Some((second, second_end)) = second_field {
            (
                Some(ParsedParameterUnit {
                    value: first,
                    offset: FrameRelative(i128::from(u64_from_index(first_at.checked_add(4)?))),
                }),
                second,
                first_end,
                second_end,
            )
        } else {
            (None, first, first_at, first_end)
        }
    };
    let evaluated_value = View::f64_le_at(payload, name_end)?;
    if !is_parameter_tail(payload.get(name_end.checked_add(8)?..)?) || source_kind.is_empty() {
        return None;
    }
    let comment_offset = prefix::LEN.checked_add(shift)?;
    let text_value = if text {
        Some(ParsedParameterUnit {
            value: text_value,
            offset: FrameRelative(i128::from(u64_from_index(source_kind_end.checked_add(4)?))),
        })
    } else {
        None
    };
    Some(Ok(ParsedDesignParameter {
        class_tag,
        record_index,
        source_ordinal,
        source_kind,
        document: discriminated.then_some(document_flag),
        owner_record_index,
        family_discriminator,
        discriminator_offset: u64_from_index(discriminator_at),
        expression,
        expression_offset: FrameRelative(i128::from(u64_from_index(expression_at.checked_add(4)?))),
        source_kind_offset: FrameRelative(i128::from(u64_from_index(
            source_kind_at.checked_add(4)?,
        ))),
        unit,
        name,
        name_offset: FrameRelative(i128::from(u64_from_index(name_at.checked_add(4)?))),
        evaluated_value,
        evaluated_value_offset: FrameRelative(i128::from(u64_from_index(name_end))),
        comment: comment
            .filter(|(text, _)| !text.is_empty())
            .map(|(value, _)| ParsedParameterUnit {
                value,
                offset: FrameRelative(i128::from(u64_from_index(comment_offset))),
            }),
        flags,
        text_value,
        trailer_flags: match (wide_flags, compact_flags, flagged) {
            (Some(wide), ..) => wide.notes,
            (None, Some((_, notes)), _) => notes,
            (None, None, Some(flagged)) => flagged.notes,
            (None, None, None) => TrailerFlagNotes::default(),
        },
        compact_null_owner: false,
        header_flag: false,
    }))
}

fn parse_comment_discriminated_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
) -> Option<Result<ParsedDesignParameter, CodecError>> {
    if payload.get(comment_prefix::ZERO_RUN_11..comment_prefix::FAMILY_DISCRIMINATOR)
        != Some(&[0; 11])
    {
        return None;
    }
    let discriminator = View::u32_le_at(payload, comment_prefix::FAMILY_DISCRIMINATOR)?;
    let family_discriminator =
        cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::try_from(u64::from(
            discriminator,
        ))
        .ok()?;
    let (comment, comment_end) =
        lp_utf16_bounded(payload, comment_prefix::COMMENT_LENGTH, 0..=4096)?;
    let source_ordinal = View::u32_le_at(payload, comment_end)?;
    let owner_at = comment_end.checked_add(4)?;
    let (owner_record_index, expression_at) = match payload.get(owner_at)? {
        0 => (None, owner_at.checked_add(1)?),
        1 => {
            let index_at = owner_at.checked_add(1)?;
            let zeros_at = index_at.checked_add(4)?;
            let expression_at = zeros_at.checked_add(6)?;
            if payload.get(zeros_at..expression_at) != Some(&[0; 6]) {
                return None;
            }
            (Some(View::u32_le_at(payload, index_at)?), expression_at)
        }
        _ => return None,
    };
    let (expression, expression_end) = lp_utf16_bounded(payload, expression_at, 1..=256)?;
    let source_kind_at = expression_end.checked_add(comment_trailer::LEN)?;
    let trailer = payload.get(expression_end..source_kind_at)?;
    if trailer.get(comment_trailer::RESERVED_1) != Some(&comment_trailer::RESERVED_1_VALUE)
        || trailer.get(comment_trailer::RESERVED_3) != Some(&comment_trailer::RESERVED_3_VALUE)
    {
        return None;
    }
    let flags = cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
        driven: trailer_flag(trailer, comment_trailer::DRIVEN)?,
        favorite: trailer_flag(trailer, comment_trailer::FAVORITE)?,
        ..Default::default()
    };
    let document = trailer_flag(trailer, comment_trailer::DOCUMENT)?;
    if document && owner_record_index.is_some() {
        return None;
    }
    let (source_kind, first_at) = lp_utf16_bounded(payload, source_kind_at, 1..=256)?;
    let reading = |with_unit: bool| {
        let (unit, name_at) = if with_unit {
            let (value, end) = lp_utf16_bounded(payload, first_at, 0..=256)?;
            let unit = if value.is_empty() {
                None
            } else {
                Some(ParsedParameterUnit {
                    value,
                    offset: FrameRelative(i128::from(u64_from_index(first_at.checked_add(4)?))),
                })
            };
            (unit, end)
        } else {
            (None, first_at)
        };
        let (name, name_end) = lp_utf16_bounded(payload, name_at, 0..=256)?;
        let evaluated_value = View::f64_le_at(payload, name_end)?;
        if !is_parameter_tail(payload.get(name_end.checked_add(8)?..)?) {
            return None;
        }
        Some((unit, name, name_at, name_end, evaluated_value))
    };
    let ((Some(value), None) | (None, Some(value))) = (reading(true), reading(false)) else {
        return None;
    };
    let (unit, name, name_at, name_end, evaluated_value) = value;
    Some(Ok(ParsedDesignParameter {
        class_tag,
        record_index,
        source_ordinal,
        source_kind,
        document: Some(document),
        owner_record_index,
        family_discriminator: Some(family_discriminator),
        discriminator_offset: u64_from_index(comment_prefix::FAMILY_DISCRIMINATOR),
        expression,
        expression_offset: FrameRelative(i128::from(u64_from_index(expression_at.checked_add(4)?))),
        source_kind_offset: FrameRelative(i128::from(u64_from_index(
            source_kind_at.checked_add(4)?,
        ))),
        unit,
        name,
        name_offset: FrameRelative(i128::from(u64_from_index(name_at.checked_add(4)?))),
        evaluated_value,
        evaluated_value_offset: FrameRelative(i128::from(u64_from_index(name_end))),
        comment: (!comment.is_empty()).then(|| ParsedParameterUnit {
            value: comment,
            offset: FrameRelative(i128::from(u64_from_index(comment_prefix::LEN))),
        }),
        flags,
        text_value: None,
        trailer_flags: TrailerFlagNotes::default(),
        compact_null_owner: false,
        header_flag: false,
    }))
}

/// Whether a discriminated parameter frame can store four further zero bytes
/// before its discriminator: offsets 11 through 25 are zero, a discriminator is
/// at offset 26, and a parameter comment follows. Discriminator 0 leaves offsets
/// 22 through 29 zero, which also read as a discriminator at offset 22.
fn wide_discriminated_parameter(payload: &[u8]) -> bool {
    let discriminator_at = prefix::FAMILY_DISCRIMINATOR + WIDE_DISCRIMINATED_SHIFT;
    payload.get(prefix::ZERO_RUN_10..prefix::HEADER_FLAG) == Some(&[0; 10])
        && payload.get(prefix::FAMILY_DISCRIMINATOR..discriminator_at)
            == Some(&[0; WIDE_DISCRIMINATED_SHIFT])
        && View::u32_le_at(payload, discriminator_at).is_some_and(|value| {
            cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::try_from(
                u64::from(value),
            )
            .is_ok()
        })
        && parameter_comment(payload, WIDE_DISCRIMINATED_SHIFT).is_some()
}

/// The LP-UTF16 comment of a discriminated parameter whose prefix starts
/// `shift` further zero bytes on, and the offset after it.
fn parameter_comment(payload: &[u8], shift: usize) -> Option<(String, usize)> {
    if *payload.get(prefix::RESERVED_26.checked_add(shift)?)? != prefix::RESERVED_26_VALUE {
        return None;
    }
    lp_utf16_bounded(
        payload,
        prefix::COMMENT_LENGTH.checked_add(shift)?,
        0..=4096,
    )
}

/// Parse the class-287 owned parameter family, which a frame of each class
/// tag can store.
///
/// This family uses the compact-owned prefix. Its expression is followed by one
/// of the two fixed five-byte trailers.
fn parse_legacy_287_design_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    let parsed = (|| {
        if payload.get(legacy_287::ZERO_RUN_15..legacy_287::SOURCE_ORDINAL) != Some(&[0; 15])
            || payload.get(legacy_287::OWNER_MARKER) != Some(&legacy_287::OWNER_MARKER_VALUE)
            || payload.get(legacy_287::ZERO_RUN_6..legacy_287::EXPRESSION_LENGTH) != Some(&[0; 6])
        {
            return None;
        }
        let source_ordinal = View::u32_le_at(payload, legacy_287::SOURCE_ORDINAL)?;
        let owner_record_index = View::u32_le_at(payload, legacy_287::OWNER_RECORD_INDEX)?;
        compact_trailer_parameter(
            payload,
            class_tag,
            record_index,
            source_ordinal,
            Some(owner_record_index),
            legacy_287::EXPRESSION_LENGTH,
            CompactTrailers::Feature,
        )
    })();
    parsed.transpose()
}

fn parse_compact_null_owner_design_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    let parsed = (|| {
        if payload.get(null_owner::ZERO_RUN_15..null_owner::SOURCE_ORDINAL) != Some(&[0; 15])
            || payload.get(null_owner::OWNER_MARKER) != Some(&null_owner::OWNER_MARKER_VALUE)
        {
            return None;
        }
        let source_ordinal = View::u32_le_at(payload, null_owner::SOURCE_ORDINAL)?;
        compact_trailer_parameter(
            payload,
            class_tag,
            record_index,
            source_ordinal,
            None,
            null_owner::EXPRESSION_LENGTH,
            CompactTrailers::FeatureOrDocument,
        )
    })();
    parsed.transpose()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactTrailers {
    Feature,
    FeatureOrDocument,
}

/// The remainder shared by the class-287 and compact null-owner forms: the
/// LP-UTF16 expression at `expression_at`, the five-byte expression trailer,
/// `source_kind`, the optional unit, the name, the f64 evaluated scalar, and
/// the twelve-byte parameter tail at the frame end.
fn compact_trailer_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
    source_ordinal: u32,
    owner_record_index: Option<u32>,
    expression_at: usize,
    trailers: CompactTrailers,
) -> Option<Result<ParsedDesignParameter, CodecError>> {
    let (expression, expression_end) = parameter_text!(payload, expression_at, 1..=256);
    let expression_trailer_end = expression_end.checked_add(CLASS_287_EXPRESSION_TRAILER_LEN)?;
    let expression_trailer = payload.get(expression_end..expression_trailer_end)?;
    let (detached, document) = match expression_trailer {
        [0, 0, 0, flag @ (0 | 1), 0] => (*flag == 1, false),
        trailer
            if trailer == TYPED_DOCUMENT_EXPRESSION_TRAILER
                && trailers != CompactTrailers::Feature =>
        {
            (false, true)
        }
        _ => return None,
    };
    let source_kind_at = expression_trailer_end;
    let (source_kind, source_kind_end) = parameter_text!(payload, source_kind_at, 1..=256);
    let (unit, name, name_at, name_end) = if View::u32_le_at(payload, source_kind_end) == Some(0) {
        let name_at = source_kind_end.checked_add(4)?;
        let (name, name_end) = parameter_text!(payload, name_at, 0..=256);
        (None, name, name_at, name_end)
    } else {
        let (unit, unit_end) = parameter_text!(payload, source_kind_end, 1..=64);
        let (name, name_end) = parameter_text!(payload, unit_end, 0..=256);
        let unit_offset = source_kind_end.checked_add(4)?;
        (
            Some(ParsedParameterUnit {
                value: unit,
                offset: FrameRelative(i128::try_from(unit_offset).ok()?),
            }),
            name,
            unit_end,
            name_end,
        )
    };
    let evaluated_value = View::f64_le_at(payload, name_end)?;
    let tail_start = name_end.checked_add(8)?;
    if !is_parameter_tail(payload.get(tail_start..)?) || source_kind.is_empty() {
        return None;
    }
    Some(Ok(ParsedDesignParameter {
        class_tag,
        record_index,
        source_ordinal,
        source_kind,
        document: document.then_some(true),
        owner_record_index,
        family_discriminator: None,
        discriminator_offset: 0,
        expression,
        expression_offset: FrameRelative(i128::try_from(expression_at.checked_add(4)?).ok()?),
        source_kind_offset: FrameRelative(i128::try_from(source_kind_at.checked_add(4)?).ok()?),
        unit,
        name,
        name_offset: FrameRelative(i128::try_from(name_at.checked_add(4)?).ok()?),
        evaluated_value,
        evaluated_value_offset: FrameRelative(i128::try_from(name_end).ok()?),
        comment: None,
        flags: cadmpeg_f3d_native::records::parameters::DesignParameterFlags::default(),
        text_value: None,
        trailer_flags: TrailerFlagNotes {
            detached,
            ..Default::default()
        },
        compact_null_owner: owner_record_index.is_none() && !document,
        header_flag: false,
    }))
}

const CLASS_287_EXPRESSION_TRAILER_LEN: usize = 5;

const PARAMETER_TAIL_TYPE_GUID: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";

struct ParameterTailTargets {
    collections: HashSet<u64>,
    others: HashSet<u64>,
}

impl ParameterTailTargets {
    fn registers_no(&self, record: u32) -> bool {
        let record = u64::from(record);
        let registered = [&self.collections, &self.others];
        registered.iter().any(|records| !records.is_empty())
            && registered.iter().all(|records| !records.contains(&record))
    }

    fn marks_parameter_frame(&self, frame: &[u8]) -> bool {
        parameter_tail_collection(frame).is_some_and(|target| {
            let target = u64::from(target);
            if self.collections.is_empty() {
                frame.get(indexed_header::LEN..prefix::FAMILY_DISCRIMINATOR) == Some(&[0; 11])
                    && !self.others.contains(&target)
            } else {
                self.collections.contains(&target)
            }
        })
    }

    /// Whether the twelve-byte tail of `frame` names a record that cannot be
    /// its parameter collection.
    fn refuses(&self, frame: &[u8]) -> bool {
        parameter_tail_collection(frame).is_some_and(|target| {
            let target = u64::from(target);
            if self.collections.is_empty() {
                self.others.contains(&target)
            } else {
                !self.collections.contains(&target)
            }
        })
    }
}

fn parameter_tail_targets(
    scan: &ContainerScan,
    stream: &str,
) -> Result<ParameterTailTargets, CodecError> {
    let mut targets = ParameterTailTargets {
        collections: HashSet::new(),
        others: HashSet::new(),
    };
    if let Some(meta) = super::meta::metadata_for_bulk_stream(scan, stream)? {
        for ty in &meta.types {
            let records = if ty.is_type(PARAMETER_TAIL_TYPE_GUID) {
                &mut targets.collections
            } else {
                &mut targets.others
            };
            records.extend(ty.entities.values().copied());
        }
    }
    Ok(targets)
}

/// The parameter collection named by the twelve-byte parameter tail that ends
/// `frame`.
fn parameter_tail_collection(frame: &[u8]) -> Option<u32> {
    let tail = frame.get(frame.len().checked_sub(parameter_tail::LEN)?..)?;
    if tail[parameter_tail::SEPARATOR] != parameter_tail::SEPARATOR_VALUE
        || tail[parameter_tail::COLLECTION_MARKER] != parameter_tail::COLLECTION_MARKER_VALUE
        || !zeros_in(tail, parameter_tail::ZERO_RUN_6..parameter_tail::LEN)
    {
        return None;
    }
    View::u32_le_at(tail, parameter_tail::COLLECTION_RECORD_INDEX).filter(|target| *target != 0)
}

fn is_parameter_tail(tail: &[u8]) -> bool {
    tail.len() == parameter_tail::LEN && parameter_tail_collection(tail).is_some()
}

const TYPED_PARAMETER_TAIL_LEN: usize = 52;

const PLAIN_OWNER_EXPRESSION_LENGTH: usize = typed::OWNER_MARKER + 11;

const TYPED_OWNED_EXPRESSION_TRAILER: [u8; 5] = [0; 5];

const TYPED_DOCUMENT_EXPRESSION_TRAILER: [u8; 5] = [0, 0, 0, 0, 1];

/// Start of the typed parameter tail when `payload` ends with one.
///
/// The tail is `u8 0` and a typed local reference whose target type GUID is
/// the parameter-collection type; it ends the frame exactly.
fn typed_parameter_tail_start(payload: &[u8]) -> Option<usize> {
    let start = payload.len().checked_sub(TYPED_PARAMETER_TAIL_LEN)?;
    if payload.get(start) != Some(&0) {
        return None;
    }
    let mut cursor = start.checked_add(1)?;
    let reference = cadmpeg_f3d_native::bytes::take_reference(payload, &mut cursor)?;
    let (_, guid) = reference.local()?;
    let typed = guid.is_some_and(|guid| guid.eq_ignore_ascii_case(PARAMETER_TAIL_TYPE_GUID));
    (typed && cursor == payload.len()).then_some(start)
}

pub(in crate::design) fn is_typed_parameter_frame(payload: &[u8]) -> bool {
    payload.get(typed::ZERO_RUN_15..typed::SOURCE_ORDINAL) == Some(&[0; 15])
        && typed_parameter_tail_start(payload).is_some()
}

fn parse_typed_design_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    match parse_typed_compact_design_parameter(payload, class_tag.clone(), record_index)? {
        Some(compact) => Ok(Some(compact)),
        None => parse_typed_legacy_design_parameter(payload, class_tag, record_index),
    }
}

fn parse_typed_legacy_design_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    let parsed = (|| {
        let tail_start = typed_parameter_tail_start(payload)?;
        let scalar_at = tail_start.checked_sub(8)?;
        if payload.get(typed_legacy::ZERO_RUN_14..typed_legacy::SOURCE_ORDINAL) != Some(&[0; 14]) {
            return None;
        }
        let source_ordinal = View::u32_le_at(payload, typed_legacy::SOURCE_ORDINAL)?;
        let (owner_record_index, _) =
            cadmpeg_f3d_native::bytes::typed_local_reference(payload, typed_legacy::OWNER_MARKER)?;
        let expression_at = typed_legacy::EXPRESSION_LENGTH;
        let (expression, expression_end) = parameter_text!(payload, expression_at, 1..=256);
        let trailer_end = expression_end.checked_add(TYPED_OWNED_EXPRESSION_TRAILER.len())?;
        if payload.get(expression_end..trailer_end) != Some(&TYPED_OWNED_EXPRESSION_TRAILER[..]) {
            return None;
        }
        let source_kind_at = trailer_end;
        let (source_kind, source_kind_end) = parameter_text!(payload, source_kind_at, 1..=256);
        if cadmpeg_f3d_native::records::parameters::is_document_source_kind(&source_kind) {
            return None;
        }
        let unit_at = source_kind_end;
        let (unit, unit_end) = parameter_text!(payload, unit_at, 0..=64);
        let name_at = unit_end;
        let (name, name_end) = parameter_text!(payload, name_at, 0..=256);
        if name_end != scalar_at {
            return None;
        }
        let evaluated_value = View::f64_le_at(payload, scalar_at)?;
        let unit = if unit.is_empty() {
            None
        } else {
            Some(ParsedParameterUnit {
                value: unit,
                offset: FrameRelative(i128::from(u64_from_index(unit_at.checked_add(4)?))),
            })
        };
        Some(Ok(ParsedDesignParameter {
            class_tag,
            record_index,
            source_ordinal,
            source_kind,
            document: None,
            owner_record_index: Some(owner_record_index),
            family_discriminator: None,
            discriminator_offset: 0,
            expression,
            expression_offset: FrameRelative(i128::from(u64_from_index(
                expression_at.checked_add(4)?,
            ))),
            source_kind_offset: FrameRelative(i128::from(u64_from_index(
                source_kind_at.checked_add(4)?,
            ))),
            unit,
            name,
            name_offset: FrameRelative(i128::from(u64_from_index(name_at.checked_add(4)?))),
            evaluated_value,
            evaluated_value_offset: FrameRelative(i128::from(u64_from_index(scalar_at))),
            comment: None,
            flags: cadmpeg_f3d_native::records::parameters::DesignParameterFlags::default(),
            text_value: None,
            trailer_flags: TrailerFlagNotes::default(),
            compact_null_owner: false,
            header_flag: false,
        }))
    })();
    parsed.transpose()
}

fn parse_typed_compact_design_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    let parsed = (|| {
        if !is_typed_parameter_frame(payload) {
            return None;
        }
        let tail_start = typed_parameter_tail_start(payload)?;
        let scalar_at = tail_start.checked_sub(8)?;
        let source_ordinal = View::u32_le_at(payload, typed::SOURCE_ORDINAL)?;
        let mut cursor = typed::OWNER_MARKER;
        let owner = cadmpeg_f3d_native::bytes::take_reference(payload, &mut cursor)?;
        let (owner_record_index, trailer) = match owner {
            cadmpeg_f3d_native::bytes::Reference::Null => (None, TYPED_DOCUMENT_EXPRESSION_TRAILER),
            cadmpeg_f3d_native::bytes::Reference::Local {
                target,
                inline_type_guid,
            } if (inline_type_guid.is_some()
                && cursor == typed::EXPRESSION_LENGTH
                && payload.get(typed::OWNER_TYPE_GUID_LENGTH..typed::OWNER_TYPE_GUID)
                    == Some(&typed::OWNER_TYPE_GUID_LENGTH_VALUE.to_le_bytes()[..]))
                || (inline_type_guid.is_none() && cursor == PLAIN_OWNER_EXPRESSION_LENGTH) =>
            {
                (
                    Some(u32::try_from(target).ok()?),
                    TYPED_OWNED_EXPRESSION_TRAILER,
                )
            }
            _ => return None,
        };
        let expression_at = cursor;
        let (expression, expression_end) = parameter_text!(payload, expression_at, 1..=256);
        let trailer_end = expression_end.checked_add(trailer.len())?;
        if payload.get(expression_end..trailer_end) != Some(&trailer[..]) {
            return None;
        }
        let source_kind_at = trailer_end;
        let (source_kind, source_kind_end) = parameter_text!(payload, source_kind_at, 1..=256);
        let (first, first_end) = if View::u32_le_at(payload, source_kind_end) == Some(0) {
            (None, source_kind_end.checked_add(4)?)
        } else {
            let (first, first_end) = parameter_text!(payload, source_kind_end, 1..=256);
            (Some(first), first_end)
        };
        let (unit, name, name_at, name_end) = match first {
            Some(first) if first_end == scalar_at => (None, first, source_kind_end, first_end),
            first => {
                let (name, name_end) = parameter_text!(payload, first_end, 0..=256);
                if name_end != scalar_at {
                    return None;
                }
                let unit = match first {
                    Some(value) => Some(ParsedParameterUnit {
                        value,
                        offset: FrameRelative(i128::from(u64_from_index(
                            source_kind_end.checked_add(4)?,
                        ))),
                    }),
                    None => None,
                };
                (unit, name, first_end, name_end)
            }
        };
        let evaluated_value = View::f64_le_at(payload, name_end)?;
        if source_kind.is_empty()
            || (owner_record_index.is_some()
                && cadmpeg_f3d_native::records::parameters::is_document_source_kind(&source_kind))
        {
            return None;
        }
        Some(Ok(ParsedDesignParameter {
            class_tag,
            record_index,
            source_ordinal,
            source_kind,
            document: owner_record_index.is_none().then_some(true),
            owner_record_index,
            family_discriminator: None,
            discriminator_offset: 0,
            expression,
            expression_offset: FrameRelative(i128::from(u64_from_index(
                expression_at.checked_add(4)?,
            ))),
            source_kind_offset: FrameRelative(i128::from(u64_from_index(
                source_kind_at.checked_add(4)?,
            ))),
            unit,
            name,
            name_offset: FrameRelative(i128::from(u64_from_index(name_at.checked_add(4)?))),
            evaluated_value,
            evaluated_value_offset: FrameRelative(i128::from(u64_from_index(name_end))),
            comment: None,
            flags: cadmpeg_f3d_native::records::parameters::DesignParameterFlags::default(),
            text_value: None,
            trailer_flags: TrailerFlagNotes::default(),
            compact_null_owner: false,
            header_flag: false,
        }))
    })();
    parsed.transpose()
}

fn parse_legacy_design_parameter(
    payload: &[u8],
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    let parsed = (|| {
        if payload.get(11..25)? != [0; 14]
            || payload.get(29) != Some(&1)
            || payload.get(34..40)? != [0; 6]
        {
            return None;
        }
        let source_ordinal = View::u32_le_at(payload, 25)?;
        let owner_record_index = View::u32_le_at(payload, 30)?;
        let expression_at = 40;
        let (expression, expression_end) = parameter_text!(payload, expression_at, 1..=256);
        let source_kind_at = expression_end.checked_add(5)?;
        if payload.get(expression_end..source_kind_at)? != [0; 5] {
            return None;
        }
        let (source_kind, source_kind_end) = parameter_text!(payload, source_kind_at, 1..=256);
        let unit_at = source_kind_end;
        let (unit, unit_end) = parameter_text!(payload, unit_at, 0..=64);
        let name_at = unit_end;
        let (name, name_end) = parameter_text!(payload, name_at, 0..=256);
        let evaluated_value = View::f64_le_at(payload, name_end)?;
        if !is_parameter_tail(payload.get(name_end.checked_add(8)?..)?) || source_kind.is_empty() {
            return None;
        }
        let unit = if unit.is_empty() {
            None
        } else {
            Some(ParsedParameterUnit {
                value: unit,
                offset: FrameRelative(i128::from(u64_from_index(unit_at.checked_add(4)?))),
            })
        };
        Some(Ok(ParsedDesignParameter {
            class_tag,
            record_index,
            source_ordinal,
            source_kind,
            document: None,
            owner_record_index: Some(owner_record_index),
            family_discriminator: None,
            discriminator_offset: 0,
            expression,
            expression_offset: FrameRelative(i128::from(u64_from_index(
                expression_at.checked_add(4)?,
            ))),
            source_kind_offset: FrameRelative(i128::from(u64_from_index(
                source_kind_at.checked_add(4)?,
            ))),
            unit,
            name,
            name_offset: FrameRelative(i128::from(u64_from_index(name_at.checked_add(4)?))),
            evaluated_value,
            evaluated_value_offset: FrameRelative(i128::from(u64_from_index(name_end))),
            comment: None,
            flags: cadmpeg_f3d_native::records::parameters::DesignParameterFlags::default(),
            text_value: None,
            trailer_flags: TrailerFlagNotes::default(),
            compact_null_owner: false,
            header_flag: false,
        }))
    })();
    parsed.transpose()
}

pub(crate) const PARAMETER_OWNER_TYPE_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";

pub(crate) fn is_legacy_parameter_owner_68_class(class_tag: &str) -> bool {
    matches!(
        class_tag,
        "268" | "282" | "284" | "289" | "292" | "297" | "299" | "325" | "336"
    )
}

pub(crate) fn is_legacy_parameter_owner_88_class(class_tag: &str) -> bool {
    matches!(class_tag, "284" | "282" | "336" | "325" | "297")
}

#[derive(Debug, Default)]
pub(crate) struct DecodedParameterOwners {
    pub(crate) owners: Vec<DesignParameterOwner>,
    pub(crate) unparsed: Vec<String>,
    pub(crate) trailer_flags: Vec<StreamParameterCount>,
}

pub(crate) fn placement_owners(
    scan: &ContainerScan,
) -> Result<Vec<DesignParameterOwner>, CodecError> {
    let parameters = decode_parameters(scan)?.parameters;
    let indices = parameters
        .iter()
        .filter_map(|parameter| {
            Some((
                native_stream(&parameter.id)?.to_owned(),
                parameter.owner_record_index()?,
            ))
        })
        .collect::<Vec<_>>();
    let headers = super::sketch::decode_related_record_headers(scan, &indices)?;
    Ok(decode_parameter_owners(scan, &parameters, &headers)?.owners)
}

pub(crate) fn decode_parameter_owners(
    scan: &ContainerScan,
    parameters: &[DesignParameter],
    headers: &[DesignRecordHeader],
) -> Result<DecodedParameterOwners, CodecError> {
    if parameters
        .iter()
        .all(|parameter| parameter.owner_record_index().is_none())
        && !has_standalone_scalar_scope(scan)?
    {
        return Ok(DecodedParameterOwners::default());
    }
    let mut headers_by_stream = HashMap::<&str, HashMap<u32, &DesignRecordHeader>>::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        let stream_headers = headers_by_stream.entry(stream).or_default();
        if stream_headers.insert(header.record_index, header).is_some() {
            return Err(crate::design::text::malformed_design(format_args!(
                "Fusion Design stream has duplicate primary headers for record {}",
                header.record_index
            )));
        }
    }
    let mut streams = HashMap::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        if streams.contains_key(&stream) {
            return Err(CodecError::Malformed(
                "F3D contains duplicate Design BulkStream identities".into(),
            ));
        }

        let owner_typed = super::meta::metadata_for_bulk_stream(scan, &entry.name)?
            .and_then(|meta| {
                super::meta::scan_design_primary_frames(scan, &entry.name, &meta)
                    .ok()
                    .map(|frames| {
                        frames
                            .iter()
                            .filter(|frame| frame.design_type.is_type(PARAMETER_OWNER_TYPE_GUID))
                            .map(|frame| frame.start)
                            .collect::<HashSet<_>>()
                    })
            })
            .unwrap_or_default();
        if let std::collections::hash_map::Entry::Vacant(slot) = streams.entry(stream) {
            slot.insert((entry, scan.design_record_offsets(&entry.name)?, owner_typed));
        }
    }
    let mut out = Vec::new();
    let mut emitted = HashMap::new();
    for (stream, (entry, records, _)) in &streams {
        for (owner, flagged) in standalone_scalar_owners(scan, &entry.name, records)? {
            let key = (stream.clone(), owner.record_index());
            if let std::collections::hash_map::Entry::Vacant(slot) = emitted.entry(key) {
                slot.insert((out.len(), flagged));
                out.push(owner);
            }
        }
    }
    let mut unparsed = Vec::new();
    let mut trailer_flag_counts = HashMap::<String, usize>::new();
    for parameter in parameters {
        let Some(owner_index) = parameter.owner_record_index() else {
            continue;
        };
        let malformed = |invariant: &str| {
            crate::design::text::malformed_design(format_args!(
                "Fusion Design parameter {} owner {} {invariant}",
                parameter.record_index, owner_index
            ))
        };
        let scope = native_stream(&parameter.id)
            .ok_or_else(|| malformed("has no Design stream identity"))?;
        if let Some((ordinal, flagged)) = emitted.get(&(scope.to_owned(), owner_index)).copied() {
            if out[ordinal].parameter_record_index() != parameter.record_index {
                unparsed.push(parameter.id.clone());
                continue;
            }
            if flagged {
                if let Some((entry, _, _)) = streams.get(scope) {
                    let count = trailer_flag_counts.entry(entry.name.clone()).or_default();
                    *count = count
                        .checked_add(1)
                        .ok_or_else(|| malformed("trailer flag count overflows usize"))?;
                }
            }
            continue;
        }
        let Some(header) = headers_by_stream
            .get(scope)
            .and_then(|headers| headers.get(&owner_index))
            .copied()
        else {
            continue;
        };
        let (entry, records, owner_typed) = streams
            .get(scope)
            .ok_or_else(|| malformed("has no containing Design BulkStream"))?;
        let bytes = scan.entry_bytes(&entry.name)?;
        let at = usize::try_from(header.byte_offset)
            .map_err(|_| malformed("primary header offset exceeds the platform address space"))?;
        if records.frames(owner_index).next().is_none() {
            continue;
        }
        let end = records
            .frames(owner_index)
            .find_map(|(start, end)| (start == at).then_some(end))
            .ok_or_else(|| malformed("has no following same-index paired header"))?;
        let frame = bytes
            .get(at..end)
            .ok_or_else(|| malformed("frame lies outside its Design BulkStream"))?;
        let evaluated = cadmpeg_f3d_native::records::identity::Located {
            value: parameter.evaluated_value().get(),
            offset: parameter.evaluated_value_offset(),
        };
        let parsed = if let Some(text) = parameter.text_value() {
            parse_text_parameter_owner(frame, text, evaluated, header.byte_offset)
        } else {
            parse_parameter_owner(frame)
                .or_else(|| {
                    parse_admitted_legacy_parameter_owner_68(
                        frame,
                        evaluated,
                        header.byte_offset,
                        owner_typed.contains(&at),
                    )
                })
                .or_else(|| {
                    parse_admitted_legacy_parameter_owner_88(
                        frame,
                        evaluated,
                        header.byte_offset,
                        owner_typed.contains(&at),
                    )
                })
        };
        let Some(parsed) = parsed else {
            unparsed.push(parameter.id.clone());
            continue;
        };
        let trailer_flag = parsed.trailer_flag;
        let owner = parsed
            .into_record(&entry.name, header.byte_offset)
            .ok_or_else(|| malformed("has invalid owner fields or evaluated-value offset"))?;
        if owner.record_index() != owner_index
            || owner.parameter_record_index() != parameter.record_index
        {
            unparsed.push(parameter.id.clone());
            continue;
        }

        if trailer_flag {
            let count = trailer_flag_counts.entry(entry.name.clone()).or_default();
            *count = count
                .checked_add(1)
                .ok_or_else(|| malformed("trailer flag count overflows usize"))?;
        }
        out.push(owner);
    }
    out.sort_by(|a, b| a.id().cmp(b.id()));
    let mut trailer_flags = trailer_flag_counts
        .into_iter()
        .map(|(stream, count)| StreamParameterCount { stream, count })
        .collect::<Vec<_>>();
    trailer_flags.sort_by(|a, b| a.stream.cmp(&b.stream));
    Ok(DecodedParameterOwners {
        owners: out,
        unparsed,
        trailer_flags,
    })
}

fn is_standalone_scalar_scope(
    data: &cadmpeg_f3d_native::records::entity_header::SegmentTypeData,
) -> bool {
    cadmpeg_f3d_native::records::feature::path_features::pipe::is_pipe(data)
        || super::scopes::parameter_scope::scan_kind(data.type_guid.as_str())
            == Some(cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Thread)
}

fn has_standalone_scalar_scope(scan: &ContainerScan) -> Result<bool, CodecError> {
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        if super::meta::metadata_for_bulk_stream(scan, &entry.name)?
            .is_some_and(|meta| meta.types.iter().any(is_standalone_scalar_scope))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

const LAST_THREAD_OWNER_ORDINAL: u32 = 1;

/// Scalar owners of uniquely registered Pipe and Thread scopes in one Design stream,
/// each with its compact-trailer flag.
///
/// An owner frame is admitted when its entity has one type registration, it
/// parses as a 103- or 104-byte parameter owner, or as the 303-byte owner of a
/// Pipe scope with typed references, it is the only indexed frame with that
/// extent, and its owning scope is uniquely registered with one primary frame.
fn standalone_scalar_owners(
    scan: &ContainerScan,
    entry_name: &str,
    records: &IndexedRecordOffsets,
) -> Result<Vec<(DesignParameterOwner, bool)>, CodecError> {
    use cadmpeg_f3d_native::records::feature::path_features::pipe;
    let Some(meta) = super::meta::metadata_for_bulk_stream(scan, entry_name)? else {
        return Ok(Vec::new());
    };
    if !meta.types.iter().any(is_standalone_scalar_scope) {
        return Ok(Vec::new());
    }
    let bytes = scan.entry_bytes(entry_name)?;
    let Ok(frames) = super::meta::scan_design_primary_frames(scan, entry_name, &meta) else {
        return Ok(Vec::new());
    };
    let registrations = meta.registrations();
    let unique = |id: u64| registrations.get(&id).is_some_and(Option::is_some);
    let mut scope_frames = HashMap::<u64, (usize, bool)>::new();
    for frame in frames
        .iter()
        .filter(|frame| is_standalone_scalar_scope(frame.design_type) && unique(frame.entity_id))
    {
        let slot = scope_frames.entry(frame.entity_id).or_default();
        slot.0 = slot.0.checked_add(1).ok_or_else(|| {
            CodecError::malformed("f3d standalone scalar scope count overflows usize")
        })?;
        slot.1 =
            !cadmpeg_f3d_native::records::feature::path_features::pipe::is_pipe(frame.design_type);
    }
    let mut out = Vec::new();
    for frame in frames
        .iter()
        .filter(|frame| pipe::is_scalar(frame.design_type) && unique(frame.entity_id))
    {
        let Some(parsed) = bytes
            .get(frame.start..frame.member_end)
            .and_then(parse_parameter_owner)
        else {
            continue;
        };
        let Some(&(1, thread)) = scope_frames.get(&u64::from(parsed.scope_record_index)) else {
            continue;
        };
        if !(matches!(parsed.frame_length, 103 | 104) || (!thread && parsed.frame_length == 303))
            || (thread && parsed.local_ordinal > LAST_THREAD_OWNER_ORDINAL)
            || records
                .frames(parsed.record_index)
                .filter(|(start, end)| *start == frame.start && *end == frame.member_end)
                .count()
                != 1
        {
            continue;
        }
        let flagged = parsed.trailer_flag;
        if let Some(owner) = parsed.into_record(entry_name, u64_from_index(frame.start)) {
            out.push((owner, flagged));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FrameRelative(pub(crate) i128);

impl FrameRelative {
    fn between(offset: u64, frame_start: u64) -> Option<Self> {
        Some(Self(
            i128::from(offset).checked_sub(i128::from(frame_start))?,
        ))
    }

    pub(super) fn absolute(self, frame_start: u64) -> Option<u64> {
        u64::try_from(i128::from(frame_start).checked_add(self.0)?).ok()
    }
}

pub(crate) struct ParsedParameterOwner {
    pub(super) frame_length: u64,
    pub(super) class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(super) record_index: u32,
    pub(super) scope_record_index: u32,
    pub(super) local_ordinal: u32,
    pub(super) evaluated_value: FiniteReal,
    pub(super) evaluated_value_offset: FrameRelative,
    pub(super) parameter_record_index: u32,
    pub(super) owned_ordinal: u32,
    variant: Option<u8>,
    pub(super) companion_record_index: u32,
    text_value: Option<(String, FrameRelative)>,
    pub(super) trailer_flag: bool,
}

impl ParsedParameterOwner {
    pub(crate) fn into_record(
        self,
        stream: &str,
        frame_start: u64,
    ) -> Option<DesignParameterOwner> {
        let wire = cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: ids::native_design_parameter_owner_id(stream, frame_start),
            byte_offset: frame_start,
            frame_length: self.frame_length,
            class_tag: self.class_tag,
            record_index: self.record_index,
            scope_record_index: self.scope_record_index,
            local_ordinal: self.local_ordinal,
            evaluated_value: self.evaluated_value,
            evaluated_value_offset: self.evaluated_value_offset.absolute(frame_start)?,
            parameter_record_index: self.parameter_record_index,
            owned_ordinal: self.owned_ordinal,
            variant: self.variant,
            companion_record_index: self.companion_record_index,
        };
        match self.text_value {
            Some((value, offset)) => DesignParameterOwner::from_text_parts(
                wire,
                cadmpeg_f3d_native::records::identity::RecordedValue {
                    value,
                    offset: offset.absolute(frame_start)?,
                },
            ),
            None => DesignParameterOwner::try_from(wire),
        }
        .ok()
    }
}

pub(crate) fn parse_parameter_owner(frame: &[u8]) -> Option<ParsedParameterOwner> {
    parse_parameter_owner_with(frame, OwnerReferenceForm::Plain, OwnerScalar::Numeric).or_else(
        || parse_parameter_owner_with(frame, OwnerReferenceForm::Typed, OwnerScalar::Numeric),
    )
}

fn parse_text_parameter_owner(
    frame: &[u8],
    text: &str,
    evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
    frame_start: u64,
) -> Option<ParsedParameterOwner> {
    let scalar = OwnerScalar::Text {
        text,
        evaluated,
        frame_start,
    };
    parse_parameter_owner_with(frame, OwnerReferenceForm::Plain, scalar)
        .or_else(|| parse_parameter_owner_with(frame, OwnerReferenceForm::Typed, scalar))
}

#[derive(Clone, Copy)]
enum OwnerScalar<'a> {
    Numeric,
    /// `00` + LP-UTF16 `text`. The text and its length select this envelope:
    /// a two-code-unit text has the length of `00 + f64`.
    Text {
        text: &'a str,
        evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
        frame_start: u64,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnerReferenceForm {
    Plain,
    Typed,
}

impl OwnerReferenceForm {
    const fn width(self) -> usize {
        match self {
            Self::Plain => 11,
            Self::Typed => 51,
        }
    }

    fn target_at(self, frame: &[u8], at: usize) -> Option<u32> {
        let mut cursor = at;
        let reference = cadmpeg_f3d_native::bytes::take_reference(frame, &mut cursor)?;
        let (target, guid) = reference.local()?;
        let typed = guid.is_some();
        (cursor == at.checked_add(self.width())? && typed == (self == Self::Typed))
            .then(|| u32::try_from(target).ok())
            .flatten()
    }
}

const _: () = {
    assert!(owner_prefix::SCOPE_RECORD_INDEX == owner_prefix::SCOPE_MARKER + 1);
    assert!(owner_prefix::ZERO_RUN_6 == owner_prefix::SCOPE_RECORD_INDEX + 4);
    assert!(
        owner_prefix::LOCAL_ORDINAL
            == owner_prefix::SCOPE_MARKER + OwnerReferenceForm::Plain.width()
    );
    assert!(owner_prefix::LEN == owner_prefix::LOCAL_ORDINAL + 4);
};

fn parse_parameter_owner_with(
    frame: &[u8],
    form: OwnerReferenceForm,
    expected_scalar: OwnerScalar<'_>,
) -> Option<ParsedParameterOwner> {
    let width = form.width();
    let (class_tag, after_tag) = lp_ascii_filtered_view(frame, 0, 0..=2000, u8::is_ascii_graphic)?;
    let class_tag = crate::design::decode::text::class_tag_from_view(class_tag).ok()?;
    if after_tag != indexed_header::RECORD_INDEX
        || frame.get(owner_prefix::ZERO_RUN_8..owner_prefix::ONE_MARKER) != Some(&[0; 8])
        || frame.get(owner_prefix::ONE_MARKER..owner_prefix::SCOPE_MARKER) != Some(&[1, 1, 0, 0, 0])
    {
        return None;
    }
    let record_index = View::u32_le_at(frame, indexed_header::RECORD_INDEX)?;
    let scope_record_index = form.target_at(frame, owner_prefix::SCOPE_MARKER)?;
    let local_ordinal_offset = owner_prefix::SCOPE_MARKER.checked_add(width)?;
    let scalar_start = local_ordinal_offset.checked_add(4)?;
    let width_plus_1 = width.checked_add(1)?;
    let width_plus_2 = width.checked_add(2)?;
    let width_plus_3 = width.checked_add(3)?;

    let final_scope_marker = frame.len().checked_sub(width)?;
    let companion_marker = final_scope_marker.checked_sub(width_plus_1)?;
    if form.target_at(frame, final_scope_marker) != Some(scope_record_index)
        || frame.get(companion_marker.checked_add(width)?) != Some(&0)
    {
        return None;
    }
    let companion_record_index = form.target_at(frame, companion_marker)?;

    let repeated_scope = |at: usize| form.target_at(frame, at) == Some(scope_record_index);
    let without_variant = companion_marker.checked_sub(width_plus_2).and_then(|at| {
        let at_w = at.checked_add(width)?;
        (repeated_scope(at) && frame.get(at_w..companion_marker) == Some(&[0; 2]))
            .then_some((at, None))
    });
    let with_variant = companion_marker.checked_sub(width_plus_3).and_then(|at| {
        let at_w = at.checked_add(width)?;
        let at_w1 = at_w.checked_add(1)?;
        let at_w2 = at_w.checked_add(2)?;
        let variant = *frame.get(at_w1)?;
        (repeated_scope(at)
            && frame.get(at_w) == Some(&1)
            && variant <= 1
            && frame.get(at_w2).is_some_and(|flag| *flag <= 1))
        .then_some((at, Some(variant)))
    });
    let with_compact_variant = companion_marker.checked_sub(width_plus_2).and_then(|at| {
        let at_w = at.checked_add(width)?;
        let at_w1 = at_w.checked_add(1)?;
        let variant = *frame.get(at_w1)?;
        (repeated_scope(at) && frame.get(at_w) == Some(&1) && variant <= 1)
            .then_some((at, Some(variant)))
    });
    let with_flagged_trailer = companion_marker.checked_sub(width_plus_2).and_then(|at| {
        let at_w = at.checked_add(width)?;
        (repeated_scope(at) && frame.get(at_w..companion_marker) == Some(&[0, 1]))
            .then_some((at, None))
    });
    if [
        without_variant,
        with_variant,
        with_compact_variant,
        with_flagged_trailer,
    ]
    .into_iter()
    .flatten()
    .count()
        != 1
    {
        return None;
    }
    let (repeated_scope_marker, variant) = without_variant
        .or(with_variant)
        .or(with_compact_variant)
        .or(with_flagged_trailer)?;

    let owned_ordinal_offset = repeated_scope_marker.checked_sub(8)?;
    let parameter_marker = owned_ordinal_offset.checked_sub(width)?;
    if frame.get(owned_ordinal_offset.checked_add(4)?..repeated_scope_marker) != Some(&[0; 4]) {
        return None;
    }
    let parameter_record_index = form.target_at(frame, parameter_marker)?;

    let scalar = frame.get(scalar_start..parameter_marker)?;
    let (evaluated_value, evaluated_value_offset, text_value) = match expected_scalar {
        OwnerScalar::Numeric => {
            let (value, offset) = match scalar.len() {
                9 if scalar.first() == Some(&0) => {
                    let offset = scalar_start.checked_add(1)?;
                    (View::f64_le_at(frame, offset)?, offset)
                }
                6 if matches!(scalar.get(..2), Some([0, 0 | 1])) => {
                    let offset = scalar_start.checked_add(2)?;
                    (f64::from(View::u32_le_at(frame, offset)?), offset)
                }
                5 if scalar.first() == Some(&0) => {
                    let offset = scalar_start.checked_add(1)?;
                    (f64::from(View::u32_le_at(frame, offset)?), offset)
                }
                13 if scalar.first() == Some(&1) && scalar.get(1..5) == Some(&[0; 4]) => {
                    let offset = scalar_start.checked_add(5)?;
                    (View::f64_le_at(frame, offset)?, offset)
                }
                _ => return None,
            };
            (
                value,
                FrameRelative(i128::from(u64_from_index(offset))),
                None,
            )
        }
        OwnerScalar::Text {
            text,
            evaluated,
            frame_start,
        } => {
            let (stored, end) = lp_utf16_bounded(frame, scalar_start.checked_add(1)?, 0..=4096)?;
            if scalar.first() != Some(&0) || end != parameter_marker || stored != text {
                return None;
            }
            (
                evaluated.value,
                FrameRelative::between(evaluated.offset, frame_start)?,
                Some((
                    stored,
                    FrameRelative(i128::from(u64_from_index(scalar_start.checked_add(5)?))),
                )),
            )
        }
    };
    let evaluated_value = FiniteReal::new(evaluated_value)?;
    let consecutive = |first: u32, second: u32, third: u32| {
        first.checked_add(1) == Some(second) && second.checked_add(1) == Some(third)
    };
    if !(consecutive(record_index, parameter_record_index, companion_record_index)
        || consecutive(parameter_record_index, record_index, companion_record_index)
        || consecutive(record_index, companion_record_index, parameter_record_index))
    {
        return None;
    }

    Some(ParsedParameterOwner {
        frame_length: u64::try_from(frame.len()).ok()?,
        class_tag,
        record_index,
        scope_record_index,
        local_ordinal: View::u32_le_at(frame, local_ordinal_offset)?,
        evaluated_value,
        evaluated_value_offset,
        parameter_record_index,
        owned_ordinal: View::u32_le_at(frame, owned_ordinal_offset)?,
        variant,
        companion_record_index,
        text_value,
        trailer_flag: with_flagged_trailer.is_some(),
    })
}

#[cfg(test)]
fn parse_legacy_parameter_owner_68(
    frame: &[u8],
    evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
    frame_start: u64,
) -> Option<ParsedParameterOwner> {
    parse_admitted_legacy_parameter_owner_68(frame, evaluated, frame_start, false)
}

/// Whether the scalar lane of a legacy 68-byte owner is zero or stores the
/// linked parameter's evaluated scalar.
fn legacy_owner_68_scalar_lane(frame: &[u8], evaluated: f64) -> bool {
    let Some(lane) = frame.get(legacy_owner_68::SCALAR_MARKER..legacy_owner_68::PARAMETER_MARKER)
    else {
        return false;
    };
    lane == [0; 9]
        || (lane[0] == legacy_owner_68::SCALAR_MARKER_VALUE
            && View::f64_le_at(frame, legacy_owner_68::SCALAR)
                .is_some_and(|scalar| scalar.to_bits() == evaluated.to_bits()))
}

/// The legacy 68-byte owner grammar, admitted when the frame has the
/// parameter-owner type (`owner_typed`) or one of the listed class tags.
fn parse_admitted_legacy_parameter_owner_68(
    frame: &[u8],
    evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
    frame_start: u64,
    owner_typed: bool,
) -> Option<ParsedParameterOwner> {
    let (class_tag, after_tag) = lp_ascii_filtered_view(frame, 0, 0..=2000, u8::is_ascii_graphic)?;
    if !(owner_typed || is_legacy_parameter_owner_68_class(class_tag))
        || frame.len() != legacy_owner_68::LEN
        || after_tag != indexed_header::RECORD_INDEX
        || frame.get(legacy_owner_68::ZERO_RUN_8..legacy_owner_68::FIRST_MARKER) != Some(&[0; 8])
        || frame.get(legacy_owner_68::FIRST_MARKER) != Some(&1)
        || frame.get(legacy_owner_68::ZERO_RUN_4..legacy_owner_68::SCALAR_MARKER) != Some(&[0; 4])
        || !legacy_owner_68_scalar_lane(frame, evaluated.value)
        || frame.get(legacy_owner_68::PARAMETER_MARKER) != Some(&1)
        || frame.get(legacy_owner_68::ZERO_RUN_6..legacy_owner_68::OWNED_ORDINAL) != Some(&[0; 6])
        || frame.get(legacy_owner_68::ZERO_RUN_5..legacy_owner_68::FIRST_FLAG) != Some(&[0; 5])
        || frame
            .get(legacy_owner_68::FIRST_FLAG)
            .is_none_or(|flag| *flag > 1)
        || frame
            .get(legacy_owner_68::SECOND_FLAG)
            .is_none_or(|flag| *flag > 1)
        || frame.get(legacy_owner_68::COMPANION_MARKER) != Some(&1)
        || frame.get(legacy_owner_68::ZERO_RUN_8_TAIL..legacy_owner_68::LEN) != Some(&[0; 8])
    {
        return None;
    }
    let record_index = View::u32_le_at(frame, indexed_header::RECORD_INDEX)?;
    let parameter_record_index = View::u32_le_at(frame, legacy_owner_68::PARAMETER_RECORD_INDEX)?;
    let companion_record_index = View::u32_le_at(frame, legacy_owner_68::COMPANION_RECORD_INDEX)?;
    let consecutive = |first: u32, second: u32, third: u32| {
        first.checked_add(1) == Some(second) && second.checked_add(1) == Some(third)
    };
    let evaluated_value = FiniteReal::new(evaluated.value)?;
    if !consecutive(record_index, parameter_record_index, companion_record_index) {
        return None;
    }
    Some(ParsedParameterOwner {
        frame_length: u64::try_from(legacy_owner_68::LEN).ok()?,
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        scope_record_index: 0,
        local_ordinal: 0,
        evaluated_value,
        evaluated_value_offset: FrameRelative::between(evaluated.offset, frame_start)?,
        parameter_record_index,
        owned_ordinal: View::u32_le_at(frame, legacy_owner_68::OWNED_ORDINAL)?,
        variant: None,
        companion_record_index,
        text_value: None,
        trailer_flag: false,
    })
}

#[cfg(test)]
fn parse_legacy_parameter_owner_88(
    frame: &[u8],
    evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
    frame_start: u64,
) -> Option<ParsedParameterOwner> {
    parse_admitted_legacy_parameter_owner_88(frame, evaluated, frame_start, false)
}

/// The legacy 88-byte owner grammar, admitted when the frame has the
/// parameter-owner type (`owner_typed`) or one of the listed class tags.
fn parse_admitted_legacy_parameter_owner_88(
    frame: &[u8],
    evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
    frame_start: u64,
    owner_typed: bool,
) -> Option<ParsedParameterOwner> {
    let (class_tag, after_tag) = lp_ascii_filtered_view(frame, 0, 0..=2000, u8::is_ascii_graphic)?;
    if !(owner_typed || is_legacy_parameter_owner_88_class(class_tag))
        || frame.len() != legacy_owner_88::LEN
        || after_tag != indexed_header::RECORD_INDEX
        || frame.get(legacy_owner_88::ZERO_RUN_8..legacy_owner_88::FIRST_MARKER) != Some(&[0; 8])
        || frame.get(legacy_owner_88::FIRST_MARKER) != Some(&1)
        || frame.get(legacy_owner_88::ZERO_RUN_13..legacy_owner_88::PARAMETER_MARKER)
            != Some(&[0; 13])
        || frame.get(legacy_owner_88::PARAMETER_MARKER) != Some(&1)
        || frame.get(legacy_owner_88::ZERO_RUN_6..legacy_owner_88::OWNED_ORDINAL) != Some(&[0; 6])
        || frame.get(legacy_owner_88::ZERO_RUN_4..legacy_owner_88::SCOPE_MARKER) != Some(&[0; 4])
        || frame.get(legacy_owner_88::SCOPE_MARKER) != Some(&1)
        || frame.get(legacy_owner_88::ZERO_RUN_8_BETWEEN_SCOPES..legacy_owner_88::COMPANION_MARKER)
            != Some(&[0; 8])
        || frame.get(legacy_owner_88::COMPANION_MARKER) != Some(&1)
        || frame.get(legacy_owner_88::ZERO_RUN_7..legacy_owner_88::REPEATED_SCOPE_MARKER)
            != Some(&[0; 7])
        || frame.get(legacy_owner_88::REPEATED_SCOPE_MARKER) != Some(&1)
        || frame.get(legacy_owner_88::ZERO_RUN_6_TAIL..legacy_owner_88::LEN) != Some(&[0; 6])
    {
        return None;
    }
    let record_index = View::u32_le_at(frame, indexed_header::RECORD_INDEX)?;
    let parameter_record_index = View::u32_le_at(frame, legacy_owner_88::PARAMETER_RECORD_INDEX)?;
    let scope_record_index = View::u32_le_at(frame, legacy_owner_88::SCOPE_RECORD_INDEX)?;
    if scope_record_index == 0
        || View::u32_le_at(frame, legacy_owner_88::REPEATED_SCOPE_RECORD_INDEX)?
            != scope_record_index
    {
        return None;
    }
    let companion_record_index = View::u32_le_at(frame, legacy_owner_88::COMPANION_RECORD_INDEX)?;
    let consecutive = |first: u32, second: u32, third: u32| {
        first.checked_add(1) == Some(second) && second.checked_add(1) == Some(third)
    };
    let evaluated_value = FiniteReal::new(evaluated.value)?;
    if !consecutive(record_index, parameter_record_index, companion_record_index) {
        return None;
    }
    Some(ParsedParameterOwner {
        frame_length: u64::try_from(legacy_owner_88::LEN).ok()?,
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        record_index,
        scope_record_index,
        local_ordinal: 0,
        evaluated_value,
        evaluated_value_offset: FrameRelative::between(evaluated.offset, frame_start)?,
        parameter_record_index,
        owned_ordinal: View::u32_le_at(frame, legacy_owner_88::OWNED_ORDINAL)?,
        variant: None,
        companion_record_index,
        text_value: None,
        trailer_flag: false,
    })
}

pub(crate) fn decode_parameter_companions(
    scan: &ContainerScan,
    owners: &[DesignParameterOwner],
    headers: &OperandHeaderIndex,
) -> Result<(Vec<DesignParameterCompanion>, NamedRecords), CodecError> {
    let mut out = Vec::new();
    let mut unread = NamedRecords::default();
    for owner in owners {
        let Some(scope) = native_stream(owner.id()) else {
            continue;
        };
        let companion_index = owner.companion_record_index();
        let entry = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, scope);
        let fallback_name;
        let stream_name = match entry {
            Some(entry) => entry.name.as_str(),
            None => {
                fallback_name = cadmpeg_f3d_native::ids::stream_entry_name(scope)
                    .unwrap_or_else(|| scope.to_owned());
                fallback_name.as_str()
            }
        };
        let Some(header) = headers.get(&(scope, companion_index)) else {
            unread.push(&format!("record {companion_index} of {stream_name}"));
            continue;
        };
        let Some(entry) = entry else {
            unread.push(&format!("record {companion_index} of {stream_name}"));
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let at = usize::try_from(header.byte_offset).ok();
        let Some(parsed) = at
            .and_then(|at| bytes.get(at..))
            .and_then(parse_parameter_companion)
        else {
            unread.push(&format!("record {companion_index} of {stream_name}"));
            continue;
        };
        if parsed.record_index != companion_index
            || parsed.owner_record_index != owner.record_index()
        {
            unread.push(&format!("record {companion_index} of {stream_name}"));
            continue;
        }
        let Some(companion) = parsed.into_record(stream_name, header.byte_offset) else {
            unread.push(&format!("record {companion_index} of {stream_name}"));
            continue;
        };

        out.push(companion);
    }
    out.sort_by(|a, b| a.id().cmp(b.id()));
    Ok((out, unread))
}

struct ParsedParameterCompanion {
    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
    owner_record_index: u32,
    timestamp_micros: std::num::NonZeroU64,
    timestamp_micros_offset: FrameRelative,
}

impl ParsedParameterCompanion {
    fn into_record(self, stream: &str, frame_start: u64) -> Option<DesignParameterCompanion> {
        let timestamp_offset = self.timestamp_micros_offset.absolute(frame_start)?;
        let id = design_record_id(stream, ":design-parameter-companion#", frame_start);
        Some(DesignParameterCompanion::unbound(
            id,
            frame_start,
            self.class_tag,
            self.record_index,
            self.owner_record_index,
            self.timestamp_micros,
            timestamp_offset,
        ))
    }
}

fn parse_parameter_companion(frame: &[u8]) -> Option<ParsedParameterCompanion> {
    parse_plain_parameter_companion(frame.get(..companion_prefix::LEN)?)
        .or_else(|| parse_typed_parameter_companion(frame.get(..typed_companion::LEN)?))
}

fn parse_typed_parameter_companion(prefix: &[u8]) -> Option<ParsedParameterCompanion> {
    let (class_tag, after_tag) = lp_ascii_filtered_view(prefix, 0, 0..=2000, u8::is_ascii_graphic)?;
    let class_tag = crate::design::decode::text::class_tag_from_view(class_tag).ok()?;
    let timestamp_at = typed_companion::TIMESTAMP_MICROS;
    if prefix.len() != typed_companion::LEN
        || after_tag != indexed_header::RECORD_INDEX
        || prefix.get(typed_companion::ZERO_RUN_20..typed_companion::OWNER_REFERENCE)
            != Some(&[0; 20])
        || prefix.get(typed_companion::ZERO_RUN_8..typed_companion::LEN) != Some(&[0; 8])
    {
        return None;
    }
    let owner_record_index = cadmpeg_f3d_native::bytes::typed_local_reference_target(
        prefix,
        typed_companion::OWNER_REFERENCE,
    )?;
    let timestamp_micros = std::num::NonZeroU64::new(View::u64_le_at(prefix, timestamp_at)?)?;
    Some(ParsedParameterCompanion {
        class_tag,
        record_index: View::u32_le_at(prefix, indexed_header::RECORD_INDEX)?,
        owner_record_index,
        timestamp_micros,
        timestamp_micros_offset: FrameRelative(i128::from(u64_from_index(timestamp_at))),
    })
}

fn parse_plain_parameter_companion(prefix: &[u8]) -> Option<ParsedParameterCompanion> {
    let (class_tag, after_tag) = lp_ascii_filtered_view(prefix, 0, 0..=2000, u8::is_ascii_graphic)?;
    let class_tag = crate::design::decode::text::class_tag_from_view(class_tag).ok()?;
    if prefix.len() != companion_prefix::LEN
        || after_tag != indexed_header::RECORD_INDEX
        || prefix.get(companion_prefix::ZERO_RUN_20..companion_prefix::OWNER_MARKER)
            != Some(&[0; 20])
        || prefix.get(companion_prefix::OWNER_MARKER) != Some(&1)
        || prefix.get(companion_prefix::ZERO_RUN_6..companion_prefix::TIMESTAMP_MICROS)
            != Some(&[0; 6])
        || prefix.get(companion_prefix::ZERO_RUN_8..companion_prefix::LEN) != Some(&[0; 8])
    {
        return None;
    }
    let timestamp_micros =
        std::num::NonZeroU64::new(View::u64_le_at(prefix, companion_prefix::TIMESTAMP_MICROS)?)?;
    Some(ParsedParameterCompanion {
        class_tag,
        record_index: View::u32_le_at(prefix, indexed_header::RECORD_INDEX)?,
        owner_record_index: View::u32_le_at(prefix, companion_prefix::OWNER_RECORD_INDEX)?,
        timestamp_micros,
        timestamp_micros_offset: FrameRelative(i128::from(u64_from_index(
            companion_prefix::TIMESTAMP_MICROS,
        ))),
    })
}

pub(crate) struct ParameterCompanionInputs<'a, S: std::hash::BuildHasher> {
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) entities: &'a [DesignEntityHeader],
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) stream_lengths: &'a HashMap<String, usize, S>,
}

pub(crate) fn bind_parameter_companion_payloads<S: std::hash::BuildHasher>(
    companions: Vec<DesignParameterCompanion>,
    inputs: &ParameterCompanionInputs<'_, S>,
) -> Vec<DesignParameterCompanion> {
    let bounds = CompanionBounds::new(
        inputs.parameters,
        inputs.owners,
        inputs.scopes,
        inputs.headers,
    );
    let owned = CompanionOwnedRecords::new(inputs);
    let mut bound = Vec::new();
    for companion in companions {
        bound.push(
            match companion_payload(&companion, inputs.stream_lengths, &bounds, &owned) {
                Some(payload) => companion.bound(payload),
                None => companion,
            },
        );
    }
    bound
}

pub(crate) fn end_payloads_at_a_position<'f>(
    companions: Vec<DesignParameterCompanion>,
    bounds: &CompanionBounds<'_>,
    followers: impl Iterator<Item = (&'f str, u64)>,
) -> Vec<DesignParameterCompanion> {
    let mut offsets = HashMap::<_, Vec<_>>::new();
    for (id, offset) in followers {
        if let Some(stream) = native_stream(id) {
            offsets.entry(stream).or_default().push(offset);
        }
    }
    let position = |companion: &DesignParameterCompanion| {
        let stream = native_stream(companion.id())?;
        let payload = payload_interval(companion)?;
        let position = bounds.first_position(stream, payload.clone())?;
        let followed = offsets.get(stream).is_some_and(|offsets| {
            offsets
                .iter()
                .any(|offset| (position..payload.end).contains(offset))
        });
        (!followed).then_some(position)
    };
    companions
        .into_iter()
        .map(|companion| match position(&companion) {
            Some(position) => companion.with_payload_end(position),
            None => companion,
        })
        .collect()
}

pub(crate) fn companions_past_a_parameter(
    companions: &[DesignParameterCompanion],
    bounds: &CompanionBounds<'_>,
) -> BTreeMap<String, NamedRecords> {
    companions_past(companions, |stream, payload| {
        bounds.passes_a_parameter(stream, payload)
    })
}

pub(crate) fn companions_past_a_position(
    companions: &[DesignParameterCompanion],
    bounds: &CompanionBounds<'_>,
) -> BTreeMap<String, NamedRecords> {
    companions_past(companions, |stream, payload| {
        bounds.first_position(stream, payload).is_some()
    })
}

fn companions_past(
    companions: &[DesignParameterCompanion],
    passes: impl Fn(&str, std::ops::Range<u64>) -> bool,
) -> BTreeMap<String, NamedRecords> {
    let mut passing = BTreeMap::<String, NamedRecords>::new();
    for companion in companions {
        let (Some(stream), Some(payload)) =
            (native_stream(companion.id()), payload_interval(companion))
        else {
            continue;
        };
        if passes(stream, payload) {
            passing
                .entry(stream.to_owned())
                .or_default()
                .push(companion.id());
        }
    }
    passing
}

fn payload_interval(companion: &DesignParameterCompanion) -> Option<std::ops::Range<u64>> {
    let payload = companion.payload()?;
    let start = payload.byte_offset();
    Some(start..start.checked_add(payload.byte_length())?)
}

struct CompanionOwnedRecords<'a> {
    entities: HashMap<&'a str, Vec<(u64, u64)>>,
    last_sketch_scope: HashMap<(&'a str, u64), u64>,
    recipes: HashMap<&'a str, Vec<&'a ConstructionRecipe>>,
}

impl<'a> CompanionOwnedRecords<'a> {
    fn new<S: std::hash::BuildHasher>(inputs: &ParameterCompanionInputs<'a, S>) -> Self {
        let mut entities = HashMap::<_, Vec<_>>::new();
        for entity in inputs.entities {
            if let Some(stream) = native_stream(&entity.id) {
                entities
                    .entry(stream)
                    .or_default()
                    .push((entity.byte_offset, entity.entity_id.suffix()));
            }
        }
        for rows in entities.values_mut() {
            rows.sort_unstable();
        }
        let mut last_sketch_scope = HashMap::<_, u64>::new();
        for scope in inputs.scopes {
            let (Some(stream), Some(binding)) = (native_stream(&scope.id), scope.sketch_entity())
            else {
                continue;
            };
            let last = last_sketch_scope
                .entry((stream, binding.entity_id.suffix()))
                .or_insert(scope.byte_offset());
            *last = (*last).max(scope.byte_offset());
        }
        let mut recipes = HashMap::<_, Vec<_>>::new();
        for recipe in inputs.recipes {
            if let Some(stream) = native_stream(&recipe.id) {
                recipes.entry(stream).or_default().push(recipe);
            }
        }
        for rows in recipes.values_mut() {
            rows.sort_by_key(|recipe| recipe.byte_offset);
        }
        Self {
            entities,
            last_sketch_scope,
            recipes,
        }
    }

    fn scope_preamble(&self, stream: &str, start: u64, end: u64) -> Option<u64> {
        let rows = self.entities.get(stream)?;
        let first = rows.partition_point(|&(offset, _)| offset < start);
        rows[first..]
            .iter()
            .take_while(|&&(offset, _)| offset < end)
            .find(|&&(_, suffix)| {
                self.last_sketch_scope
                    .get(&(stream, suffix))
                    .is_some_and(|&scope| scope >= end)
            })
            .map(|&(offset, _)| offset)
    }

    fn recipes(&self, stream: &str, start: u64, end: u64) -> &[&'a ConstructionRecipe] {
        let Some(rows) = self.recipes.get(stream) else {
            return &[];
        };
        let first = rows.partition_point(|recipe| recipe.byte_offset < start);
        let last = rows.partition_point(|recipe| recipe.byte_offset < end);
        rows.get(first..last).unwrap_or_default()
    }
}

fn companion_payload<S: std::hash::BuildHasher>(
    companion: &DesignParameterCompanion,
    stream_lengths: &HashMap<String, usize, S>,
    bounds: &CompanionBounds<'_>,
    owned: &CompanionOwnedRecords<'_>,
) -> Option<cadmpeg_f3d_native::records::parameters::DesignCompanionPayload> {
    let stream = native_stream(companion.id())?;
    let stream_length = stream_lengths.get(stream).copied()?;
    let (start, mut end) = bounds.interval(companion, stream_length)?;
    // Entity headers precede their owning scope record. A parameter companion
    // immediately before a new scope does not own that scope's preamble even
    // though no indexed sibling separates the two records. Bind the preamble
    // through the scope's entity identity, not by an assumed class-tag or byte
    // length.
    if let Some(preamble) = owned
        .scope_preamble(stream, u64_from_index(start), u64_from_index(end))
        .and_then(|offset| usize::try_from(offset).ok())
    {
        end = preamble;
    }
    let byte_offset = u64::try_from(start).ok()?;
    let byte_length = u64::try_from(end.checked_sub(start)?).ok()?;
    let owned_ids = owned
        .recipes(stream, u64_from_index(start), u64_from_index(end))
        .iter()
        .map(|recipe| recipe.id.clone())
        .collect();
    Some(
        cadmpeg_f3d_native::records::parameters::DesignCompanionPayload::new(
            byte_offset,
            byte_length,
            owned_ids,
        ),
    )
}

#[cfg(test)]
mod tests;
