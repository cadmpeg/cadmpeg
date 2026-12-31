// SPDX-License-Identifier: Apache-2.0
//! Rectangular-pattern operands and bounded neutral projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::result::FeatureResult;
use super::{
    charge_history_feature, history, length_reference, resolve_property, result_from_collection,
    PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcPatternFamily, PmDcPatternFeature,
    ProjectionIndex,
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
use crate::pmdc::class_offsets::WORK_AXIS_TYPE;
use crate::pmdc::{content_header, state_content_header};
use crate::reader::Cursor;
use crate::record_identity::history_feature_id;
use crate::record_identity::{Located, RecordPayload, RecordTypeId};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::NonzeroVector3;
use cadmpeg_ir::scalar::PositiveLength;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

pub(super) const SUPPRESSION_TYPE: [u8; 16] = [
    0xbe, 0xf0, 0x6e, 0x8d, 0x35, 0x4c, 0xc7, 0xaa, 0xd7, 0xc8, 0x8d, 0xb7, 0xea, 0x9b, 0x0f, 0xfb,
];
const SELECTION_CONTROL_TYPE: [u8; 16] = [
    0x5a, 0x4a, 0x68, 0x99, 0xd2, 0x11, 0x7f, 0xec, 0x60, 0x00, 0xb0, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];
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
    pub(super) count_bindings: HashMap<(String, u32), Option<crate::pmdc::PmDcReference>>,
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
    Arc {
        state: i32,
        reverse: crate::pmdc::PmDcReference,
        geometry: crate::pmdc::PmDcReference,
        links: [crate::pmdc::PmDcReference; 2],
        center: Vector3,
        axis: Vector3,
        ref_dir: Vector3,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        pick: Vector3,
    },
}

const ARC_CURVE_FORM_VALUE: u32 = 11;
const CACHED_ARC_EDGE_BODY_LEN: usize = 151;
const EPS_ARC_FRAME: f64 = 1e-9;
const EPS_ARC_PICK: f64 = 1e-9;

fn single_segment() -> u32 {
    1
}

fn is_single_segment<T: PartialEq<u32>>(segments: &T) -> bool {
    *segments == 1
}

const EPS_CHAIN_JOIN: f64 = 1e-9;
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
            cadmpeg_core::decode::insert_unique_with(&mut operands.raw, key, || type_id);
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
            cadmpeg_core::decode::insert_unique_with(&mut operands.records, key, || value);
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
        cadmpeg_core::decode::insert_unique(&mut self.raw, (token.to_owned(), ordinal), type_id);
    }

    fn resolves(&self, token: &str, reference: crate::pmdc::PmDcReference) -> bool {
        reference.record_ordinal().is_some_and(|ordinal| {
            self.raw
                .get(&(token.to_owned(), ordinal))
                .is_some_and(Option::is_some)
        })
    }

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
        cadmpeg_core::decode::insert_unique_with(
            &mut self.count_bindings,
            (token.to_owned(), ordinal),
            || parameter,
        );
        Ok(())
    }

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
        cadmpeg_core::decode::insert_unique(
            &mut self.records,
            (token.to_owned(), ordinal),
            operand,
        );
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
        let second_slot = base
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor pattern slot overflows"))?;
        let first = count(base).ok_or_else(|| {
            CodecError::malformed("Inventor pattern first instance count is unresolved or zero")
        })?;
        let second = if slot(source, second_slot).is_some_and(|reference| reference.index() == 0) {
            1
        } else {
            count(second_slot).ok_or_else(|| {
                CodecError::malformed(
                    "Inventor pattern second instance count is unresolved or zero",
                )
            })?
        };
        if !super::circpat::suppression_pairs_valid(pairs, Some(first), Some(second)) {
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
    if type_id == SUPPRESSION_TYPE {
        return Ok(Operand::Suppression {
            pairs: super::circpat::read_suppression(ctx, source, version)?,
        });
    }
    let mut cursor = Cursor::new(source);
    if type_id == SELECTION_CONTROL_TYPE {
        content_header(&mut cursor, version)?;
    } else {
        state_content_header(&mut cursor, version)?;
    }
    let operand = match type_id {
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
            if type_id == EDGE_DIRECTION_TYPE
                && selection_form == cached_edge::SELECTION_FORM_VALUE
                && zero == cached_edge::ZERO_VALUE
                && curve_form == ARC_CURVE_FORM_VALUE
            {
                if body_len != CACHED_ARC_EDGE_BODY_LEN {
                    return Ok(Operand::Unresolved);
                }
                let vec3 = |cursor: &mut Cursor<'_>, label: &'static str| {
                    let v = cursor.f64_array::<3>(label)?;
                    Ok::<_, CodecError>(Vector3::new(v[0].get(), v[1].get(), v[2].get()))
                };
                let center = vec3(&mut cursor, "pattern arc center")?;
                let axis = vec3(&mut cursor, "pattern arc axis")?;
                let ref_dir = vec3(&mut cursor, "pattern arc ref direction")?;
                let radius = cursor.f64("pattern arc radius")?.get();
                let start_angle = cursor.f64("pattern arc start angle")?.get();
                let end_angle = cursor.f64("pattern arc end angle")?.get();
                let pick = vec3(&mut cursor, "pattern arc selection point")?;
                if cursor.u8("pattern arc state")? != cached_edge::LINE_STATE_VALUE {
                    return Ok(Operand::Unresolved);
                }
                let links = [
                    cursor.reference("pattern arc source")?,
                    cursor.reference("pattern arc source")?,
                ];
                let norm = |v: Vector3| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
                let dot = |a: Vector3, b: Vector3| a.x * b.x + a.y * b.y + a.z * b.z;
                let rel = Vector3::new(pick.x - center.x, pick.y - center.y, pick.z - center.z);
                if radius <= 0.0
                    || start_angle.to_bits() == end_angle.to_bits()
                    || (norm(axis) - 1.0).abs() > EPS_ARC_FRAME
                    || (norm(ref_dir) - 1.0).abs() > EPS_ARC_FRAME
                    || dot(axis, ref_dir).abs() > EPS_ARC_FRAME
                    || dot(rel, axis).abs() > EPS_ARC_PICK
                    || (norm(rel) - radius).abs() > EPS_ARC_PICK * radius.max(1.0)
                {
                    return Ok(Operand::Unresolved);
                }
                return cursor.finish("pattern operand").map(|()| Operand::Arc {
                    state,
                    reverse,
                    geometry,
                    links,
                    center,
                    axis,
                    ref_dir,
                    radius,
                    start_angle,
                    end_angle,
                    pick,
                });
            }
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
                let origin = cursor.f64_array::<3>("pattern line origin")?;
                let span = cursor.f64_array::<3>("pattern line span")?;
                entries.push((
                    Vector3::new(origin[0].get(), origin[1].get(), origin[2].get()),
                    Vector3::new(span[0].get(), span[1].get(), span[2].get()),
                ));
            }
            cursor.f64_array::<3>("pattern line selection point")?;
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
    let stamps: usize = match version {
        0..=22 => 0,
        23..=24 => 1,
        _ => 2,
    };
    let stamped_prefix = prefix.checked_add(stamps.checked_mul(std::mem::size_of::<i32>())?)?;
    let len = match operand {
        Operand::Suppression { pairs } => stamped_prefix
            .checked_add(suppression::LEN)?
            .checked_add(if pairs.is_empty() {
                0
            } else {
                std::mem::size_of::<[u32; 2]>()
                    .checked_add(pairs.len().checked_mul(suppression_pair::LEN)?)?
            })?,
        Operand::SelectionControl { .. } => stamped_prefix.checked_add(selection_control::LEN)?,
        Operand::Line { segments, .. } => {
            let extra = usize::try_from(segments.checked_sub(1)?)
                .ok()?
                .checked_mul(chain_entry::LEN)?;
            let base_len = if type_id == EDGE_DIRECTION_TYPE {
                cached_edge::LEN
            } else {
                cached_line::LEN
            };
            prefix.checked_add(extra)?.checked_add(base_len)?
        }
        Operand::Arc { .. } => prefix.checked_add(CACHED_ARC_EDGE_BODY_LEN)?,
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
        Operand::Arc { .. } => type_id == EDGE_DIRECTION_TYPE,
        Operand::Unresolved => matches!(type_id, EDGE_DIRECTION_TYPE | LINE_DIRECTION_TYPE),
    }
}

fn hex_type(text: &str) -> Option<[u8; 16]> {
    let mut bytes = [0_u8; 16];
    let pairs = text.as_bytes().chunks_exact(2);
    if !pairs.remainder().is_empty() || pairs.len() != bytes.len() {
        return None;
    }
    for (byte, pair) in bytes.iter_mut().zip(pairs) {
        let chunk = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(chunk, 16).ok()?;
    }
    Some(bytes)
}

fn slot(source: &PmDcPatternFeature, slot: usize) -> Option<crate::pmdc::PmDcReference> {
    super::slot_reference(source, slot)
}

fn property_at<'a>(
    source: &PmDcPatternFeature,
    slot_number: usize,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a PmDcFeatureProperty> {
    index.slot_property(source, slot_number)
}

fn bool_at(
    source: &PmDcPatternFeature,
    slot_number: usize,
    index: &ProjectionIndex<'_>,
) -> Option<bool> {
    index.slot_boolean(source, slot_number)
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
        if !record.is_plain() {
            return None;
        }
        return record.unit().map(NonzeroVector3::from);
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
    let mut vector = cadmpeg_ir::scalar::UnitVector3::normalized(*span)?;
    if operands
        .raw
        .get(&(token.to_owned(), geometry.record_ordinal()?))
        == Some(&Some(WORK_AXIS_TYPE))
    {
        let axis = axis_direction(
            resolve_property(token, geometry.index(), index)?,
            source.save_version_major,
        )?;
        if cadmpeg_ir::topology::parallel::directions(vector, axis, EPS_CHAIN_PARALLEL)
            != Some(cadmpeg_ir::topology::Sense::Forward)
        {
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
) -> Option<cadmpeg_ir::scalar::UnitVector3> {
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
    cadmpeg_ir::scalar::UnitVector3::normalized(Vector3::new(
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
    let count_slot = base.checked_add(axis)?;
    let count = count_at(source, count_slot, index)?;
    let spacing = PositiveLength::try_from(length_reference(
        source.identity.segment_token.as_str(),
        slot(source, spacing_slots(source).get(axis).copied()?)?.index(),
        index,
    )?)
    .ok()?;
    let direction_slot = base.checked_add(4)?.checked_add(axis)?;
    let direction = direction(source, direction_slot, index, operands)?;
    for offset in [8_usize, 10, 12] {
        let flag_slot = base.checked_add(offset)?.checked_add(axis)?;
        if bool_at(source, flag_slot, index) != Some(false) {
            return None;
        }
    }
    let whole_length_slot = base.checked_add(6)?.checked_add(axis)?;
    let whole_length = bool_at(source, whole_length_slot, index)?;
    if whole_length && count < 2 {
        return None;
    }
    Some(super::operation::LinearAxis {
        direction,
        spacing,
        count,
        count_parameter: slot(source, count_slot)
            .and_then(crate::pmdc::PmDcReference::record_ordinal)
            .and_then(|ordinal| count_parameter(source, ordinal, count, index, operands)),
        symmetric: false,
        whole_length,
    })
}

pub(super) fn count_parameter(
    source: &PmDcPatternFeature,
    ordinal: u32,
    count: u32,
    index: &ProjectionIndex<'_>,
    operands: &Operands,
) -> Option<cadmpeg_ir::design::ids::ParameterId> {
    let token = source.identity.segment_token.as_str();
    let parameter = operands.count_parameter(token, ordinal)?;
    let record = index.parameter(token, parameter.record_ordinal()?)?;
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

const COMPUTATION_MODE_MAX: u32 = 2;

const COMPUTATION_MODE_SLOT: usize = 2;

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

fn direction_base(version: u8) -> usize {
    if version >= 21 {
        18
    } else {
        12
    }
}

pub(crate) fn spacing_slots(source: &PmDcPatternFeature) -> [usize; 2] {
    if source.save_version_major >= 21 {
        [20, 21]
    } else {
        [14, 15]
    }
}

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
    let second = if slot(source, base.checked_add(1)?)?.index() == 0 {
        for offset in [3_usize, 5, 7, 9, 11, 13] {
            if slot(source, base.checked_add(offset)?)
                .is_none_or(|reference| reference.index() != 0)
            {
                return None;
            }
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
    if !super::circpat::suppression_pairs_valid(
        suppressed,
        Some(first.count),
        Some(second.as_ref().map_or(1, |axis| axis.count)),
    ) {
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

pub(super) fn feature_seeds(
    source: &PmDcPatternFeature,
    history: &history::History,
    placement: history::HistoryPlacement,
) -> Option<Result<Vec<super::operation::Seed>, CodecError>> {
    let mut seeds = Vec::new();
    let mut distinct = HashSet::new();
    for reference in source.participants.references() {
        let ordinal = reference.record_ordinal()?;
        if !history.seed(ordinal, placement)?.model_history || !distinct.insert(ordinal) {
            return None;
        }
        let mut identity = source.identity.clone();
        identity.record_ordinal = ordinal;
        match history_feature_id(&identity) {
            Ok(id) => seeds.push(super::operation::Seed::Feature(id)),
            Err(error) => return Some(Err(error)),
        }
    }
    (!seeds.is_empty()).then_some(Ok(seeds))
}

fn is_seed_record(
    source: &PmDcPatternFeature,
    reference: crate::pmdc::PmDcReference,
    operands: &Operands,
) -> bool {
    reference.record_ordinal().is_some_and(|ordinal| {
        let key = (source.identity.segment_token.as_str().to_owned(), ordinal);
        operands
            .raw
            .get(&key)
            .copied()
            .flatten()
            .is_some_and(|type_id| {
                type_id == super::FEATURE_TYPE || super::PATTERN_FEATURE_TYPES.contains(&type_id)
            })
    })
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
    let seeds = if bodies_mode {
        vec![super::operation::Seed::Bodies(body_seed(source, index)?)]
    } else {
        if !source
            .participants
            .references()
            .iter()
            .all(|reference| is_seed_record(source, *reference, operands))
        {
            return None;
        }
        match feature_seeds(source, history, placement)? {
            Ok(seeds) => seeds,
            Err(error) => return Some(Err(error)),
        }
    };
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

pub(crate) fn whole_length_assumed_loss(
    source: &PmDcPatternFeature,
    properties: &[PmDcFeatureProperty],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if source.family != PmDcPatternFamily::Rectangular {
        return None;
    }
    let whole_slots: [(usize, &str); 2] = if source.save_version_major >= 21 {
        [(24, "1"), (25, "2")]
    } else {
        [(18, "1"), (19, "2")]
    };
    let whole = whole_slots
        .into_iter()
        .filter_map(|(flag_slot, label)| {
            unique_property(source, flag_slot, properties)
                .is_some_and(|record| {
                    matches!(
                        record.kind,
                        PmDcFeaturePropertyKind::Boolean { value: true, .. }
                    )
                })
                .then_some(label)
        })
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
