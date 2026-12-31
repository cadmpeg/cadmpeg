// SPDX-License-Identifier: Apache-2.0
//! Frame NX object-model entities using external boundary and identity arrays.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod journal_group;
pub(crate) mod scan;
pub(crate) mod state_journal;
use cadmpeg_core::bytes::take_at;
use cadmpeg_core::text::is_decimal_digits;
use journal_group::JournalGroup;
pub(crate) mod state_counter;
use state_counter::StateCounterMap;
pub(crate) mod column_row;
pub(crate) mod compact_lane;
pub(crate) mod reference_value;
use reference_value::{DirectReference, LocatedReference, RecordReference, Tagged28};

pub(crate) mod csys_descriptor;
pub(crate) mod datum_csys;
pub(crate) mod datum_index;
pub(crate) mod datum_plane_header;
pub(crate) mod draft_identity;
pub(crate) mod draft_leading;
pub(crate) mod draft_references;
pub(crate) mod draft_terminal;
pub(crate) mod header_references;
pub(crate) mod operation_record;
pub(crate) mod plane_descriptor;
pub(crate) mod reference_index;
pub(crate) mod sketch_references;
use header_references::{HeaderReferences, OperationHeader};
use operation_record::{OperationBodyInput, OperationPayload, OperationRecord};
use sketch_references::SketchReferenceField;
pub(crate) mod block_construction;
pub(crate) mod body_write;
pub(crate) mod boolean_bodies;
pub(crate) mod common_frame;
mod core_reader;
pub(crate) mod direct_reference;
pub(crate) mod edge_picks;
mod extrude_labels;
pub(crate) mod feature_constructions;
pub(crate) mod linked_face;
pub(crate) mod model_objects;
pub(crate) mod move_face;
pub(crate) mod operation_chain;
pub(crate) mod operation_core;
pub(crate) mod operation_state;
pub(crate) mod pattern_members;
pub(crate) mod sketch_constraints;
pub(crate) mod sketch_frames;
use body_write::{BodyWriteFrame, BodyWriteIndex};
use common_frame::{CommonFrame, CommonFramePrefix, CommonFrameSuffix, TerminalFrame};
pub(crate) mod instances;
pub(crate) mod named_target;
use reference_index::ReferenceIndexToken;
pub(crate) mod control_word;
use control_word::ControlWord24;

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU8;
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::printable::PrintableString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;

pub(crate) mod compact;
pub(crate) mod rmfastload;
use compact::{CompactIndexAtom, LocatedCompactIndex, NullableCompactIndex};
pub(crate) mod color;
use color::{ColorComponent, PaletteIndex, BACKGROUND_NAME, PALETTE_SIZE};
use registry::registry_token_at;
pub(crate) mod body_scalar_triple;
pub(crate) mod branch_items;
pub(crate) mod discriminators;
pub(crate) mod enlarge;
pub(crate) mod extract_face;
pub(crate) mod extrude_32;
pub(crate) mod extrude_profile;
pub(crate) mod simple_hole_references;
pub(crate) mod studio_references;
pub(crate) mod surface_branches;
pub(crate) mod surface_envelope;
pub(crate) mod symbolic_thread;
use branch_items::BranchItems;
pub(crate) mod binary64_pair;
pub(crate) mod name_field;
pub(crate) mod parameter_name;
pub(crate) mod scalar_pair;
use scalar_pair::{DatumPairForm, SketchPairForm};
pub(crate) mod scalar_run;
use scalar_run::{FramedScalarRun, ScalarFrame};
pub(crate) mod sketch_scalar;
use sketch_scalar::{SketchMixedScalars, SketchScalarLaneForm, SketchScaledAtom};
pub(crate) mod fixed;
use discriminators::ConstructionBinary64Frame;
use fixed::Q155;
pub(crate) mod state_index;
pub(crate) mod state_slot_lane;
pub(crate) mod state_slots;
pub(crate) mod state_status;
pub(crate) mod state_table;
pub(crate) mod state_tagged_value;
use state_table::OperationStateStatusTable;
mod state_block;
use state_block::{operation_state_block_before_boundary, OperationStateBlock};
pub(crate) mod roll_forward;
pub(crate) mod state_link;
use roll_forward::{
    operation_state_group_at, operation_state_group_end_at, OperationStateGroupTable,
};
pub(crate) mod state_group;
use number_token::read_index;
use state_index::{NumberToken, ShortToken};
mod state_message_text;
use cadmpeg_core::nonempty::NonEmpty;
pub(crate) mod state_message;
use state_message::OperationStateMessage;
use state_tagged_value::StateTaggedValue;
pub(crate) mod counted_pattern_references;
pub(crate) mod delete_references;
pub(crate) mod fset_indices;
pub(crate) mod fset_references;
pub(crate) mod pattern;
pub(crate) mod pattern_references;
pub(crate) mod projected_references;
use pattern::{
    LocatedPatternInstance, PatternAtom, PatternInstance, PatternRow, PatternRows, PatternTerminal,
    PatternValue, PatternWide, PatternWideValues,
};
pub(crate) mod number_token;
pub(crate) mod scalar;
pub(crate) mod swp104_state;
use scalar::{
    LocatedBinary64, PayloadScalarAtom, RepeatedScalar, ShiftedBinary32, ShiftedBinary64,
    ShiftedScalar,
};
pub(crate) mod thru_curve_branches;
pub(crate) mod thru_curve_controls;
pub(crate) mod thru_curve_endings;
pub(crate) mod thru_curve_state;
use discriminators::DraftBinary32Branch;
use swp104_state::Swp104StateLane;
pub(crate) mod audit;
pub(crate) mod cache;
pub(crate) mod product;
pub(crate) mod registry;
use audit::{AuditRecord, AuditTrailRow};
pub(crate) mod control_leading_value;
use control_leading_value::ControlLeadingValue;
use product::{ProductRecord, ProductRecordForm, ProductText};
mod index_table;
use index_table::{DescendingU32Edges, FixedIndex, OffsetIndex};
use parameter_name::ParameterName;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EntityRecord<'a> {
    pub(crate) offset: usize,
    pub(crate) bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FixedEntityRecord<'a> {
    pub(crate) object_id: (u32, u64),
    pub(crate) offset: usize,
    pub(crate) bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IndexedStore<'a> {
    Fixed {
        records: Arc<[FixedEntityRecord<'a>]>,
    },
    OffsetOnly {
        control: EntityRecord<'a>,
        column_storage: &'a [u8],
        records: Arc<[EntityRecord<'a>]>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeDefinition<'a> {
    pub(crate) offset: usize,
    pub(crate) name: &'a str,
    pub(crate) registry_tail: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldDefinition<'a> {
    pub(crate) offset: usize,
    pub(crate) name: &'a str,
    pub(crate) registry_tail: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StringValue<'a> {
    pub(crate) offset: usize,
    pub(crate) value: PrintableString<&'a str>,
}

/// One canonical UUID in the compact NX OM string frame `03 26, text, 00`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UuidStringValue<'a> {
    pub(crate) offset: usize,
    /// Canonical lowercase UUID text.
    pub(crate) value: crate::canonical_uuid::CanonicalUuid<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfacePayloadString<'a> {
    pub(crate) offset: usize,
    pub(crate) value: crate::payload_text::PayloadText<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoreVersion<'a> {
    pub(crate) offset: usize,
    pub(crate) value: ProductText<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordAreaHeader<'a> {
    pub(crate) offset: usize,
    /// Three little-endian control words preceding the product record.
    pub(crate) control_words: [u32; 3],
    pub(crate) product: StoreVersion<'a>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ColorTableDefinition<'a> {
    pub(crate) name: &'a str,
    pub(crate) components: [(ColorComponent, usize); 3],
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ColorTable<'a> {
    pub(crate) offset: usize,
    pub(crate) background: [(ColorComponent, usize); 3],
    pub(crate) definitions: [ColorTableDefinition<'a>; PALETTE_SIZE],
}

impl ColorTable<'_> {
    /// The opaque neutral color of one index.
    pub(crate) fn color(&self, index: PaletteIndex) -> Option<Color> {
        let definition = self
            .definitions
            .get(usize::from(index.value()).checked_sub(1)?)?;
        let [red, green, blue] = definition
            .components
            .map(|(component, _)| f64::from(component.value()));
        Color::new(red, green, blue, 1.0)
    }
}

pub(crate) fn checked_relocate(base: u64, offset: usize) -> Option<u64> {
    base.checked_add(cadmpeg_core::decode::u64_from_index(offset))
}

pub(super) fn read_fixed_array<T, const N: usize>(
    bytes: &[u8],
    at: &mut usize,
    mut read_one: impl FnMut(&[u8], usize) -> Option<(T, usize)>,
) -> Option<[T; N]> {
    let mut out = Vec::with_capacity(N);
    for _ in 0..N {
        let (value, width) = read_one(bytes, *at)?;
        *at = at.checked_add(width)?;
        out.push(value);
    }
    out.try_into().ok()
}

pub(crate) fn check_wire<T>(
    token: Option<T>,
    matches: impl FnOnce(&T) -> bool,
    parse_err: &'static str,
    mismatch_err: &'static str,
) -> Result<T, &'static str> {
    let token = token.ok_or(parse_err)?;
    matches(&token).then_some(token).ok_or(mismatch_err)
}

fn color_components(bytes: &[u8], at: &mut usize) -> Option<[(ColorComponent, usize); 3]> {
    read_fixed_array(bytes, at, |bytes, offset| {
        let component = ColorComponent::read(bytes.get(offset..)?)?;
        let width = component.raw().len();
        Some(((component, offset), width))
    })
}

fn color_name_frame(bytes: &[u8], offset: usize) -> Option<(&str, usize)> {
    let byte_len = usize::from(bytes.get(offset).copied()?);
    if byte_len < 2 {
        return None;
    }
    let end = offset.checked_add(byte_len)?;
    let text = bytes.get(offset.checked_add(1)?..end)?.strip_suffix(&[0])?;
    if text.is_empty()
        || !text
            .iter()
            .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        return None;
    }
    Some((std::str::from_utf8(text).ok()?, byte_len))
}

/// The start of the name roster: a counted list whose first entry is the
/// background name.
const COLOR_NAME_ROSTER: &[u8] = &[0x02, 0x80, 0xd9, 0x01];
/// The fixed bytes of the palette record, through its entry count of 217.
const COLOR_TABLE_ENTRIES: &[u8] = &[0x00, 0xc0, 0x13, 0x0a, 0xc6, 0x01, 0x80, 0xd9];
const COLOR_TABLE_ENTRY_COUNT: usize = PALETTE_SIZE + 1;

/// The name rosters of one section, in order. No name holds the first byte of
/// a roster, so reading them all takes one pass.
struct ColorNameRosters<'a>(Vec<(usize, Option<Vec<&'a str>>)>);

impl<'a> ColorNameRosters<'a> {
    fn read(bytes: &'a [u8]) -> Self {
        Self(
            memchr::memmem::find_iter(bytes, COLOR_NAME_ROSTER)
                .map(|start| {
                    let names = (|| {
                        let mut at = start.checked_add(COLOR_NAME_ROSTER.len())?;
                        (0..COLOR_TABLE_ENTRY_COUNT)
                            .map(|_| {
                                let (name, width) = color_name_frame(bytes, at)?;
                                at = at.checked_add(width)?;
                                Some(name)
                            })
                            .collect()
                    })();
                    (start, names)
                })
                .collect(),
        )
    }

    /// The name of entry `ordinal` in the last roster before `offset`.
    fn name(&self, offset: usize, ordinal: usize) -> Option<&'a str> {
        let last = self
            .0
            .partition_point(|(start, _)| *start < offset)
            .checked_sub(1)?;
        self.0.get(last)?.1.as_ref()?.get(ordinal).copied()
    }
}

/// The palette whose entries start at `first`.
fn color_table_at<'a>(
    bytes: &'a [u8],
    rosters: &ColorNameRosters<'a>,
    first: usize,
    reversed: bool,
) -> Option<ColorTable<'a>> {
    let mut at = first;
    let class_width = registry_token_at(bytes, at)?.width();
    let class = bytes.get(at..at.checked_add(class_width)?)?;
    let mut entry = |ordinal: usize| {
        let offset = at;
        if take_at(bytes, &mut at, class.len())? != class {
            return None;
        }
        let components = color_components(bytes, &mut at)?;
        let name = match bytes.get(at)? {
            // The name is in the entry.
            0x03 if !reversed => {
                let name_at = at.checked_add(1)?;
                let (name, width) = color_name_frame(bytes, name_at)?;
                at = name_at.checked_add(width)?;
                name
            }
            // The entry names its roster entry.
            0x05 => {
                let token_at = at.checked_add(1)?;
                let token = registry_token_at(bytes, token_at)?;
                let index = usize::try_from(token.value()).ok()?.checked_sub(1)?;
                let expected = if reversed {
                    PALETTE_SIZE.checked_sub(ordinal)?
                } else {
                    ordinal
                };
                if index != expected {
                    return None;
                }
                at = token_at.checked_add(token.width())?;
                rosters.name(first, index)?
            }
            _ => return None,
        };
        if bytes.get(at) != Some(&0x01) {
            return None;
        }
        at = at.checked_add(1)?;
        Some(ColorTableDefinition {
            name,
            components,
            offset,
        })
    };
    let background = entry(0).filter(|entry| entry.name == BACKGROUND_NAME)?;
    let definitions = (1..COLOR_TABLE_ENTRY_COUNT)
        .map(entry)
        .collect::<Option<Vec<_>>>()?;
    Some(ColorTable {
        offset: background.offset,
        background: background.components,
        definitions: definitions.try_into().ok()?,
    })
}

pub(crate) fn color_tables_with_reverse(
    bytes: &[u8],
    include_reversed: bool,
) -> Vec<ColorTable<'_>> {
    let mut anchors = memchr::memmem::find_iter(bytes, COLOR_TABLE_ENTRIES).peekable();
    if anchors.peek().is_none() {
        return Vec::new();
    }
    let rosters = ColorNameRosters::read(bytes);
    let mut tables = Vec::new();
    for start in anchors {
        let Some(first) = start.checked_add(COLOR_TABLE_ENTRIES.len()) else {
            continue;
        };
        if let Some(table) = color_table_at(bytes, &rosters, first, false) {
            tables.push(table);
        }
        if include_reversed {
            if let Some(table) = color_table_at(bytes, &rosters, first, true) {
                tables.push(table);
            }
        }
    }
    if include_reversed {
        tables.sort_by_key(|table| table.offset);
    }
    tables
}

#[cfg(test)]
pub(crate) fn color_tables(bytes: &[u8]) -> Vec<ColorTable<'_>> {
    color_tables_with_reverse(bytes, false)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ConstructionPayloadScalarField {
    pub(crate) offset: usize,
    pub(crate) field_code: u8,
    pub(crate) scalar: ShiftedBinary64,
}

const SHIFTED_BINARY64_SCALAR_FRAME_LEN: usize = 13;

pub(crate) fn construction_payload_scalar_fields(
    bytes: &[u8],
) -> Vec<ConstructionPayloadScalarField> {
    construction_payload_scalar_fields_from(bytes, 0)
}

fn construction_payload_scalar_fields_from(
    bytes: &[u8],
    from: usize,
) -> Vec<ConstructionPayloadScalarField> {
    let mut fields = Vec::new();
    let Some(last) = bytes.len().checked_sub(12) else {
        return fields;
    };
    for start in from..last {
        let Some(prefix_end) = start.checked_add(3) else {
            break;
        };
        let Some(code_at) = start.checked_add(3) else {
            break;
        };
        let Some(zero_at) = start.checked_add(4) else {
            break;
        };
        let Some(scalar_start) = start.checked_add(5) else {
            break;
        };
        let Some(scalar_end) = start.checked_add(SHIFTED_BINARY64_SCALAR_FRAME_LEN) else {
            break;
        };
        if bytes.get(start..prefix_end) != Some(b"PYf") || bytes.get(zero_at) != Some(&0x00) {
            continue;
        }
        let Some(scalar) = bytes
            .get(scalar_start..scalar_end)
            .and_then(ShiftedBinary64::read)
        else {
            continue;
        };
        let Some(&field_code) = bytes.get(code_at) else {
            continue;
        };
        fields.push(ConstructionPayloadScalarField {
            offset: start,
            field_code,
            scalar,
        });
    }
    fields
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OffsetStoreNamedPoint {
    pub(crate) name: String,
    pub(crate) values: [LocatedBinary64; 2],
    pub(crate) block_count: usize,
}

/// A typed name is `0x66`, a 1- or 2-byte index, `0x03`, a length, at most 253
/// graphic bytes, and a NUL. A frame that long can start this many bytes before
/// the next block and still finish inside it. A scalar frame is 13 bytes.
const NAMED_POINT_JOIN_OVERLAP: usize = 1 + 2 + 1 + 1 + 253 + 1 - 1;

pub(crate) fn offset_store_named_point<'a>(
    blocks: impl IntoIterator<Item = &'a [u8]>,
) -> Option<OffsetStoreNamedPoint> {
    let mut bytes = Vec::new();
    // Names own their text. `bytes` grows, and a reallocation would invalidate a borrow of it.
    let mut names: Vec<name_field::NameField<String, usize, ()>> = Vec::new();
    let mut scalars = Vec::new();
    let mut candidate = None;
    for (block_ordinal, block) in blocks.into_iter().enumerate() {
        if !bytes.is_empty()
            && name_field::scan(block)
                .first()
                .is_some_and(|name| name.code().is_none())
        {
            return candidate;
        }
        let old_len = bytes.len();
        let from = if let Some(start) = old_len.checked_sub(NAMED_POINT_JOIN_OVERLAP) {
            names.retain(|name| name.offset() < start);
            scalars.retain(|scalar: &ConstructionPayloadScalarField| scalar.offset < start);
            start
        } else {
            names.clear();
            scalars.clear();
            0
        };
        bytes.extend_from_slice(block);
        names.extend(
            name_field::scan_from(&bytes, from)
                .into_iter()
                .map(name_field::NameField::into_owned),
        );
        scalars.extend(construction_payload_scalar_fields_from(&bytes, from));
        let name = names.first()?;
        if name.code().is_some() || parse_positive_decimal_suffix(name.value(), "Point").is_none() {
            return None;
        }
        let next_name = names
            .iter()
            .find(|next| next.code().is_some() && next.offset() > name.offset());
        let interval_end = next_name.map_or(bytes.len(), name_field::NameField::offset);
        let mut matched = scalars.iter().filter(|scalar| {
            scalar.offset > name.offset()
                && scalar
                    .offset
                    .checked_add(SHIFTED_BINARY64_SCALAR_FRAME_LEN)
                    .is_some_and(|end| end <= interval_end)
        });
        match (matched.next(), matched.next(), matched.next()) {
            (Some(first_scalar), Some(second_scalar), None) => {
                if candidate.is_none() {
                    candidate = Some(OffsetStoreNamedPoint {
                        name: name.value().to_owned(),
                        values: [*first_scalar, *second_scalar].map(|field| LocatedBinary64 {
                            scalar: field.scalar,
                            offset: field.offset,
                        }),
                        block_count: block_ordinal.checked_add(1)?,
                    });
                }
            }
            (None, _, _) | (Some(_), None, _) => {}
            _ => return None,
        }
        if next_name.is_some() {
            return candidate;
        }
    }
    candidate
}

pub(crate) fn parse_positive_decimal_suffix(value: &str, prefix: &str) -> Option<u32> {
    let suffix = value.strip_prefix(prefix)?;
    if !is_decimal_digits(suffix) {
        return None;
    }
    let ordinal = suffix.parse::<u32>().ok()?;
    (ordinal != 0).then_some(ordinal)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExpressionUnit {
    Millimeter,
    Inch,
    Degree,
    Native(String),
}

#[must_use]
pub(crate) fn unit_for(token: &str) -> Option<ExpressionUnit> {
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return None;
    }
    Some(match token {
        "mm" => ExpressionUnit::Millimeter,
        "in" => ExpressionUnit::Inch,
        "degrees" => ExpressionUnit::Degree,
        token => ExpressionUnit::Native(token.to_string()),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NumericExpression<'a> {
    pub(crate) object_id: Option<u32>,
    pub(crate) offset: usize,
    pub(crate) name: ParameterName<&'a str>,
    pub(crate) unit: ExpressionUnit,
    pub(crate) expression: &'a str,
}

impl NumericExpression<'_> {
    pub(crate) fn constant_value(&self) -> Option<FiniteReal> {
        crate::formula::constant(self.expression)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexedSection<'a> {
    pub(crate) base: usize,
    pub(crate) entity_index_offset: usize,
    pub(crate) object_id_table_offset: usize,
    pub(crate) types: Arc<[TypeDefinition<'a>]>,
    pub(crate) fields: Arc<[FieldDefinition<'a>]>,
    pub(crate) type_registry_complete: bool,
    pub(crate) store: IndexedStore<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordArea<'a> {
    pub(crate) offset: usize,
    pub(crate) bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section<'a> {
    pub(crate) offset: usize,
    /// Complete section length including its 16-byte header.
    byte_len: usize,
    pub(crate) types: Arc<[TypeDefinition<'a>]>,
    pub(crate) fields: Arc<[FieldDefinition<'a>]>,
    pub(crate) type_registry_complete: bool,
    pub(crate) record_area: Option<RecordArea<'a>>,
    operation_headers: Arc<[OperationHeader]>,
    cached_operation_labels: Arc<[OperationLabel<'a>]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationLabel<'a> {
    pub(crate) header: OperationHeader,
    pub(crate) value: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnlabeledOperationRecord<'a> {
    header: OperationHeader,
    bytes: &'a [u8],
}

impl<'a> UnlabeledOperationRecord<'a> {
    fn new(header: OperationHeader, bytes: &'a [u8]) -> Option<Self> {
        bytes.get(usize::from(header.byte_len())..)?;
        header.offset().checked_add(bytes.len())?;
        Some(Self { header, bytes })
    }

    pub(crate) fn header(self) -> OperationHeader {
        self.header
    }
    pub(crate) fn bytes(self) -> &'a [u8] {
        self.bytes
    }
    pub(crate) fn payload(self) -> &'a [u8] {
        &self.bytes[usize::from(self.header.byte_len())..]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationTerminalFrame {
    pub(crate) immediate_common_frame_offset: Option<usize>,
    pub(crate) frame: TerminalFrame<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationPayloadString<'a> {
    pub(crate) offset: usize,
    pub(crate) value: crate::payload_text::PayloadText<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperationTextMarker {
    Text,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationPayloadTextFrame<'a> {
    pub(crate) marker: OperationTextMarker,
    pub(crate) offset: usize,
    pub(crate) value: crate::payload_text::PayloadText<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PayloadObjectReference<T = ReferenceIndexToken, O = usize> {
    pub(crate) offset: O,
    pub(crate) token: T,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PatternPayloadTransformLane {
    pub(crate) offset: usize,
    pub(crate) row_schema_index: NonZeroU8,
    pub(crate) rows: PatternRows<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MultiInstanceOutputPayloadLane {
    pub(crate) offset: usize,
    pub(crate) outputs: instances::MultiInstanceOutputs<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IdenticalInstanceSchemaIndex {
    value: u8,
    row_indices: [u8; 3],
}

impl IdenticalInstanceSchemaIndex {
    pub(crate) fn new(value: u8) -> Option<Self> {
        let row_indices = [
            value.checked_add(1)?,
            value.checked_add(2)?,
            value.checked_add(3)?,
        ];
        Some(Self { value, row_indices })
    }

    pub(crate) fn value(self) -> u8 {
        self.value
    }

    pub(crate) fn row_indices(self) -> [u8; 3] {
        self.row_indices
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IdenticalInstanceOutputPayloadLane {
    pub(crate) offset: usize,
    pub(crate) leading_schema_index: u8,
    pub(crate) count_schema_index: IdenticalInstanceSchemaIndex,
    pub(crate) selectors: compact::CountedIndexMembers<LocatedCompactIndex>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PointFeaturePayloadHeader {
    pub(crate) reference: PayloadObjectReference,
    pub(crate) mode: discriminators::PointHeaderMode,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PointFeatureScalarLane {
    pub(crate) values: [ShiftedBinary64; 6],
    value_offsets: [usize; 6],
}

impl PointFeatureScalarLane {
    pub(crate) fn value_offsets(&self) -> [usize; 6] {
        self.value_offsets
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Swp104PayloadLeadingBranch {
    pub(crate) parameter_class_index: NonZeroU8,
    pub(crate) scalars: [ShiftedBinary64; 4],
    pub(crate) leading_zero: bool,
    pub(crate) profile_class_index: NonZeroU8,
    pub(crate) state_lane: Swp104StateLane,
    pub(crate) members: BranchItems<reference_index::PayloadIndexToken>,
    pub(crate) successor: reference_index::PayloadIndexToken,
    byte_len: usize,
}

impl Swp104PayloadLeadingBranch {
    pub(crate) fn frame_layout(
        leading_zero: bool,
        state_len: usize,
        member_widths: impl IntoIterator<Item = usize>,
        successor_width: usize,
    ) -> Option<(u64, u64, u64)> {
        let members_pos = 40_u64.checked_add(u64::from(leading_zero))?;
        let members_len = member_widths
            .into_iter()
            .try_fold(0_u64, crate::om::checked_relocate)?;
        let successor_pos =
            crate::om::checked_relocate(members_pos.checked_add(members_len)?, state_len)?
                .checked_add(3)?;
        let byte_len =
            crate::om::checked_relocate(successor_pos, successor_width)?.checked_add(1)?;
        Some((members_pos, successor_pos, byte_len))
    }

    pub(crate) fn consecutive_column_indices(
        indices: impl IntoIterator<Item = reference_index::PayloadIndexToken>,
    ) -> bool {
        let mut indices = indices.into_iter();
        let Some(first) = indices.next() else {
            return false;
        };
        let mut previous = first.value();
        if previous == 0 {
            return false;
        }
        for index in indices {
            if previous.checked_add(1) != Some(index.value()) {
                return false;
            }
            previous = index.value();
        }
        true
    }

    pub(crate) fn byte_len(&self) -> usize {
        self.byte_len
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPayloadFixedPair {
    pub(crate) offset: usize,
    pub(crate) values: [SketchScaledAtom; 2],
    pub(crate) form: SketchPairForm,
    value_offsets: [usize; 2],
}

impl SketchPayloadFixedPair {
    pub(crate) fn value_offsets(&self) -> [usize; 2] {
        self.value_offsets
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPayloadMixedPair {
    pub(crate) offset: usize,
    pub(crate) scalars: SketchMixedScalars,
    value_offsets: [usize; 2],
}

impl SketchPayloadMixedPair {
    pub(crate) fn value_offsets(&self) -> [usize; 2] {
        self.value_offsets
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumCsysPayloadFixedPair {
    pub(crate) offset: usize,
    pub(crate) values: [Q155; 2],
    pub(crate) form: DatumPairForm,
    value_offsets: [usize; 2],
}

impl DatumCsysPayloadFixedPair {
    pub(crate) fn value_offsets(&self) -> [usize; 2] {
        self.value_offsets
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ExtrudePayloadHeader {
    pub(crate) offset: usize,
    pub(crate) scalars: [ShiftedBinary64; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HolePackageConstructionGroupLane {
    pub(crate) offset: usize,
    pub(crate) selector: NonZeroU8,
    pub(crate) branch: NonZeroU8,
    pub(crate) references: [PayloadObjectReference; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationBodyMemberGroup {
    pub(crate) body_reference_ordinal: u32,
    pub(crate) body_object_index: u32,
    pub(crate) members: Vec<LocatedCompactIndex>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationBody11Continuation {
    pub(crate) body_reference_ordinal: u32,
    pub(crate) body_object_index: u32,
    pub(crate) continuation: LocatedCompactIndex,
    pub(crate) terminal: PayloadObjectReference,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperationBodyReferenceLaneValues {
    CompactIndex(Vec<LocatedCompactIndex>),
    PayloadObjectIndex(Vec<PayloadObjectReference<reference_index::PayloadIndexToken>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationBodyReferenceLane {
    pub(crate) body_reference_ordinal: u32,
    pub(crate) body_object_index: u32,
    pub(crate) branch: discriminators::OperationBodyReferenceBranch,
    pub(crate) values: OperationBodyReferenceLaneValues,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ExpressionDeclarationName<'a> {
    pub(crate) offset: usize,
    pub(crate) name: ParameterName<&'a str, u32>,
    pub(crate) literal: Option<&'a str>,
    pub(crate) cached_value: Option<FiniteReal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationBodyReference {
    pub(crate) offset: usize,
    pub(crate) object_index: reference_index::FeatureReferenceToken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DataBlockObjectReference {
    pub(crate) offset: usize,
    pub(crate) object_index: reference_index::FeatureReferenceToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BooleanOperationKind {
    Unite,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BooleanOperation {
    pub(crate) offset: usize,
    pub(crate) kind: BooleanOperationKind,
    pub(crate) target: PayloadObjectReference,
    pub(crate) tools: Vec<PayloadObjectReference>,
}

impl<'a> IndexedSection<'a> {
    pub(crate) const fn base_offset(&self) -> usize {
        self.base
    }

    pub(crate) fn as_fixed(&self) -> Option<&[FixedEntityRecord<'a>]> {
        match &self.store {
            IndexedStore::Fixed { records } => Some(records.as_ref()),
            IndexedStore::OffsetOnly { .. } => None,
        }
    }

    pub(crate) fn as_offset_only(
        &self,
    ) -> Option<(&EntityRecord<'a>, &'a [u8], &[EntityRecord<'a>])> {
        match &self.store {
            IndexedStore::OffsetOnly {
                control,
                column_storage,
                records,
            } => Some((control, column_storage, records.as_ref())),
            IndexedStore::Fixed { .. } => None,
        }
    }

    pub(crate) fn numeric_expressions(&self) -> Vec<NumericExpression<'a>> {
        self.numeric_expression_records()
            .into_iter()
            .map(|(_, expression)| expression)
            .collect()
    }

    pub(crate) fn numeric_expression_records(&self) -> Vec<(usize, NumericExpression<'a>)> {
        let records: Vec<(usize, &'a [u8], Option<u32>)> = match &self.store {
            IndexedStore::Fixed { records: source } => source
                .iter()
                .map(|record| (record.offset, record.bytes, Some(record.object_id.0)))
                .collect(),
            IndexedStore::OffsetOnly {
                records: source, ..
            } => source
                .iter()
                .map(|record| (record.offset, record.bytes, None))
                .collect(),
        };
        if !records
            .iter()
            .any(|(_, bytes, _)| cadmpeg_core::bytes::contains(bytes, b"hostglobalvariables"))
        {
            return Vec::new();
        }
        let mut expressions = Vec::new();
        for (record_ordinal, (offset, bytes, object_id)) in records.into_iter().enumerate() {
            if let Some(expression) = numeric_expression_at(bytes, offset, object_id) {
                expressions.push((record_ordinal, expression));
            }
        }
        expressions
    }
}

impl<'a> FixedEntityRecord<'a> {
    pub(crate) fn string_values(&self) -> Vec<StringValue<'a>> {
        string_values(self.bytes, self.offset)
    }

    pub(crate) fn references(
        &self,
        record_count: usize,
    ) -> Vec<LocatedReference<RecordReference<()>>> {
        let direct = record_references(self.bytes, self.offset);
        let counted = counted_record_references(self.bytes, self.offset, record_count);
        let mut references = Vec::new();
        for reference in direct {
            references.push(LocatedReference {
                offset: reference.offset,
                value: RecordReference::Direct(reference.value),
            });
        }
        for reference in counted {
            references.push(LocatedReference {
                offset: reference.offset,
                value: RecordReference::RecordOrdinal16 {
                    ordinal: reference.value,
                    target: (),
                },
            });
        }
        references.sort_by_key(|item| item.offset);
        references
    }
}

impl<'a> Section<'a> {
    /// The section among the bytes of its entry.
    pub(crate) fn in_entry<'b>(&self, entry: &'b [u8]) -> Option<&'b [u8]> {
        entry.get(self.offset..self.offset.checked_add(self.byte_len)?)
    }

    pub(crate) fn byte_len(&self) -> usize {
        self.byte_len
    }

    fn record_area_parts(&self) -> Option<(usize, &'a [u8])> {
        self.record_area.map(|area| (area.offset, area.bytes))
    }

    pub(crate) fn record_area_header(&self) -> Option<RecordAreaHeader<'a>> {
        let (offset, bytes) = self.record_area_parts()?;
        let control_words = [
            View::u32_le_at(bytes, 0)?,
            View::u32_le_at(bytes, 4)?,
            View::u32_le_at(bytes, 8)?,
        ];
        let suffix = bytes.get(12..)?;
        let layout = ProductRecord::read(suffix, ProductRecordForm::Modern)
            .or_else(|| ProductRecord::read(suffix, ProductRecordForm::LegacyFeature))?;
        Some(RecordAreaHeader {
            offset,
            control_words,
            product: StoreVersion {
                offset: offset.checked_add(12)?,
                value: layout.text(),
            },
        })
    }

    #[cfg(test)]
    pub(crate) fn operation_labels(&self) -> Vec<OperationLabel<'a>> {
        self.cached_operation_labels.to_vec()
    }

    fn with_record_area<T>(&self, f: impl FnOnce(&'a [u8], usize) -> Vec<T>) -> Vec<T> {
        let Some((base_offset, bytes)) = self.record_area_parts() else {
            return Vec::new();
        };
        f(bytes, base_offset)
    }

    pub(crate) fn boolean_operations(&self) -> Vec<BooleanOperation> {
        self.with_record_area(|bytes, base_offset| {
            boolean_operations_with_labels(bytes, base_offset, &self.cached_operation_labels)
        })
    }

    pub(crate) fn operation_records_with_label_ordinals(
        &self,
    ) -> Vec<(usize, OperationRecord<'a>)> {
        self.with_record_area(|bytes, base_offset| {
            operation_records_with_labels_and_ordinals(
                bytes,
                base_offset,
                &self.operation_headers,
                &self.cached_operation_labels,
            )
        })
    }

    pub(crate) fn unlabeled_operation_records_with_ordinals(
        &self,
    ) -> Vec<(usize, UnlabeledOperationRecord<'a>)> {
        self.with_record_area(|bytes, base_offset| {
            unlabeled_operation_records_with_ordinals(
                bytes,
                base_offset,
                &self.operation_headers,
                &self.cached_operation_labels,
            )
        })
    }

    fn declares_operation_state(&self) -> bool {
        self.types
            .iter()
            .any(|definition| definition.name == "UGS::FEATURE_RECORD")
            || self
                .fields
                .iter()
                .any(|definition| definition.name == "m_rollForwardStates")
    }

    pub(crate) fn operation_state_counter_map(&self) -> Option<StateCounterMap> {
        if !self.declares_operation_state() {
            return None;
        }
        let (base_offset, bytes) = self.record_area_parts()?;
        StateCounterMap::read(bytes, base_offset)
    }

    pub(crate) fn operation_state_group_table(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<OperationStateGroupTable>, CodecError> {
        if !self
            .fields
            .iter()
            .any(|definition| definition.name == "m_rollForwardStates")
        {
            return Ok(None);
        }
        let Some(map) = self.operation_state_counter_map() else {
            return Ok(None);
        };
        let Some((base_offset, bytes)) = self.record_area_parts() else {
            return Ok(None);
        };
        let Some(map_start) = map.offset().checked_sub(base_offset) else {
            return Ok(None);
        };
        operation_state_group_table_before_counter_map(ctx, bytes, map_start, base_offset)
    }

    pub(crate) fn operation_state_journal_groups(&self) -> Option<Vec<JournalGroup<usize>>> {
        if !self.declares_operation_state() {
            return None;
        }
        let (base_offset, bytes, start, end) = (|| {
            let (base_offset, bytes) = self.record_area_parts()?;
            let header = self.record_area_header()?;
            let product = header.product.offset.checked_sub(base_offset)?;
            let product_end = record_area_product_end(bytes, product)?;
            let start = operation_state_journal_start(bytes, product_end)?;
            let end = self
                .cached_operation_labels
                .first()
                .and_then(|label| label.header.offset().checked_sub(base_offset))
                .unwrap_or(bytes.len());
            Some((base_offset, bytes, start, end))
        })()?;
        operation_state_journal_groups_before_boundary(bytes, start, end, base_offset)
    }

    fn operation_state_block(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<OperationStateBlock<'a>>, CodecError> {
        let Some(map) = self.operation_state_counter_map() else {
            return Ok(None);
        };
        let Some((base_offset, bytes)) = self.record_area_parts() else {
            return Ok(None);
        };
        let Some((_, last_record)) = self
            .operation_records_with_label_ordinals()
            .into_iter()
            .last()
        else {
            return Ok(None);
        };
        let start_offset = last_record.payload_offset();
        let Some(start) = start_offset.checked_sub(base_offset) else {
            return Ok(None);
        };
        let group = self.operation_state_group_table(ctx)?;
        let Some(terminal) = group
            .as_ref()
            .map_or(map.offset(), OperationStateGroupTable::offset)
            .checked_sub(base_offset)
        else {
            return Ok(None);
        };
        let mut ends = Vec::new();
        if let Some(table) = &group {
            let Some(overlap_end) =
                terminal.checked_add(table.groups().first().opener().bytes().len())
            else {
                return Ok(None);
            };
            ends.push(overlap_end);
        }
        ends.push(terminal);
        for end in ends {
            if let Some(block) =
                operation_state_block_before_boundary(bytes, start, end, base_offset)
            {
                return Ok(Some(block));
            }
        }
        Ok(None)
    }

    pub(crate) fn operation_state_status_table(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<OperationStateStatusTable<'a>>, CodecError> {
        Ok(self
            .operation_state_block(ctx)?
            .and_then(OperationStateBlock::into_status_table))
    }

    pub(crate) fn operation_state_messages(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Vec<OperationStateMessage<'a>>>, CodecError> {
        let Some(block) = self.operation_state_block(ctx)? else {
            return Ok(None);
        };
        Ok(block.into_messages())
    }

    pub(crate) fn audit_trail_rows(&self) -> Option<Vec<AuditTrailRow>> {
        let has_audit_marker = self
            .types
            .iter()
            .any(|definition| definition.name == "UGS::OM::SaveAuditTrail");
        let has_specialized_marker = self.types.iter().any(|definition| {
            matches!(
                definition.name,
                "UGS::FEATURE_RECORD" | "UGS::EXP_expression" | "UGS::Solid::Topol"
            )
        });
        if !has_audit_marker || has_specialized_marker {
            return None;
        }
        let (base_offset, bytes, start) = (|| {
            let (base_offset, bytes) = self.record_area_parts()?;
            let header = self.record_area_header()?;
            let product = header.product.offset.checked_sub(base_offset)?;
            let product_end = record_area_product_end(bytes, product)?;
            let start = bytes
                .get(product_end..)?
                .windows(2)
                .position(|window| window == [0x41, 0x00])?
                .checked_add(product_end.checked_add(2)?)?;
            Some((base_offset, bytes, start))
        })()?;
        audit_trail_rows(bytes, start, bytes.len(), base_offset)
    }

    pub(crate) fn operation_body_references(&self) -> Vec<(usize, OperationBodyReference)> {
        let mut references = Vec::new();
        for (ordinal, record) in self.operation_records_with_label_ordinals() {
            if let Some(reference) = operation_body_reference(record.body_view()) {
                references.push((ordinal, reference));
            }
        }
        references
    }
}

fn operation_labels<'a>(
    bytes: &'a [u8],
    base_offset: usize,
    headers: &[OperationHeader],
) -> Vec<OperationLabel<'a>> {
    let mut labels = Vec::new();
    for &header in headers {
        if let Some(label) = operation_label_at(bytes, base_offset, header) {
            labels.push(label);
        }
    }
    labels
}

fn validated_operation_headers(bytes: &[u8], base_offset: usize) -> Vec<OperationHeader> {
    const PREFIX: &[u8] = &[0x80, 0xcd, 0x01, 0x04, 0x01];
    const SCALAR_LEN: usize = 8;

    let mut headers = Vec::new();
    let mut at: usize = 0;
    while let Some(marker) = cadmpeg_core::bytes::find_from(bytes, PREFIX, at) {
        let Some(next_marker) = marker.checked_add(1) else {
            break;
        };
        let header = (|| {
            let scalar_at = marker.checked_add(PREFIX.len())?;
            let scalar_end = scalar_at.checked_add(SCALAR_LEN)?;
            let marker_end = scalar_end.checked_add(2)?;
            let raw_scalar = bytes.get(scalar_at..scalar_end)?;
            if ShiftedBinary64::read(raw_scalar).is_none()
                || bytes.get(scalar_end..marker_end) != Some(&[0xff, 0xff])
            {
                return None;
            }
            let objects = HeaderReferences::read(bytes.get(marker_end..)?)?;
            let header = OperationHeader::<usize>::new(base_offset.checked_add(marker)?, objects)?;
            let end = header.end_offset().checked_sub(base_offset)?;
            Some((header, end))
        })();
        if let Some((header, end)) = header {
            at = end.max(next_marker);
            headers.push(header);
        } else {
            at = next_marker;
        }
    }
    headers
}

fn operation_label_at(
    bytes: &[u8],
    base_offset: usize,
    header: OperationHeader,
) -> Option<OperationLabel<'_>> {
    let at = header.end_offset().checked_sub(base_offset)?;
    if bytes.get(at) != Some(&0x03) {
        return None;
    }
    let length = bytes.get(at.checked_add(1)?).copied().map(usize::from)?;
    if length < 3 {
        return None;
    }
    let end = at.checked_add(length)?;
    if bytes.get(end) != Some(&0) {
        return None;
    }
    let name = bytes.get(at.checked_add(2)?..end)?;
    if !name
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        return None;
    }
    let Ok(value) = std::str::from_utf8(name) else {
        return None;
    };
    Some(OperationLabel { header, value })
}

fn label_for_header<'a>(
    labels: &[OperationLabel<'a>],
    index: &mut usize,
    header_offset: usize,
) -> Option<OperationLabel<'a>> {
    while labels
        .get(*index)
        .is_some_and(|label| label.header.offset() < header_offset)
    {
        *index = index.checked_add(1)?;
    }
    let label = *labels.get(*index)?;
    if label.header.offset() != header_offset {
        return None;
    }
    *index = index.checked_add(1)?;
    Some(label)
}

fn collect_operation_records<'a, R>(
    bytes: &'a [u8],
    base_offset: usize,
    headers: &[OperationHeader],
    labels: &[OperationLabel<'a>],
    mut build: impl FnMut(OperationHeader, Option<OperationLabel<'a>>, &'a [u8]) -> Option<R>,
) -> Vec<(usize, R)> {
    let mut records = Vec::new();
    let mut label_index: usize = 0;
    for (ordinal, header) in headers.iter().enumerate() {
        let label = label_for_header(labels, &mut label_index, header.offset());
        let Some(record) = (|| {
            let start = header.offset().checked_sub(base_offset)?;
            let end = match ordinal.checked_add(1).and_then(|next| headers.get(next)) {
                Some(next) => next.offset().checked_sub(base_offset)?,
                None => bytes.len(),
            };
            build(*header, label, bytes.get(start..end)?)
        })() else {
            continue;
        };
        records.push((ordinal, record));
    }
    records
}

fn operation_records_with_labels_and_ordinals<'a>(
    bytes: &'a [u8],
    base_offset: usize,
    headers: &[OperationHeader],
    labels: &[OperationLabel<'a>],
) -> Vec<(usize, OperationRecord<'a>)> {
    collect_operation_records(bytes, base_offset, headers, labels, |_, label, slice| {
        OperationRecord::new(slice, label?)
    })
}

fn unlabeled_operation_records_with_ordinals<'a>(
    bytes: &'a [u8],
    base_offset: usize,
    headers: &[OperationHeader],
    labels: &[OperationLabel<'a>],
) -> Vec<(usize, UnlabeledOperationRecord<'a>)> {
    collect_operation_records(
        bytes,
        base_offset,
        headers,
        labels,
        |header, label, slice| {
            label
                .is_none()
                .then(|| UnlabeledOperationRecord::new(header, slice))?
        },
    )
}

pub(crate) fn operation_payload_text_frames(
    record: OperationPayload<'_>,
) -> Vec<OperationPayloadTextFrame<'_>> {
    let mut frames = Vec::new();
    let mut at: usize = 0;
    while at
        .checked_add(4)
        .is_some_and(|end| end <= record.payload().len())
    {
        let Some(next_at) = at.checked_add(1) else {
            break;
        };
        let marker = match record.payload()[at] {
            0x03 => OperationTextMarker::Text,
            0x04 => OperationTextMarker::String,
            _ => {
                at = next_at;
                continue;
            }
        };
        let declared = usize::from(record.payload()[next_at]);
        let Some(end) = at.checked_add(declared) else {
            at = next_at;
            continue;
        };
        let Some(raw) = at
            .checked_add(2)
            .and_then(|start| record.payload().get(start..end))
        else {
            at = next_at;
            continue;
        };
        let Some(value) = std::str::from_utf8(raw)
            .ok()
            .and_then(|value| crate::payload_text::PayloadText::new(value).ok())
        else {
            at = next_at;
            continue;
        };
        if declared < 3 || record.payload().get(end) != Some(&0) {
            at = next_at;
            continue;
        }
        let Some(offset) = record.payload_offset().checked_add(at) else {
            break;
        };
        frames.push(OperationPayloadTextFrame {
            marker,
            offset,
            value,
        });
        let Some(after) = end.checked_add(1) else {
            break;
        };
        at = after;
    }
    frames
}

pub(crate) fn operation_payload_strings(
    record: OperationPayload<'_>,
) -> Vec<OperationPayloadString<'_>> {
    let mut strings = Vec::new();
    for frame in operation_payload_text_frames(record) {
        if frame.marker == OperationTextMarker::String {
            strings.push(OperationPayloadString {
                offset: frame.offset,
                value: frame.value,
            });
        }
    }
    strings
}

pub(crate) fn simple_hole_repeated_scalar_lane(
    record: OperationPayload<'_>,
) -> Option<NonEmpty<RepeatedScalar<usize>>> {
    if record.name() != "SIMPLE HOLE" {
        return None;
    }
    let template = unique_candidate(
        operation_payload_strings(record)
            .into_iter()
            .filter(|value| value.value.as_str().starts_with("Hole_")),
    )?;
    let boundary = template.offset.checked_sub(record.payload_offset())?;
    let prefix = record.payload().get(..boundary)?;
    let mut scalars = Vec::new();
    let mut at: usize = 0;
    while let Some(end) = at.checked_add(8) {
        if end > prefix.len() {
            break;
        }
        if prefix[at] == 0x30 {
            if let Some(scalar) = prefix.get(at..end).and_then(ShiftedBinary64::read) {
                scalars.push((scalar, record.payload_offset().checked_add(at)?));
                at = end;
                continue;
            }
        }
        at = at.checked_add(1)?;
    }
    let half = scalars.len() / 2;
    if scalars.len() != half.checked_mul(2)? {
        return None;
    }
    let (first, second) = scalars.split_at(half);
    if first
        .iter()
        .zip(second)
        .any(|(left, right)| left.0 != right.0)
    {
        return None;
    }
    let mut repeated = Vec::new();
    for (left, right) in first.iter().zip(second) {
        repeated.push(RepeatedScalar {
            scalar: left.0,
            witness_offsets: [left.1, right.1],
        });
    }
    NonEmpty::from_admitted_vec(repeated)
}

pub(crate) fn hole_package_construction_group_lane(
    record: OperationPayload<'_>,
) -> Option<HolePackageConstructionGroupLane> {
    const PREFIX: [u8; 5] = [0x00, 0x00, 0x01, 0x00, 0x00];
    const ZEROES: [u8; 4] = [0; 4];
    const SUFFIX: [u8; 3] = [0x00, 0x00, 0xff];
    if record.name() != "HOLE PACKAGE" {
        return None;
    }
    unique_candidate(
        record
            .payload()
            .len()
            .checked_sub(PREFIX.len())
            .into_iter()
            .flat_map(|last| 0..last)
            .filter_map(|start| {
                if record
                    .payload()
                    .get(start..start.checked_add(PREFIX.len())?)
                    != Some(&PREFIX)
                {
                    return None;
                }
                (|| {
                    let selector = NonZeroU8::new(*record.payload().get(start.checked_add(5)?)?)?;
                    let branch = NonZeroU8::new(*record.payload().get(start.checked_add(7)?)?)?;
                    if record.payload().get(start.checked_add(6)?) != Some(&0)
                        || record
                            .payload()
                            .get(start.checked_add(8)?..start.checked_add(12)?)
                            != Some(&ZEROES)
                    {
                        return None;
                    }
                    let mut at = start.checked_add(12)?;
                    let read_ref = |bytes: &[u8], offset: usize| {
                        let (object_index, width) = payload_object_index(bytes.get(offset..)?)?;
                        Some((
                            PayloadObjectReference {
                                offset: record.payload_offset().checked_add(offset)?,
                                token: object_index,
                            },
                            width,
                        ))
                    };
                    let [a, b] = read_fixed_array(record.payload(), &mut at, read_ref)?;
                    if record.payload().get(at) != Some(&branch.get())
                        || record.payload().get(at.checked_add(1)?..at.checked_add(5)?)
                            != Some(&ZEROES)
                    {
                        return None;
                    }
                    at = at.checked_add(5)?;
                    let [c, d] = read_fixed_array(record.payload(), &mut at, read_ref)?;
                    let references = [a, b, c, d];
                    if record.payload().get(at..at.checked_add(SUFFIX.len())?) != Some(&SUFFIX) {
                        return None;
                    }
                    Some(HolePackageConstructionGroupLane {
                        offset: start,
                        selector,
                        branch,
                        references,
                    })
                })()
            }),
    )
}

pub(crate) fn sketch_payload_references(
    record: OperationPayload<'_>,
) -> Option<SketchReferenceField> {
    if record.name() != "SKETCH" {
        return None;
    }
    unique_candidate(
        record
            .payload()
            .len()
            .checked_sub(3)
            .into_iter()
            .flat_map(|last| 0..last)
            .filter_map(|start| {
                if record.payload().get(start..start.checked_add(2)?) != Some(&[0x01, 0x00]) {
                    return None;
                }
                SketchReferenceField::read(record, start)
            }),
    )
}

fn payload_object_index(bytes: &[u8]) -> Option<(ReferenceIndexToken, usize)> {
    let token = ReferenceIndexToken::read_payload(bytes)?;
    Some((token, token.raw().len()))
}

pub(crate) fn pattern_payload_transform_lane(
    record: OperationPayload<'_>,
) -> Option<PatternPayloadTransformLane> {
    const FEATURE_PREFIX_TAIL: [u8; 3] = [0x01, 0x00, 0x00];
    const FEATURE_SCALAR_SUFFIX: [u8; 11] = [
        0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    ];
    const GEOMETRY_PREFIX_TAIL: [u8; 7] = [0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00];
    const GEOMETRY_SCALAR_SUFFIX: [u8; 7] = [0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00];
    let payload = record.payload();
    let (prefix_tail, scalar_suffix) = match record.name() {
        "Pattern Feature" => (
            FEATURE_PREFIX_TAIL.as_slice(),
            FEATURE_SCALAR_SUFFIX.as_slice(),
        ),
        "Pattern Geometry" => (
            GEOMETRY_PREFIX_TAIL.as_slice(),
            GEOMETRY_SCALAR_SUFFIX.as_slice(),
        ),
        _ => return None,
    };
    let decode = |start: usize| {
        let (row_schema_index, rows) = pattern_rows(record, start, [0x00, 0x00, 0x01], |at| {
            (take_at(payload, at, prefix_tail.len())? == prefix_tail).then_some(())?;
            let scalar = PatternAtom::read(payload.get(*at..)?)?;
            let value = PatternValue {
                scalar,
                offset: record.payload_offset().checked_add(*at)?,
            };
            *at = at.checked_add(scalar.raw().len())?;
            (take_at(payload, at, scalar_suffix.len())? == scalar_suffix).then_some(())?;
            Some(value)
        })?;
        Some(PatternPayloadTransformLane {
            offset: record.payload_offset().checked_add(start)?,
            row_schema_index,
            rows: PatternRows::Scalar(rows),
        })
    };
    let decode_wide = |start: usize| {
        (record.name() == "Pattern Feature").then_some(())?;
        let (row_schema_index, rows) = pattern_rows(record, start, [0x00, 0x00, 0x02], |at| {
            let mut decode_value = |value_ordinal| {
                let offset = record.payload_offset().checked_add(*at)?;
                let scalar = PatternWide::read(take_at(payload, at, 8)?)?;
                let value = PatternValue { scalar, offset };
                if value_ordinal == 1 {
                    (take_at(payload, at, 2)? == [0x00, 0x00]).then_some(())?;
                }
                Some(value)
            };
            let first = [
                decode_value(0)?,
                decode_value(1)?,
                decode_value(2)?,
                decode_value(3)?,
            ];
            (cadmpeg_core::bytes::take_at(payload, at, 4)? == [0x00; 4]).then_some(())?;
            let scalar = PatternTerminal::read(payload.get(*at..)?)?;
            let terminal = PatternValue {
                scalar,
                offset: record.payload_offset().checked_add(*at)?,
            };
            *at = at.checked_add(scalar.raw().len())?;
            (cadmpeg_core::bytes::take_at(payload, at, 4)? == [0x00; 4]).then_some(())?;
            Some(PatternWideValues { first, terminal })
        })?;
        Some(PatternPayloadTransformLane {
            offset: record.payload_offset().checked_add(start)?,
            row_schema_index,
            rows: PatternRows::Wide(rows),
        })
    };
    let starts = payload.len().checked_sub(1).into_iter().flat_map(|l| 0..l);
    unique_candidate(
        starts
            .clone()
            .filter_map(decode)
            .chain(starts.filter_map(decode_wide)),
    )
}

fn pattern_rows<V>(
    record: OperationPayload<'_>,
    start: usize,
    terminal: [u8; 3],
    value: impl Fn(&mut usize) -> Option<V>,
) -> Option<(NonZeroU8, BranchItems<PatternRow<V, usize>>)> {
    let payload = record.payload();
    (payload.get(start) == Some(&0x01)).then_some(())?;
    let declared_count @ 2.. = *payload.get(start.checked_add(1)?)? else {
        return None;
    };
    let mut at = start.checked_add(2)?;
    let row_schema_index = NonZeroU8::new(*payload.get(at)?)?;
    let mut rows = Vec::new();
    let mut keys = BTreeSet::new();
    for _ in 1..declared_count {
        (payload.get(at) == Some(&row_schema_index.get())).then_some(())?;
        at = at.checked_add(1)?;
        let values = value(&mut at)?;
        let (instance, offset) = PatternInstance::read_row_end(payload, &mut at)?;
        keys.insert(instance.key()).then_some(())?;
        rows.push(PatternRow {
            values,
            end: LocatedPatternInstance {
                instance,
                offset: record.payload_offset().checked_add(offset)?,
            },
        });
    }
    let terminal_schema_index = row_schema_index.get().checked_sub(1)?;
    (payload.get(at) == Some(&terminal_schema_index)).then_some(())?;
    (payload.get(at.checked_add(1)?..at.checked_add(4)?) == Some(&terminal)).then_some(())?;
    Some((row_schema_index, BranchItems::new(rows).ok()?))
}

pub(crate) fn multi_instance_output_payload_lane(
    record: OperationPayload<'_>,
) -> Option<MultiInstanceOutputPayloadLane> {
    const ENVELOPE: [u8; 10] = [0x3a, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x25, 0x01];
    const ROW_PREFIX: [u8; 7] = [0x26, 0x27, 0x01, 0x02, 0x65, 0x01, 0x02];
    const ROW_ORDINAL_MARKER: u8 = 0x28;
    const REFERENCE_PREFIX: [u8; 2] = [0x00, 0x3b];

    if record.name() != "Multi Instance Output" {
        return None;
    }
    let decode = |start: usize| {
        let count_at = start.checked_add(ENVELOPE.len())?;
        (record.payload().get(start..count_at) == Some(&ENVELOPE)).then_some(())?;
        let declared_count = *record.payload().get(count_at)?;
        (declared_count >= 2).then_some(())?;
        let mut instance_count = 0;
        let mut at = count_at.checked_add(1)?;
        let mut rows = Vec::new();
        for expected_row_index in 2..=declared_count {
            (take_at(record.payload(), &mut at, ROW_PREFIX.len())? == ROW_PREFIX).then_some(())?;
            let selector_offset = at;
            let atom = CompactIndexAtom::read(record.payload().get(at..)?)?;
            let width = atom.raw().len();
            let selector = LocatedCompactIndex {
                atom,
                offset: record.payload_offset().checked_add(selector_offset)?,
            };
            at = at.checked_add(width)?;
            (record.payload().get(at) == Some(&ROW_ORDINAL_MARKER)).then_some(())?;
            let ordinal = *record.payload().get(at.checked_add(1)?)?;
            instance_count = instance_count.max(ordinal);
            (record.payload().get(at.checked_add(2)?) == Some(&expected_row_index)).then_some(())?;
            rows.push((selector, ordinal));
            at = at.checked_add(3)?;
        }
        (take_at(record.payload(), &mut at, REFERENCE_PREFIX.len())? == REFERENCE_PREFIX)
            .then_some(())?;
        let trailing_instances = 1..instance_count;
        let mut trailing_references = Vec::new();
        for _ in trailing_instances {
            let reference_offset = at;
            let object_index =
                reference_index::FeatureReferenceToken::read(record.payload().get(at..)?)?;
            let end = at.checked_add(object_index.raw().len())?;
            trailing_references.push(PayloadObjectReference {
                offset: record.payload_offset().checked_add(reference_offset)?,
                token: object_index,
            });
            at = end;
        }
        (record.payload().get(at..at.checked_add(2)?) == Some(&[0x01, instance_count]))
            .then_some(())?;
        let outputs = instances::MultiInstanceOutputs::new(rows, trailing_references).ok()?;
        Some(MultiInstanceOutputPayloadLane {
            offset: record.payload_offset().checked_add(start)?.checked_add(8)?,
            outputs,
        })
    };
    let candidate = unique_candidate(
        record
            .payload()
            .len()
            .checked_sub(ENVELOPE.len())
            .into_iter()
            .flat_map(|last| 0..=last)
            .filter_map(decode),
    );
    candidate
}

pub(crate) fn identical_instance_output_payload_lane(
    record: OperationPayload<'_>,
) -> Option<IdenticalInstanceOutputPayloadLane> {
    const ROW_MIDDLE: [u8; 2] = [0x01, 0x02];
    const SENTINEL: [u8; 7] = [0xe0, 0x7f, 0xff, 0xff, 0xff, 0x00, 0x00];

    if record.name() != "IDENTICAL INSTANCE OUTPUT" {
        return None;
    }
    let mut scratch = Vec::new();
    let decode = |start: usize| {
        let leading_schema_index = *record.payload().get(start)?;
        let count_schema_index =
            IdenticalInstanceSchemaIndex::new(*record.payload().get(start.checked_add(1)?)?)?;
        (record.payload().get(start.checked_add(2)?) == Some(&0x01)).then_some(())?;
        let declared_count = *record.payload().get(start.checked_add(3)?)?;
        (declared_count >= 2).then_some(())?;
        let [first_schema_index, second_schema_index, third_schema_index] =
            count_schema_index.row_indices();
        let mut at = start.checked_add(4)?;
        scratch.clear();
        for ordinal in 2..=declared_count {
            let &[first, second, middle_first, middle_second, third] =
                take_at(record.payload(), &mut at, 5)?
            else {
                return None;
            };
            (first == first_schema_index
                && second == second_schema_index
                && [middle_first, middle_second] == ROW_MIDDLE
                && third == third_schema_index)
                .then_some(())?;
            let atom = CompactIndexAtom::read(record.payload().get(at..)?)?;
            let width = atom.raw().len();
            scratch.push(LocatedCompactIndex {
                atom,
                offset: record.payload_offset().checked_add(at)?,
            });
            at = at.checked_add(width)?;
            (record.payload().get(at) == Some(&0x00)).then_some(())?;
            (record.payload().get(at.checked_add(1)?) == Some(&ordinal)).then_some(())?;
            at = at.checked_add(2)?;
        }
        let terminal_count = declared_count.checked_add(1)?;
        (record.payload().get(at) == Some(&0x00)).then_some(())?;
        (record.payload().get(at.checked_add(1)?) == Some(&terminal_count)).then_some(())?;
        let sentinel_start = at.checked_add(2)?;
        (record
            .payload()
            .get(sentinel_start..sentinel_start.checked_add(SENTINEL.len())?)
            == Some(&SENTINEL))
        .then_some(())?;
        let selectors = compact::CountedIndexMembers::new(scratch.clone()).ok()?;
        let offset = record.payload_offset().checked_add(start)?;
        Some(IdenticalInstanceOutputPayloadLane {
            offset,
            leading_schema_index,
            count_schema_index,
            selectors,
        })
    };
    unique_candidate(
        record
            .payload()
            .len()
            .checked_sub(3)
            .into_iter()
            .flat_map(|last| 0..last)
            .filter_map(decode),
    )
}

pub(crate) fn point_feature_payload_header(
    record: OperationPayload<'_>,
) -> Option<PointFeaturePayloadHeader> {
    const PREFIX: [u8; 7] = [0x72, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
    const REFERENCE_SUFFIX: [u8; 42] = [
        0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x01, 0x02, 0x01, 0x00, 0x00, 0x00, 0x89,
        0x02, 0x01, 0x01, 0x01, 0x00, 0xa5, 0x57, 0x95, 0x01, 0x00, 0x00, 0xff,
    ];
    const MODE_SUFFIX: [u8; 20] = [
        0xc0, 0x1f, 0xff, 0xfd, 0x01, 0x00, 0x00, 0x01, 0x01, 0x01, 0x03, 0x02, 0x01, 0x01, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    if record.name() != "POINT" || record.payload().get(..PREFIX.len()) != Some(&PREFIX) {
        return None;
    }
    let mut at = PREFIX.len();
    let reference_offset = at;
    let (object_index, width) = payload_object_index(record.payload().get(at..)?)?;
    at = at.checked_add(width)?;
    (take_at(record.payload(), &mut at, REFERENCE_SUFFIX.len())? == REFERENCE_SUFFIX)
        .then_some(())?;
    let mode = discriminators::PointHeaderMode::try_from(*record.payload().get(at)?).ok()?;
    at = at.checked_add(1)?;
    (record.payload().get(at..at.checked_add(MODE_SUFFIX.len())?) == Some(&MODE_SUFFIX))
        .then_some(())?;
    Some(PointFeaturePayloadHeader {
        reference: PayloadObjectReference {
            offset: record.payload_offset().checked_add(reference_offset)?,
            token: object_index,
        },
        mode,
    })
}

pub(crate) fn point_feature_scalar_lane(
    preceding_block: &[u8],
    target_block: &[u8],
) -> Option<PointFeatureScalarLane> {
    const SUFFIX: [u8; 19] = [
        0x00, 0x25, 0x25, 0x41, 0x00, 0x04, 0x01, 0x07, 0x01, 0xc0, 0x45, 0x10, 0x00, 0x80, 0x86,
        0x02, 0x00, 0x01, 0x00,
    ];
    let preceding_start = preceding_block.len().checked_sub(3)?;
    if target_block.get(45..64) != Some(&SUFFIX) {
        return None;
    }
    let target = target_block.get(..45)?;
    let mut lane = [0; 48];
    lane[..3].copy_from_slice(&preceding_block[preceding_start..]);
    lane[3..].copy_from_slice(target);
    let first = ShiftedBinary64::read(&lane[..8])?;
    let mut values = [first; 6];
    for (value, bytes) in values.iter_mut().zip(lane.chunks_exact(8)) {
        let scalar = ShiftedBinary64::read(bytes)?;
        *value = scalar;
    }
    let value_offsets = [
        preceding_start,
        preceding_start.checked_add(8)?,
        preceding_start.checked_add(16)?,
        preceding_start.checked_add(24)?,
        preceding_start.checked_add(32)?,
        preceding_start.checked_add(40)?,
    ];
    Some(PointFeatureScalarLane {
        values,
        value_offsets,
    })
}

pub(crate) fn swp104_payload_leading_branch(
    record: OperationPayload<'_>,
) -> Option<Swp104PayloadLeadingBranch> {
    const HEADER: [u8; 4] = [0x00, 0x00, 0x01, 0x00];
    if record.name() != "SWP104" {
        return None;
    }
    let payload = record.payload();
    let parameter_class_index = NonZeroU8::new(*payload.first()?)?;
    (payload.get(1..5) == Some(&HEADER)).then_some(())?;
    let scalars = [
        ShiftedBinary64::read(payload.get(5..13)?)?,
        ShiftedBinary64::read(payload.get(13..21)?)?,
        ShiftedBinary64::read(payload.get(21..29)?)?,
        ShiftedBinary64::read(payload.get(29..37)?)?,
    ];
    let leading_zero = payload.get(37) == Some(&0x00);
    let at = if leading_zero { 38_usize } else { 37_usize };
    let frame = branch_items::read_branch_frame(payload, at, |bytes, cursor, _| {
        let (witnessed_count, lane, state_end) = branch_items::read_state_lane(bytes, cursor)?;
        let state_lane = Swp104StateLane::from_parts(witnessed_count, lane.to_vec()).ok()?;
        Some((state_lane, state_end))
    })?;
    let profile_class_index = NonZeroU8::new(frame.mode)?;
    let branch_items::BranchFrame {
        members,
        lane: state_lane,
        terminal: successor,
        ..
    } = frame;
    if !Swp104PayloadLeadingBranch::consecutive_column_indices(
        members
            .as_slice()
            .iter()
            .copied()
            .chain(std::iter::once(successor)),
    ) {
        return None;
    }
    let (_, _, byte_len) = Swp104PayloadLeadingBranch::frame_layout(
        leading_zero,
        state_lane.byte_len(),
        members.as_slice().iter().map(|token| token.raw().len()),
        successor.raw().len(),
    )?;
    let byte_len = usize::try_from(byte_len).ok()?;
    Some(Swp104PayloadLeadingBranch {
        parameter_class_index,
        scalars,
        leading_zero,
        profile_class_index,
        state_lane,
        members,
        successor,
        byte_len,
    })
}

pub(crate) fn extrude_payload_header(record: OperationPayload<'_>) -> Option<ExtrudePayloadHeader> {
    if record.name() != "EXTRUDE"
        || record.payload().get(..5) != Some(&[0x0f, 0x00, 0x00, 0x01, 0x00])
    {
        return None;
    }
    Some(ExtrudePayloadHeader {
        offset: record.payload_offset().checked_add(5)?,
        scalars: [
            ShiftedBinary64::read(record.payload().get(5..13)?)?,
            ShiftedBinary64::read(record.payload().get(13..21)?)?,
        ],
    })
}

fn read_payload_scalar_triple(
    bytes: &[u8],
    mut at: usize,
) -> Option<([PayloadScalarAtom; 3], usize)> {
    let mut read = || {
        let atom = PayloadScalarAtom::read(bytes.get(at..)?)?;
        at = at.checked_add(atom.raw().len())?;
        Some(atom)
    };
    let atoms = [read()?, read()?, read()?];
    Some((atoms, at))
}

fn counted_member_header(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    if bytes.get(at) != Some(&0x01) {
        return None;
    }
    let count = usize::from(*bytes.get(at.checked_add(1)?)?);
    (count >= 2).then_some((count, at.checked_add(2)?))
}

fn collect_body_lanes<T>(
    record: OperationBodyInput<'_>,
    mut parse: impl FnMut(u32, u32, usize, usize, usize) -> Option<T>,
) -> Vec<T> {
    operation_body_reference_candidates(record)
        .enumerate()
        .filter_map(|(body_ordinal, reference)| {
            let end = reference
                .offset
                .checked_sub(record.offset())?
                .checked_add(reference.object_index.raw().len())?;
            let (_, at) = read_payload_scalar_triple(record.bytes(), end.checked_add(2)?)?;
            let (count, next) = counted_member_header(record.bytes(), at)?;
            parse(
                u32::try_from(body_ordinal).ok()?,
                reference.object_index.value(),
                end,
                count.checked_sub(1)?,
                next,
            )
        })
        .collect()
}

fn walk_body_members(
    bytes: &[u8],
    at: &mut usize,
    count: usize,
    mut read_one: impl FnMut(&[u8], usize) -> Option<usize>,
) -> Option<()> {
    for _ in 0..count {
        if bytes.get(*at) != Some(&0x2e) {
            return None;
        }
        *at = at.checked_add(1)?;
        let width = read_one(bytes, *at)?;
        *at = at.checked_add(width)?;
        if bytes.get(*at) != Some(&0x00) {
            return None;
        }
        *at = at.checked_add(1)?;
    }
    Some(())
}

pub(crate) fn operation_body_members(
    record: OperationBodyInput<'_>,
) -> Vec<OperationBodyMemberGroup> {
    collect_body_lanes(
        record,
        |body_reference_ordinal, body_object_index, end, count, mut at| {
            if record.bytes().get(end..end.checked_add(2)?) != Some(&[0xff, 0x11]) {
                return None;
            }
            let mut members = Vec::with_capacity(count);
            walk_body_members(record.bytes(), &mut at, count, |bytes, member_at| {
                let atom = bytes.get(member_at..).and_then(CompactIndexAtom::read)?;
                let width = atom.raw().len();
                members.push(LocatedCompactIndex {
                    atom,
                    offset: record.offset().checked_add(member_at)?,
                });
                Some(width)
            })?;
            Some(OperationBodyMemberGroup {
                body_reference_ordinal,
                body_object_index,
                members,
            })
        },
    )
}

pub(crate) fn operation_body_11_continuations(
    record: OperationBodyInput<'_>,
) -> Vec<OperationBody11Continuation> {
    if record.name() != "TRIM BODY" {
        return Vec::new();
    }
    collect_body_lanes(
        record,
        |body_reference_ordinal, body_object_index, end, member_count, mut at| {
            if record.bytes().get(end..end.checked_add(2)?) != Some(&[0xff, 0x11]) {
                return None;
            }
            walk_body_members(record.bytes(), &mut at, member_count, |bytes, member_at| {
                let token = NullableCompactIndex::read(bytes, member_at)?;
                token.atom?;
                Some(token.raw().len())
            })?;
            if take_at(record.bytes(), &mut at, 2)? != [0x01, 0x02] {
                return None;
            }
            let mut continuation = LocatedCompactIndex::read(record.bytes(), at)?;
            at = at.checked_add(continuation.atom.raw().len())?;
            continuation.offset = continuation.offset.checked_add(record.offset())?;
            if take_at(record.bytes(), &mut at, 3)? != [0x00, 0x00, 0x01] {
                return None;
            }
            let terminal_at = at;
            let terminal_token = ReferenceIndexToken::read_feature(record.bytes().get(at..)?)?;
            let next = at.checked_add(terminal_token.raw().len())?;
            if record.bytes().get(next..next.checked_add(2)?) != Some(&[0x00, 0x00]) {
                return None;
            }
            Some(OperationBody11Continuation {
                body_reference_ordinal,
                body_object_index,
                continuation,
                terminal: PayloadObjectReference {
                    token: terminal_token,
                    offset: record.offset().checked_add(terminal_at)?,
                },
            })
        },
    )
}

pub(crate) fn operation_body_reference_lanes(
    record: OperationBodyInput<'_>,
) -> Vec<OperationBodyReferenceLane> {
    collect_body_lanes(
        record,
        |body_reference_ordinal, body_object_index, end, count, at| {
            let branch = discriminators::OperationBodyReferenceBranch::try_from(
                *record.bytes().get(end.checked_add(1)?)?,
            )
            .ok()?;
            let compact =
                operation_body_reference_lane_values(record, at, count, |bytes, offset| {
                    let atom = CompactIndexAtom::read(bytes)?;
                    let width = atom.raw().len();
                    Some((LocatedCompactIndex { atom, offset }, width))
                });
            let objects =
                operation_body_reference_lane_values(record, at, count, |bytes, offset| {
                    let token = reference_index::PayloadIndexToken::read(bytes)?;
                    let width = token.raw().len();
                    Some((PayloadObjectReference { offset, token }, width))
                });
            let values = match (compact, objects) {
                (Some(values), None) => OperationBodyReferenceLaneValues::CompactIndex(values),
                (None, Some(values)) => {
                    OperationBodyReferenceLaneValues::PayloadObjectIndex(values)
                }
                _ => return None,
            };
            Some(OperationBodyReferenceLane {
                body_reference_ordinal,
                body_object_index,
                branch,
                values,
            })
        },
    )
}

fn operation_body_reference_lane_values<T>(
    record: OperationBodyInput<'_>,
    mut at: usize,
    count: usize,
    read: impl Fn(&[u8], usize) -> Option<(T, usize)>,
) -> Option<Vec<T>> {
    let mut values = Vec::new();
    for _ in 0..count {
        let (value, width) = read(record.bytes().get(at..)?, record.offset().checked_add(at)?)?;
        at = at.checked_add(width)?;
        values.push(value);
    }
    (record.bytes().get(at..at.checked_add(4)?) == Some(&[0x00, 0x00, 0x0b, 0x00]))
        .then_some(values)
}

pub(crate) fn datum_plane_descriptor_block(
    bytes: &[u8],
) -> Option<crate::om::plane_descriptor::PlaneDescriptor> {
    plane_descriptor::PlaneDescriptor::read(bytes)
}

fn terminated_scalar_lanes<F: ScalarFrame, D: AsRef<[u8]>>(
    bytes: &[u8],
    forms: impl IntoIterator<Item = F>,
    discriminator: impl Fn(F) -> D,
    read: impl Fn(&[u8]) -> Option<(F::Atom, usize)>,
) -> Vec<FramedScalarRun<F, ()>> {
    let mut lanes = Vec::new();
    for form in forms {
        let discriminator = discriminator(form);
        let discriminator = discriminator.as_ref();
        for offset in scan::prefix_matches(bytes, discriminator) {
            let Some(mut at) = offset.checked_add(discriminator.len()) else {
                continue;
            };
            let mut values = Vec::new();
            let complete = loop {
                if bytes.get(at) == Some(&0x00) {
                    break true;
                }
                let Some((scalar, width)) = bytes.get(at..).and_then(&read) else {
                    break false;
                };
                let Some(next) = at.checked_add(width) else {
                    break false;
                };
                at = next;
                values.push((scalar, ()));
            };
            if !complete {
                continue;
            }
            let Some(values) = NonEmpty::from_admitted_vec(values) else {
                continue;
            };
            let Ok(lane) =
                FramedScalarRun::new(form, cadmpeg_core::decode::u64_from_index(offset), values)
            else {
                continue;
            };
            lanes.push(lane);
        }
    }
    lanes.sort_by_key(FramedScalarRun::offset);
    lanes
}

pub(crate) fn sketch_payload_scalar_lanes(
    bytes: &[u8],
) -> Vec<FramedScalarRun<SketchScalarLaneForm, ()>> {
    terminated_scalar_lanes(
        bytes,
        [SketchScalarLaneForm::Form03, SketchScalarLaneForm::Form07],
        SketchScalarLaneForm::discriminator,
        |tail| {
            let scalar = ShiftedScalar::read(tail)?;
            let width = scalar.raw().len();
            Some((scalar, width))
        },
    )
}

pub(crate) fn sketch_payload_fixed_pairs(bytes: &[u8]) -> Vec<SketchPayloadFixedPair> {
    let mut pairs = Vec::new();
    for form in SketchPairForm::ALL {
        let discriminator = form.discriminator();
        let separator_width = form.separator_width();
        for offset in scan::prefix_matches(bytes, discriminator) {
            let Some(first) = offset.checked_add(discriminator.len()) else {
                continue;
            };
            let Some(first_end) = first.checked_add(8) else {
                continue;
            };
            let Some(second) = first_end.checked_add(separator_width) else {
                continue;
            };
            if bytes.get(first) != Some(&0x30)
                || (separator_width != 0 && bytes.get(first_end) != Some(&0x00))
                || bytes.get(second) != Some(&0x30)
            {
                continue;
            }
            let Some(first_value) = sketch_fixed_atom(bytes, first) else {
                continue;
            };
            let Some(second_value) = sketch_fixed_atom(bytes, second) else {
                continue;
            };
            pairs.push(SketchPayloadFixedPair {
                offset,
                values: [first_value, second_value],
                form,
                value_offsets: [first, second],
            });
        }
    }
    pairs.sort_by_key(|item| item.offset);
    pairs
}

pub(crate) fn sketch_payload_mixed_pairs(bytes: &[u8]) -> Vec<SketchPayloadMixedPair> {
    let discriminator = SketchPairForm::Legacy.discriminator();
    let mut pairs = Vec::new();
    for offset in scan::prefix_matches(bytes, discriminator) {
        let Some(fixed_offset) = offset.checked_add(discriminator.len()) else {
            continue;
        };
        let Some(separator_offset) = fixed_offset.checked_add(8) else {
            continue;
        };
        let Some(binary32_offset) = fixed_offset.checked_add(9) else {
            continue;
        };
        let Some(binary32_end) = binary32_offset.checked_add(4) else {
            continue;
        };
        if bytes.get(fixed_offset) != Some(&0x30) || bytes.get(separator_offset) != Some(&0x00) {
            continue;
        }
        let Some(binary32_raw_value): Option<[u8; 4]> = bytes
            .get(binary32_offset..binary32_end)
            .and_then(|raw| raw.try_into().ok())
        else {
            continue;
        };
        let Some(binary32_atom) = ShiftedBinary32::read(&binary32_raw_value) else {
            continue;
        };
        let Some(fixed) = sketch_fixed_atom(bytes, fixed_offset) else {
            continue;
        };
        pairs.push(SketchPayloadMixedPair {
            offset,
            scalars: SketchMixedScalars {
                fixed,
                binary32: binary32_atom,
            },
            value_offsets: [fixed_offset, binary32_offset],
        });
    }
    pairs
}

fn sketch_fixed_atom(bytes: &[u8], offset: usize) -> Option<SketchScaledAtom> {
    Some(SketchScaledAtom::from_raw(
        bytes
            .get(offset.checked_add(1)?..offset.checked_add(8)?)?
            .try_into()
            .ok()?,
    ))
}

pub(crate) fn datum_csys_payload_fixed_pairs(bytes: &[u8]) -> Vec<DatumCsysPayloadFixedPair> {
    let mut pairs = Vec::new();
    for form in DatumPairForm::ALL {
        let discriminator = form.discriminator();
        for offset in scan::prefix_matches(bytes, discriminator) {
            let Some(first) = offset.checked_add(discriminator.len()) else {
                continue;
            };
            let Some(separator) = first.checked_add(8) else {
                continue;
            };
            let Some(second) = first.checked_add(9) else {
                continue;
            };
            if bytes.get(first) != Some(&0x30)
                || bytes.get(separator) != Some(&0x00)
                || bytes.get(second) != Some(&0x30)
            {
                continue;
            }
            let Some(first_raw) = first
                .checked_add(1)
                .and_then(|start| bytes.get(start..separator))
                .and_then(|raw| raw.try_into().ok())
            else {
                continue;
            };
            let Some(second_raw) = second
                .checked_add(1)
                .and_then(|start| second.checked_add(8).and_then(|end| bytes.get(start..end)))
                .and_then(|raw| raw.try_into().ok())
            else {
                continue;
            };
            let (Some(first_value), Some(second_value)) =
                (Q155::from_raw(first_raw), Q155::from_raw(second_raw))
            else {
                continue;
            };
            pairs.push(DatumCsysPayloadFixedPair {
                offset,
                values: [first_value, second_value],
                form,
                value_offsets: [first, second],
            });
        }
    }
    pairs.sort_by_key(|item| item.offset);
    pairs
}

pub(crate) fn construction_binary64_lanes(
    bytes: &[u8],
) -> Vec<FramedScalarRun<ConstructionBinary64Frame, ()>> {
    terminated_scalar_lanes(
        bytes,
        [ConstructionBinary64Frame],
        |_| ConstructionBinary64Frame::DISCRIMINATOR,
        |tail| {
            if !matches!(tail.first(), Some(0x30 | 0xb0)) {
                return None;
            }
            let scalar = ShiftedBinary64::read(tail.get(..8)?)?;
            Some((scalar, 8))
        },
    )
}

pub(crate) fn draft_construction_binary32_lanes(
    bytes: &[u8],
) -> Vec<FramedScalarRun<DraftBinary32Branch, ()>> {
    terminated_scalar_lanes(
        bytes,
        [DraftBinary32Branch::Form04, DraftBinary32Branch::Form03],
        DraftBinary32Branch::discriminator,
        |tail| Some((ShiftedBinary32::read(tail.get(..4)?)?, 4)),
    )
}

pub(crate) fn datum_csys_descriptor_block(
    bytes: &[u8],
) -> Option<crate::om::csys_descriptor::CsysDescriptor> {
    csys_descriptor::CsysDescriptor::read(bytes)
}

pub(crate) fn draft_construction_identity_frames(
    bytes: &[u8],
) -> Vec<crate::om::draft_identity::DraftIdentityFrame> {
    let mut frames = Vec::new();
    for offset in 0..bytes.len() {
        if let Some(frame) = draft_identity::DraftIdentityFrame::read(bytes, offset) {
            frames.push(frame);
        }
    }
    frames
}

pub(crate) fn data_block_object_frames(bytes: &[u8]) -> Vec<LocatedCompactIndex> {
    const DISCRIMINATOR: [u8; 18] = [
        0x00, 0x72, 0x01, 0xc0, 0x20, 0x02, 0x01, 0xc0, 0x45, 0x04, 0x00, 0x80, 0x86, 0x02, 0x01,
        0x02, 0x80, 0xa4,
    ];
    let mut references = Vec::new();
    let mut offset: usize = 0;
    while offset < bytes.len() {
        let Some(next_offset) = offset.checked_add(1) else {
            break;
        };
        let Some(atom) = bytes.get(offset..).and_then(CompactIndexAtom::read) else {
            offset = next_offset;
            continue;
        };
        let width = atom.raw().len();
        let Some(disc_start) = offset.checked_add(width) else {
            break;
        };
        let Some(disc_end) = disc_start.checked_add(DISCRIMINATOR.len()) else {
            break;
        };
        if bytes.get(disc_start..disc_end) != Some(&DISCRIMINATOR) {
            offset = next_offset;
            continue;
        }
        references.push(LocatedCompactIndex { atom, offset });
        offset = disc_end;
    }
    references
}

pub(crate) fn expression_declaration_name(bytes: &[u8]) -> Option<ExpressionDeclarationName<'_>> {
    let mut literal = None;
    let mut multiple_literals = false;
    let (offset, name) = unique_candidate(
        bytes
            .len()
            .checked_sub(4)
            .into_iter()
            .flat_map(|last| 0..last)
            .filter_map(|at| {
                if bytes[at] != 0x04 {
                    return None;
                }
                let declared = usize::from(*bytes.get(at.checked_add(1)?)?);
                if declared < 4 {
                    return None;
                }
                let end = at.checked_add(declared)?;
                let raw = bytes.get(at.checked_add(2)?..end)?;
                if bytes.get(end) != Some(&0) {
                    return None;
                }
                let value = std::str::from_utf8(raw).ok()?;
                let Some(name) = ParameterName::<_, u32>::parse(value) else {
                    if crate::formula::constant(value).is_some() && literal.replace(value).is_some()
                    {
                        multiple_literals = true;
                    }
                    return None;
                };
                Some((at, name))
            }),
    )?;
    let literal = (!multiple_literals).then_some(literal).flatten();
    Some(ExpressionDeclarationName {
        offset,
        name,
        literal,
        cached_value: expression_declaration_cache(bytes),
    })
}

fn expression_declaration_cache(bytes: &[u8]) -> Option<FiniteReal> {
    unique_candidate(
        (0..bytes.len())
            .filter_map(|offset| expression_cache_lane(&bytes[offset..]).map(|(value, _)| value)),
    )
}

fn expression_cache_lane(bytes: &[u8]) -> Option<(FiniteReal, usize)> {
    let forms: &[(usize, usize)] = match bytes {
        [0x02, 0x01 | 0x03, 0x82, 0xcc | 0xc8, 0x01, _, ..] => &[(6, 3), (5, 1)],
        [0x02, 0x03, 0x01, 0x0c, ..] => &[(4, 1)],
        [0x22, 0x01, 0x82, 0xc8, 0x01, ..] => &[(5, 1)],
        _ => return None,
    };
    unique_candidate(forms.iter().filter_map(|&(mut at, count)| {
        let mut first = None;
        for index in 0..count {
            let tail = bytes.get(at..)?;
            let (value, width) = match tail.first()? {
                0 => (Some(FiniteReal::ZERO), 1),
                1 => (Some(FiniteReal::ONE), 1),
                2 => (FiniteReal::new(2.0), 1),
                _ => {
                    let atom = pattern::PatternAtom::read(tail)?;
                    (Some(atom.value()), atom.raw().len())
                }
            };
            if index == 0 {
                first = value;
            }
            at = at.checked_add(width)?;
        }
        let end = at.checked_add(2)?;
        matches!(bytes.get(at..end), Some([0xf0, 0x00 | 0x01])).then_some((first?, end))
    }))
}

pub(crate) struct UnindexedExpressionCache<'a> {
    pub(crate) name: &'a str,
    pub(crate) formula: Option<&'a str>,
    pub(crate) value: FiniteReal,
}

pub(crate) fn unindexed_expression_caches(bytes: &[u8]) -> Vec<UnindexedExpressionCache<'_>> {
    let mut values = Vec::new();
    for start in 0..bytes.len() {
        let parsed = (|| {
            (bytes.get(start) == Some(&0x04)).then_some(())?;
            let name_len = usize::from(*bytes.get(start.checked_add(1)?)?);
            let name_end = start.checked_add(name_len)?;
            let name = std::str::from_utf8(bytes.get(start.checked_add(2)?..name_end)?).ok()?;
            (!name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
            .then_some(())?;
            (bytes.get(name_end) == Some(&0)).then_some(())?;
            let field_start = name_end.checked_add(1)?;
            let (formula, after_field) = match bytes.get(field_start)? {
                0x04 => {
                    let formula_len = usize::from(*bytes.get(field_start.checked_add(1)?)?);
                    let end = field_start.checked_add(formula_len)?;
                    let text =
                        std::str::from_utf8(bytes.get(field_start.checked_add(2)?..end)?).ok()?;
                    (bytes.get(end) == Some(&0)).then_some(())?;
                    (Some(text), end.checked_add(1)?)
                }
                0x06 => {
                    let index_start = field_start.checked_add(1)?;
                    let index = CompactIndexAtom::read(bytes.get(index_start..)?)?;
                    (
                        None,
                        index_start.checked_add(usize::from(index.byte_len()))?,
                    )
                }
                _ => return None,
            };
            let mut header = after_field;
            match bytes.get(header..)? {
                [0xff, 0, ..] => header = header.checked_add(2)?,
                [0xff, 1, 2, ..] => {
                    header = header.checked_add(3)?;
                    let index = state_index::StateIndexToken::read_at(bytes, header)?;
                    header = header.checked_add(usize::from(index.byte_len()))?;
                }
                _ => return None,
            }
            matches!(bytes.get(header), Some(0x0a | 0x0b)).then_some(())?;
            header = header.checked_add(1)?;
            let zeroes = take_at(bytes, &mut header, 10)?;
            zeroes.iter().all(|byte| *byte == 0).then_some(())?;
            let mut at = header;
            match bytes.get(at..)? {
                [0x11, ..] => {
                    at = at.checked_add(1)?;
                    let index = state_index::StateIndexToken::read_at(bytes, at)?;
                    at = at.checked_add(usize::from(index.byte_len()))?;
                }
                [0x80, 0x90, _, _, ..] => at = at.checked_add(4)?,
                _ => return None,
            }
            let (value, width) = expression_cache_lane(bytes.get(at..)?)?;
            at = at.checked_add(width)?;
            let first = CompactIndexAtom::read(bytes.get(at..)?)?;
            let next = at.checked_add(usize::from(first.byte_len()))?;
            let second = CompactIndexAtom::read(bytes.get(next..)?)?;
            (first.raw() == second.raw()).then_some(())?;
            Some(UnindexedExpressionCache {
                name,
                formula,
                value,
            })
        })();
        if let Some(value) = parsed {
            values.push(value);
        }
    }
    values
}

pub(crate) fn operation_body_reference(
    record: OperationBodyInput<'_>,
) -> Option<OperationBodyReference> {
    unique_candidate(operation_body_reference_candidates(record))
}

fn operation_body_reference_candidates(
    record: OperationBodyInput<'_>,
) -> impl Iterator<Item = OperationBodyReference> + '_ {
    let mut cursor: usize = 0;
    std::iter::from_fn(move || loop {
        let window_end = cursor.checked_add(3)?;
        let window = record.bytes().get(cursor..window_end)?;
        let marker = cursor;
        cursor = cursor.checked_add(1)?;
        let body_write = marker
            .checked_sub(record.payload_start())
            .and_then(|payload_marker| {
                operation_body_write_frame_at(
                    record.payload(),
                    record.payload_offset(),
                    payload_marker,
                )
            });
        if let Some(body_write) = body_write {
            cursor = cursor.max(body_write.end_offset().checked_sub(record.offset())?);
            continue;
        }
        if window == [0x01, 0x02, 0x10] {
            let token = window_end;
            let Some(object_index) = record
                .bytes()
                .get(token..)
                .and_then(reference_index::FeatureReferenceToken::read)
            else {
                continue;
            };
            let end = token.checked_add(object_index.raw().len())?;
            if record.bytes().get(end) != Some(&0xff) {
                continue;
            }
            return Some(OperationBodyReference {
                offset: record.offset().checked_add(token)?,
                object_index,
            });
        }
    })
}

pub(crate) fn operation_body_references(
    record: OperationBodyInput<'_>,
) -> Vec<OperationBodyReference> {
    let mut references = Vec::new();
    for reference in operation_body_reference_candidates(record) {
        references.push(reference);
    }
    references
}

pub(crate) fn operation_body_write_frames(
    record: OperationPayload<'_>,
) -> Vec<BodyWriteFrame<usize>> {
    body_write_frames(record.payload(), record.payload_offset())
}

pub(crate) fn unlabeled_operation_body_write_frames(
    record: UnlabeledOperationRecord<'_>,
) -> Vec<BodyWriteFrame<usize>> {
    body_write_frames(record.payload(), record.header().end_offset())
}

fn body_write_frames(payload: &[u8], payload_offset: usize) -> Vec<BodyWriteFrame<usize>> {
    let mut relations = Vec::new();
    for marker in payload
        .windows(2)
        .enumerate()
        .filter_map(|(offset, window)| (window == [0x01, 0x02]).then_some(offset))
    {
        if let Some(write) = operation_body_write_frame_at(payload, payload_offset, marker) {
            relations.push(write);
        }
    }
    relations
}

fn operation_body_write_frame_at(
    payload: &[u8],
    payload_offset: usize,
    marker: usize,
) -> Option<BodyWriteFrame<usize>> {
    let body_identity = *payload.get(marker.checked_add(2)?)?;
    let node_start = marker.checked_add(3)?;
    let group_node = BodyWriteIndex::read(payload.get(node_start..)?)?;
    let first_end = node_start.checked_add(group_node.raw().len())?;
    (payload.get(first_end..first_end.checked_add(4)?) == Some(&[0x97, 0x75, 0x01, 0x02]))
        .then_some(())?;
    let endpoint_class_index = NonZeroU8::new(*payload.get(first_end.checked_add(4)?)?)?;
    let image_at = first_end.checked_add(5)?;
    let body_image = BodyWriteIndex::read(payload.get(image_at..)?)?;
    (payload.get(image_at.checked_add(body_image.raw().len())?) == Some(&0xff)).then_some(())?;
    BodyWriteFrame::<usize>::new(
        body_identity,
        group_node,
        endpoint_class_index,
        body_image,
        payload_offset.checked_add(marker)?,
    )
}

fn operation_state_group_table_before_counter_map(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    map_start: usize,
    base_offset: usize,
) -> Result<Option<OperationStateGroupTable>, CodecError> {
    #[derive(Clone, Copy)]
    struct GroupPath {
        last_candidate: usize,
        length: usize,
        first_start: usize,
    }

    if map_start > bytes.len() {
        return Ok(None);
    }
    let mut candidates = Vec::new();
    for at in map_start
        .checked_sub(2)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        let Some(end_at) = at.checked_add(2) else {
            break;
        };
        if !matches!(bytes.get(at..end_at), Some([0x01, 0x00 | 0x01])) {
            continue;
        }
        let Some(end) = operation_state_group_end_at(bytes, at, map_start, base_offset) else {
            continue;
        };
        candidates.push((at, end));
    }
    candidates.sort_by(|(left_start, left_end), (right_start, right_end)| {
        (left_end, left_start).cmp(&(right_end, right_start))
    });

    let mut predecessors = ctx.alloc_filled(
        candidates.len(),
        None,
        "nx operation-state group predecessors",
    )?;
    let mut best_by_end = BTreeMap::<usize, GroupPath>::new();
    for (candidate_index, (start, end)) in candidates.iter().enumerate() {
        let previous = best_by_end.get(start).copied();
        let length = match previous {
            Some(path) => path
                .length
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("nx operation-state group path overflow"))?,
            None => 1,
        };
        let path = GroupPath {
            last_candidate: candidate_index,
            length,
            first_start: previous.map_or(*start, |path| path.first_start),
        };
        predecessors[candidate_index] = previous.map(|path| path.last_candidate);
        let replace = best_by_end.get(end).is_none_or(|current| {
            path.length > current.length
                || (path.length == current.length && path.first_start < current.first_start)
        });
        if replace {
            best_by_end.insert(*end, path);
        }
    }

    let trailing_start = match map_start.checked_sub(2) {
        Some(start) if bytes.get(start..map_start) == Some(&[0x01, 0x01]) => start,
        _ => map_start,
    };
    let Some(terminal) = best_by_end.get(&trailing_start).copied() else {
        return Ok(None);
    };
    let mut path = Vec::new();
    let mut candidate = Some(terminal.last_candidate);
    while let Some(candidate_index) = candidate {
        path.push(candidate_index);
        candidate = predecessors[candidate_index];
    }
    path.reverse();
    let Some(&last) = path.last() else {
        return Ok(None);
    };
    let mut groups = Vec::new();
    for candidate in path {
        let Some(group) =
            operation_state_group_at(bytes, candidates[candidate].0, map_start, base_offset)
        else {
            return Ok(None);
        };
        groups.push(group);
    }
    let Some(trailing) = bytes.get(candidates[last].1..map_start) else {
        return Ok(None);
    };
    Ok(OperationStateGroupTable::new(groups, trailing))
}

/// Reads one row: the user where the row is the first one of a chain, then
/// `e0 timestamp:u32 BE, value, last object id, save, closing number`. The row
/// keeps the user where it is a place of one byte in the shared list.
fn audit_trail_row_at(
    bytes: &[u8],
    mut at: usize,
    end: usize,
    base_offset: usize,
) -> Option<AuditTrailRow> {
    let bytes = bytes.get(..end)?;
    let mut cursor = at;
    let mut frame_selector = None;
    if let Some(end) = held_text_end(bytes, at, ENTRY_CLASS) {
        if bytes.get(end) != Some(&NO_HELD_OBJECT) {
            return None;
        }
        cursor = end.checked_add(1)?;
        match bytes.get(at..cursor)? {
            [_, SHARED_TEXT, selector, _] => frame_selector = Some(*selector),
            _ => at = cursor,
        }
    }
    if bytes.get(cursor) != Some(&0xe0) {
        return None;
    }
    let timestamp = View::u32_be_at(bytes, cursor.checked_add(1)?)?;
    cursor = cursor.checked_add(5)?;
    let value = StateTaggedValue::read_at(bytes, cursor)?;
    cursor = cursor.checked_add(value.raw().len())?;
    let last_object_id = NumberToken::read_at(bytes, cursor)?;
    cursor = cursor.checked_add(last_object_id.raw().len())?;
    let save = ShortToken::read_at(bytes, cursor)?;
    cursor = cursor.checked_add(save.raw().len())?;
    let closing_number = ShortToken::read_at(bytes, cursor)?;
    AuditTrailRow::new(
        base_offset,
        at,
        AuditRecord {
            frame_selector,
            timestamp,
            value,
            last_object_id,
            save,
            closing_number,
        },
    )
}

/// The class ordinals of a save audit trail and of one of its entries, which
/// hold the next object of their class (`siemens_nx.md` §3.4).
const TRAIL_CLASS: u8 = 3;
const ENTRY_CLASS: u8 = 4;
const NO_HELD_OBJECT: u8 = 0;
/// The forms of a string.
const NO_TEXT: u8 = 0;
const OWN_TEXT: u8 = 3;
const SHARED_TEXT: u8 = 5;

/// The place after the class ordinal and the string of a held object: the
/// message of a trail, or the user of an entry.
fn held_text_end(bytes: &[u8], at: usize, class: u8) -> Option<usize> {
    if bytes.get(at) != Some(&class) {
        return None;
    }
    let form = at.checked_add(1)?;
    let mut end = form.checked_add(1)?;
    match *bytes.get(form)? {
        NO_TEXT => {}
        SHARED_TEXT => {
            read_index(bytes, &mut end)?;
        }
        OWN_TEXT => {
            // The text and the zero that ends it.
            let len = read_index(bytes, &mut end)?;
            let text = bytes.get(end..end.checked_add(len)?)?;
            if text.last() != Some(&0) {
                return None;
            }
            end = end.checked_add(len)?;
        }
        _ => return None,
    }
    Some(end)
}

/// The place of the last user of the chain of entries that starts at `at`,
/// before which only the users of the other entries stand.
fn last_user(bytes: &[u8], mut at: usize) -> usize {
    while let Some(next) =
        held_text_end(bytes, at, ENTRY_CLASS).filter(|next| bytes.get(*next) == Some(&ENTRY_CLASS))
    {
        at = next;
    }
    at
}

/// Reads the rows from the first one on. Only the users of the next chain
/// stand between two rows. An entry with the time 0 has no `e0` and ends the
/// rows.
fn audit_trail_rows(
    bytes: &[u8],
    start: usize,
    end: usize,
    base_offset: usize,
) -> Option<Vec<AuditTrailRow>> {
    if start >= end || end > bytes.len() {
        return None;
    }
    let mut rows: Vec<AuditTrailRow> = Vec::new();
    let mut at = start;
    while at < end {
        if let Some(row) = audit_trail_row_at(bytes, at, end, base_offset) {
            if rows
                .last()
                .is_some_and(|last| row.record().save.number() <= last.record().save.number())
            {
                return None;
            }
            at = row.local_end();
            rows.push(row);
        } else if rows.is_empty() {
            at = held_text_end(bytes, at, TRAIL_CLASS)
                .or_else(|| held_text_end(bytes, at, ENTRY_CLASS))
                .or_else(|| at.checked_add(1))?;
        } else {
            let next = last_user(bytes, at);
            if next == at {
                break;
            }
            at = next;
        }
    }
    Some(rows)
}

fn operation_state_journal_start(bytes: &[u8], product_end: usize) -> Option<usize> {
    let marker = bytes
        .get(product_end..)?
        .windows(2)
        .position(|window| window == [0x41, 0x00])?
        .checked_add(product_end)?;
    let trails = marker.checked_add(2)?;
    let mut at = trails;
    while let Some(next) = held_text_end(bytes, at, TRAIL_CLASS) {
        at = next;
    }
    if at == trails {
        return None;
    }
    if bytes.get(at) == Some(&NO_HELD_OBJECT) {
        at = at.checked_add(1)?;
    }
    Some(last_user(bytes, at))
}

fn operation_state_journal_groups_before_boundary(
    bytes: &[u8],
    start: usize,
    end: usize,
    base_offset: usize,
) -> Option<Vec<JournalGroup<usize>>> {
    if start >= end || end > bytes.len() {
        return None;
    }
    let mut groups = Vec::new();
    let mut at = start;
    let mut previous_ordinal = None;
    loop {
        let Some(group) = JournalGroup::read(bytes, at, end, base_offset) else {
            let next = last_user(bytes, at);
            if next == at || JournalGroup::read(bytes, next, end, base_offset).is_none() {
                break;
            }
            at = next;
            continue;
        };
        for row in group.rows().iter() {
            let ordinal = row.save();
            if previous_ordinal.is_some_and(|previous| ordinal <= previous) {
                return None;
            }
            previous_ordinal = Some(ordinal);
        }
        let next = group.end_offset().checked_sub(base_offset)?;
        at = next;
        groups.push(group);
    }
    (!groups.is_empty()).then_some(groups)
}

/// The one value `candidates` yields, or `None` when it yields nothing or a second value.
/// Stops reading at that second value.
pub(crate) fn unique_candidate<T>(candidates: impl IntoIterator<Item = T>) -> Option<T> {
    let mut candidate = None;
    for next in candidates {
        if candidate.is_some() {
            return None;
        }
        candidate = Some(next);
    }
    candidate
}

pub(crate) fn operation_common_frames(record: OperationPayload<'_>) -> Vec<CommonFrame<usize>> {
    let decode = |start: usize, marker| {
        if marker == [1, 1, 1] && record.name() != "DELETE" {
            return None;
        }
        let bytes = record.payload().get(start..)?;
        let prefix = CommonFramePrefix::read(bytes, marker)?;
        let state_at = prefix.byte_len();
        let state_end = state_at.checked_add(8)?;
        let state = bytes.get(state_at..state_end)?.try_into().ok()?;
        let suffix = CommonFrameSuffix::read(bytes.get(state_end..)?)?;
        CommonFrame::<usize>::new(
            prefix,
            state,
            suffix,
            record.payload_offset().checked_add(start)?,
        )
    };
    let mut frames = Vec::new();
    for start in 0..record.payload().len() {
        if let Some(frame) = decode(start, [1, 3, 2]) {
            frames.push(frame);
        }
        if let Some(frame) = decode(start, [1, 1, 1]) {
            frames.push(frame);
        }
    }
    frames.sort_by_key(CommonFrame::<usize>::offset);
    frames
}

pub(crate) fn operation_terminal_frame(
    record: OperationPayload<'_>,
) -> Option<OperationTerminalFrame> {
    let terminator = record.payload().len().checked_sub(1)?;
    if record.payload().get(terminator) != Some(&0) {
        return None;
    }
    let common_frames = operation_common_frames(record);
    unique_candidate((0..terminator).rev().take(9).filter_map(|start| {
        let suffix = CommonFrameSuffix::read(record.payload().get(start..)?)?;
        (start.checked_add(suffix.byte_len())? == record.payload().len()).then_some(())?;
        let frame =
            TerminalFrame::<usize>::new(suffix, record.payload_offset().checked_add(start)?)?;
        let immediate_common_frame_offset = common_frames
            .iter()
            .find(|common| {
                common.local_ordinal_offset() == frame.offset()
                    && common.end_offset() == frame.end_offset()
            })
            .map(CommonFrame::<usize>::offset);
        Some(OperationTerminalFrame {
            immediate_common_frame_offset,
            frame,
        })
    }))
}

pub(crate) fn data_block_object_references(bytes: &[u8]) -> Vec<DataBlockObjectReference> {
    let mut references = Vec::new();
    let mut at: usize = 0;
    while let Some(window_end) = at.checked_add(5) {
        if window_end > bytes.len() {
            break;
        }
        let Some(next_at) = at.checked_add(1) else {
            break;
        };
        let Some(token) = at.checked_add(2) else {
            break;
        };
        if bytes.get(at..token) != Some(&[0x04, 0x00]) {
            at = next_at;
            continue;
        }
        let Some(object_index) = bytes
            .get(token..)
            .and_then(reference_index::FeatureReferenceToken::read)
        else {
            at = next_at;
            continue;
        };
        let Some(end) = token.checked_add(object_index.raw().len()) else {
            break;
        };
        let Some(after) = end.checked_add(2) else {
            break;
        };
        if bytes.get(end..after) != Some(&[0x02, 0x0b]) {
            at = next_at;
            continue;
        }
        references.push(DataBlockObjectReference {
            offset: token,
            object_index,
        });
        at = after;
    }
    references
}

fn boolean_operations_with_labels(
    bytes: &[u8],
    base_offset: usize,
    labels: &[OperationLabel<'_>],
) -> Vec<BooleanOperation> {
    const BODY_HEADER: &[u8] = &[
        0x31, 0x00, 0x00, 0x01, 0x00, 0x14, 0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b, 0x03,
        0x00, 0x00, 0xe0, 0x7f, 0xff, 0xff, 0xff, 0x01, 0x01,
    ];
    let mut operations = Vec::new();
    for label in labels.iter().copied() {
        let operation = (|| {
            let kind = match label.value {
                "UNITE" => BooleanOperationKind::Unite,
                "SUBTRACT" => BooleanOperationKind::Subtract,
                "INTERSECT" => BooleanOperationKind::Intersect,
                _ => return None,
            };
            let at = label.header.end_offset().checked_sub(base_offset)?;
            let label_len = usize::from(*bytes.get(at.checked_add(1)?)?);
            let label_end = at.checked_add(label_len)?.checked_add(1)?;
            let body_end = label_end.checked_add(BODY_HEADER.len())?;
            if bytes.get(label_end..body_end) != Some(BODY_HEADER) {
                return None;
            }
            let (targets, next) = counted_feature_object_indices(bytes, base_offset, body_end)?;
            if targets.len() != 1 || bytes.get(next) != Some(&0) {
                return None;
            }
            let (tools, end) =
                counted_feature_object_indices(bytes, base_offset, next.checked_add(1)?)?;
            if tools.is_empty() || bytes.get(end) != Some(&0) {
                return None;
            }
            let target = targets.into_iter().next()?;
            Some(BooleanOperation {
                offset: label.header.end_offset(),
                kind,
                target,
                tools,
            })
        })();
        if let Some(operation) = operation {
            operations.push(operation);
        }
    }
    operations
}

fn counted_feature_object_indices(
    bytes: &[u8],
    base_offset: usize,
    at: usize,
) -> Option<(Vec<PayloadObjectReference>, usize)> {
    if bytes.get(at) != Some(&0x01) {
        return None;
    }
    let count = bytes
        .get(at.checked_add(1)?)
        .and_then(|value| usize::from(*value).checked_sub(1))?;
    let mut cursor = at.checked_add(2)?;
    let mut values = Vec::new();
    for _ in 0..count {
        let value = ReferenceIndexToken::read_feature(bytes.get(cursor..)?)?;
        values.push(PayloadObjectReference {
            offset: base_offset.checked_add(cursor)?,
            token: value,
        });
        cursor = cursor.checked_add(value.raw().len())?;
    }
    Some((values, cursor))
}

pub(crate) fn counted_record_references(
    bytes: &[u8],
    base_offset: usize,
    record_count: usize,
) -> Vec<LocatedReference<u16>> {
    let mut references = Vec::new();
    let mut at: usize = 0;
    while let Some(window_end) = at.checked_add(5) {
        if window_end > bytes.len() {
            break;
        }
        let Some(next_at) = at.checked_add(1) else {
            break;
        };
        if bytes[at] != 0x01 || bytes[next_at] < 2 {
            at = next_at;
            continue;
        }
        let Some(count) = bytes[next_at].checked_sub(1).map(usize::from) else {
            at = next_at;
            continue;
        };
        let Some(entries_start) = at.checked_add(2) else {
            break;
        };
        let Some(end) = count
            .checked_mul(3)
            .and_then(|span| entries_start.checked_add(span))
        else {
            at = next_at;
            continue;
        };
        if end > bytes.len() {
            at = next_at;
            continue;
        }
        let start_len = references.len();
        let mut complete = true;
        for index in 0..count {
            let Some(token) = index
                .checked_mul(3)
                .and_then(|off| entries_start.checked_add(off))
            else {
                complete = false;
                break;
            };
            let Some(value) = token
                .checked_add(1)
                .and_then(|val_at| View::u16_be_at(bytes, val_at))
                .filter(|&value| {
                    bytes.get(token) == Some(&0x90) && usize::from(value) < record_count
                })
            else {
                complete = false;
                break;
            };
            let Some(offset) = base_offset.checked_add(token) else {
                complete = false;
                break;
            };
            references.push(LocatedReference { offset, value });
        }
        if !complete {
            references.truncate(start_len);
            at = next_at;
            continue;
        }
        at = end;
    }
    references
}

fn record_references(bytes: &[u8], base_offset: usize) -> Vec<LocatedReference<DirectReference>> {
    let parsed = references(bytes, base_offset);
    let mut out = Vec::new();
    for reference in parsed
        .iter()
        .copied()
        .filter(|reference| matches!(reference.value, DirectReference::PersistentHandle(_)))
    {
        out.push(reference);
    }
    for (persistent, tagged) in parsed.iter().zip(parsed.iter().skip(1)) {
        let adjacent = persistent
            .offset
            .checked_add(5)
            .is_some_and(|offset| tagged.offset == offset);
        if matches!(persistent.value, DirectReference::PersistentHandle(_))
            && matches!(tagged.value, DirectReference::Tagged28(_))
            && adjacent
        {
            out.push(*tagged);
        }
    }
    out.sort_by_key(|item| item.offset);
    out
}

pub(crate) fn references(
    bytes: &[u8],
    base_offset: usize,
) -> Vec<LocatedReference<DirectReference>> {
    let mut out = Vec::new();
    let mut at: usize = 0;
    while at < bytes.len() {
        let Some(next_at) = at.checked_add(1) else {
            break;
        };
        if bytes[at] == 0xe0 {
            if let Some(value) = View::u32_be_at(bytes, next_at) {
                let Some(offset) = base_offset.checked_add(at) else {
                    break;
                };
                out.push(LocatedReference {
                    offset,
                    value: DirectReference::PersistentHandle(value),
                });
                let Some(after) = at.checked_add(5) else {
                    break;
                };
                at = after;
                continue;
            }
        } else if bytes[at] & 0xf0 == 0xc0 {
            if let Some(value) = View::u32_be_at(bytes, at) {
                let Some(offset) = base_offset.checked_add(at) else {
                    break;
                };
                out.push(LocatedReference {
                    offset,
                    value: DirectReference::Tagged28(Tagged28::from_word(value)),
                });
                let Some(after) = at.checked_add(4) else {
                    break;
                };
                at = after;
                continue;
            }
        }
        at = next_at;
    }
    out
}

fn values_at_marker<'a, T>(
    bytes: &'a [u8],
    marker: &[u8],
    mut bounds: impl FnMut(usize) -> Option<(usize, usize)>,
    mut build: impl FnMut(usize, &'a str) -> Option<T>,
) -> Vec<T> {
    scan::prefix_matches(bytes, marker)
        .filter_map(|offset| {
            let (start, len) = bounds(offset)?;
            let end = start.checked_add(len)?;
            let raw = bytes.get(start..end)?;
            (bytes.get(end) == Some(&0)).then_some(())?;
            let text = std::str::from_utf8(raw).ok()?;
            build(offset, text)
        })
        .collect()
}

pub(crate) fn string_values(bytes: &[u8], base_offset: usize) -> Vec<StringValue<'_>> {
    const MARKER: &[u8] = &[0x66, 0x32, 0x03];

    values_at_marker(
        bytes,
        MARKER,
        |offset| {
            let declared = usize::from(*bytes.get(offset.checked_add(3)?)?);
            let text_len = declared.checked_sub(2)?;
            Some((offset.checked_add(4)?, text_len))
        },
        |offset, text| {
            Some(StringValue {
                offset: base_offset.checked_add(offset)?,
                value: PrintableString::new(text).ok()?,
            })
        },
    )
}

/// Decode complete `03 26, canonical UUID text, 00` values in `bytes`.
pub(crate) fn uuid_string_values(bytes: &[u8], base_offset: usize) -> Vec<UuidStringValue<'_>> {
    const MARKER: &[u8] = &[0x03, 0x26];
    const TEXT_LEN: usize = 36;

    values_at_marker(
        bytes,
        MARKER,
        |offset| Some((offset.checked_add(MARKER.len())?, TEXT_LEN)),
        |offset, text| {
            Some(UuidStringValue {
                offset: base_offset.checked_add(offset)?,
                value: crate::canonical_uuid::CanonicalUuid::new(text).ok()?,
            })
        },
    )
}

pub(crate) fn surface_payload_strings(bytes: &[u8]) -> Vec<SurfacePayloadString<'_>> {
    const MARKER: &[u8] = &[0x66, 0x1b, 0x03];

    values_at_marker(
        bytes,
        MARKER,
        |offset| {
            let text_len = usize::from(*bytes.get(offset.checked_add(MARKER.len())?)?);
            Some((offset.checked_add(MARKER.len())?.checked_add(1)?, text_len))
        },
        |offset, text| {
            Some(SurfacePayloadString {
                offset,
                value: crate::payload_text::PayloadText::new(text).ok()?,
            })
        },
    )
}

pub(crate) fn numeric_expressions(bytes: &[u8]) -> Vec<NumericExpression<'_>> {
    if !cadmpeg_core::bytes::contains(bytes, b"hostglobalvariables") {
        return Vec::new();
    }
    let mut expressions = Vec::new();
    for offset in scan::prefix_matches(bytes, b"(Number [") {
        let Some(start) = offset.checked_sub(3) else {
            continue;
        };
        let Some(expression) = numeric_expression_at(&bytes[start..], start, None) else {
            continue;
        };
        expressions.push(expression);
    }
    expressions
}

pub(super) fn section_envelopes(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut envelopes = Vec::new();
    let mut at: usize = 0;
    while at.checked_add(16).is_some_and(|end| end <= bytes.len()) {
        let Some(relative) = bytes
            .get(at..)
            .and_then(|tail| cadmpeg_core::bytes::find(tail, &[0xff; 4]))
        else {
            break;
        };
        let Some(offset) = at.checked_add(relative) else {
            break;
        };
        let Some(payload_len) = offset
            .checked_add(8)
            .and_then(|len_at| View::u32_be_at(bytes, len_at))
            .map(cadmpeg_core::decode::index_from_u32)
        else {
            break;
        };
        let Some(retry_at) = offset.checked_add(4) else {
            break;
        };
        let standard_end = offset
            .checked_add(16)
            .and_then(|header_end| header_end.checked_add(payload_len));
        let compact_terminal_end = offset
            .checked_add(12)
            .and_then(|header_end| header_end.checked_add(payload_len))
            .filter(|end| *end == bytes.len());
        let Some(end) = standard_end
            .filter(|end| *end <= bytes.len())
            .or(compact_terminal_end)
        else {
            at = retry_at;
            continue;
        };
        let magic_ok = offset
            .checked_add(12)
            .zip(offset.checked_add(14))
            .is_some_and(|(start, stop)| bytes.get(start..stop) == Some(b"OM"));
        if !magic_ok || end > bytes.len() {
            at = retry_at;
            continue;
        }
        envelopes.push((offset, end));
        at = end;
    }
    envelopes
}

pub(crate) fn sections(bytes: &[u8]) -> Result<Vec<Section<'_>>, CodecError> {
    let mut out = Vec::new();
    for (offset, end) in section_envelopes(bytes) {
        let schema_start = offset
            .checked_add(16)
            .ok_or_else(|| CodecError::malformed("NX section offset overflow"))?;
        let type_registry = registry::type_registry(bytes, schema_start, end);
        let field_owner_count = type_registry.field_owner_count;
        let types = type_registry.definitions;
        let field_start = type_registry.field_start;
        let record_area_pointer = section_record_area_pointer(bytes, offset, field_start, end)
            .or_else(|| {
                legacy_feature_record_area_pointer(bytes, offset, field_start, end, &types)
            });
        let (fields, record_area_offset) =
            if let Some((record_area_offset, pointer_offset)) = record_area_pointer {
                (
                    registry::all_field_definitions(
                        bytes,
                        field_start,
                        pointer_offset,
                        field_owner_count,
                    ),
                    Some(record_area_offset),
                )
            } else {
                (
                    registry::field_definitions(bytes, field_start, end, field_owner_count)?,
                    None,
                )
            };
        let record_area = record_area_offset
            .map(|start| {
                let slice = bytes
                    .get(start..end)
                    .ok_or_else(|| CodecError::malformed("NX record area range out of bounds"))?;
                Ok::<_, CodecError>(RecordArea {
                    offset: start,
                    bytes: slice,
                })
            })
            .transpose()?;
        let (operation_headers, cached_operation_labels) = match record_area {
            Some(area) => {
                let headers = validated_operation_headers(area.bytes, area.offset);
                let labels = operation_labels(area.bytes, area.offset, &headers);
                (headers, labels)
            }
            None => (Vec::new(), Vec::new()),
        };
        let byte_len = end
            .checked_sub(offset)
            .ok_or_else(|| CodecError::malformed("NX section byte length underflow"))?;
        out.push(Section {
            offset,
            byte_len,
            types: types.into(),
            fields: fields.into(),
            type_registry_complete: field_owner_count.is_some(),
            record_area,
            operation_headers: operation_headers.into(),
            cached_operation_labels: cached_operation_labels.into(),
        });
    }
    Ok(out)
}

fn section_record_area_pointer(
    bytes: &[u8],
    section_offset: usize,
    schema_start: usize,
    section_end: usize,
) -> Option<(usize, usize)> {
    unique_candidate(
        (schema_start..section_end.checked_sub(3)?).filter_map(|at| {
            let relative = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
            let target = section_offset.checked_add(relative)?;
            (target >= at.checked_add(4)? && target.checked_add(15)? <= section_end)
                .then_some(())?;
            ProductRecord::read(
                bytes.get(target.checked_add(12)?..section_end)?,
                ProductRecordForm::Modern,
            )
            .is_some()
            .then_some((target, at))
        }),
    )
}

fn legacy_feature_record_area_pointer(
    bytes: &[u8],
    section_offset: usize,
    schema_start: usize,
    section_end: usize,
    types: &[TypeDefinition<'_>],
) -> Option<(usize, usize)> {
    if !types
        .iter()
        .any(|definition| definition.name == "UGS::FEATURE_RECORD")
    {
        return None;
    }
    unique_candidate(
        (schema_start..section_end.checked_sub(4)?).filter_map(|at| {
            if bytes.get(at) != Some(&0x01) {
                return None;
            }
            let relative = usize::try_from(View::u32_le_at(bytes, at.checked_add(1)?)?).ok()?;
            let target = section_offset.checked_add(relative)?.checked_add(1)?;
            (target >= at.checked_add(5)? && target.checked_add(12)? <= section_end)
                .then_some(())?;
            View::u32_le_at(bytes, target)?;
            View::u32_le_at(bytes, target.checked_add(4)?)?;
            View::u32_le_at(bytes, target.checked_add(8)?)?;
            ProductRecord::read(
                bytes.get(target.checked_add(12)?..section_end)?,
                ProductRecordForm::LegacyFeature,
            )?;
            Some((target, at))
        }),
    )
}

#[derive(Debug, Clone, Copy)]
struct ProductRecordRange {
    start: usize,
    end: usize,
}

#[derive(Debug, Clone)]
enum IndexedCandidateKind<'a> {
    Fixed(FixedIndex<'a>),
    OffsetOnly(OffsetIndex<'a>),
}

#[derive(Debug, Clone)]
struct IndexedCandidate<'a> {
    discovery_order: usize,
    kind: IndexedCandidateKind<'a>,
}

impl<'a> IndexedCandidate<'a> {
    fn start(&self) -> usize {
        match &self.kind {
            IndexedCandidateKind::Fixed(index) => index.index_start(),
            IndexedCandidateKind::OffsetOnly(index) => index.index_start(),
        }
    }

    fn source(&self) -> &'a [u8] {
        match &self.kind {
            IndexedCandidateKind::Fixed(index) => index.source(),
            IndexedCandidateKind::OffsetOnly(index) => index.source(),
        }
    }

    fn base(&self) -> usize {
        match &self.kind {
            IndexedCandidateKind::Fixed(index) => index.base(),
            IndexedCandidateKind::OffsetOnly(_) => 0,
        }
    }

    fn registry_span(&self) -> Option<usize> {
        self.start().checked_sub(self.base())
    }
}

// resource-cap: MAX_INDEXED_SECTION_REGISTRY_WORK = 4
pub(crate) const MAX_INDEXED_SECTION_REGISTRY_WORK: usize = 1 << 28;

fn product_record_range_at(bytes: &[u8], offset: usize) -> Option<ProductRecordRange> {
    let suffix = bytes.get(offset..)?;
    let layout = ProductRecord::read(suffix, ProductRecordForm::Modern)?;
    Some(ProductRecordRange {
        start: offset,
        end: offset.checked_add(layout.byte_len())?,
    })
}

fn record_area_product_end(bytes: &[u8], offset: usize) -> Option<usize> {
    let suffix = bytes.get(offset..)?;
    let layout = ProductRecord::read(suffix, ProductRecordForm::Modern)
        .or_else(|| ProductRecord::read(suffix, ProductRecordForm::LegacyFeature))?;
    offset.checked_add(layout.byte_len())
}

fn product_record_count_within(ranges: &[ProductRecordRange], lower: usize, upper: usize) -> usize {
    let first = ranges.partition_point(|range| range.start < lower);
    let end = ranges.partition_point(|range| range.end <= upper);
    let Some(contained) = ranges.get(first..end) else {
        return 0;
    };
    contained.len()
}

fn select_outer_indexed_candidates(
    mut candidates: Vec<IndexedCandidate<'_>>,
) -> Vec<IndexedCandidate<'_>> {
    candidates.sort_by(|left, right| {
        left.start()
            .cmp(&right.start())
            .then_with(|| right.source().len().cmp(&left.source().len()))
    });
    let mut furthest_end = 0;
    candidates.retain(|candidate| {
        if candidate.source().len() <= furthest_end {
            return false;
        }
        furthest_end = candidate.source().len();
        true
    });
    candidates.sort_by_key(|candidate| candidate.discovery_order);
    candidates
}

fn materialize_indexed_candidate(candidate: IndexedCandidate<'_>) -> IndexedSection<'_> {
    let bytes = candidate.source();
    let entity_index_offset = candidate.start();
    let base = match &candidate.kind {
        IndexedCandidateKind::Fixed(index) => index.base(),
        IndexedCandidateKind::OffsetOnly(_) => 0,
    };
    let type_registry = registry::type_registry(bytes, base, entity_index_offset);
    let fields = registry::all_field_definitions(
        bytes,
        type_registry.field_start,
        entity_index_offset,
        type_registry.field_owner_count,
    );
    let (object_id_table_offset, store) = match candidate.kind {
        IndexedCandidateKind::Fixed(index) => (
            index.object_id_table_offset(),
            IndexedStore::Fixed {
                records: {
                    let mut records = Vec::new();
                    for record in index.records() {
                        records.push(record);
                    }
                    records.into()
                },
            },
        ),
        IndexedCandidateKind::OffsetOnly(index) => {
            let control = index.control();
            (
                control.offset,
                IndexedStore::OffsetOnly {
                    control,
                    column_storage: index.column_storage(),
                    records: {
                        let mut records = Vec::new();
                        for record in index.records() {
                            records.push(record);
                        }
                        records.into()
                    },
                },
            )
        }
    };
    IndexedSection {
        base,
        entity_index_offset,
        object_id_table_offset,
        types: type_registry.definitions.into(),
        fields: fields.into(),
        type_registry_complete: type_registry.field_owner_count.is_some(),
        store,
    }
}

pub(crate) fn indexed_sections<'a>(
    bytes: &'a [u8],
    budget: &WorkBudget,
) -> Vec<IndexedSection<'a>> {
    let mut candidates = Vec::new();
    let envelopes = section_envelopes(bytes);
    let mut seen_record_starts = BTreeSet::new();
    let mut product_record_ranges = Vec::new();
    for one_at in memchr::memchr_iter(0x01, bytes) {
        let Some(offset) = one_at.checked_sub(1) else {
            continue;
        };
        if !matches!(bytes[offset], 0x04 | 0x05) {
            continue;
        }
        if let Some(range) = product_record_range_at(bytes, offset) {
            product_record_ranges.push(range);
        }
    }
    let descending_u32_edges = DescendingU32Edges::new(bytes);
    if let Some(last) = bytes.len().checked_sub(4) {
        for table in 0..last {
            let Some(count) =
                View::u32_le_at(bytes, table).map(cadmpeg_core::decode::index_from_u32)
            else {
                continue;
            };
            if !(2..=100_000).contains(&count) {
                continue;
            }
            let Some(index_len) = count.checked_add(1).and_then(|n| n.checked_mul(4)) else {
                continue;
            };
            let Some(index_start) = table.checked_sub(index_len) else {
                continue;
            };
            let Some(table_end) = count
                .checked_mul(4)
                .and_then(|length| length.checked_add(4))
                .and_then(|length| table.checked_add(length))
            else {
                continue;
            };
            let Some(product) = bytes
                .get(table_end..)
                .and_then(|suffix| ProductRecord::read(suffix, ProductRecordForm::IndexedRoot))
            else {
                continue;
            };
            if View::u32_le_at(bytes, index_start) != Some(0) {
                continue;
            }
            let Some(first) = index_start
                .checked_add(4)
                .and_then(|slot| View::u32_le_at(bytes, slot))
                .map(cadmpeg_core::decode::index_from_u32)
            else {
                continue;
            };
            let section_base = unique_candidate(envelopes.iter().filter_map(|(offset, end)| {
                if index_start < offset.checked_add(16)? || table_end >= *end {
                    return None;
                }
                let payload_len = cadmpeg_core::decode::index_from_u32(View::u32_be_at(
                    bytes,
                    offset.checked_add(8)?,
                )?);
                if offset.checked_add(16)?.checked_add(payload_len)? != *end {
                    return None;
                }
                let base = offset.checked_add(14)?;
                let first_boundary = base.checked_add(first)?;
                let last_index = index_start.checked_add(count.checked_mul(4)?)?;
                let last =
                    cadmpeg_core::decode::index_from_u32(View::u32_le_at(bytes, last_index)?);
                let last_boundary = base.checked_add(last)?;
                (first_boundary >= table_end.checked_add(product.byte_len())?
                    && last_boundary <= *end)
                    .then_some(base)
            }));
            if section_base.is_none() && bytes.get(table_end) == Some(&6) {
                continue;
            }
            let Some(base) = section_base.or_else(|| table_end.checked_sub(first)) else {
                continue;
            };
            let Some(index) =
                FixedIndex::new(&descending_u32_edges, index_start, count, base, table)
            else {
                continue;
            };
            if !seen_record_starts.insert(table_end) {
                continue;
            }
            candidates.push(IndexedCandidate {
                discovery_order: candidates.len(),
                kind: IndexedCandidateKind::Fixed(index),
            });
        }
    }
    if let Some(last_offset) = bytes.len().checked_sub(4).filter(|_| bytes.len() >= 12) {
        for count_offset in 8..last_offset {
            let Some(record_count) =
                View::u32_le_at(bytes, count_offset).map(cadmpeg_core::decode::index_from_u32)
            else {
                continue;
            };
            if !(2..=100_000).contains(&record_count) {
                continue;
            }
            let Some(offset_count) = record_count.checked_add(2) else {
                continue;
            };
            let Some(index_len) = offset_count.checked_mul(4) else {
                continue;
            };
            let Some(index_start) = count_offset.checked_sub(index_len) else {
                continue;
            };
            let Some(first) =
                View::u32_le_at(bytes, index_start).map(cadmpeg_core::decode::index_from_u32)
            else {
                continue;
            };
            let Some(second) = index_start
                .checked_add(4)
                .and_then(|slot| View::u32_le_at(bytes, slot))
                .map(cadmpeg_core::decode::index_from_u32)
            else {
                continue;
            };
            let Some(third) = index_start
                .checked_add(8)
                .and_then(|slot| View::u32_le_at(bytes, slot))
                .map(cadmpeg_core::decode::index_from_u32)
            else {
                continue;
            };
            let Some(last) = count_offset
                .checked_sub(4)
                .and_then(|slot| View::u32_le_at(bytes, slot))
                .map(cadmpeg_core::decode::index_from_u32)
            else {
                continue;
            };
            if count_offset.checked_add(4).is_none_or(|end| first < end)
                || first >= second
                || second > third
                || third > last
                || last > bytes.len()
            {
                continue;
            }
            let product_record_count =
                product_record_count_within(&product_record_ranges, first, second).checked_add(
                    product_record_count_within(&product_record_ranges, second, third),
                );
            if product_record_count != Some(1) {
                continue;
            }
            let Some(index) = OffsetIndex::new(
                &descending_u32_edges,
                index_start,
                offset_count,
                count_offset,
            ) else {
                continue;
            };
            if !seen_record_starts.insert(second) {
                continue;
            }
            candidates.push(IndexedCandidate {
                discovery_order: candidates.len(),
                kind: IndexedCandidateKind::OffsetOnly(index),
            });
        }
    }
    let mut sections = Vec::new();
    for candidate in select_outer_indexed_candidates(candidates) {
        if candidate
            .registry_span()
            .is_some_and(|span| !budget.charge_by(span))
        {
            break;
        }
        sections.push(materialize_indexed_candidate(candidate));
    }
    sections
}

pub(crate) fn store_version(
    bytes: &[u8],
    base_offset: usize,
    form: ProductRecordForm,
) -> Option<StoreVersion<'_>> {
    bytes
        .len()
        .checked_sub(3)
        .into_iter()
        .flat_map(|last| 0..last)
        .find_map(|at| {
            let product = ProductRecord::read(&bytes[at..], form)?;
            Some(StoreVersion {
                offset: base_offset.checked_add(at)?,
                value: product.text(),
            })
        })
}

fn offset_store_control_values(bytes: &[u8]) -> Option<NonEmpty<ControlWord24>> {
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    NonEmpty::new(
        bytes
            .chunks_exact(4)
            .map(|word| (word[0] == 0).then(|| ControlWord24::new([word[1], word[2], word[3]]))),
    )?
    .transpose()
}

pub(crate) fn offset_store_control_class_ordinals(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<Vec<u32>>, cadmpeg_core::CodecError> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Ok(None);
    }
    let value_at = |index: usize| {
        let start = index.checked_mul(4)?;
        let end = start.checked_add(4)?;
        let word = bytes.get(start..end)?;
        (word[0] == 0).then(|| ControlWord24::new([word[1], word[2], word[3]]).value())
    };
    let count = bytes.len() / 4;
    if (0..count).any(|index| value_at(index).is_none()) {
        return Ok(None);
    }
    let Some(last_index) = count.checked_sub(1) else {
        return Ok(None);
    };
    let mut suffix_minima = ctx.alloc_filled(count, u32::MAX, "nx offset-store suffix minima")?;
    for index in (0..last_index).rev() {
        let Some(next_index) = index.checked_add(1) else {
            return Ok(None);
        };
        let Some(next) = value_at(next_index) else {
            return Ok(None);
        };
        suffix_minima[index] = suffix_minima[next_index].min(next);
    }
    let mut identities = BTreeSet::new();
    let mut maximum_identity = 0;
    let mut boundary = None;
    for (index, minimum) in suffix_minima.iter().take(last_index).enumerate() {
        let Some(identity) = value_at(index) else {
            return Ok(None);
        };
        if identities.contains(&identity) {
            break;
        }
        identities.insert(identity);
        maximum_identity = maximum_identity.max(identity);
        let Some(next_index) = index.checked_add(1) else {
            return Ok(None);
        };
        if maximum_identity < *minimum && boundary.replace(next_index).is_some() {
            return Ok(None);
        }
    }
    let Some(boundary) = boundary else {
        return Ok(None);
    };
    let mut ordinals = Vec::new();
    for index in 0..boundary {
        let Some(identity) = value_at(index) else {
            return Ok(None);
        };
        ordinals.push(identity);
    }
    Ok(Some(ordinals))
}

fn joined_control_byte(control: &[u8], first_record: &[u8], offset: usize) -> Option<u8> {
    if offset < control.len() {
        control.get(offset).copied()
    } else {
        first_record
            .get(offset.checked_sub(control.len())?)
            .copied()
    }
}

fn joined_control_u32_le(control: &[u8], first_record: &[u8], offset: usize) -> Option<u32> {
    Some(
        u32::from(joined_control_byte(control, first_record, offset)?)
            | (u32::from(joined_control_byte(
                control,
                first_record,
                offset.checked_add(1)?,
            )?) << 8)
            | (u32::from(joined_control_byte(
                control,
                first_record,
                offset.checked_add(2)?,
            )?) << 16)
            | (u32::from(joined_control_byte(
                control,
                first_record,
                offset.checked_add(3)?,
            )?) << 24),
    )
}

fn offset_store_product_anchored_form(
    control: &[u8],
    first_record: &[u8],
) -> Option<OffsetStoreControlForm> {
    let (product_offset, leading_width, leading_value) = (|| {
        let product_offset = unique_candidate(
            (0..control.len())
                .filter(|offset| {
                    ProductRecord::read(&control[*offset..], ProductRecordForm::Modern).is_some()
                })
                .chain(
                    (0..first_record.len())
                        .filter(|offset| {
                            ProductRecord::read(&first_record[*offset..], ProductRecordForm::Modern)
                                .is_some()
                        })
                        .filter_map(|offset| control.len().checked_add(offset)),
                ),
        )?;
        let leading_width = product_offset % 4;
        if product_offset >= control.len() {
            let control_array_bytes = control.len().checked_sub(leading_width)?;
            (!control_array_bytes.is_multiple_of(4)).then_some(())?;
        }
        let leading_value = if leading_width == 0 {
            None
        } else {
            Some(ControlLeadingValue::read(
                leading_width,
                control.iter().chain(first_record).copied(),
            )?)
        };
        Some((product_offset, leading_width, leading_value))
    })()?;
    let word_count = product_offset.checked_sub(leading_width)? / 4;
    let values = NonEmpty::new((0..word_count).map(|index| {
        let start = index
            .checked_mul(4)
            .and_then(|offset| leading_width.checked_add(offset))?;
        joined_control_u32_le(control, first_record, start)
    }))?
    .transpose()?;
    Some(OffsetStoreControlForm::ProductAnchored {
        leading_value,
        values,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OffsetStoreControlForm {
    /// Complete `00 + value:u24 LE` word array.
    ZeroPrefixed { values: NonEmpty<ControlWord24> },
    /// Compact leading value and aligned `u32 LE` array preceding one
    /// self-framed product record.
    ProductAnchored {
        /// Width and value of the compact leading little-endian integer.
        leading_value: Option<ControlLeadingValue>,
        values: NonEmpty<u32>,
    },
}

pub(crate) fn offset_store_control_form(
    control: &[u8],
    first_record: Option<&[u8]>,
) -> Option<OffsetStoreControlForm> {
    let zero = offset_store_control_values(control);
    let product = offset_store_product_anchored_form(control, first_record.unwrap_or_default());
    match (zero, product) {
        (Some(values), None) => Some(OffsetStoreControlForm::ZeroPrefixed { values }),
        (_, Some(form)) => Some(form),
        (None, None) => None,
    }
}

fn numeric_expression_at(
    bytes: &[u8],
    base_offset: usize,
    object_id: Option<u32>,
) -> Option<NumericExpression<'_>> {
    const PREFIX: &[u8] = b"(Number [";
    let relative = cadmpeg_core::bytes::find(bytes, PREFIX)?;
    if relative < 3 || bytes.get(relative.checked_sub(2)?) != Some(&0x04) {
        return None;
    }
    let declared = usize::from(*bytes.get(relative.checked_sub(1)?)?);
    let text_len = declared.checked_sub(2)?;
    let text_end = relative.checked_add(text_len)?;
    (bytes.get(text_end) == Some(&0)).then_some(())?;
    let text = std::str::from_utf8(bytes.get(relative..text_end)?).ok()?;
    let text = text.strip_prefix("(Number [")?;
    let (unit, rest) = text.split_once("]) ")?;
    let unit = unit_for(unit)?;
    let (name, value_tail) = rest.split_once(": ")?;
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    let (value_text, comment) = value_tail.split_once("; ")?;
    if !comment.is_empty() && !numeric_expression_comment_is_valid(comment) {
        return None;
    }
    Some(NumericExpression {
        object_id,
        offset: base_offset.checked_add(relative)?,
        name: ParameterName::new(name),
        unit,
        expression: value_text,
    })
}

fn numeric_expression_comment_is_valid(comment: &str) -> bool {
    comment.starts_with("//")
        && comment
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

#[cfg(test)]
mod tests;
