// SPDX-License-Identifier: Apache-2.0
//! Parse Design parameter, owner, and companion frames.

use crate::bytes::lp_utf16_bounded;
use cadmpeg_core::container::ContainerRole;

use crate::bytes::lp_ascii_filtered_view;
use crate::container::ContainerScan;
use crate::design::decode::body::decode_stream;
use crate::design::decode::dimension_frames::CompanionBounds;
use crate::design::decode::scopes::sheet_metal_rule::rule_values;
use crate::design::decode::text::design_record_id;
use crate::ids::{self, native_stream};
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
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use crate::records::{
    decal::DesignRecordHeader,
    entity_header::DesignEntityHeader,
    feature::scope::DesignParameterScope,
    parameters::{
        DesignParameter, DesignParameterCompanion, DesignParameterKind, DesignParameterOwner,
    },
    recipes::ConstructionRecipe,
};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::{HashMap, HashSet};

macro_rules! parameter_text {
    ($payload:expr, $at:expr, $bounds:expr) => {
        lp_utf16_bounded($payload, $at, $bounds)?
    };
}

/// Decode every parametric construction-recipe record (`body_recipe_data`,
/// `face_recipe_data`, `bounded_face_recipe_data`, `edge_recipe_data`,
/// `vertex_recipe_data`) from each design `BulkStream` entry in `scan`.
/// `recipe_index` is assigned per `(kind, design_id)` group in stream order.
pub(crate) fn decode_recipes(scan: &ContainerScan) -> Result<Vec<ConstructionRecipe>, CodecError> {
    let mut out = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        decode_stream(bytes, &entry.name, &mut out)?;
    }
    Ok(out)
}

/// Parameter frames in one Design `BulkStream` that match no parameter grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnparsedParameterRecords {
    /// Design `BulkStream` entry name.
    pub(crate) stream: String,
    /// Byte range of each unparsed frame in the stream.
    pub(crate) frames: Vec<std::ops::Range<usize>>,
}

/// A count of decoded parameters in one Design `BulkStream`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamParameterCount {
    /// Design `BulkStream` entry name.
    pub(crate) stream: String,
    /// Number of decoded parameters.
    pub(crate) count: usize,
}

/// Decoded Design parameters and the parameter frames left unparsed.
#[derive(Debug, Default)]
pub(crate) struct DecodedParameters {
    /// Canonical parameter records, sorted by identity.
    pub(crate) parameters: Vec<DesignParameter>,
    /// Per-stream ranges of parameter frames that match no grammar.
    pub(crate) unparsed: Vec<UnparsedParameterRecords>,
    /// Per-stream counts of decoded parameters with a set uninterpreted
    /// expression-trailer flag.
    pub(crate) trailer_flags: Vec<StreamParameterCount>,
    /// Per-stream counts of decoded parameters whose nine-byte or ten-byte
    /// expression trailer sets the driven flag.
    pub(crate) driven_flags: Vec<StreamParameterCount>,
    /// Per-stream counts of decoded compact null-owner parameters of which no
    /// flag states why they have no owner.
    pub(crate) null_owners: Vec<StreamParameterCount>,
    /// Per-stream counts of decoded parameters with a set header flag that no
    /// sheet-metal rule holds.
    pub(crate) header_flags: Vec<StreamParameterCount>,
}

/// Decode every indexed parameter record in each Design `BulkStream`.
///
/// A frame whose tail names the stream's parameter collection and that matches
/// no parameter grammar is listed per stream so the caller reports it instead
/// of dropping it silently.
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
        let tail_targets = parameter_tail_targets(scan, &entry.name)?;
        let mut position = 0usize;
        let mut emitted_record_indices = HashSet::new();
        let mut unparsed_frames = Vec::new();
        let mut trailer_flag_count = 0usize;
        let mut driven_flag_count = 0usize;
        let mut unowned = Vec::new();
        let mut header_flagged = Vec::new();
        while let Some(at) = next_indexed_record_offset(bytes, position) {
            let end = next_indexed_record_offset(bytes, at + 11).unwrap_or(bytes.len());
            let frame = &bytes[at..end];
            let grammar = parse_design_parameter(frame)?;
            let refused = grammar.is_some() && tail_targets.refuses(frame);
            if let Some(parsed) = grammar.filter(|_| !refused) {
                // The Design primary index exposes one live header for each
                // logical record index. Keep the first serialized parameter
                // frame so stale copies cannot create duplicate owner
                // bindings or duplicate neutral parameter identities.
                if emitted_record_indices.contains(&parsed.record_index) {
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
                        trailer_flag_count += usize::from(
                            trailer_flags.uninterpreted || (trailer_flags.detached && !detached),
                        );
                        driven_flag_count += usize::from(trailer_flags.assumed_driven);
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
                position = at + 1;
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

/// The parameters that the sheet-metal rule records of the Design `BulkStream`
/// `stream` hold.
fn rule_thickness_parameters(
    scan: &ContainerScan,
    stream: &str,
    bytes: &[u8],
) -> Result<HashSet<u32>, CodecError> {
    let Some(meta) = super::meta::metadata_for_bulk_stream(scan, stream)? else {
        return Ok(HashSet::new());
    };
    let types = meta
        .types
        .iter()
        .flat_map(|row| {
            row.entities
                .values()
                .map(|entity| (*entity, (row.type_guid.as_str(), row.version)))
        })
        .collect::<super::meta::StreamTypes<'_>>();
    let records = scan.design_record_offsets(stream)?;
    Ok(types
        .keys()
        .filter_map(|index| {
            let index = u32::try_from(*index).ok()?;
            rule_values(bytes, &records, &types, index).map(|rule| rule.thickness_parameter)
        })
        .collect())
}

/// Design parameter parsed in frame-relative coordinates.
pub(in crate::design) struct ParsedDesignParameter {
    class_tag: crate::records::references::DesignClassTag,
    record_index: u32,
    source_ordinal: u32,
    source_kind: String,
    document: Option<bool>,
    owner_record_index: Option<u32>,
    family_discriminator: Option<crate::records::parameters::DesignParameterDiscriminator>,
    /// Frame-relative offset of the family discriminator.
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
    flags: crate::records::parameters::DesignParameterFlags,
    text_value: Option<ParsedParameterUnit>,
    /// The expression-trailer flags the frame sets.
    trailer_flags: TrailerFlagNotes,
    /// Whether the frame is the compact null-owner form.
    compact_null_owner: bool,
    /// The header flag at offset 21 of the discriminated form.
    header_flag: bool,
}

/// Expression-trailer flags of one parameter frame that the decode reports.
#[derive(Clone, Copy, Default)]
struct TrailerFlagNotes {
    /// Whether the expression trailer sets a flag the decoder does not
    /// interpret: a compact opaque or third flag, or a flag byte of a
    /// nine-byte, ten-byte or wide trailer that the `uninterpreted` field of
    /// `DiscriminatedTrailer` or `WideTrailerFlags` names.
    uninterpreted: bool,
    /// Whether the fourth flag is set, which states that no record holds the
    /// parameter.
    detached: bool,
    /// Whether the driven flag of a nine-byte or ten-byte trailer is set.
    assumed_driven: bool,
}

/// Unit token parsed in frame-relative coordinates.
struct ParsedParameterUnit {
    value: String,
    offset: FrameRelative,
}

impl ParsedDesignParameter {
    /// Locate this parameter in its containing stream.
    pub(in crate::design) fn into_record(
        self,
        stream: &str,
        frame_start: u64,
    ) -> Option<DesignParameter> {
        let family_discriminator = match self.family_discriminator {
            Some(value) => Some(crate::records::identity::Located {
                value,
                offset: FrameRelative(i128::from(self.discriminator_offset))
                    .absolute(frame_start)?,
            }),
            None => None,
        };
        let unit = match self.unit {
            Some(unit) => Some(crate::records::identity::RecordedValue {
                value: unit.value,
                offset: unit.offset.absolute(frame_start)?,
            }),
            None => None,
        };
        let comment = match self.comment {
            Some(comment) => Some(crate::records::identity::RecordedValue {
                value: comment.value,
                offset: comment.offset.absolute(frame_start)?,
            }),
            None => None,
        };
        let text_value = match self.text_value {
            Some(text) => Some(crate::records::identity::RecordedValue {
                value: text.value,
                offset: text.offset.absolute(frame_start)?,
            }),
            None => None,
        };
        crate::records::parameters::DesignParameter::try_from(
            crate::records::parameters::DesignParameterDraft {
                id: ids::native_design_parameter_id(stream, frame_start),
                byte_offset: frame_start,
                class_tag: self.class_tag,
                record_index: self.record_index,
                source_ordinal: self.source_ordinal,
                source: crate::records::parameters::DesignParameterSource::from_document_flag(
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

/// Further zero bytes before the discriminator in the wide discriminated form.
const WIDE_DISCRIMINATED_SHIFT: usize = 4;

/// Parse one indexed parameter frame in a Design `BulkStream` test fixture.
#[cfg(test)]
pub(crate) fn parse_design_parameter_record(payload: &[u8]) -> Option<DesignParameter> {
    parse_design_parameter(payload)
        .unwrap()?
        .into_record(TEST_PARAMETER_STREAM, 0)
}

/// Decode a bounded parameter frame at its location in the Design stream.
pub(crate) fn decode_parameter_frame(
    frame: &[u8],
    stream: &str,
    at: usize,
) -> Result<Option<DesignParameter>, CodecError> {
    Ok(parse_design_parameter(frame)?
        .and_then(|parsed| locate_design_parameter(parsed, stream, at)))
}

/// Design `BulkStream` name used when a test parses one isolated frame.
#[cfg(test)]
const TEST_PARAMETER_STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

/// Locate one parsed parameter frame in its containing stream. A frame that
/// closes the grammar with fields no parameter record admits yields `None`.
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
        let class_tag = crate::records::references::DesignClassTag::try_from(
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

/// Length of the expression trailer a discriminated frame is read with.
#[derive(Clone, Copy)]
enum DiscriminatedTrailerLength {
    /// Four zero bytes and five flag bytes.
    Nine,
    /// The text flag, four zero bytes, and five flag bytes.
    Ten,
}

/// The position of the driven flag among the five flag bytes of the
/// nine-byte and ten-byte expression trailers (f3d-open-items.md DR-144).
pub(crate) const DRIVEN_FLAG: usize = 1;
/// The position of the flag that states that no record holds the parameter
/// among those five bytes.
const DETACHED_FLAG: usize = 3;

/// Flags of a nine-byte or ten-byte discriminated expression trailer.
#[derive(Clone, Copy)]
struct DiscriminatedTrailer {
    len: usize,
    text: bool,
    /// The driven flag of a parameter that is not a document parameter.
    record: crate::records::parameters::DesignParameterFlags,
    /// The other flags. The driven flag of a document parameter is not
    /// interpreted.
    notes: TrailerFlagNotes,
    document: bool,
}

/// The discriminated expression trailer of `length` that starts `bytes`.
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
    let driven_at = flags + DRIVEN_FLAG;
    let mut uninterpreted = false;
    let detached_at = flags + DETACHED_FLAG;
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
        record: crate::records::parameters::DesignParameterFlags {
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

/// Flags of a wide expression trailer.
#[derive(Clone, Copy)]
struct WideTrailerFlags {
    record: crate::records::parameters::DesignParameterFlags,
    text: bool,
    /// The first flag byte (f3d-open-items.md DR-144) and the detached flag.
    notes: TrailerFlagNotes,
    document: bool,
}

/// Flags of the wide expression trailer that starts `bytes`.
fn wide_expression_trailer_flags(bytes: &[u8]) -> Option<WideTrailerFlags> {
    if bytes.get(wide_trailer::ZERO_RUN_4..wide_trailer::FIRST_FLAG) != Some(&[0; 4][..])
        || bytes.get(wide_trailer::RESERVED_7) != Some(&wide_trailer::RESERVED_7_VALUE)
    {
        return None;
    }
    Some(WideTrailerFlags {
        record: crate::records::parameters::DesignParameterFlags {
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

/// The driven flag of a compact owned expression trailer and its other flags.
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
    class_tag: crate::records::references::DesignClassTag,
    record_index: u32,
    discriminated: bool,
    shift: usize,
    trailer: DiscriminatedTrailerLength,
) -> Option<Result<ParsedDesignParameter, CodecError>> {
    let discriminator_at = prefix::FAMILY_DISCRIMINATOR + shift;
    let comment = if discriminated {
        Some(parameter_comment(payload, shift)?)
    } else {
        None
    };
    let field_shift = comment.as_ref().map_or(shift, |(_, end)| end - prefix::LEN);
    let (family_discriminator, source_ordinal, owner_record_index, expression_at) = if discriminated
    {
        let discriminator = u64::from(View::u32_le_at(payload, discriminator_at)?);
        let discriminator =
            crate::records::parameters::DesignParameterDiscriminator::try_from(discriminator)
                .ok()?;
        let owner = match payload.get(35 + field_shift)? {
            0 => (None, 36 + field_shift),
            1 if payload.get(40 + field_shift..46 + field_shift) == Some(&[0; 6]) => (
                Some(View::u32_le_at(payload, 36 + field_shift)?),
                46 + field_shift,
            ),
            _ => return None,
        };
        (
            Some(discriminator),
            View::u32_le_at(payload, 31 + field_shift)?,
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
        lp_utf16_bounded(payload, expression_end + wide_trailer::LEN, 1..=256)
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
    let source_kind_at = expression_end
        + match (flagged, compact_flags) {
            (Some(flagged), _) => flagged.len,
            (None, Some(_)) => compact_trailer::LEN,
            (None, None) => wide_trailer::LEN,
        };
    let (source_kind, source_kind_end) = match extended_kind {
        Some(value) => value,
        None => parameter_text!(payload, source_kind_at, 1..=256),
    };
    let (document_flag, text) = match (wide_flags, flagged) {
        (Some(wide), _) => (wide.document, wide.text),
        (None, Some(flagged)) => (flagged.document, flagged.text),
        (None, None) => (false, false),
    };
    // The document flag selects a document parameter whatever its
    // `source_kind`, and a document parameter has no owner.
    if discriminated && document_flag && owner_record_index.is_some() {
        return None;
    }
    let flags = match (wide_flags, compact_flags) {
        (Some(wide), _) => wide.record,
        (None, Some((driven, _))) => crate::records::parameters::DesignParameterFlags {
            driven,
            ..Default::default()
        },
        (None, None) => flagged.map_or_else(
            crate::records::parameters::DesignParameterFlags::default,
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
        let name_at = first_at + 4;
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
                    offset: FrameRelative(i128::from(u64_from_index(first_at + 4))),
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
    if !is_parameter_tail(payload.get(name_end + 8..)?) || source_kind.is_empty() {
        return None;
    }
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
        expression_offset: FrameRelative(i128::from(u64_from_index(expression_at + 4))),
        source_kind_offset: FrameRelative(i128::from(u64_from_index(source_kind_at + 4))),
        unit,
        name,
        name_offset: FrameRelative(i128::from(u64_from_index(name_at + 4))),
        evaluated_value,
        evaluated_value_offset: FrameRelative(i128::from(u64_from_index(name_end))),
        comment: comment
            .filter(|(text, _)| !text.is_empty())
            .map(|(value, _)| ParsedParameterUnit {
                value,
                offset: FrameRelative(i128::from(u64_from_index(prefix::LEN + shift))),
            }),
        flags,
        text_value: text.then(|| ParsedParameterUnit {
            value: text_value,
            offset: FrameRelative(i128::from(u64_from_index(source_kind_end + 4))),
        }),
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
    class_tag: crate::records::references::DesignClassTag,
    record_index: u32,
) -> Option<Result<ParsedDesignParameter, CodecError>> {
    if payload.get(comment_prefix::ZERO_RUN_11..comment_prefix::FAMILY_DISCRIMINATOR)
        != Some(&[0; 11])
    {
        return None;
    }
    let discriminator = View::u32_le_at(payload, comment_prefix::FAMILY_DISCRIMINATOR)?;
    let family_discriminator = crate::records::parameters::DesignParameterDiscriminator::try_from(
        u64::from(discriminator),
    )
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
    let flags = crate::records::parameters::DesignParameterFlags {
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
            (
                (!value.is_empty()).then(|| ParsedParameterUnit {
                    value,
                    offset: FrameRelative(i128::from(u64_from_index(first_at + 4))),
                }),
                end,
            )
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
        expression_offset: FrameRelative(i128::from(u64_from_index(expression_at + 4))),
        source_kind_offset: FrameRelative(i128::from(u64_from_index(source_kind_at + 4))),
        unit,
        name,
        name_offset: FrameRelative(i128::from(u64_from_index(name_at + 4))),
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
            crate::records::parameters::DesignParameterDiscriminator::try_from(u64::from(value))
                .is_ok()
        })
        && parameter_comment(payload, WIDE_DISCRIMINATED_SHIFT).is_some()
}

/// The LP-UTF16 comment of a discriminated parameter whose prefix starts
/// `shift` further zero bytes on, and the offset after it.
fn parameter_comment(payload: &[u8], shift: usize) -> Option<(String, usize)> {
    if *payload.get(prefix::RESERVED_26 + shift)? != prefix::RESERVED_26_VALUE {
        return None;
    }
    lp_utf16_bounded(payload, prefix::COMMENT_LENGTH + shift, 0..=4096)
}

/// Parse the class-287 owned parameter family, which a frame of each class
/// tag can store.
///
/// This family uses the compact-owned prefix. Its expression is followed by one
/// of the two fixed five-byte trailers.
fn parse_legacy_287_design_parameter(
    payload: &[u8],
    class_tag: crate::records::references::DesignClassTag,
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

/// Read a frame in the compact prefix with the null owner: a document
/// parameter or a feature parameter.
fn parse_compact_null_owner_design_parameter(
    payload: &[u8],
    class_tag: crate::records::references::DesignClassTag,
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

/// Five-byte expression trailers that a compact frame admits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactTrailers {
    /// Three zero bytes, the compact flag, and a zero byte.
    Feature,
    /// The feature trailer, or four zero bytes and the document flag `1`.
    FeatureOrDocument,
}

/// The remainder shared by the class-287 and compact null-owner forms: the
/// LP-UTF16 expression at `expression_at`, the five-byte expression trailer,
/// `source_kind`, the optional unit, the name, the f64 evaluated scalar, and
/// the twelve-byte parameter tail at the frame end.
fn compact_trailer_parameter(
    payload: &[u8],
    class_tag: crate::records::references::DesignClassTag,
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
    if !is_parameter_tail(payload.get(tail_start..)?)
        || source_kind.is_empty()
        || (document && !crate::records::parameters::is_document_source_kind(&source_kind))
    {
        return None;
    }
    Some(Ok(ParsedDesignParameter {
        class_tag,
        record_index,
        source_ordinal,
        source_kind,
        document: None,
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
        flags: crate::records::parameters::DesignParameterFlags::default(),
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

/// Design type of a parameter collection, which every parameter tail names.
const PARAMETER_TAIL_TYPE_GUID: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";

/// Records that the paired Design `MetaStream` registers for one `BulkStream`.
struct ParameterTailTargets {
    /// Records registered to the parameter-collection type.
    collections: HashSet<u64>,
    /// Records registered to every other type.
    others: HashSet<u64>,
}

impl ParameterTailTargets {
    /// Whether the type table of the stream registers no record `record`.
    fn registers_no(&self, record: u32) -> bool {
        let record = u64::from(record);
        let registered = [&self.collections, &self.others];
        registered.iter().any(|records| !records.is_empty())
            && registered.iter().all(|records| !records.contains(&record))
    }

    /// Whether `frame` is shaped as a parameter record by its parameter tail.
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
            let records = if ty
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(PARAMETER_TAIL_TYPE_GUID)
            {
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
        || tail[parameter_tail::ZERO_RUN_6..]
            .iter()
            .any(|byte| *byte != 0)
    {
        return None;
    }
    View::u32_le_at(tail, parameter_tail::COLLECTION_RECORD_INDEX).filter(|target| *target != 0)
}

/// Whether `tail` is exactly one twelve-byte parameter tail.
fn is_parameter_tail(tail: &[u8]) -> bool {
    tail.len() == parameter_tail::LEN && parameter_tail_collection(tail).is_some()
}

/// Byte length of the typed parameter tail: `u8 0` plus a typed local reference.
const TYPED_PARAMETER_TAIL_LEN: usize = 52;

/// Expression offset after an owner reference without an inline type GUID.
const PLAIN_OWNER_EXPRESSION_LENGTH: usize = typed::OWNER_MARKER + 11;

/// Expression trailer of a typed compact owned parameter.
const TYPED_OWNED_EXPRESSION_TRAILER: [u8; 5] = [0; 5];

/// Expression trailer of a typed compact document parameter.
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
    let mut cursor = start + 1;
    let reference = crate::bytes::take_reference(payload, &mut cursor)?;
    let (_, guid) = reference.local()?;
    (guid == Some(PARAMETER_TAIL_TYPE_GUID) && cursor == payload.len()).then_some(start)
}

/// Whether `payload` is shaped as a typed compact parameter frame: the
/// compact fifteen-byte zero run and the typed parameter tail.
pub(in crate::design) fn is_typed_parameter_frame(payload: &[u8]) -> bool {
    payload.get(typed::ZERO_RUN_15..typed::SOURCE_ORDINAL) == Some(&[0; 15])
        && typed_parameter_tail_start(payload).is_some()
}

/// Parse a frame that ends with the typed parameter tail in the typed compact
/// form, else in the typed legacy form.
fn parse_typed_design_parameter(
    payload: &[u8],
    class_tag: crate::records::references::DesignClassTag,
    record_index: u32,
) -> Result<Option<ParsedDesignParameter>, CodecError> {
    match parse_typed_compact_design_parameter(payload, class_tag.clone(), record_index)? {
        Some(compact) => Ok(Some(compact)),
        None => parse_typed_legacy_design_parameter(payload, class_tag, record_index),
    }
}

/// Parse the typed legacy parameter form: fourteen zero bytes, the source
/// ordinal, a typed owner reference, the expression and its five zero bytes,
/// the source kind, the unit token, the name, and the evaluated scalar that
/// ends where the typed parameter tail begins.
fn parse_typed_legacy_design_parameter(
    payload: &[u8],
    class_tag: crate::records::references::DesignClassTag,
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
            crate::bytes::typed_local_reference(payload, typed_legacy::OWNER_MARKER)?;
        let expression_at = typed_legacy::EXPRESSION_LENGTH;
        let (expression, expression_end) = parameter_text!(payload, expression_at, 1..=256);
        let trailer_end = expression_end.checked_add(TYPED_OWNED_EXPRESSION_TRAILER.len())?;
        if payload.get(expression_end..trailer_end) != Some(&TYPED_OWNED_EXPRESSION_TRAILER[..]) {
            return None;
        }
        let source_kind_at = trailer_end;
        let (source_kind, source_kind_end) = parameter_text!(payload, source_kind_at, 1..=256);
        if crate::records::parameters::is_document_source_kind(&source_kind) {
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
            expression_offset: FrameRelative(i128::from(u64_from_index(expression_at + 4))),
            source_kind_offset: FrameRelative(i128::from(u64_from_index(source_kind_at + 4))),
            unit: (!unit.is_empty()).then(|| ParsedParameterUnit {
                value: unit,
                offset: FrameRelative(i128::from(u64_from_index(unit_at + 4))),
            }),
            name,
            name_offset: FrameRelative(i128::from(u64_from_index(name_at + 4))),
            evaluated_value,
            evaluated_value_offset: FrameRelative(i128::from(u64_from_index(scalar_at))),
            comment: None,
            flags: crate::records::parameters::DesignParameterFlags::default(),
            text_value: None,
            trailer_flags: TrailerFlagNotes::default(),
            compact_null_owner: false,
            header_flag: false,
        }))
    })();
    parsed.transpose()
}

/// Parse the typed compact parameter form.
///
/// The owner field is a reference: a typed local reference for an owned
/// parameter or the null reference for a document parameter. The evaluated
/// scalar ends exactly where the typed parameter tail begins.
fn parse_typed_compact_design_parameter(
    payload: &[u8],
    class_tag: crate::records::references::DesignClassTag,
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
        let owner = crate::bytes::take_reference(payload, &mut cursor)?;
        let (owner_record_index, trailer) = match owner {
            crate::bytes::Reference::Null => (None, TYPED_DOCUMENT_EXPRESSION_TRAILER),
            crate::bytes::Reference::Local {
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
                let unit = first.map(|value| ParsedParameterUnit {
                    value,
                    offset: FrameRelative(i128::from(u64_from_index(source_kind_end + 4))),
                });
                (unit, name, first_end, name_end)
            }
        };
        let evaluated_value = View::f64_le_at(payload, name_end)?;
        // The null owner reference denotes a document parameter; an ownerless
        // feature input or dimension has no admitted typed form.
        if source_kind.is_empty()
            || owner_record_index.is_none()
                != crate::records::parameters::is_document_source_kind(&source_kind)
        {
            return None;
        }
        Some(Ok(ParsedDesignParameter {
            class_tag,
            record_index,
            source_ordinal,
            source_kind,
            document: None,
            owner_record_index,
            family_discriminator: None,
            discriminator_offset: 0,
            expression,
            expression_offset: FrameRelative(i128::from(u64_from_index(expression_at + 4))),
            source_kind_offset: FrameRelative(i128::from(u64_from_index(source_kind_at + 4))),
            unit,
            name,
            name_offset: FrameRelative(i128::from(u64_from_index(name_at + 4))),
            evaluated_value,
            evaluated_value_offset: FrameRelative(i128::from(u64_from_index(name_end))),
            comment: None,
            flags: crate::records::parameters::DesignParameterFlags::default(),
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
    class_tag: crate::records::references::DesignClassTag,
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
        if payload.get(expression_end..expression_end + 5)? != [0; 5] {
            return None;
        }
        let source_kind_at = expression_end + 5;
        let (source_kind, source_kind_end) = parameter_text!(payload, source_kind_at, 1..=256);
        let unit_at = source_kind_end;
        let (unit, unit_end) = parameter_text!(payload, unit_at, 1..=64);
        let name_at = unit_end;
        let (name, name_end) = parameter_text!(payload, name_at, 0..=256);
        let evaluated_value = View::f64_le_at(payload, name_end)?;
        if !is_parameter_tail(payload.get(name_end + 8..)?) || source_kind.is_empty() {
            return None;
        }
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
            expression_offset: FrameRelative(i128::from(u64_from_index(expression_at + 4))),
            source_kind_offset: FrameRelative(i128::from(u64_from_index(source_kind_at + 4))),
            unit: Some(ParsedParameterUnit {
                value: unit,
                offset: FrameRelative(i128::from(u64_from_index(unit_at + 4))),
            }),
            name,
            name_offset: FrameRelative(i128::from(u64_from_index(name_at + 4))),
            evaluated_value,
            evaluated_value_offset: FrameRelative(i128::from(u64_from_index(name_end))),
            comment: None,
            flags: crate::records::parameters::DesignParameterFlags::default(),
            text_value: None,
            trailer_flags: TrailerFlagNotes::default(),
            compact_null_owner: false,
            header_flag: false,
        }))
    })();
    parsed.transpose()
}

/// Whether a class tag admits the legacy owner grammar without scope or scalar
/// lanes.
/// Design type of every parameter-owner record.
pub(crate) const PARAMETER_OWNER_TYPE_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";

pub(crate) fn is_legacy_parameter_owner_68_class(class_tag: &str) -> bool {
    matches!(
        class_tag,
        "268" | "282" | "284" | "289" | "292" | "297" | "299" | "325" | "336"
    )
}

/// Whether a class tag admits the legacy owner grammar with repeated scope
/// references but without scalar or local-ordinal lanes.
pub(crate) fn is_legacy_parameter_owner_88_class(class_tag: &str) -> bool {
    matches!(class_tag, "284" | "282" | "336" | "325" | "297")
}

/// Decoded owner bindings and parameters with an unsupported owner frame.
#[derive(Debug, Default)]
pub(crate) struct DecodedParameterOwners {
    /// Owner frames that satisfy an admitted grammar.
    pub(crate) owners: Vec<DesignParameterOwner>,
    /// Native identities of parameters with an unsupported owner frame.
    pub(crate) unparsed: Vec<String>,
    /// Per-stream counts of owners whose compact trailer sets its final flag byte.
    pub(crate) trailer_flags: Vec<StreamParameterCount>,
}

/// The owner records that witness occurrence placement at geometry depth.
/// No sketch entity index or unrelated record headers are needed.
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

/// Decode the exact same-index-delimited owner frame for every owned Design
/// parameter. Retain an unsupported binding without an interpreted owner.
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
        let stream = crate::ids::native_scope(&entry.name);
        if streams.contains_key(&stream) {
            return Err(CodecError::Malformed(
                "F3D contains duplicate Design BulkStream identities".into(),
            ));
        }

        // Primary frames whose MetaStream type is the parameter-owner type.
        let owner_typed = super::meta::metadata_for_bulk_stream(scan, &entry.name)?
            .and_then(|meta| {
                super::meta::scan_design_primary_frames(scan, &entry.name, &meta)
                    .ok()
                    .map(|frames| {
                        frames
                            .iter()
                            .filter(|frame| {
                                frame
                                    .design_type
                                    .type_guid
                                    .as_str()
                                    .eq_ignore_ascii_case(PARAMETER_OWNER_TYPE_GUID)
                            })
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
    // Read standalone scalar owners through their registered scope type.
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
                return Err(malformed("does not link back to its referencing parameter"));
            }
            if flagged {
                if let Some((entry, _, _)) = streams.get(scope) {
                    *trailer_flag_counts.entry(entry.name.clone()).or_default() += 1;
                }
            }
            continue;
        }
        let Some(header) = headers_by_stream
            .get(scope)
            .and_then(|headers| headers.get(&owner_index))
            .copied()
        else {
            // A parameter can retain a source owner reference after Fusion has
            // omitted that owner's primary frame. Keep the parameter native;
            // projection reports the unresolved binding as a loss.
            continue;
        };
        let (entry, records, owner_typed) = streams
            .get(scope)
            .ok_or_else(|| malformed("has no containing Design BulkStream"))?;
        let bytes = scan.entry_bytes(&entry.name)?;
        let at = usize::try_from(header.byte_offset)
            .map_err(|_| malformed("primary header offset exceeds the platform address space"))?;
        if records.frames(owner_index).next().is_none() {
            // The lone record is the paired record of an omitted owner frame.
            continue;
        }
        let end = records
            .frames(owner_index)
            .find_map(|(start, end)| (start == at).then_some(end))
            .ok_or_else(|| malformed("has no following same-index paired header"))?;
        let frame = bytes
            .get(at..end)
            .ok_or_else(|| malformed("frame lies outside its Design BulkStream"))?;
        let evaluated = crate::records::identity::Located {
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
            return Err(malformed("does not link back to its referencing parameter"));
        }

        if trailer_flag {
            *trailer_flag_counts.entry(entry.name.clone()).or_default() += 1;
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

fn is_standalone_scalar_scope(data: &crate::records::entity_header::SegmentTypeData) -> bool {
    crate::records::feature::path_features::pipe::is_pipe(data)
        || super::scopes::parameter_scope::scan_kind(data.type_guid.as_str())
            == Some(crate::records::feature::scope::DesignFeatureKind::Thread)
}

/// Whether a Design stream registers a scope with standalone scalar owners.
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

/// Last local ordinal of a Thread scope's standalone scalar owner: the
/// scope stores its offset and its length.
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
    use crate::records::feature::path_features::pipe;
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
    let mut registrations = HashMap::<u64, usize>::new();
    for data in &meta.types {
        for id in data.entities.values() {
            *registrations.entry(*id).or_default() += 1;
        }
    }
    let unique = |id: u64| registrations.get(&id) == Some(&1);
    // Primary-frame count of each standalone scalar scope, and whether it is a Thread.
    let mut scope_frames = HashMap::<u64, (usize, bool)>::new();
    for frame in frames
        .iter()
        .filter(|frame| is_standalone_scalar_scope(frame.design_type) && unique(frame.entity_id))
    {
        let slot = scope_frames.entry(frame.entity_id).or_default();
        slot.0 += 1;
        slot.1 = !crate::records::feature::path_features::pipe::is_pipe(frame.design_type);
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

/// Byte offset measured from an indexed frame start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FrameRelative(pub(crate) i128);

impl FrameRelative {
    fn between(offset: u64, frame_start: u64) -> Self {
        Self(i128::from(offset) - i128::from(frame_start))
    }

    /// Convert this offset to a stream-absolute position.
    pub(super) fn absolute(self, frame_start: u64) -> Option<u64> {
        u64::try_from(i128::from(frame_start).checked_add(self.0)?).ok()
    }
}

/// Parameter owner parsed in frame-relative coordinates.
pub(crate) struct ParsedParameterOwner {
    pub(super) frame_length: u64,
    pub(super) class_tag: crate::records::references::DesignClassTag,
    pub(super) record_index: u32,
    pub(super) scope_record_index: u32,
    pub(super) local_ordinal: u32,
    pub(super) evaluated_value: FiniteReal,
    pub(super) evaluated_value_offset: FrameRelative,
    pub(super) parameter_record_index: u32,
    pub(super) owned_ordinal: u32,
    variant: Option<u8>,
    pub(super) companion_record_index: u32,
    /// Text of a text parameter's owner and the offset of its code units.
    text_value: Option<(String, FrameRelative)>,
    /// Whether the compact trailer before the companion reference stores
    /// `00 01` in place of `00 00`.
    pub(super) trailer_flag: bool,
}

impl ParsedParameterOwner {
    /// Locate this owner in its containing stream.
    pub(crate) fn into_record(
        self,
        stream: &str,
        frame_start: u64,
    ) -> Option<DesignParameterOwner> {
        let wire = crate::records::parameters::DesignParameterOwnerWire {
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
                crate::records::identity::RecordedValue {
                    value,
                    offset: offset.absolute(frame_start)?,
                },
            ),
            None => DesignParameterOwner::from_parts(wire),
        }
        .ok()
    }
}

pub(crate) fn parse_parameter_owner(frame: &[u8]) -> Option<ParsedParameterOwner> {
    parse_parameter_owner_with(frame, OwnerReferenceForm::Plain, OwnerScalar::Numeric).or_else(
        || parse_parameter_owner_with(frame, OwnerReferenceForm::Typed, OwnerScalar::Numeric),
    )
}

/// Parse the owner of a text parameter, whose scalar envelope is `00` +
/// LP-UTF16 `text` and whose evaluated scalar is the parameter's.
fn parse_text_parameter_owner(
    frame: &[u8],
    text: &str,
    evaluated: crate::records::identity::Located<f64>,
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

/// Scalar envelope that an ordinary parameter-owner frame stores.
#[derive(Clone, Copy)]
enum OwnerScalar<'a> {
    /// One of the numeric envelopes.
    Numeric,
    /// `00` + LP-UTF16 `text`. The text and its length select this envelope:
    /// a two-code-unit text has the length of `00 + f64`.
    Text {
        text: &'a str,
        evaluated: crate::records::identity::Located<f64>,
        frame_start: u64,
    },
}

/// Same-segment reference spelling inside an ordinary parameter-owner frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnerReferenceForm {
    /// `01 + u64 target + 00 00`: eleven bytes.
    Plain,
    /// `01 + u64 target + LP-ASCII 36 type GUID + 00 00`: 51 bytes.
    Typed,
}

impl OwnerReferenceForm {
    /// Byte width of one non-null local reference in this spelling.
    const fn width(self) -> usize {
        match self {
            Self::Plain => 11,
            Self::Typed => 51,
        }
    }

    /// The u32 target of the local reference that occupies exactly
    /// `frame[at..at + width]`.
    fn target_at(self, frame: &[u8], at: usize) -> Option<u32> {
        let mut cursor = at;
        let reference = crate::bytes::take_reference(frame, &mut cursor)?;
        let (target, guid) = reference.local()?;
        let typed = guid.is_some();
        (cursor == at.checked_add(self.width())? && typed == (self == Self::Typed))
            .then(|| u32::try_from(target).ok())
            .flatten()
    }
}

// The plain spelling reproduces the fixed owner-prefix table: the scope
// reference's u32 target and six-byte high-half-and-flags run, then the local
// ordinal and the scalar envelope.
const _: () = {
    assert!(owner_prefix::SCOPE_RECORD_INDEX == owner_prefix::SCOPE_MARKER + 1);
    assert!(owner_prefix::ZERO_RUN_6 == owner_prefix::SCOPE_RECORD_INDEX + 4);
    assert!(
        owner_prefix::LOCAL_ORDINAL
            == owner_prefix::SCOPE_MARKER + OwnerReferenceForm::Plain.width()
    );
    assert!(owner_prefix::LEN == owner_prefix::LOCAL_ORDINAL + 4);
};

/// Parse the ordinary parameter-owner grammar with one reference spelling.
///
/// Every reference field has the same width within one frame, so the fixed
/// suffix is parsed backward from the exact paired-header boundary.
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
    let local_ordinal_offset = owner_prefix::SCOPE_MARKER + width;
    let scalar_start = local_ordinal_offset + 4;

    // Parse the fixed suffix backward from the exact paired-header boundary.
    // This prevents a valid shorter prefix from being accepted as the record.
    let final_scope_marker = frame.len().checked_sub(width)?;
    let companion_marker = final_scope_marker.checked_sub(width + 1)?;
    if form.target_at(frame, final_scope_marker) != Some(scope_record_index)
        || frame.get(companion_marker + width) != Some(&0)
    {
        return None;
    }
    let companion_record_index = form.target_at(frame, companion_marker)?;

    let repeated_scope = |at: usize| form.target_at(frame, at) == Some(scope_record_index);
    let without_variant = companion_marker.checked_sub(width + 2).and_then(|at| {
        (repeated_scope(at) && frame.get(at + width..companion_marker) == Some(&[0; 2]))
            .then_some((at, None))
    });
    let with_variant = companion_marker.checked_sub(width + 3).and_then(|at| {
        let variant = *frame.get(at + width + 1)?;
        (repeated_scope(at)
            && frame.get(at + width) == Some(&1)
            && variant <= 1
            && frame.get(at + width + 2).is_some_and(|flag| *flag <= 1))
        .then_some((at, Some(variant)))
    });
    let with_compact_variant = companion_marker.checked_sub(width + 2).and_then(|at| {
        let variant = *frame.get(at + width + 1)?;
        (repeated_scope(at) && frame.get(at + width) == Some(&1) && variant <= 1)
            .then_some((at, Some(variant)))
    });
    let with_flagged_trailer = companion_marker.checked_sub(width + 2).and_then(|at| {
        (repeated_scope(at) && frame.get(at + width..companion_marker) == Some(&[0, 1]))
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
    if frame.get(owned_ordinal_offset + 4..repeated_scope_marker) != Some(&[0; 4]) {
        return None;
    }
    let parameter_record_index = form.target_at(frame, parameter_marker)?;

    let scalar = frame.get(scalar_start..parameter_marker)?;
    let (evaluated_value, evaluated_value_offset, text_value) = match expected_scalar {
        OwnerScalar::Numeric => {
            let (value, offset) = match scalar.len() {
                9 if scalar.first() == Some(&0) => {
                    (View::f64_le_at(frame, scalar_start + 1)?, scalar_start + 1)
                }
                6 if matches!(scalar.get(..2), Some([0, 0 | 1])) => (
                    f64::from(View::u32_le_at(frame, scalar_start + 2)?),
                    scalar_start + 2,
                ),
                5 if scalar.first() == Some(&0) && variant.is_none() => (
                    f64::from(View::u32_le_at(frame, scalar_start + 1)?),
                    scalar_start + 1,
                ),
                13 if scalar.first() == Some(&1) && scalar.get(1..5) == Some(&[0; 4]) => {
                    (View::f64_le_at(frame, scalar_start + 5)?, scalar_start + 5)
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
            let (stored, end) = lp_utf16_bounded(frame, scalar_start + 1, 0..=4096)?;
            if scalar.first() != Some(&0) || end != parameter_marker || stored != text {
                return None;
            }
            (
                evaluated.value,
                FrameRelative::between(evaluated.offset, frame_start),
                Some((
                    stored,
                    FrameRelative(i128::from(u64_from_index(scalar_start + 5))),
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

/// Parse the legacy owner envelope whose scope and scalar lanes are absent.
///
/// The class admission is intentional. A short frame is not enough to select
/// this grammar because older class tags also occur on modern owner records.
#[cfg(test)]
fn parse_legacy_parameter_owner_68(
    frame: &[u8],
    evaluated: crate::records::identity::Located<f64>,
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
    evaluated: crate::records::identity::Located<f64>,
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
        evaluated_value_offset: FrameRelative::between(evaluated.offset, frame_start),
        parameter_record_index,
        owned_ordinal: View::u32_le_at(frame, legacy_owner_68::OWNED_ORDINAL)?,
        variant: None,
        companion_record_index,
        text_value: None,
        trailer_flag: false,
    })
}

/// Parse the legacy owner envelope whose scope is repeated in the suffix but
/// whose scalar and local-ordinal lanes are absent.
#[cfg(test)]
fn parse_legacy_parameter_owner_88(
    frame: &[u8],
    evaluated: crate::records::identity::Located<f64>,
    frame_start: u64,
) -> Option<ParsedParameterOwner> {
    parse_admitted_legacy_parameter_owner_88(frame, evaluated, frame_start, false)
}

/// The legacy 88-byte owner grammar, admitted when the frame has the
/// parameter-owner type (`owner_typed`) or one of the listed class tags.
fn parse_admitted_legacy_parameter_owner_88(
    frame: &[u8],
    evaluated: crate::records::identity::Located<f64>,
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
        evaluated_value_offset: FrameRelative::between(evaluated.offset, frame_start),
        parameter_record_index,
        owned_ordinal: View::u32_le_at(frame, legacy_owner_88::OWNED_ORDINAL)?,
        variant: None,
        companion_record_index,
        text_value: None,
        trailer_flag: false,
    })
}

/// Decode the fixed prefix of every indexed record paired with a parameter
/// owner. Record-specific payload after the prefix is decoded independently.
pub(crate) fn decode_parameter_companions(
    scan: &ContainerScan,
    owners: &[DesignParameterOwner],
    headers: &[DesignRecordHeader],
) -> Result<Vec<DesignParameterCompanion>, CodecError> {
    let mut headers_by_record = HashMap::new();
    for header in headers {
        let Some(stream) = native_stream(&header.id) else {
            continue;
        };
        let key = (stream, header.record_index);
        headers_by_record.insert(key, header);
    }
    let mut out = Vec::new();
    for owner in owners {
        let Some(scope) = native_stream(owner.id()) else {
            continue;
        };
        let Some(header) = headers_by_record.get(&(scope, owner.companion_record_index())) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, scope)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let at = usize::try_from(header.byte_offset).ok();
        let Some(parsed) = at
            .and_then(|at| bytes.get(at..))
            .and_then(parse_parameter_companion)
        else {
            continue;
        };
        if parsed.record_index != owner.companion_record_index()
            || parsed.owner_record_index != owner.record_index()
        {
            continue;
        }
        let Some(companion) = parsed.into_record(&entry.name, header.byte_offset) else {
            continue;
        };

        out.push(companion);
    }
    out.sort_by(|a, b| a.id().cmp(b.id()));
    Ok(out)
}

/// Parameter companion prefix parsed in frame-relative coordinates.
struct ParsedParameterCompanion {
    class_tag: crate::records::references::DesignClassTag,
    record_index: u32,
    owner_record_index: u32,
    timestamp_micros: std::num::NonZeroU64,
    timestamp_micros_offset: FrameRelative,
}

impl ParsedParameterCompanion {
    /// Locate this companion prefix in its containing stream. The owned payload
    /// extent and recipes are bound afterward by
    /// `bind_parameter_companion_payloads`.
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

/// Parse the companion prefix at the start of `frame` in either reference
/// spelling.
fn parse_parameter_companion(frame: &[u8]) -> Option<ParsedParameterCompanion> {
    parse_plain_parameter_companion(frame.get(..companion_prefix::LEN)?)
        .or_else(|| parse_typed_parameter_companion(frame.get(..typed_companion::LEN)?))
}

/// Parse the typed-reference companion prefix: the indexed header, twenty
/// zero bytes, a typed owner reference, the nonzero timestamp, and eight
/// zero bytes.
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
    let owner_record_index =
        crate::bytes::typed_local_reference_target(prefix, typed_companion::OWNER_REFERENCE)?;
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

/// Records a companion payload is resolved against.
pub(crate) struct ParameterCompanionInputs<'a, S: std::hash::BuildHasher> {
    /// Indexed parameter records.
    pub(crate) parameters: &'a [DesignParameter],
    /// Parameter owner frames.
    pub(crate) owners: &'a [DesignParameterOwner],
    /// Parameter scope records.
    pub(crate) scopes: &'a [DesignParameterScope],
    /// Design entity headers.
    pub(crate) entities: &'a [DesignEntityHeader],
    /// Indexed Design record headers.
    pub(crate) headers: &'a [DesignRecordHeader],
    /// Construction recipes.
    pub(crate) recipes: &'a [ConstructionRecipe],
    /// Byte length of each Design `BulkStream`, by scope.
    pub(crate) stream_lengths: &'a HashMap<String, usize, S>,
}

/// Bind each companion to its exact owned byte interval and the construction
/// recipes nested in that interval. A companion whose payload cannot be
/// resolved is returned unbound.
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

/// End the payload of each companion at its first Position scope without
/// ordered references when none of `followers`, the id and the byte offset of
/// each construction recipe and typed dimension frame, starts between that
/// scope and the end of the payload.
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

/// The number of bound companions of each stream scope whose payload holds a
/// parameter (f3d-open-items.md DR-4322).
pub(crate) fn companions_past_a_parameter(
    companions: &[DesignParameterCompanion],
    bounds: &CompanionBounds<'_>,
) -> std::collections::BTreeMap<String, usize> {
    companions_past(companions, |stream, payload| {
        bounds.passes_a_parameter(stream, payload)
    })
}

/// The number of bound companions of each stream scope whose payload holds a
/// Position scope without ordered references (f3d-open-items.md DR-4471).
pub(crate) fn companions_past_a_position(
    companions: &[DesignParameterCompanion],
    bounds: &CompanionBounds<'_>,
) -> std::collections::BTreeMap<String, usize> {
    companions_past(companions, |stream, payload| {
        bounds.first_position(stream, payload).is_some()
    })
}

fn companions_past(
    companions: &[DesignParameterCompanion],
    passes: impl Fn(&str, std::ops::Range<u64>) -> bool,
) -> std::collections::BTreeMap<String, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for companion in companions {
        let (Some(stream), Some(payload)) =
            (native_stream(companion.id()), payload_interval(companion))
        else {
            continue;
        };
        if passes(stream, payload) {
            *counts.entry(stream.to_owned()).or_insert(0) += 1;
        }
    }
    counts
}

fn payload_interval(companion: &DesignParameterCompanion) -> Option<std::ops::Range<u64>> {
    let payload = companion.payload()?;
    let start = payload.byte_offset();
    Some(start..start.checked_add(payload.byte_length())?)
}

/// The entity headers, scope preambles and construction recipes that cut and
/// fill a companion's interval, indexed by stream.
struct CompanionOwnedRecords<'a> {
    /// Entity headers of each stream as (byte offset, entity suffix), sorted
    /// by offset.
    entities: HashMap<&'a str, Vec<(u64, u64)>>,
    /// The greatest byte offset of a scope bound to a sketch entity, by
    /// stream and entity suffix.
    last_sketch_scope: HashMap<(&'a str, u64), u64>,
    /// Construction recipes of each stream in a stable sort by offset.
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

    /// The offset of the first entity header of `stream` in `start..end`
    /// whose sketch entity binds a scope at or after `end`.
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

    /// The recipes of `stream` that start in `start..end`, by offset.
    fn recipes(&self, stream: &str, start: u64, end: u64) -> &[&'a ConstructionRecipe] {
        let Some(rows) = self.recipes.get(stream) else {
            return &[];
        };
        let first = rows.partition_point(|recipe| recipe.byte_offset < start);
        let last = rows.partition_point(|recipe| recipe.byte_offset < end);
        rows.get(first..last).unwrap_or_default()
    }
}

/// Resolve the byte interval and nested recipes one companion owns.
fn companion_payload<S: std::hash::BuildHasher>(
    companion: &DesignParameterCompanion,
    stream_lengths: &HashMap<String, usize, S>,
    bounds: &CompanionBounds<'_>,
    owned: &CompanionOwnedRecords<'_>,
) -> Option<crate::records::parameters::DesignCompanionPayload> {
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
    let byte_length = u64::try_from(end - start).ok()?;
    let owned_ids = owned
        .recipes(stream, u64_from_index(start), u64_from_index(end))
        .iter()
        .map(|recipe| recipe.id.clone())
        .collect();
    Some(crate::records::parameters::DesignCompanionPayload::new(
        byte_offset,
        byte_length,
        owned_ids,
    ))
}

#[cfg(test)]
mod tests;
