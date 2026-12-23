// SPDX-License-Identifier: Apache-2.0
//! Rectangular-pattern operands and bounded neutral projection.

use super::{
    charge_history_feature, f64_triple, history, history_feature_id, length_reference,
    resolve_property, result::FeatureResult, result_from_collection, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcPatternFamily, PmDcPatternFeature, ProjectionIndex,
    WORK_AXIS_TYPE,
};
use crate::layout::{
    pm_dc_content_header as header, pm_dc_content_header_v28 as header_v28,
    pm_dc_pattern_cached_edge_body as cached_edge, pm_dc_pattern_cached_line_body as cached_line,
    pm_dc_pattern_cached_line_chain_entry as chain_entry,
    pm_dc_pattern_count_binding_body as count_binding,
    pm_dc_pattern_selection_control_body as selection_control,
    pm_dc_pattern_suppression_pair as suppression_pair,
    pm_dc_pattern_suppression_prefix as suppression,
};
use crate::pmdc::{content_header, state_content_header, Cursor};
use crate::record_identity::{Located, RecordPayload, RecordTypeId};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::NonzeroVector3;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

pub(super) const SUPPRESSION_TYPE: [u8; 16] = [
    0xbe, 0xf0, 0x6e, 0x8d, 0x35, 0x4c, 0xc7, 0xaa, 0xd7, 0xc8, 0x8d, 0xb7, 0xea, 0x9b, 0x0f, 0xfb,
];
const SELECTION_CONTROL_TYPE: [u8; 16] = [
    0x5a, 0x4a, 0x68, 0x99, 0xd2, 0x11, 0x7f, 0xec, 0x60, 0x00, 0xb0, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];
/// The record that binds a count integer variable to a parameter.
pub(super) const COUNT_BINDING_TYPE: [u8; 16] = [
    0x14, 0xe8, 0xb3, 0x17, 0xd2, 0x11, 0x4d, 0x68, 0x60, 0x00, 0x34, 0xab, 0x01, 0xf3, 0x1b, 0xb0,
];
const EDGE_DIRECTION_TYPE: [u8; 16] = [
    0x7b, 0x45, 0x44, 0xa2, 0xab, 0x4d, 0x9e, 0x16, 0x85, 0x0c, 0x48, 0xa2, 0x1e, 0xdf, 0x9e, 0x3a,
];
const LINE_DIRECTION_TYPE: [u8; 16] = [
    0xaa, 0x7b, 0x97, 0xa5, 0x70, 0x45, 0x79, 0x58, 0x97, 0xb5, 0x13, 0x96, 0xff, 0xc5, 0xd6, 0x31,
];
const IDENTITY_PLACEMENT: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[derive(Debug, Default)]
pub(crate) struct Operands {
    records: HashMap<(String, u32), Option<Operand>>,
    raw: HashMap<(String, u32), Option<[u8; 16]>>,
    lengths: HashMap<(String, u32), u64>,
    /// The parameter each count integer variable is bound to, by segment token
    /// and the ordinal of the count record.
    count_bindings: HashMap<(String, u32), Option<crate::pmdc::PmDcReference>>,
}

#[derive(Debug, Clone, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum Operand {
    Unresolved,
    Suppression {
        pairs: Vec<[u32; 2]>,
    },
    SelectionControl {
        references: [crate::pmdc::PmDcReference; 2],
        value: u8,
    },
    Line {
        state: i32,
        reverse: crate::pmdc::PmDcReference,
        geometry: crate::pmdc::PmDcReference,
        links: Vec<crate::pmdc::PmDcReference>,
        span: Vector3,
        /// Number of cached line entries, at least 1. Entries after the first
        /// continue the first one in a straight line.
        #[serde(default = "single_segment", skip_serializing_if = "is_single_segment")]
        segments: u32,
    },
}

fn single_segment() -> u32 {
    1
}

/// serde's `skip_serializing_if` passes the field by reference.
fn is_single_segment<T: PartialEq<u32>>(segments: &T) -> bool {
    *segments == 1
}

/// Largest gap, in internal centimetres, between the end of a cached line entry and the start of the next one.
const EPS_CHAIN_JOIN: f64 = 1e-9;
/// Largest sine of the angle between the spans of two entries of one straight chain.
const EPS_CHAIN_PARALLEL: f64 = 1e-9;

pub(super) fn is_operand(type_id: [u8; 16]) -> bool {
    matches!(
        type_id,
        SUPPRESSION_TYPE | SELECTION_CONTROL_TYPE | EDGE_DIRECTION_TYPE | LINE_DIRECTION_TYPE
    )
}

impl RecordPayload for Operand {
    const KIND: &'static str = "pattern-operand";
}

pub(crate) type NativeOperand = Located<Operand>;

impl Operands {
    pub(crate) fn native_records(&self) -> Result<Vec<NativeOperand>, CodecError> {
        let mut records = Vec::new();
        for ((token, ordinal), operand) in &self.records {
            let (Some(operand), Some(Some(type_id))) =
                (operand, self.raw.get(&(token.clone(), *ordinal)))
            else {
                continue;
            };
            records.push(Located::new(
                operand.clone(),
                RecordTypeId::from_bytes(*type_id),
                cadmpeg_ir::ids::IdentityKey::try_new(token.clone())
                    .map_err(CodecError::malformed)?,
                *ordinal,
            ));
        }
        records.sort_by_key(Located::id);
        Ok(records)
    }

    pub(crate) fn from_native(
        records: &[NativeOperand],
        raw: &[crate::native::RseRecordRecord],
    ) -> Self {
        let mut operands = Self::default();
        for record in raw {
            let key = (record.token.as_str().to_owned(), record.ordinal);
            operands.lengths.insert(key.clone(), record.payload_len());
            let type_id = hex_type(&record.type_id);
            operands
                .raw
                .entry(key)
                .and_modify(|value| *value = None)
                .or_insert(type_id);
        }
        for record in records {
            let key = (
                record.identity.segment_token.as_str().to_owned(),
                record.identity.record_ordinal,
            );
            let type_id = hex_type(record.identity.type_id.as_str());
            let value = if operands.raw.get(&key) == Some(&type_id)
                && type_id.is_some_and(|type_id| operand_type(record, type_id))
            {
                Some((**record).clone())
            } else {
                None
            };
            operands
                .records
                .entry(key)
                .and_modify(|value| *value = None)
                .or_insert(value);
        }
        operands
    }

    pub(crate) fn matches_record(&self, record: &NativeOperand) -> bool {
        let key = (
            record.identity.segment_token.as_str().to_owned(),
            record.identity.record_ordinal,
        );
        self.raw.get(&key).is_some_and(Option::is_some)
            && self.records.get(&key).is_some_and(Option::is_some)
    }

    pub(super) fn note_record(&mut self, token: &str, ordinal: u32, type_id: [u8; 16]) {
        self.raw
            .entry((token.to_owned(), ordinal))
            .and_modify(|value| *value = None)
            .or_insert(Some(type_id));
    }

    fn resolves(&self, token: &str, reference: crate::pmdc::PmDcReference) -> bool {
        reference.record_ordinal().is_some_and(|ordinal| {
            self.raw
                .get(&(token.to_owned(), ordinal))
                .is_some_and(Option::is_some)
        })
    }

    /// Reads a count binding: its marker, the parameter, and the count integer
    /// variable that parameter drives. The count record keys the binding, and a
    /// record that does not parse leaves its count a literal.
    pub(super) fn read_count_binding(
        &mut self,
        ctx: &DecodeContext<'_>,
        token: &str,
        source: View<'_>,
        version: u8,
    ) -> Result<(), CodecError> {
        let mut cursor = Cursor::new(source);
        state_content_header(&mut cursor, version)?;
        if cursor.u32("count binding marker")? != count_binding::MARKER_VALUE {
            return Err(CodecError::malformed(
                "Inventor pattern count binding marker is invalid",
            ));
        }
        let parameter = cursor.reference("count binding parameter")?;
        let count = cursor.reference("count binding count")?;
        cursor.finish("pattern count binding")?;
        let Some(ordinal) = count.record_ordinal() else {
            return Ok(());
        };
        ctx.charge_entities(1, "admit Inventor pattern count binding")?;
        let parameter = parameter.record_ordinal().map(|_| parameter);
        match self.count_bindings.entry((token.to_owned(), ordinal)) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(parameter);
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
        Ok(())
    }

    /// The record of the parameter that drives the count record at `ordinal`.
    fn count_parameter(&self, token: &str, ordinal: u32) -> Option<crate::pmdc::PmDcReference> {
        self.count_bindings
            .get(&(token.to_owned(), ordinal))?
            .as_ref()
            .copied()
    }

    pub(super) fn read(
        &mut self,
        ctx: &DecodeContext<'_>,
        token: &str,
        ordinal: u32,
        type_id: [u8; 16],
        source: View<'_>,
        version: u8,
    ) -> Result<(), CodecError> {
        let operand = parse(ctx, type_id, source, version)?;
        self.lengths.insert(
            (token.to_owned(), ordinal),
            cadmpeg_core::decode::u64_from_index(source.window().len()),
        );
        ctx.charge_entities(1, "admit Inventor rectangular-pattern operand")?;
        match self.records.entry((token.to_owned(), ordinal)) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(operand));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
        Ok(())
    }

    pub(crate) fn validate_suppression(
        &self,
        source: &PmDcPatternFeature,
        properties: &[PmDcFeatureProperty],
    ) -> Result<(), CodecError> {
        let Some(reference) = slot(source, 1) else {
            return Ok(());
        };
        let Some(Operand::Suppression { pairs }) = self.get_for(source, reference) else {
            return Ok(());
        };
        let count = |number| match unique_property(source, number, properties)?.kind {
            PmDcFeaturePropertyKind::RdxVariable { model_value, .. } if model_value > 0 => {
                Some(model_value)
            }
            _ => None,
        };
        let base = direction_base(source.save_version_major);
        let first = count(base).ok_or_else(|| {
            CodecError::malformed("Inventor pattern first instance count is unresolved or zero")
        })?;
        let second = if slot(source, base + 1).is_some_and(|reference| reference.index() == 0) {
            1
        } else {
            count(base + 1).ok_or_else(|| {
                CodecError::malformed(
                    "Inventor pattern second instance count is unresolved or zero",
                )
            })?
        };
        if pairs.iter().any(|pair| pair[1] > first || pair[0] > second) {
            return Err(CodecError::malformed(
                "Inventor pattern suppression coordinate exceeds its instance count",
            ));
        }
        Ok(())
    }

    fn get_for(
        &self,
        source: &PmDcPatternFeature,
        reference: crate::pmdc::PmDcReference,
    ) -> Option<&Operand> {
        let token = source.identity.segment_token.as_str();
        let operand = self.get(token, reference)?;
        let key = (token.to_owned(), reference.record_ordinal()?);
        let type_id = self.raw.get(&key)?.as_ref()?;
        (self.lengths.get(&key).copied()
            == operand_length(source.save_version_major, *type_id, operand))
        .then_some(operand)
    }

    fn get(&self, token: &str, reference: crate::pmdc::PmDcReference) -> Option<&Operand> {
        if !self.resolves(token, reference) {
            return None;
        }
        let key = (token.to_owned(), reference.record_ordinal()?);
        let operand = self.records.get(&key)?.as_ref()?;
        let type_id = self.raw.get(&key)?.as_ref()?;
        (operand_type(operand, *type_id) && !matches!(operand, Operand::Unresolved))
            .then_some(operand)
    }
}

fn parse(
    ctx: &DecodeContext<'_>,
    type_id: [u8; 16],
    source: View<'_>,
    version: u8,
) -> Result<Operand, CodecError> {
    let mut cursor = Cursor::new(source);
    if matches!(type_id, SUPPRESSION_TYPE | SELECTION_CONTROL_TYPE) {
        content_header(&mut cursor, version)?;
    } else {
        state_content_header(&mut cursor, version)?;
    }
    let operand = match type_id {
        SUPPRESSION_TYPE => {
            if [
                cursor.u16("suppression marker")?,
                cursor.u16("suppression marker")?,
            ] != [suppression::MARKER_VALUE, suppression::MARKER_KIND_VALUE]
            {
                return Err(CodecError::malformed(
                    "Inventor pattern suppression marker is invalid",
                ));
            }
            let count = cursor.u32("suppression count")?;
            if count != 0 && cursor.u32_array::<2>("suppression metadata")? != [0, 0] {
                return Err(CodecError::malformed(
                    "Inventor pattern suppression metadata is invalid",
                ));
            }
            let count = cadmpeg_core::decode::bounded_count(
                u64::from(count),
                suppression_pair::LEN,
                cursor.remaining(),
            )
            .ok_or_else(|| {
                CodecError::malformed("Inventor pattern suppression count exceeds payload")
            })?;
            let mut pairs =
                ctx.alloc_filled_bounded(count, [0; 2], "read Inventor pattern suppressions")?;
            for pair in &mut pairs {
                *pair = cursor.u32_array("suppressed instance coordinates")?;
            }
            cursor.finish("pattern suppressions")?;
            let mut distinct = HashSet::new();
            if pairs
                .iter()
                .any(|pair| pair.contains(&0) || *pair == [1, 1] || !distinct.insert(*pair))
            {
                return Err(CodecError::malformed(
                    "Inventor pattern suppression coordinates are invalid",
                ));
            }
            return Ok(Operand::Suppression { pairs });
        }
        SELECTION_CONTROL_TYPE => {
            if cursor.remaining() != selection_control::LEN {
                return Err(CodecError::malformed(
                    "Inventor pattern selection control length is invalid",
                ));
            }
            Operand::SelectionControl {
                references: [
                    cursor.reference("pattern selection control reference")?,
                    cursor.reference("pattern selection control reference")?,
                ],
                value: cursor.u8("pattern selection control value")?,
            }
        }
        EDGE_DIRECTION_TYPE | LINE_DIRECTION_TYPE => {
            let body_len = cursor.remaining();
            let state = cursor.i32("pattern selection state")?;
            let reverse = cursor.reference("pattern selection reversal")?;
            let geometry = cursor.reference("pattern selection geometry")?;
            let selection_form = cursor.u32("pattern selection form")?;
            let zero = cursor.u16("pattern selection value")?;
            let curve_form = cursor.u32("pattern selection curve form")?;
            let chain = type_id == LINE_DIRECTION_TYPE && selection_form > 1;
            if curve_form != cached_edge::CURVE_FORM_VALUE
                || (selection_form != cached_edge::SELECTION_FORM_VALUE && !chain)
            {
                return Ok(Operand::Unresolved);
            }
            let segments = if chain {
                let Some(segments) = chain_segments(selection_form, body_len) else {
                    return Ok(Operand::Unresolved);
                };
                segments
            } else {
                1
            };
            let expected_len = if type_id == EDGE_DIRECTION_TYPE {
                cached_edge::LEN
            } else {
                cached_line::LEN
            };
            if chain && zero != cached_edge::ZERO_VALUE {
                return Ok(Operand::Unresolved);
            }
            if (!chain && body_len != expected_len) || zero != cached_edge::ZERO_VALUE {
                return Err(CodecError::malformed(
                    "Inventor pattern line selection prefix is invalid",
                ));
            }
            let mut entries = Vec::new();
            for index in 0..segments {
                if index != 0
                    && (cursor.u16("pattern chain entry value")? != cached_edge::ZERO_VALUE
                        || cursor.u32("pattern chain entry curve form")?
                            != cached_edge::CURVE_FORM_VALUE)
                {
                    return Ok(Operand::Unresolved);
                }
                let origin = f64_triple(&mut cursor, "pattern line origin")?;
                let span = f64_triple(&mut cursor, "pattern line span")?;
                entries.push((
                    Vector3::new(origin[0].get(), origin[1].get(), origin[2].get()),
                    Vector3::new(span[0].get(), span[1].get(), span[2].get()),
                ));
            }
            f64_triple(&mut cursor, "pattern line selection point")?;
            if cursor.u8("pattern line state")? != cached_edge::LINE_STATE_VALUE {
                if chain {
                    return Ok(Operand::Unresolved);
                }
                return Err(CodecError::malformed(
                    "Inventor pattern line state is invalid",
                ));
            }
            let mut links = vec![cursor.reference("pattern line source")?];
            if type_id == EDGE_DIRECTION_TYPE {
                links.push(cursor.reference("pattern line source")?);
            }
            let span = entries[0].1;
            if span == Vector3::new(0.0, 0.0, 0.0) {
                if chain {
                    return Ok(Operand::Unresolved);
                }
                return Err(CodecError::malformed("Inventor pattern line span is zero"));
            }
            if chain && !is_straight_chain(&entries) {
                return Ok(Operand::Unresolved);
            }
            Operand::Line {
                state,
                reverse,
                geometry,
                links,
                span,
                segments,
            }
        }
        _ => {
            return Err(CodecError::malformed(
                "Inventor pattern operand type is invalid",
            ))
        }
    };
    cursor.finish("pattern operand")?;
    Ok(operand)
}

/// Entry count of a cached line chain whose body has `body_len` bytes, when the length fits `selection_form` entries.
fn chain_segments(selection_form: u32, body_len: usize) -> Option<u32> {
    let extra = usize::try_from(selection_form.checked_sub(1)?)
        .ok()?
        .checked_mul(chain_entry::LEN)?;
    (body_len == cached_line::LEN.checked_add(extra)?).then_some(selection_form)
}

fn is_straight_chain(entries: &[(Vector3, Vector3)]) -> bool {
    let norm =
        |vector: Vector3| (vector.x * vector.x + vector.y * vector.y + vector.z * vector.z).sqrt();
    entries.windows(2).all(|pair| {
        let (origin, span) = pair[0];
        let (next_origin, next_span) = pair[1];
        let join = Vector3::new(
            origin.x + span.x - next_origin.x,
            origin.y + span.y - next_origin.y,
            origin.z + span.z - next_origin.z,
        );
        let cross = Vector3::new(
            span.y * next_span.z - span.z * next_span.y,
            span.z * next_span.x - span.x * next_span.z,
            span.x * next_span.y - span.y * next_span.x,
        );
        let lengths = norm(span) * norm(next_span);
        let dot = span.x * next_span.x + span.y * next_span.y + span.z * next_span.z;
        lengths > 0.0
            && norm(join) <= EPS_CHAIN_JOIN
            && norm(cross) <= EPS_CHAIN_PARALLEL * lengths
            && dot > 0.0
    })
}

fn operand_length(version: u8, type_id: [u8; 16], operand: &Operand) -> Option<u64> {
    let prefix = if version >= 28 {
        header_v28::LEN
    } else {
        header::LEN
    };
    let stamps = match version {
        0..=22 => 0,
        23..=24 => 1,
        _ => 2,
    };
    let stamped_prefix = prefix + stamps * std::mem::size_of::<i32>();
    let len = match operand {
        Operand::Suppression { pairs } => stamped_prefix
            .checked_add(suppression::LEN)?
            .checked_add(if pairs.is_empty() {
                0
            } else {
                std::mem::size_of::<[u32; 2]>()
                    .checked_add(pairs.len().checked_mul(suppression_pair::LEN)?)?
            })?,
        Operand::SelectionControl { .. } => stamped_prefix + selection_control::LEN,
        Operand::Line { segments, .. } => {
            let extra = usize::try_from(segments.checked_sub(1)?)
                .ok()?
                .checked_mul(chain_entry::LEN)?;
            prefix
                + extra
                + if type_id == EDGE_DIRECTION_TYPE {
                    cached_edge::LEN
                } else {
                    cached_line::LEN
                }
        }
        Operand::Unresolved => return None,
    };
    Some(cadmpeg_core::decode::u64_from_index(len))
}

fn operand_type(operand: &Operand, type_id: [u8; 16]) -> bool {
    match operand {
        Operand::Suppression { .. } => type_id == SUPPRESSION_TYPE,
        Operand::SelectionControl { .. } => type_id == SELECTION_CONTROL_TYPE,
        Operand::Line { links, .. } => match type_id {
            EDGE_DIRECTION_TYPE => links.len() == 2,
            LINE_DIRECTION_TYPE => links.len() == 1,
            _ => false,
        },
        Operand::Unresolved => matches!(type_id, EDGE_DIRECTION_TYPE | LINE_DIRECTION_TYPE),
    }
}

fn hex_type(text: &str) -> Option<[u8; 16]> {
    let mut bytes = [0; 16];
    if text.len() != 32 {
        return None;
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

fn slot(source: &PmDcPatternFeature, slot: usize) -> Option<crate::pmdc::PmDcReference> {
    source.property_slots.get(slot).copied()
}

fn property_at<'a>(
    source: &PmDcPatternFeature,
    slot_number: usize,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a PmDcFeatureProperty> {
    resolve_property(
        source.identity.segment_token.as_str(),
        slot(source, slot_number)?.index(),
        index,
    )
}

fn bool_at(
    source: &PmDcPatternFeature,
    slot_number: usize,
    index: &ProjectionIndex<'_>,
) -> Option<bool> {
    match property_at(source, slot_number, index)?.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
        _ => None,
    }
}

fn count_at(
    source: &PmDcPatternFeature,
    slot_number: usize,
    index: &ProjectionIndex<'_>,
) -> Option<u32> {
    match property_at(source, slot_number, index)?.kind {
        PmDcFeaturePropertyKind::RdxVariable {
            nominal_value,
            model_value,
            ..
        } if model_value >= 1 && nominal_value == model_value => Some(model_value),
        _ => None,
    }
}

fn direction(
    source: &PmDcPatternFeature,
    slot_number: usize,
    index: &ProjectionIndex<'_>,
    operands: &Operands,
) -> Option<NonzeroVector3> {
    let token = source.identity.segment_token.as_str();
    let reference = slot(source, slot_number)?;
    if !operands.resolves(token, reference) {
        return None;
    }
    if let Some(record) = index
        .directions
        .get(&(token, reference.record_ordinal()?))
        .and_then(Option::as_ref)
    {
        if record.entity_flags != 0
            || record.parameter.get() != 0.0
            || record.extension.is_some_and(|value| value != 0)
        {
            return None;
        }
        return cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(
            record.direction[0].get(),
            record.direction[1].get(),
            record.direction[2].get(),
        ))
        .map(NonzeroVector3::from);
    }
    let Operand::Line {
        state,
        reverse,
        geometry,
        links,
        span,
        ..
    } = operands.get_for(source, reference)?
    else {
        return None;
    };
    let type_id = operands
        .raw
        .get(&(token.to_owned(), reference.record_ordinal()?))?
        .as_ref()?;
    if !matches!(
        (*type_id, *state),
        (LINE_DIRECTION_TYPE, -1) | (EDGE_DIRECTION_TYPE, 1 | 2)
    ) || !operands.resolves(token, *geometry)
        || !links.iter().all(|link| operands.resolves(token, *link))
    {
        return None;
    }
    let mut vector = cadmpeg_ir::units::UnitVector3::normalized(*span)?;
    if operands
        .raw
        .get(&(token.to_owned(), geometry.record_ordinal()?))
        == Some(&Some(WORK_AXIS_TYPE))
    {
        let axis = axis_direction(
            resolve_property(token, geometry.index(), index)?,
            source.save_version_major,
        )?;
        if vector != axis {
            return None;
        }
    }
    match resolve_property(token, reverse.index(), index)?.kind {
        PmDcFeaturePropertyKind::Boolean { value: true, .. } => vector = vector.reversed(),
        PmDcFeaturePropertyKind::Boolean { value: false, .. } => {}
        _ => return None,
    }
    Some(vector.into())
}

fn axis_direction(
    record: &PmDcFeatureProperty,
    version: u8,
) -> Option<cadmpeg_ir::units::UnitVector3> {
    let PmDcFeaturePropertyKind::WorkAxis {
        entity_flags: 0,
        values,
        references,
        marker: false,
        span,
        state: 0 | 1,
        ..
    } = &record.kind
    else {
        return None;
    };
    if values.len() != if version > 21 { 3 } else { 2 }
        || values.iter().any(|value| *value != 0)
        || !references.references().is_empty()
    {
        return None;
    }
    cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(
        span[0].get(),
        span[1].get(),
        span[2].get(),
    ))
}

fn axis(
    source: &PmDcPatternFeature,
    axis: usize,
    index: &ProjectionIndex<'_>,
    operands: &Operands,
) -> Option<super::operation::LinearAxis> {
    let base = direction_base(source.save_version_major);
    let count = count_at(source, base + axis, index)?;
    let spacing = PositiveLength::try_from(length_reference(
        source.identity.segment_token.as_str(),
        slot(source, spacing_slot(source, axis))?.index(),
        index,
    )?)
    .ok()?;
    let direction = direction(source, base + 4 + axis, index, operands)?;
    if [8, 10, 12]
        .into_iter()
        .any(|offset| bool_at(source, base + offset + axis, index) != Some(false))
    {
        return None;
    }
    let whole_length = bool_at(source, base + 6 + axis, index)?;
    if whole_length && count < 2 {
        return None;
    }
    Some(super::operation::LinearAxis {
        direction,
        spacing,
        count,
        count_parameter: count_parameter(source, base + axis, count, index, operands),
        symmetric: false,
        whole_length,
    })
}

/// The parameter that drives the count in `slot_number`, when the record binds
/// one to a dimensionless parameter whose value is that count.
fn count_parameter(
    source: &PmDcPatternFeature,
    slot_number: usize,
    count: u32,
    index: &ProjectionIndex<'_>,
    operands: &Operands,
) -> Option<cadmpeg_ir::design::ids::ParameterId> {
    let token = source.identity.segment_token.as_str();
    let ordinal = slot(source, slot_number)?.record_ordinal()?;
    let parameter = operands.count_parameter(token, ordinal)?;
    let record = index
        .parameters
        .get(&(token, parameter.record_ordinal()?))
        .and_then(Option::as_ref)?;
    let bound = index.parameter_values.get(record.id().as_str())?;
    match bound {
        crate::design::ParameterValue::Real(value) if value.get() == f64::from(count) => {}
        _ => return None,
    }
    Some(cadmpeg_ir::design::ids::ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "parameter"),
        record.identity.key().ok()?,
    ))
}

fn fixed_header(source: &PmDcPatternFeature) -> bool {
    source.family == PmDcPatternFamily::Rectangular
        && crate::pmdc::record_version_supported(source.save_version_major)
        && source.property_slots.len()
            == if source.save_version_major >= 21 {
                32
            } else {
                26
            }
        && source.control == 0
        && source.properties.references().is_empty()
        && [3, 7, 8]
            .into_iter()
            .all(|number| slot(source, number).is_some_and(|reference| reference.index() == 0))
        && (source.save_version_major < 21
            || (12..18)
                .all(|number| slot(source, number).is_some_and(|reference| reference.index() == 0)))
}

/// Largest slot-2 computation-mode value that the projection reads.
const COMPUTATION_MODE_MAX: u32 = 2;

/// Slot of the computation-mode integer variable.
const COMPUTATION_MODE_SLOT: usize = 2;

/// The computation-mode value of a slot-2 integer variable whose nominal and
/// model words agree.
fn computation_mode(record: &PmDcFeatureProperty) -> Option<u32> {
    match record.kind {
        PmDcFeaturePropertyKind::RdxVariable {
            nominal_value,
            model_value,
            ..
        } if nominal_value == model_value => Some(model_value),
        _ => None,
    }
}

/// First direction slot of the count, spacing, direction, and control groups.
fn direction_base(version: u8) -> usize {
    if version >= 21 {
        18
    } else {
        12
    }
}

/// Spacing-parameter slot of direction `axis`.
fn spacing_slot(source: &PmDcPatternFeature, axis: usize) -> usize {
    direction_base(source.save_version_major) + 2 + axis
}

/// Spacing-parameter slots of the first and second directions.
pub(crate) fn spacing_slots(source: &PmDcPatternFeature) -> [usize; 2] {
    [spacing_slot(source, 0), spacing_slot(source, 1)]
}

/// The one property record that slot `number` of `source` references.
fn unique_property<'a>(
    source: &PmDcPatternFeature,
    number: usize,
    properties: &'a [PmDcFeatureProperty],
) -> Option<&'a PmDcFeatureProperty> {
    let ordinal = slot(source, number)?.record_ordinal()?;
    let mut records = properties.iter().filter(|record| {
        record.identity.segment_token == source.identity.segment_token
            && record.identity.record_ordinal == ordinal
    });
    let record = records.next()?;
    records.next().is_none().then_some(record)
}

fn fixed_properties<'a>(property: impl Fn(usize) -> Option<&'a PmDcFeatureProperty>) -> bool {
    matches!(
        property(11).map(|record| &record.kind),
        Some(PmDcFeaturePropertyKind::Boolean { value: false, .. })
    ) && property(COMPUTATION_MODE_SLOT)
        .and_then(computation_mode)
        .is_some_and(|mode| mode <= COMPUTATION_MODE_MAX)
        && matches!(
            property(5).map(|record| &record.kind),
            Some(PmDcFeaturePropertyKind::References {
                family: super::PmDcFeatureReferenceFamily::FeatureDimensions,
                ..
            })
        )
}

fn construction<'a>(
    source: &PmDcPatternFeature,
    index: &ProjectionIndex<'_>,
    operands: &'a Operands,
) -> Option<LinearConstruction<'a>> {
    if !fixed_header(source) || !fixed_properties(|number| property_at(source, number, index)) {
        return None;
    }
    let bodies_mode = bool_at(source, 6, index)?;
    if slot(source, if bodies_mode { 9 } else { 10 })?.index() != 0
        || (bodies_mode && !source.participants.references().is_empty())
    {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    let Operand::Suppression { pairs: suppressed } = operands.get_for(source, slot(source, 1)?)?
    else {
        return None;
    };
    let Operand::SelectionControl { references, value } =
        operands.get_for(source, slot(source, 4)?)?
    else {
        return None;
    };
    if *value != 0 || references.iter().any(|reference| reference.index() != 0) {
        return None;
    }
    let placement_transform = index
        .transforms
        .get(&(token, slot(source, 0)?.record_ordinal()?))?
        .as_ref()?;
    if placement_transform.matrix.rows() != IDENTITY_PLACEMENT {
        return None;
    }
    let first = axis(source, 0, index, operands)?;
    let base = direction_base(source.save_version_major);
    let second = if slot(source, base + 1)?.index() == 0 {
        if [3, 5, 7, 9, 11, 13].into_iter().any(|offset| {
            slot(source, base + offset).is_none_or(|reference| reference.index() != 0)
        }) {
            return None;
        }
        None
    } else {
        Some(axis(source, 1, index, operands)?)
    };
    let count = first
        .count
        .checked_mul(second.as_ref().map_or(1, |axis| axis.count))?;
    if !fixed_extensions(source, count) || count < 2 {
        return None;
    }
    let mut distinct = HashSet::new();
    if suppressed.iter().any(|pair| {
        pair.contains(&0)
            || *pair == [1, 1]
            || pair[1] > first.count
            || pair[0] > second.as_ref().map_or(1, |axis| axis.count)
            || !distinct.insert(*pair)
    }) {
        return None;
    }
    Some(LinearConstruction {
        first,
        second,
        suppressed,
    })
}

struct LinearConstruction<'a> {
    first: super::operation::LinearAxis,
    second: Option<super::operation::LinearAxis>,
    suppressed: &'a [[u32; 2]],
}

impl LinearConstruction<'_> {
    fn pattern(
        self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<super::operation::PatternLaw>, CodecError> {
        let mut omitted_instances = ctx.alloc_filled(
            self.suppressed.len(),
            [0; 2],
            "project Inventor pattern instance omissions",
        )?;
        for (position, pair) in omitted_instances.iter_mut().zip(self.suppressed) {
            let (Some(along_second), Some(along_first)) =
                (pair[0].checked_sub(1), pair[1].checked_sub(1))
            else {
                return Ok(None);
            };
            *position = [along_first, along_second];
        }
        Ok(Some(super::operation::PatternLaw::Linear {
            direction: Some(self.first.direction),
            spacing: self.first.spacing,
            count: self.first.count,
            count_parameter: self.first.count_parameter,
            second: self.second,
            omitted: omitted_instances,
            symmetric: false,
            whole_length: self.first.whole_length,
        }))
    }
}

fn fixed_extensions(source: &PmDcPatternFeature, count: u32) -> bool {
    let expected_len = match source.save_version_major {
        0..=28 => 0,
        29 => 8,
        _ => 14,
    };
    source.extension_values.len() == expected_len
        && source
            .extension_values
            .iter()
            .enumerate()
            .all(|(index, value)| *value == if index == 5 { count } else { 0 })
}

fn seed_kind(
    source: &PmDcPatternFeature,
    reference: crate::pmdc::PmDcReference,
    operands: &Operands,
) -> Option<&'static str> {
    let key = (
        source.identity.segment_token.as_str().to_owned(),
        reference.record_ordinal()?,
    );
    match *operands.raw.get(&key)?.as_ref()? {
        super::FEATURE_TYPE => Some("feature"),
        super::RECTANGULAR_PATTERN_FEATURE_TYPE | super::MIRROR_FEATURE_TYPE => {
            Some("pattern-feature")
        }
        _ => None,
    }
}

fn seed_placement_is_admitted(
    seed_ordinal: u64,
    pattern_ordinal: u64,
    seed_model_history: bool,
    pattern_model_history: bool,
    seed_is_sketch: bool,
) -> bool {
    seed_model_history && pattern_model_history && !seed_is_sketch && seed_ordinal < pattern_ordinal
}

fn body_seed(
    source: &PmDcPatternFeature,
    index: &ProjectionIndex<'_>,
) -> Option<super::maps::BodyOperand> {
    let collection = property_at(source, 10, index)?;
    let PmDcFeaturePropertyKind::References {
        family: super::PmDcFeatureReferenceFamily::ObjectCollection,
        items,
    } = &collection.kind
    else {
        return None;
    };
    let mut wrappers = Vec::new();
    for reference in items.references() {
        let wrapper = resolve_property(
            source.identity.segment_token.as_str(),
            reference.index(),
            index,
        )?;
        if !matches!(wrapper.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }) {
            return None;
        }
        wrappers.push(wrapper.id());
    }
    Some(super::maps::BodyOperand::local(collection.id(), wrappers))
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcPatternFeature,
    index: &ProjectionIndex<'_>,
    operands: &Operands,
    history: &history::History,
) -> Option<Result<FeatureResult, CodecError>> {
    let construction = construction(source, index, operands)?;
    let placement = history.placement(source.identity.record_ordinal)?;
    if !placement.model_history {
        return None;
    }
    let bodies_mode = bool_at(source, 6, index)?;
    let mut seeds = Vec::new();
    if bodies_mode {
        seeds.push(super::operation::Seed::Bodies(body_seed(source, index)?));
    }
    let mut distinct = HashSet::new();
    for reference in source.participants.references() {
        seed_kind(source, *reference, operands)?;
        let ordinal = reference.record_ordinal()?;
        let seed = history.placement(ordinal)?;
        if !distinct.insert(ordinal)
            || !seed_placement_is_admitted(
                seed.ordinal,
                placement.ordinal,
                seed.model_history,
                placement.model_history,
                seed.kind == history::HistoryNodeKind::Sketch,
            )
        {
            return None;
        }
        let mut identity = source.identity.clone();
        identity.record_ordinal = ordinal;
        let id = match history_feature_id(&identity) {
            Ok(id) => id,
            Err(error) => return Some(Err(error)),
        };
        seeds.push(super::operation::Seed::Feature(id));
    }
    if seeds.is_empty() {
        return None;
    }
    let collection = property_at(source, if bodies_mode { 10 } else { 9 }, index)?;
    let result = match result_from_collection(ctx, &source.identity, collection, index)? {
        Ok(result) => result,
        Err(error) => return Some(Err(error)),
    };
    let law = match construction.pattern(ctx) {
        Ok(Some(law)) => law,
        Ok(None) => return None,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = charge_history_feature(ctx) {
        return Some(Err(error));
    }
    index.note_operation(
        &source.id(),
        super::operation::Operation::Pattern { seeds, law },
    );
    Some(Ok(result))
}

/// The slot-2 computation-mode value of a pattern, when its slot resolves to
/// one integer variable with equal nominal and model words.
fn stated_computation_mode(
    source: &PmDcPatternFeature,
    properties: &[PmDcFeatureProperty],
) -> Option<u32> {
    computation_mode(unique_property(source, COMPUTATION_MODE_SLOT, properties)?)
}

pub(crate) fn native_losses<'a>(
    sources: impl Iterator<Item = &'a PmDcPatternFeature>,
    nodes: super::node::Nodes<'_>,
    properties: &[PmDcFeatureProperty],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use super::operation::{Operation, PatternLaw};
    let projected = nodes
        .stated()
        .filter(|(_, operation)| {
            matches!(
                operation,
                Operation::Pattern {
                    law: PatternLaw::Linear { .. },
                    ..
                }
            )
        })
        .map(|(node, _)| node.record.as_str())
        .collect::<HashSet<_>>();
    sources
        .filter(|source| {
            source.family == PmDcPatternFamily::Rectangular
                && !projected.contains(source.id().as_str())
        })
        .map(|source| {
            let reason = match stated_computation_mode(source, properties) {
                Some(mode) if mode > COMPUTATION_MODE_MAX => {
                    format!("computation mode {mode} has no construction rule")
                }
                _ => "construction operands are unresolved".to_owned(),
            };
            crate::loss::InventorLossCode::FeatureRectangularPatternOperandsNative.note(format!(
                "Rectangular pattern {} stays native: {reason}.",
                source.id()
            ))
        })
        .collect()
}

/// The assumption note for the Adjust or Optimized option of a stated
/// rectangular pattern. The neutral linear pattern is the Identical
/// construction.
pub(crate) fn computation_assumed_loss(
    source: &PmDcPatternFeature,
    properties: &[PmDcFeatureProperty],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if source.family != PmDcPatternFamily::Rectangular {
        return None;
    }
    let mode = stated_computation_mode(source, properties)?;
    let assumption = match mode {
        1 => "the Adjust option (computation mode 1); each instance's extents are assumed to equal the seed's",
        2 => "the Optimized option (computation mode 2); every instance is assumed to fit, with none dropped",
        _ => return None,
    };
    Some(
        crate::loss::InventorLossCode::FeatureRectangularPatternComputationAssumed.note(format!(
            "Rectangular pattern {} uses {assumption}; its instances are read as translated copies of the seeds.",
            source.id()
        )),
    )
}

/// The assumption note for a direction whose stored spacing is the distance
/// from its first instance to its last.
pub(crate) fn whole_length_assumed_loss(
    source: &PmDcPatternFeature,
    properties: &[PmDcFeatureProperty],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if source.family != PmDcPatternFamily::Rectangular {
        return None;
    }
    let base = direction_base(source.save_version_major);
    let whole = (0..2)
        .filter(|axis| {
            unique_property(source, base + 6 + axis, properties).is_some_and(|record| {
                matches!(
                    record.kind,
                    PmDcFeaturePropertyKind::Boolean { value: true, .. }
                )
            })
        })
        .map(|axis| (axis + 1).to_string())
        .collect::<Vec<_>>();
    if whole.is_empty() {
        return None;
    }
    Some(
        crate::loss::InventorLossCode::FeatureRectangularPatternWholeLengthAssumed.note(format!(
            "Rectangular pattern {} states a whole length for direction {}; its instances are assumed to be split evenly over that length.",
            source.id(),
            whole.join(" and ")
        )),
    )
}

#[cfg(test)]
pub(crate) mod tests;
