// SPDX-License-Identifier: Apache-2.0
//! Apply fixed-width edits to a framed ASM SAB stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::mem::discriminant;

use crate::kernel_header::{BinaryHeader, RefWidth};
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::transform::Transform;

use crate::nurbs::proc_curve::{ContextFields, ProjectionTailFields};
use crate::nurbs::reader::KnotLayout;
use crate::nurbs::reader::MAX_NURBS_DEGREE;
use crate::nurbs::toks::LexedPayload;
use crate::units::LEN_TO_MM;

const LENGTH_PER_MILLIMETRE: FiniteReal = match FiniteReal::new(1.0 / LEN_TO_MM) {
    Some(scale) => scale,
    None => panic!("the native length unit must be a finite nonzero millimeter count"),
};
use crate::sab::{self, Record};
use cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload;
use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext;
use cadmpeg_ir::geometry::procedural_curves::{
    CompoundComponent, IntersectionAsm, ProceduralCurveDefinition,
};
use cadmpeg_ir::geometry::revision_forms::RevisionCacheForm;
use cadmpeg_ir::geometry::surface_curves::{
    CacheFirstCurveForm, ProjectionRole, ProjectionTail, SurfaceCurveFamily, SurfaceCurveTail,
};
use cadmpeg_ir::ids::CurveId;

/// Framing and fixed-width write context for one ASM record stream.
///
/// The context owns the framed record table and the stream-wide integer width.
/// Callers retain format-specific edit selection and pass each selected record
/// to the typed field writers.
pub struct AsmEditSet {
    positions: std::sync::OnceLock<crate::fast_hash::FastMap<usize, usize>>,
    senses: std::sync::OnceLock<crate::fast_hash::FastMap<i64, u8>>,
    definitions: std::sync::OnceLock<Vec<(usize, usize)>>,
    records: Vec<Record>,
    ref_width: RefWidth,
}

/// Writable values for one solved NURBS surface cache.
#[derive(Clone, Copy)]
pub struct NurbsSurfaceEdit<'a> {
    /// Neutral surface geometry.
    pub surface: &'a NurbsSurface,
    /// Optional native periodic flags in U/V order.
    pub periodic: Option<[bool; 2]>,
}

/// The solved NURBS curve cache selected for patching.
#[derive(Clone, Copy)]
pub enum CacheTarget {
    /// The curve cache that the decoder reads as the record's own curve.
    Solved,
    /// The final curve cache, such as the spine of a rolling-ball blend.
    Final,
}

/// Which solved procedural cache carries the fit tolerance.
#[derive(Clone, Copy)]
pub enum ProceduralCacheKind {
    /// The surface cache of a spline record.
    Surface,
    /// The curve cache of an intcurve record.
    Curve,
}

/// Writable values for one solved NURBS curve cache.
#[derive(Clone, Copy)]
pub struct NurbsCurveEdit<'a> {
    /// Neutral curve geometry.
    pub curve: &'a NurbsCurve,
    /// Optional native periodic flag.
    pub periodic: Option<bool>,
}

/// Writable values for one solved NURBS parameter-curve cache, selected by the
/// carrier the caller resolved.
#[derive(Clone, Copy)]
pub enum InlinePcurveEdit<'a> {
    /// A `pcurve` wrapper, which carries the native wrapper metadata.
    PcurveWrapper {
        /// Stored pole geometry in the carrier's native chart.
        native_geometry: &'a PcurveNurbs,
        /// Optional native periodic flag.
        periodic: Option<bool>,
        /// Optional wrapper reversal flag.
        wrapper_reversed: Option<bool>,
        /// Optional four-flag native metadata tail.
        native_tail_flags: Option<[bool; 4]>,
        /// Optional native wrapper UV offset.
        uv_offset: Option<[f64; 2]>,
        /// Optional solved-cache fit tolerance.
        fit_tolerance: Option<f64>,
    },
    /// An `intcurve` UV cache, which has no wrapper fields.
    IntcurveCache {
        /// Stored pole geometry in the carrier's native chart.
        native_geometry: &'a PcurveNurbs,
        /// Optional native periodic flag.
        periodic: Option<bool>,
        /// Optional solved-cache fit tolerance.
        fit_tolerance: Option<f64>,
    },
}

impl<'a> InlinePcurveEdit<'a> {
    fn native_geometry(&self) -> &'a PcurveNurbs {
        match self {
            Self::PcurveWrapper {
                native_geometry, ..
            }
            | Self::IntcurveCache {
                native_geometry, ..
            } => native_geometry,
        }
    }

    fn periodic(&self) -> Option<bool> {
        match self {
            Self::PcurveWrapper { periodic, .. } | Self::IntcurveCache { periodic, .. } => {
                *periodic
            }
        }
    }

    fn fit_tolerance(&self) -> Option<f64> {
        match self {
            Self::PcurveWrapper { fit_tolerance, .. }
            | Self::IntcurveCache { fit_tolerance, .. } => *fit_tolerance,
        }
    }
}

/// Writable fields selected by the native pcurve form.
#[derive(Clone, Copy)]
pub enum PcurveEdit<'a> {
    /// Geometry and optional metadata of an inline cache.
    Inline(InlinePcurveEdit<'a>),
    /// The UV translation stored by a reference wrapper.
    Ref {
        /// The replacement translation, when edited.
        uv_offset: Option<[f64; 2]>,
    },
}

impl AsmEditSet {
    /// Frame the solved record partition and apply edits through one context.
    pub fn apply<T>(
        bytes: &mut [u8],
        edit: impl FnOnce(&mut [u8], &Self) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        let edits = Self::frame(bytes)?;
        edit(bytes, &edits)
    }

    /// Frame the solved record partition without changing the input bytes.
    pub fn frame(bytes: &[u8]) -> Result<Self, CodecError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::desktop(),
        )?;
        let header = BinaryHeader::parse(bytes)
            .ok_or_else(|| CodecError::Malformed("active BREP has no SAB record stream".into()))?;
        let start = header
            .record_stream_start(bytes)
            .ok_or_else(|| CodecError::Malformed("active BREP has no SAB record stream".into()))?;
        let solved = sab::frame_solved(&ctx, bytes, start, &header).map_err(|failure| {
            failure.into_codec_error(&ctx, |error| {
                CodecError::malformed(format_args!("cannot frame active BREP: {error}"))
            })
        })?;
        if let Some((offset, reason)) = solved.unread_tail() {
            return Err(CodecError::Malformed(format!(
                "cannot edit active BREP: the binary record stream stopped at byte {offset} ({reason})"
            )));
        }
        Ok(Self::from_framed(solved.records, header.width))
    }

    /// Build a context from an already framed record partition.
    pub fn from_framed(records: Vec<Record>, ref_width: RefWidth) -> Self {
        Self {
            records,
            ref_width,
            positions: std::sync::OnceLock::new(),
            senses: std::sync::OnceLock::new(),
            definitions: std::sync::OnceLock::new(),
        }
    }

    /// The framed solved records in record-table order.
    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Find one solved record by its record-table index. The last record of an
    /// index holds, as in the decode of the record table.
    pub fn record(&self, index: usize) -> Option<&Record> {
        self.positions
            .get_or_init(|| {
                let mut map = crate::fast_hash::FastMap::default();
                for (pos, record) in self.records.iter().enumerate() {
                    map.insert(record.index, pos);
                }
                map
            })
            .get(&index)
            .map(|&pos| &self.records[pos])
    }

    /// Locate a payload value token and require its exact tag.
    pub fn required_payload_field(
        &self,
        bytes: &[u8],
        record: &Record,
        index: usize,
        tag: u8,
    ) -> Result<usize, CodecError> {
        Self::required_payload_field_at(bytes, record, self.ref_width, index, tag)
    }

    fn payload_field(
        bytes: &[u8],
        record: &Record,
        ref_width: RefWidth,
        index: usize,
    ) -> Result<(usize, sab::Token), CodecError> {
        sab::payload_token(bytes, record, ref_width, index).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} record {} lacks payload field {index}",
                record.head(),
                record.index
            ))
        })
    }

    /// Locate a payload value token with an explicit stream integer width.
    pub fn required_payload_field_at(
        bytes: &[u8],
        record: &Record,
        ref_width: RefWidth,
        index: usize,
        tag: u8,
    ) -> Result<usize, CodecError> {
        let (offset, _) = Self::payload_field(bytes, record, ref_width, index)?;
        if bytes.get(offset) != Some(&tag) {
            return Err(CodecError::malformed(format_args!(
                "{} record {} payload field {index} is not tag {tag:#04x}",
                record.head(),
                record.index
            )));
        }
        Ok(offset)
    }

    fn required_payload_value<T>(
        &self,
        bytes: &[u8],
        record: &Record,
        index: usize,
        tag: u8,
        extract: impl FnOnce(sab::Token) -> Option<T>,
    ) -> Result<(usize, T), CodecError> {
        let (offset, token) = Self::payload_field(bytes, record, self.ref_width, index)?;
        extract(token).map(|value| (offset, value)).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} record {} payload field {index} is not tag {tag:#04x}",
                record.head(),
                record.index
            ))
        })
    }

    /// Locate one double payload and retain its decoded value.
    pub fn required_payload_double(
        &self,
        bytes: &[u8],
        record: &Record,
        index: usize,
    ) -> Result<(usize, f64), CodecError> {
        self.required_payload_value(bytes, record, index, 0x06, |token| match token {
            sab::Token::Double(value) => Some(value),
            _ => None,
        })
    }

    /// Locate one vector payload and retain its decoded components.
    pub fn required_payload_vector(
        &self,
        bytes: &[u8],
        record: &Record,
        index: usize,
    ) -> Result<(usize, [f64; 3]), CodecError> {
        self.required_payload_value(bytes, record, index, 0x14, |token| match token {
            sab::Token::Vector3(value) => Some(value),
            _ => None,
        })
    }

    /// Replace one tagged integer payload without changing its encoded width.
    pub fn patch_integer_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        index: usize,
        tag: u8,
        value: i64,
    ) -> Result<(), CodecError> {
        let offset = self.required_payload_field(bytes, record, index, tag)?;
        let at = offset
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASM field offset overflows".into()))?;
        Self::patch_layout_integer(bytes, at, self.ref_width, value)
    }

    fn patch_boolean_payload(
        &self,
        bytes: &mut [u8],
        record: &Record,
        index: usize,
        value: bool,
        kind: &str,
    ) -> Result<(), CodecError> {
        let (offset, _) = Self::payload_field(bytes, record, self.ref_width, index)?;
        Self::patch_boolean_at(bytes, offset, value).map_err(|_| {
            CodecError::malformed(format_args!(
                "{} record {} payload field {index} is not {kind}",
                record.head(),
                record.index
            ))
        })
    }

    /// Replace one boolean sense token without changing its field position.
    pub fn patch_sense_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        index: usize,
        sense: Sense,
    ) -> Result<(), CodecError> {
        self.patch_boolean_payload(
            bytes,
            record,
            index,
            sense == Sense::Reversed,
            "a sense token",
        )
    }

    /// Replace one boolean token without changing its field position.
    pub fn patch_boolean_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        index: usize,
        value: bool,
    ) -> Result<(), CodecError> {
        self.patch_boolean_payload(bytes, record, index, value, "a boolean token")
    }

    /// Replace one boolean carrier at an absolute byte offset.
    pub fn patch_boolean_at(
        bytes: &mut [u8],
        offset: usize,
        value: bool,
    ) -> Result<(), CodecError> {
        if !matches!(bytes.get(offset), Some(0x0a | 0x0b)) {
            return Err(CodecError::Malformed(
                "ASM boolean token carrier is missing".into(),
            ));
        }
        Self::patch_native_bool(bytes, offset, value)
    }

    /// Replace one fixed-width ASCII token payload.
    pub fn patch_ascii_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        index: usize,
        value: &str,
    ) -> Result<(), CodecError> {
        let offset = self.required_payload_field(bytes, record, index, 0x07)?;
        let encoded_length = usize::from(
            offset
                .checked_add(1)
                .and_then(|at| bytes.get(at))
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "{} record string is truncated",
                        record.head()
                    ))
                })?,
        );
        let resize = || {
            CodecError::NotImplemented(format!(
                "{} record {} string edit must retain its encoded ASCII length",
                record.head(),
                record.index
            ))
        };
        if !value.is_ascii() {
            return Err(resize());
        }
        let target = offset
            .checked_add(2)
            .ok_or_else(|| CodecError::Malformed("native byte payload offset overflows".into()))?;
        cadmpeg_core::bytes::replace_same_length(
            bytes,
            cadmpeg_core::decode::u64_from_index(target),
            encoded_length,
            value.as_bytes(),
        )
        .map_err(|error| match error {
            cadmpeg_core::bytes::FixedWriteError::Resize => resize(),
            cadmpeg_core::bytes::FixedWriteError::Range(error) => {
                CodecError::malformed(format_args!("native byte payload {error}"))
            }
        })
    }

    /// Replace one packed true-color integer without changing its carrier.
    pub fn patch_truecolor_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        field: usize,
        packed: u32,
    ) -> Result<(), CodecError> {
        let (offset, _) =
            sab::payload_token(bytes, record, self.ref_width, field).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{} record {} lacks packed truecolor field {field}",
                    record.head(),
                    record.index
                ))
            })?;
        match (bytes.get(offset).copied(), self.ref_width) {
            (Some(0x17), _) => {
                Self::patch_bytes_at(bytes, offset, 1, &i64::from(packed).to_le_bytes())?;
            }
            (Some(0x04), RefWidth::Four) => {
                Self::patch_bytes_at(bytes, offset, 1, &packed.to_le_bytes())?;
            }
            (Some(0x04), RefWidth::Eight) => {
                Self::patch_bytes_at(bytes, offset, 1, &i64::from(packed).to_le_bytes())?;
            }
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "{} record {} truecolor field {field} is not an integer",
                    record.head(),
                    record.index
                )));
            }
        }
        Ok(())
    }

    /// Replace one decimal RGB string without changing its encoded width.
    pub fn patch_decimal_rgb_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        field: usize,
        packed: u32,
    ) -> Result<(), CodecError> {
        let Some(sab::Token::Str(current)) = record.chunk(field) else {
            return Err(CodecError::malformed(format_args!(
                "{} record {} decimal-color field {field} is not text",
                record.head(),
                record.index
            )));
        };
        let (offset, _) =
            sab::payload_token(bytes, record, self.ref_width, field).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{} record {} lacks decimal-color field {field}",
                    record.head(),
                    record.index
                ))
            })?;
        let length_width = match bytes.get(offset).copied() {
            Some(0x07) => 1,
            Some(0x08) => 2,
            Some(0x09 | 0x12) => self.ref_width.bytes(),
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "{} record {} decimal-color field {field} has an invalid text tag",
                    record.head(),
                    record.index
                )));
            }
        };
        let width = current.len();
        let value = packed.to_string();
        if value.len() > width {
            return Err(CodecError::NotImplemented(format!(
                "{} record {} decimal-color edit exceeds its encoded text width",
                record.head(),
                record.index
            )));
        }
        let encoded = format!("{packed:0width$}");
        let skip = 1_usize
            .checked_add(length_width)
            .ok_or_else(|| CodecError::Malformed("ASM length prefix overflows".into()))?;
        Self::patch_bytes_at(bytes, offset, skip, encoded.as_bytes())
    }

    fn patch_bytes_at(
        bytes: &mut [u8],
        offset: usize,
        skip: usize,
        payload: &[u8],
    ) -> Result<(), CodecError> {
        let offset = offset
            .checked_add(skip)
            .ok_or_else(|| CodecError::Malformed("native byte payload offset overflows".into()))?;
        cadmpeg_core::bytes::overwrite(bytes, offset, payload)
            .map_err(|error| CodecError::malformed(format_args!("native byte payload {error}")))
    }

    /// Replace one fixed-width little-endian integer payload.
    pub fn patch_layout_integer(
        bytes: &mut [u8],
        offset: usize,
        width: RefWidth,
        value: i64,
    ) -> Result<(), CodecError> {
        if width == RefWidth::Four && i32::try_from(value).is_err() {
            return Err(CodecError::NotImplemented(
                "ASM NURBS integer edit exceeds BinaryFile4 range".into(),
            ));
        }
        Self::patch_bytes_at(bytes, offset, 0, &value.to_le_bytes()[..width.bytes()])
    }

    /// Replace an integer payload whose carrier tag is at `tag_offset`.
    pub fn patch_tagged_integer_at(
        bytes: &mut [u8],
        tag_offset: usize,
        width: RefWidth,
        value: i64,
    ) -> Result<(), CodecError> {
        if !matches!(bytes.get(tag_offset), Some(0x04 | 0x0c | 0x15)) {
            return Err(CodecError::Malformed(
                "ASM tagged integer carrier is missing".into(),
            ));
        }
        let at = tag_offset
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASM tagged integer offset overflows".into()))?;
        Self::patch_layout_integer(bytes, at, width, value)
    }

    /// Replace one 8-byte integer field in a fixed-stride tagged record.
    pub fn patch_tagged_i64(
        bytes: &mut [u8],
        record_offset: u64,
        ordinal: usize,
        expected_tag: u8,
        value: i64,
    ) -> Result<(), CodecError> {
        let tag = usize::try_from(record_offset)
            .ok()
            .and_then(|offset| {
                ordinal
                    .checked_mul(9)
                    .and_then(|step| offset.checked_add(step))
            })
            .ok_or_else(|| {
                CodecError::Malformed("ASM record offset exceeds address space".into())
            })?;
        if bytes.get(tag) != Some(&expected_tag) {
            return Err(CodecError::malformed(format_args!(
                "ASM field {ordinal} at byte {tag} has the wrong token tag"
            )));
        }
        let start = tag
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASM tagged integer offset overflows".into()))?;
        cadmpeg_core::bytes::overwrite(bytes, start, &value.to_le_bytes())
            .map_err(|error| CodecError::malformed(format_args!("ASM tagged integer {error}")))
    }

    /// Replace one little-endian `f64` payload. A number has one zero
    /// (cadir-v11.md §2.5): a payload that stores `value` keeps the sign of
    /// its zero, and any other takes no negative zero.
    pub fn patch_f64_payload(
        bytes: &mut [u8],
        offset: usize,
        value: f64,
    ) -> Result<(), CodecError> {
        let payload = cadmpeg_core::bytes::slot_mut(bytes, offset, 8).map_err(|error| {
            CodecError::malformed(format_args!("native double payload {error}"))
        })?;
        if cadmpeg_core::decode::View::f64_le_at(payload, 0) != Some(value) {
            payload.copy_from_slice(&(value + 0.0).to_le_bytes());
        }
        Ok(())
    }

    /// Replace one native boolean byte at a checked offset.
    pub fn patch_native_bool(
        bytes: &mut [u8],
        offset: usize,
        value: bool,
    ) -> Result<(), CodecError> {
        cadmpeg_core::bytes::overwrite(bytes, offset, &[native_bool(value)])
            .map_err(|error| CodecError::malformed(format_args!("native boolean payload {error}")))
    }

    /// Replace three consecutive little-endian `f64` payloads.
    pub fn patch_vector_payload(
        bytes: &mut [u8],
        offset: usize,
        components: [f64; 3],
    ) -> Result<(), CodecError> {
        for (component, value) in components.into_iter().enumerate() {
            let component_offset = component
                .checked_mul(8)
                .and_then(|step| offset.checked_add(step))
                .ok_or_else(|| {
                    CodecError::Malformed("native vector payload offset overflows".into())
                })?;
            Self::patch_f64_payload(bytes, component_offset, value)?;
        }
        Ok(())
    }

    /// Replace knot values and multiplicities without changing cardinality.
    pub fn patch_knot_structure(
        bytes: &mut [u8],
        record_offset: usize,
        layout: &KnotLayout,
        knots: &[f64],
        int_width: RefWidth,
    ) -> Result<(), CodecError> {
        let run_count = knots.chunk_by(|a, b| a == b).count();
        if run_count != layout.value_offsets.len() {
            return Err(CodecError::NotImplemented(
                "NURBS edit changes the distinct-knot count".into(),
            ));
        }
        for (ordinal, (run, value_offset)) in knots
            .chunk_by(|a, b| a == b)
            .zip(&layout.value_offsets)
            .enumerate()
        {
            let (value, expanded_count) = (run[0], run.len());
            let endpoint_extra = usize::from(
                ordinal == 0 || ordinal.checked_add(1) == Some(layout.value_offsets.len()),
            );
            let stored = expanded_count
                .checked_sub(endpoint_extra)
                .filter(|count| *count > 0)
                .ok_or_else(|| {
                    CodecError::NotImplemented("NURBS knot multiplicity is not writable".into())
                })?;
            let stored = i64::try_from(stored)
                .map_err(|_| CodecError::Malformed("NURBS knot multiplicity exceeds i64".into()))?;
            let value_at = record_offset.checked_add(*value_offset).ok_or_else(|| {
                CodecError::Malformed("ASM knot value offset exceeds address space".into())
            })?;
            Self::patch_f64_payload(bytes, value_at, value)?;
            let multiplicity_at = value_at.checked_add(9).ok_or_else(|| {
                CodecError::Malformed("ASM knot multiplicity offset exceeds address space".into())
            })?;
            Self::patch_layout_integer(bytes, multiplicity_at, int_width, stored)?;
        }
        Ok(())
    }

    fn patch_degree(
        bytes: &mut [u8],
        offset: usize,
        int_width: RefWidth,
        degree: u32,
    ) -> Result<(), CodecError> {
        if !(1..=MAX_NURBS_DEGREE).contains(&index_from_u32(degree)) {
            return Err(CodecError::malformed(format_args!(
                "NURBS degree {degree} is outside [1, {MAX_NURBS_DEGREE}]"
            )));
        }
        Self::patch_layout_integer(bytes, offset, int_width, i64::from(degree))
    }

    /// Apply one writable procedural-curve definition to its SAB carrier.
    pub fn patch_procedural_curve_definition(
        &self,
        bytes: &mut [u8],
        record: &Record,
        definition: &ProceduralCurveDefinition,
    ) -> Result<(), CodecError> {
        let mut stored;
        let definition = if crate::brep::geometry::carrier_cache_reversed(
            self.senses
                .get_or_init(|| crate::brep::geometry::curve_senses(&self.records)),
            record,
        ) {
            stored = definition.clone();
            if stored.reverse_support_contexts().is_some() {
                &stored
            } else {
                definition
            }
        } else {
            definition
        };
        let fields = &mut FieldWriter::new(bytes, record, self.ref_width)?;
        match definition {
            ProceduralCurveDefinition::Helix(helix) => patch_helix_definition(fields, helix),
            ProceduralCurveDefinition::VectorOffset(definition) => patch_vector_offset_definition(
                fields,
                definition.parameter_range().endpoints(),
                definition.offset().get(),
            ),
            ProceduralCurveDefinition::Subset(definition) => {
                patch_subset_definition(fields, definition.parameter_range().endpoints())
            }
            ProceduralCurveDefinition::Compound(compound) => {
                patch_compound_definition(fields, compound.parameters(), compound.components())
            }
            ProceduralCurveDefinition::TwoSidedOffset(definition) => {
                patch_two_sided_offset_definition(
                    fields,
                    definition.context(),
                    *definition.discontinuity_flag(),
                    definition.offsets().get(),
                )
            }
            ProceduralCurveDefinition::SurfaceOffset(definition) => {
                patch_surface_offset_definition(fields, definition)
            }
            ProceduralCurveDefinition::Spring(definition) => {
                patch_spring_definition(fields, definition)
            }
            ProceduralCurveDefinition::Projection(definition) => patch_projection_definition(
                fields,
                definition.context(),
                *definition.discontinuity_flag(),
                definition.tail(),
            ),
            ProceduralCurveDefinition::Intersection { context, asm, .. } => {
                patch_intersection_definition(fields, context, asm.as_ref())
            }
            ProceduralCurveDefinition::ThreeSurfaceIntersection(definition) => {
                patch_three_surface_intersection_definition(
                    fields,
                    definition.context(),
                    *definition.selector(),
                )
            }
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
                patch_surface_curve_definition(fields, family)
            }
            ProceduralCurveDefinition::Silhouette(definition) => {
                patch_silhouette_definition(fields, definition)
            }
            ProceduralCurveDefinition::Exact { .. } => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
            ProceduralCurveDefinition::Law { .. } => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
            ProceduralCurveDefinition::TolerantIntersection { .. } => {
                Err(CodecError::NotImplemented(
                    "ASM procedural-curve definition is not writable".into(),
                ))
            }
            ProceduralCurveDefinition::Deformable(_) => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
            ProceduralCurveDefinition::Offset(_) => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
            ProceduralCurveDefinition::SpatialOffset(_) => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
            ProceduralCurveDefinition::Replica { .. } => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
            ProceduralCurveDefinition::BlendSpine { .. } => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
            ProceduralCurveDefinition::Unknown { .. } => Err(CodecError::NotImplemented(
                "ASM procedural-curve definition is not writable".into(),
            )),
        }
    }

    /// Apply an extrusion construction to its solved spline carrier.
    pub fn patch_extrusion_definition(
        &self,
        bytes: &mut [u8],
        record: &Record,
        parameter_interval: [f64; 2],
        direction: Vector3,
        native_position: Point3,
    ) -> Result<(), CodecError> {
        let mut fields = FieldWriter::new(bytes, record, self.ref_width)?;
        let stored = crate::nurbs::blend::extrusion_fields(fields.tokens()).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "spline record {} lacks writable extrusion fields",
                record.index
            ))
        })?;
        fields.numbers(
            stored
                .parameter_interval
                .into_iter()
                .zip(parameter_interval),
        )?;
        fields.vector(stored.direction, native_lengths(direction))?;
        fields.vector(stored.native_position, native_lengths(native_position))
    }

    /// Apply the two rolling-ball radii to their solved spline carrier.
    pub fn patch_blend_radii(
        &self,
        bytes: &mut [u8],
        record: &Record,
        radii: [f64; 2],
    ) -> Result<(), CodecError> {
        let mut fields = FieldWriter::new(bytes, record, self.ref_width)?;
        let stored =
            crate::nurbs::blend::rolling_ball_radii_fields(fields.tokens()).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "spline record {} lacks a writable rolling-ball radius pair",
                    record.index
                ))
            })?;
        fields.numbers(
            stored
                .into_iter()
                .zip(radii.map(|radius| radius / LEN_TO_MM)),
        )
    }

    /// Apply the solved procedural fit tolerance of `kind`.
    pub fn patch_procedural_fit(
        &self,
        bytes: &mut [u8],
        record: &Record,
        kind: ProceduralCacheKind,
        tolerance: f64,
    ) -> Result<(), CodecError> {
        let end = {
            let record_bytes = record.bytes_in(bytes)?;
            let (end, head, cache) = match kind {
                ProceduralCacheKind::Surface => (
                    crate::nurbs::core::solved_surface_patch_layout(record_bytes, self.ref_width)
                        .map(|layout| layout.end()),
                    "spline",
                    "surface",
                ),
                ProceduralCacheKind::Curve => (
                    crate::nurbs::core::solved_curve_patch_layout(record_bytes, self.ref_width)
                        .map(|layout| layout.end()),
                    "intcurve",
                    "curve",
                ),
            };
            let end = end.ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{head} record {} has no solved {cache} cache",
                    record.index
                ))
            })?;
            if record_bytes.get(end) != Some(&0x06) {
                return Err(CodecError::NotImplemented(format!(
                    "{head} record {} has no writable fit-tolerance carrier",
                    record.index
                )));
            }
            end
        };
        let at = record
            .offset
            .checked_add(end)
            .and_then(|offset| offset.checked_add(1))
            .ok_or_else(|| CodecError::Malformed("ASM tolerance offset overflows".into()))?;
        Self::patch_f64_payload(bytes, at, tolerance / LEN_TO_MM)
    }

    /// Apply a homogeneous transform to one ASM transform record.
    pub fn patch_transform(
        &self,
        bytes: &mut [u8],
        record: &Record,
        transform: Transform,
    ) -> Result<(), CodecError> {
        let [translation_x, translation_y, translation_z] = transform.translation().components();
        let vectors = [
            [
                transform.rows()[0][0],
                transform.rows()[1][0],
                transform.rows()[2][0],
            ],
            [
                transform.rows()[0][1],
                transform.rows()[1][1],
                transform.rows()[2][1],
            ],
            [
                transform.rows()[0][2],
                transform.rows()[1][2],
                transform.rows()[2][2],
            ],
            [
                cadmpeg_ir::scalar::multiply_divide(
                    translation_x,
                    LENGTH_PER_MILLIMETRE,
                    FiniteReal::ONE,
                )
                .ok_or_else(|| CodecError::malformed("native transform translation is non-finite"))?
                .get(),
                cadmpeg_ir::scalar::multiply_divide(
                    translation_y,
                    LENGTH_PER_MILLIMETRE,
                    FiniteReal::ONE,
                )
                .ok_or_else(|| CodecError::malformed("native transform translation is non-finite"))?
                .get(),
                cadmpeg_ir::scalar::multiply_divide(
                    translation_z,
                    LENGTH_PER_MILLIMETRE,
                    FiniteReal::ONE,
                )
                .ok_or_else(|| CodecError::malformed("native transform translation is non-finite"))?
                .get(),
            ],
        ];
        for (index, vector) in vectors.into_iter().enumerate() {
            let offset = self.required_payload_field(bytes, record, index, 0x14)?;
            let at = offset.checked_add(1).ok_or_else(|| {
                CodecError::Malformed("ASM transform vector offset overflows".into())
            })?;
            Self::patch_vector_payload(bytes, at, vector)?;
        }
        let scale = self.required_payload_field(bytes, record, 4, 0x06)?;
        let scale_at = scale
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASM transform scale offset overflows".into()))?;
        Self::patch_f64_payload(bytes, scale_at, transform.rows()[3][3])
    }

    /// Apply one solved NURBS surface cache edit.
    pub fn patch_nurbs_surface(
        &self,
        bytes: &mut [u8],
        record: &Record,
        edit: NurbsSurfaceEdit<'_>,
        surface_ordinal: Option<usize>,
    ) -> Result<(), CodecError> {
        patch_nurbs_surface_record(bytes, self.ref_width, record, &edit, surface_ordinal)
    }

    /// Apply one solved NURBS curve cache edit.
    pub fn patch_nurbs_curve(
        &self,
        bytes: &mut [u8],
        record: &Record,
        edit: NurbsCurveEdit<'_>,
        target: CacheTarget,
    ) -> Result<(), CodecError> {
        patch_nurbs_curve_record(bytes, self.ref_width, record, &edit, target)
    }

    /// Apply the fields selected by an inline cache or reference wrapper edit.
    pub fn patch_pcurve(
        &self,
        bytes: &mut [u8],
        record: &Record,
        edit: PcurveEdit<'_>,
    ) -> Result<(), CodecError> {
        match edit {
            PcurveEdit::Inline(edit) => {
                patch_nurbs_pcurve_record(bytes, self.ref_width, self, record, &edit)
            }
            PcurveEdit::Ref { uv_offset } => {
                patch_ref_pcurve_contract(bytes, self.ref_width, record, uv_offset)
            }
        }
    }
}

const fn native_bool(value: bool) -> u8 {
    if value {
        0x0a
    } else {
        0x0b
    }
}

fn native_lengths(millimetres: impl Into<[f64; 3]>) -> [f64; 3] {
    millimetres.into().map(|value| value / LEN_TO_MM)
}

struct FieldWriter<'a> {
    bytes: &'a mut [u8],
    record: &'a Record,
    width: RefWidth,
    payload: LexedPayload,
}

impl<'a> FieldWriter<'a> {
    fn new(bytes: &'a mut [u8], record: &'a Record, width: RefWidth) -> Result<Self, CodecError> {
        let payload = LexedPayload::new(record.bytes_in(bytes)?, width);
        Ok(Self {
            bytes,
            record,
            width,
            payload,
        })
    }

    fn tokens(&self) -> &[sab::Token] {
        self.payload.tokens()
    }

    fn tag(&self, position: usize) -> Result<usize, CodecError> {
        self.payload
            .offset(position)
            .and_then(|offset| self.record.offset.checked_add(offset))
            .ok_or_else(|| CodecError::Malformed("ASM field is outside its record".into()))
    }

    fn numbers(
        &mut self,
        values: impl IntoIterator<Item = (usize, f64)>,
    ) -> Result<(), CodecError> {
        for (position, value) in values {
            let tag = self.tag(position)?;
            let at = tag
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("ASM double offset overflows".into()))?;
            AsmEditSet::patch_f64_payload(self.bytes, at, value)?;
        }
        Ok(())
    }

    fn vector(&mut self, position: usize, value: [f64; 3]) -> Result<(), CodecError> {
        let tag = self.tag(position)?;
        let at = tag
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASM vector offset overflows".into()))?;
        AsmEditSet::patch_vector_payload(self.bytes, at, value)
    }

    fn boolean(&mut self, position: usize, value: bool) -> Result<(), CodecError> {
        let tag = self.tag(position)?;
        AsmEditSet::patch_native_bool(self.bytes, tag, value)
    }

    fn integer(&mut self, position: usize, value: i64) -> Result<(), CodecError> {
        let tag = self.tag(position)?;
        AsmEditSet::patch_tagged_integer_at(self.bytes, tag, self.width, value)
    }

    fn text(&mut self, position: usize, value: &str) -> Result<(), CodecError> {
        let start = self
            .tag(
                position
                    .checked_add(1)
                    .ok_or_else(|| self.missing("field offset"))?,
            )?
            .checked_sub(value.len())
            .ok_or_else(|| CodecError::Malformed("ASM field is outside its record".into()))?;
        AsmEditSet::patch_bytes_at(self.bytes, start, 0, value.as_bytes())
    }

    fn missing(&self, what: &str) -> CodecError {
        CodecError::malformed(format_args!(
            "{what} is malformed in record {}",
            self.record.index
        ))
    }
}

fn patch_helix_definition(
    fields: &mut FieldWriter<'_>,
    definition: &cadmpeg_ir::geometry::helix::HelixCurveConstruction,
) -> Result<(), CodecError> {
    let major = definition.major();
    let minor = definition.minor();
    let axis = definition.axis();
    let (_, stored) = crate::nurbs::proc_curve::helix_definition(fields.tokens())
        .ok_or_else(|| fields.missing("helix construction"))?;
    fields.numbers(
        stored
            .angle_range
            .into_iter()
            .zip(definition.angle_range().get()),
    )?;
    for (position, value) in stored.frame_vectors.zip([
        native_lengths(*definition.center().as_raw()),
        native_lengths(major.get()),
        native_lengths(minor.get()),
        native_lengths(definition.pitch().get()),
    ]) {
        fields.vector(position, value)?;
    }
    fields.numbers([(stored.apex_factor, definition.apex_factor().get())])?;
    let sign = if crate::brep::geometry::record_reversed(fields.record) {
        -1.0
    } else {
        1.0
    };
    let stated_axis = crate::nurbs::proc_curve::helix_radial_plane_normal(major.get(), minor.get())
        .map(|normal| <[f64; 3]>::from(normal).map(|component| sign * component));
    let axis = [axis.x, axis.y, axis.z];
    let axis_is_stated_normal = stated_axis == Some(axis);
    let stores_zero_axis = fields.tokens().get(stored.axis) == Some(&sab::Token::Vector3([0.0; 3]));
    if !(stores_zero_axis && axis_is_stated_normal) {
        fields.vector(stored.axis, axis)?;
    }
    Ok(())
}

fn patch_vector_offset_definition(
    fields: &mut FieldWriter<'_>,
    parameter_range: [f64; 2],
    offset: Vector3,
) -> Result<(), CodecError> {
    let (_, stored) = crate::nurbs::proc_curve::vector_offset_definition(fields.tokens())
        .ok_or_else(|| fields.missing("vector-offset construction"))?;
    fields.numbers(stored.parameter_range.into_iter().zip(parameter_range))?;
    fields.vector(stored.offset, native_lengths(offset))
}

fn patch_subset_definition(
    fields: &mut FieldWriter<'_>,
    parameter_range: [f64; 2],
) -> Result<(), CodecError> {
    let (_, stored) = crate::nurbs::proc_curve::subset_definition(fields.tokens())
        .ok_or_else(|| fields.missing("subset construction"))?;
    fields.numbers(stored.into_iter().zip(parameter_range))
}

fn patch_compound_definition(
    fields: &mut FieldWriter<'_>,
    parameters: &[FiniteReal],
    components: &[CompoundComponent<CurveId, FiniteReal>],
) -> Result<(), CodecError> {
    let (_, stored) = crate::nurbs::proc_curve::compound_definition(fields.tokens())
        .ok_or_else(|| fields.missing("compound construction"))?;
    if stored.parameters.len() != parameters.len()
        || stored.component_parameters.len() != components.len()
    {
        return Err(CodecError::NotImplemented(
            "compound edit changes native parameter cardinality".into(),
        ));
    }
    fields.numbers(
        stored.parameters.chain(stored.component_parameters).zip(
            parameters
                .iter()
                .map(|value| value.get())
                .chain(components.iter().map(|item| item.parameter.get())),
        ),
    )
}

fn patch_two_sided_offset_definition(
    fields: &mut FieldWriter<'_>,
    context: &IntcurveSupportContext,
    discontinuity_flag: bool,
    offsets: [f64; 2],
) -> Result<(), CodecError> {
    let (_, stored) = crate::nurbs::proc_curve::embedded_two_sided_offset(fields.tokens())
        .ok_or_else(|| fields.missing("two-sided offset construction"))?;
    let flag = Some(discontinuity_flag);
    patch_intcurve_context(
        fields,
        stored.context,
        context,
        flag,
        None,
        "two-sided offset",
    )?;
    fields.numbers(
        stored
            .offsets
            .into_iter()
            .zip(offsets.map(|offset| offset / LEN_TO_MM)),
    )
}

/// Write an interval whose ends the record states or omits.
fn patch_optional_range(
    fields: &mut FieldWriter<'_>,
    stored: [Option<usize>; 2],
    range: [Option<f64>; 2],
    what: &str,
) -> Result<(), CodecError> {
    let changed = stored.map(|end| end.is_some()) != range.map(|end| end.is_some());
    refuse_shape_change(fields.record, what, changed)?;
    fields.numbers(
        stored
            .into_iter()
            .flatten()
            .zip(range.into_iter().flatten()),
    )
}

/// Write the interval, the discontinuities, the boolean after them and the
/// cache-first integer of a support context.
fn patch_intcurve_context(
    fields: &mut FieldWriter<'_>,
    stored: ContextFields,
    context: &IntcurveSupportContext,
    discontinuity_flag: Option<bool>,
    form: Option<CacheFirstCurveForm>,
    label: &str,
) -> Result<(), CodecError> {
    let empty = [const { Vec::new() }; 3];
    let lanes = context.discontinuities().unwrap_or(&empty);
    if stored
        .discontinuities
        .iter()
        .map(ExactSizeIterator::len)
        .ne(lanes.iter().map(Vec::len))
    {
        return Err(CodecError::malformed(format_args!(
            "{label} context is incomplete"
        )));
    }
    let record = fields.record;
    let range = context.parameter_range().endpoints();
    for ((position, end), solved) in stored.parameter_range.into_iter().zip(range).zip(
        stored
            .solved_domain
            .map_or([None; 2], |domain| domain.map(Some)),
    ) {
        let changed = position.is_none() && solved != Some(end);
        refuse_shape_change(record, "solved range that the solved curve gives", changed)?;
    }
    let extension = match (stored.cache_first, form) {
        (Some((mut before, position)), Some(form)) => {
            let stated = stored.parameter_range.map(|end| end.is_some());
            before.solved_range = std::array::from_fn(|end| stated[end].then_some(range[end]));
            before.extension = form.extension;
            if let (
                RevisionCacheForm::SolvedCache { fit_tolerance },
                RevisionCacheForm::SolvedCache {
                    fit_tolerance: target,
                },
            ) = (&mut before.cache, &form.cache)
            {
                *fit_tolerance = *target;
            }
            refuse_shape_change(record, "cache-first form", before != form)?;
            Some((position, form.extension))
        }
        (None, None) => None,
        _ => return refuse_shape_change(record, "cache layout", true),
    };
    match (stored.discontinuity_flag, discontinuity_flag) {
        (Some(position), Some(flag)) => fields.boolean(position, flag)?,
        (None, None) => {}
        _ => return refuse_shape_change(record, "discontinuity flag", true),
    }
    if let Some((position, extension)) = extension {
        fields.integer(position, extension)?;
    }
    fields.numbers(
        stored
            .parameter_range
            .into_iter()
            .zip(range)
            .filter_map(|(position, end)| Some((position?, end)))
            .chain(
                stored
                    .discontinuities
                    .into_iter()
                    .flatten()
                    .zip(lanes.iter().flatten().map(|value| value.get())),
            ),
    )
}

fn patch_surface_offset_definition(
    fields: &mut FieldWriter<'_>,
    definition: &cadmpeg_ir::geometry::curve_payloads::SurfaceOffsetCurveConstruction,
) -> Result<(), CodecError> {
    let stored = crate::nurbs::proc_curve::surface_offset_fields(fields.tokens())
        .ok_or_else(|| fields.missing("surface-offset construction"))?;
    let form = definition.cache_first();
    let flag = *definition.discontinuity_flag();
    patch_intcurve_context(
        fields,
        stored.context,
        definition.context(),
        (flag || form.is_none()).then_some(flag),
        form.map(CacheFirstCurveForm::to_raw),
        "surface-offset",
    )?;
    patch_optional_range(
        fields,
        stored.base_endpoints,
        FiniteReal::raw_optional(definition.base_endpoints()),
        "base-curve endpoints",
    )?;
    for (positions, range) in [
        (stored.base_u_range, definition.base_u_range()),
        (stored.base_v_range, definition.base_v_range()),
        (stored.base_range, definition.base_range()),
    ] {
        fields.numbers(positions.into_iter().zip(range.endpoints()))?;
    }
    fields.numbers(stored.scalars.zip([
        definition.distance().get() / LEN_TO_MM,
        definition.shift().get(),
        definition.scale().get(),
    ]))
}

fn patch_spring_definition(
    fields: &mut FieldWriter<'_>,
    definition: &SpringCurvePayload,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::surface_curves::SpringLayout;
    let (flag, form) = match definition.layout() {
        SpringLayout::ContextFirst {
            discontinuity_flag, ..
        } => (Some(*discontinuity_flag), None),
        SpringLayout::CacheFirst { form, .. } => (None, Some(form.to_raw())),
    };
    let stored = crate::nurbs::proc_curve::spring_fields(fields.tokens())
        .ok_or_else(|| fields.missing("spring construction"))?;
    patch_intcurve_context(
        fields,
        stored.context,
        definition.support_context(),
        flag,
        form,
        "spring",
    )?;
    fields.integer(stored.direction, *definition.direction())
}

fn patch_projection_definition(
    fields: &mut FieldWriter<'_>,
    context: &IntcurveSupportContext,
    discontinuity_flag: bool,
    tail: &ProjectionTail<FiniteReal>,
) -> Result<(), CodecError> {
    let (_, stored) = crate::nurbs::proc_curve::embedded_projection(fields.tokens())
        .ok_or_else(|| fields.missing("projection construction"))?;
    let (flag_field, flag, range) = match (stored.tail, tail) {
        (
            ProjectionTailFields::EarlyClose { flag: position },
            ProjectionTail::EarlyClose { flag },
        ) => (position, *flag, None),
        (
            ProjectionTailFields::Ranged {
                flag: position,
                parameter_range: positions,
                role: role_position,
            },
            ProjectionTail::Ranged {
                flag,
                parameter_range,
                role,
            },
        ) => (
            position,
            *flag,
            Some((
                positions.into_iter().zip(parameter_range),
                role_position,
                role,
            )),
        ),
        _ => {
            return Err(CodecError::NotImplemented(
                "projection edit cannot change native tail form".into(),
            ))
        }
    };
    let discontinuity_flag = Some(discontinuity_flag);
    patch_intcurve_context(
        fields,
        stored.context,
        context,
        discontinuity_flag,
        None,
        "projection",
    )?;
    fields.boolean(flag_field, flag)?;
    let Some((bounds, role_field, role)) = range else {
        return Ok(());
    };
    fields.numbers(bounds.map(|(position, value)| (position, value.get())))?;
    fields.text(
        role_field,
        match role {
            ProjectionRole::Surf1 => "surf1",
            ProjectionRole::Surf2 => "surf2",
        },
    )
}

fn patch_intersection_definition(
    fields: &mut FieldWriter<'_>,
    context: &IntcurveSupportContext,
    asm: Option<&IntersectionAsm>,
) -> Result<(), CodecError> {
    let stored = crate::nurbs::proc_curve::intersection_fields(fields.tokens())
        .ok_or_else(|| fields.missing("intersection construction"))?;
    let (flag, form) = match asm {
        Some(IntersectionAsm::DiscontinuityFlag(discontinuity_flag)) => {
            (Some(*discontinuity_flag), None)
        }
        Some(IntersectionAsm::CacheFirst(form)) => (None, Some(form.to_raw())),
        None => (None, None),
    };
    patch_intcurve_context(fields, stored, context, flag, form, "intersection")
}

fn patch_three_surface_intersection_definition(
    fields: &mut FieldWriter<'_>,
    context: &IntcurveSupportContext,
    selector: i64,
) -> Result<(), CodecError> {
    let (_, stored) =
        crate::nurbs::proc_curve::embedded_three_surface_intersection(fields.tokens())
            .ok_or_else(|| fields.missing("three-surface construction"))?;
    patch_intcurve_context(
        fields,
        stored.context,
        context,
        None,
        None,
        "three-surface intersection",
    )?;
    fields.integer(stored.selector, selector)
}

fn patch_surface_curve_definition(
    fields: &mut FieldWriter<'_>,
    family: &SurfaceCurveFamily,
) -> Result<(), CodecError> {
    let (_, stored) = crate::nurbs::proc_curve::surface_curve_fields(fields.tokens())
        .filter(|(kind, _)| *kind == family.kind())
        .ok_or_else(|| fields.missing("surface-curve construction"))?;
    let form = family.cache_first().map(SurfaceCurveTail::to_raw);
    patch_intcurve_context(
        fields,
        stored,
        family.context(),
        None,
        form,
        "surface-curve",
    )
}

fn patch_silhouette_definition(
    fields: &mut FieldWriter<'_>,
    construction: &cadmpeg_ir::geometry::curve_payloads::SilhouetteCurveConstruction,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::surface_curves::SilhouetteKind;
    let silhouette = construction.silhouette();
    let light_direction = *construction.light_direction();
    let (_, stored) = crate::nurbs::proc_curve::embedded_silhouette(fields.tokens())
        .filter(|(stored, _)| discriminant(&stored.silhouette) == discriminant(silhouette))
        .ok_or_else(|| fields.missing("silhouette construction"))?;
    fields.vector(
        stored.light_direction,
        [light_direction.x, light_direction.y, light_direction.z],
    )?;
    if let (Some(position), SilhouetteKind::Taper { draft_factor }) =
        (stored.draft_factor, silhouette)
    {
        fields.numbers([(position, draft_factor.get())])?;
    }
    Ok(())
}

fn refuse_shape_change(record: &sab::Record, what: &str, changed: bool) -> Result<(), CodecError> {
    if changed {
        return Err(CodecError::NotImplemented(format!(
            "edit changes the {what} of spline record {}",
            record.index
        )));
    }
    Ok(())
}

/// Closure written for one edit. Periodic stores 2. A non-periodic edit stores 0
/// only when the field is already periodic, and leaves a closed value of 1.
fn closure_to_store(
    bytes: &[u8],
    offset: usize,
    width: RefWidth,
    periodic: bool,
) -> Result<i64, CodecError> {
    if periodic {
        return Ok(2);
    }
    let stored = sab::int_le_at(bytes, offset, width)
        .ok_or_else(|| CodecError::Malformed("ASM NURBS closure integer is truncated".into()))?;
    Ok(if stored == 2 { 0 } else { stored })
}

fn patch_nurbs_surface_record(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    edit: &NurbsSurfaceEdit<'_>,
    surface_ordinal: Option<usize>,
) -> Result<(), CodecError> {
    let surface = edit.surface;
    let record_bytes = record.bytes_in(bytes)?;
    let layout = surface_ordinal
        .map_or_else(
            || crate::nurbs::core::solved_surface_patch_layout(record_bytes, stream_width),
            |ordinal| {
                crate::nurbs::core::surface_patch_layout_at(record_bytes, ordinal, stream_width)
            },
        )
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "spline record {} has no writable surface cache",
                record.index
            ))
        })?;
    let v_count = surface.v_count();
    for (what, changed) in [
        (
            "u control-point count",
            layout.surface.u_count() != surface.u_count(),
        ),
        ("v control-point count", layout.surface.v_count() != v_count),
        (
            "rational form",
            discriminant(layout.surface.pole_grid()) != discriminant(surface.pole_grid()),
        ),
    ] {
        refuse_shape_change(record, what, changed)?;
    }
    for (offset, degree) in layout
        .degree_value_offsets
        .into_iter()
        .zip([surface.u_degree(), surface.v_degree()])
    {
        let at = record
            .offset
            .checked_add(offset)
            .ok_or_else(|| CodecError::Malformed("ASM degree offset overflows".into()))?;
        AsmEditSet::patch_degree(bytes, at, stream_width, degree)?;
    }
    AsmEditSet::patch_knot_structure(
        bytes,
        record.offset,
        &layout.u_knots,
        surface.u_knots(),
        stream_width,
    )?;
    AsmEditSet::patch_knot_structure(
        bytes,
        record.offset,
        &layout.v_knots,
        surface.v_knots(),
        stream_width,
    )?;
    if let Some(periodic) = edit.periodic {
        for (offset, periodic) in layout.periodic_value_offsets.into_iter().zip(periodic) {
            let at = record
                .offset
                .checked_add(offset)
                .ok_or_else(|| CodecError::Malformed("ASM closure offset overflows".into()))?;
            let value = closure_to_store(bytes, at, stream_width, periodic)?;
            AsmEditSet::patch_layout_integer(bytes, at, stream_width, value)?;
        }
    }
    match surface.pole_grid() {
        cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Polynomial { rows } => {
            let values = (0..v_count).flat_map(|v| {
                rows.iter().flat_map(move |row| {
                    let point = row[v];
                    [
                        point.x / LEN_TO_MM,
                        point.y / LEN_TO_MM,
                        point.z / LEN_TO_MM,
                    ]
                })
            });
            for (offset, value) in layout.control_value_offsets().zip(values) {
                let at = record
                    .offset
                    .checked_add(offset)
                    .ok_or_else(|| CodecError::Malformed("ASM control offset overflows".into()))?;
                AsmEditSet::patch_f64_payload(bytes, at, value)?;
            }
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Rational { rows } => {
            let values = (0..v_count).flat_map(|v| {
                rows.iter().flat_map(move |row| {
                    let pole = row[v];
                    [
                        pole.point.x / LEN_TO_MM,
                        pole.point.y / LEN_TO_MM,
                        pole.point.z / LEN_TO_MM,
                        pole.weight.get(),
                    ]
                })
            });
            for (offset, value) in layout.control_value_offsets().zip(values) {
                let at = record
                    .offset
                    .checked_add(offset)
                    .ok_or_else(|| CodecError::Malformed("ASM control offset overflows".into()))?;
                AsmEditSet::patch_f64_payload(bytes, at, value)?;
            }
        }
    }
    Ok(())
}

fn patch_nurbs_curve_record(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    edit: &NurbsCurveEdit<'_>,
    target: CacheTarget,
) -> Result<(), CodecError> {
    let curve = edit.curve;
    let record_bytes = record.bytes_in(bytes)?;
    let layout = match target {
        CacheTarget::Final => {
            crate::nurbs::core::final_curve_patch_layout(record_bytes, stream_width)
        }
        CacheTarget::Solved => {
            crate::nurbs::core::solved_curve_patch_layout(record_bytes, stream_width)
        }
    }
    .ok_or_else(|| {
        CodecError::malformed(format_args!(
            "spline record {} has no writable curve cache",
            record.index
        ))
    })?;
    refuse_shape_change(
        record,
        "control-point count",
        layout.curve.pole_count() != curve.pole_count(),
    )?;
    refuse_shape_change(
        record,
        "rational form",
        discriminant(layout.curve.pole_rows()) != discriminant(curve.pole_rows()),
    )?;
    let degree_at = record
        .offset
        .checked_add(layout.degree_value_offset)
        .ok_or_else(|| CodecError::Malformed("ASM degree offset overflows".into()))?;
    AsmEditSet::patch_degree(bytes, degree_at, stream_width, curve.degree())?;
    AsmEditSet::patch_knot_structure(
        bytes,
        record.offset,
        &layout.knots,
        curve.knots(),
        stream_width,
    )?;
    if let Some(periodic) = edit.periodic {
        let periodic_at = record
            .offset
            .checked_add(layout.periodic_value_offset)
            .ok_or_else(|| CodecError::Malformed("ASM closure offset overflows".into()))?;
        let value = closure_to_store(bytes, periodic_at, stream_width, periodic)?;
        AsmEditSet::patch_layout_integer(bytes, periodic_at, stream_width, value)?;
    }
    let components = if layout.curve.weights().is_some() {
        4
    } else {
        3
    };
    let weights = curve.weights();
    let control_points = curve.control_points();
    let values = control_points
        .iter()
        .enumerate()
        .flat_map(|(index, point)| {
            [
                point.x / LEN_TO_MM,
                point.y / LEN_TO_MM,
                point.z / LEN_TO_MM,
                weights.as_ref().map_or(0.0, |weights| weights[index].get()),
            ]
            .into_iter()
            .take(components)
        });
    for (offset, value) in layout.control_value_offsets().zip(values) {
        let at = record
            .offset
            .checked_add(offset)
            .ok_or_else(|| CodecError::Malformed("ASM control offset overflows".into()))?;
        AsmEditSet::patch_f64_payload(bytes, at, value)?;
    }
    Ok(())
}

enum PcurvePatchCarrier {
    Pcurve(std::ops::Range<usize>),
    Intcurve(std::ops::Range<usize>),
    WrappedReference(std::ops::Range<usize>),
}

impl PcurvePatchCarrier {
    fn admit(
        bytes: &[u8],
        record: &Record,
        edits: &AsmEditSet,
        stream_width: RefWidth,
        edit: &InlinePcurveEdit<'_>,
    ) -> Result<Self, CodecError> {
        match (record.head(), edit) {
            ("pcurve", _) => {
                if let Some(reference) = crate::nurbs::toks::payload_subtype_toks(record, 5, "ref")
                {
                    let index = match reference.interior() {
                        [_, sab::Token::Long(index)] => usize::try_from(*index).ok(),
                        _ => None,
                    }
                    .ok_or_else(|| CodecError::malformed("pcurve subtype reference is invalid"))?;
                    if crate::nurbs::toks::records_naming_subtype(&edits.records, index) > 1 {
                        return Err(CodecError::NotImplemented(format!(
                            "pcurve record {} shares subtype definition {index}",
                            record.index
                        )));
                    }
                    let scope = edits
                        .definitions
                        .get_or_init(|| crate::nurbs::toks::definitions(&edits.records).collect())
                        .get(index)
                        .and_then(|&(owner, at)| {
                            let owner = &edits.records[owner];
                            let field = owner.tokens[..at]
                                .iter()
                                .filter(|token| !token.is_payload_ident())
                                .count();
                            let name = crate::nurbs::toks::definition_name(&owner.tokens, at)?;
                            sab::payload_subtype_range(bytes, owner, field, stream_width, name)
                        })
                        .ok_or_else(|| {
                            CodecError::malformed(
                                "pcurve subtype reference has no writable definition",
                            )
                        })?;
                    return Ok(Self::WrappedReference(scope));
                }
                let scope =
                    sab::payload_subtype_range(bytes, record, 5, stream_width, "exp_par_cur")
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "pcurve record {} has no exp_par_cur payload",
                                record.index
                            ))
                        })?;
                Ok(Self::Pcurve(scope))
            }
            ("intcurve", InlinePcurveEdit::IntcurveCache { .. }) => {
                let end = record.offset.checked_add(record.len).ok_or_else(|| {
                    CodecError::Malformed(
                        "NURBS pcurve record extent overflows address space".into(),
                    )
                })?;
                Ok(Self::Intcurve(record.offset..end))
            }
            _ => Err(CodecError::malformed(format_args!(
                "record {} is not a pcurve wrapper carrier",
                record.index
            ))),
        }
    }

    fn scope(&self) -> &std::ops::Range<usize> {
        match self {
            Self::Pcurve(scope) | Self::Intcurve(scope) | Self::WrappedReference(scope) => scope,
        }
    }
}

fn patch_nurbs_pcurve_record(
    bytes: &mut [u8],
    stream_width: RefWidth,
    edits: &AsmEditSet,
    record: &sab::Record,
    edit: &InlinePcurveEdit<'_>,
) -> Result<(), CodecError> {
    let (wrapper_reversed, native_tail_flags, uv_offset) = match edit {
        InlinePcurveEdit::PcurveWrapper {
            wrapper_reversed,
            native_tail_flags,
            uv_offset,
            ..
        } => (*wrapper_reversed, *native_tail_flags, *uv_offset),
        InlinePcurveEdit::IntcurveCache { .. } => (None, None, None),
    };
    let nurbs = edit.native_geometry();
    let carrier = PcurvePatchCarrier::admit(bytes, record, edits, stream_width, edit)?;
    let scope = carrier.scope();
    let layout = crate::nurbs::pcurve::final_pcurve_patch_layout(
        bytes.get(scope.clone()).ok_or_else(|| {
            CodecError::Malformed("NURBS pcurve subtype extent is truncated".into())
        })?,
        stream_width,
    )
    .ok_or_else(|| {
        CodecError::malformed(format_args!(
            "pcurve record {} has no writable UV cache",
            record.index
        ))
    })?;
    refuse_shape_change(
        record,
        "control-point count",
        layout.control_count != nurbs.control_points().len(),
    )?;
    refuse_shape_change(
        record,
        "rational form",
        layout.rational() != nurbs.weights().is_some(),
    )?;
    let at = scope
        .start
        .checked_add(layout.degree_value_offset)
        .ok_or_else(|| CodecError::Malformed("ASM degree offset overflows".into()))?;
    AsmEditSet::patch_degree(bytes, at, stream_width, nurbs.degree())?;
    AsmEditSet::patch_knot_structure(
        bytes,
        scope.start,
        &layout.knots,
        nurbs.knots(),
        stream_width,
    )?;
    if let Some(periodic) = edit.periodic() {
        let at = scope
            .start
            .checked_add(layout.periodic_value_offset)
            .ok_or_else(|| CodecError::Malformed("ASM closure offset overflows".into()))?;
        let value = closure_to_store(bytes, at, stream_width, periodic)?;
        AsmEditSet::patch_layout_integer(bytes, at, stream_width, value)?;
    }
    if let PcurvePatchCarrier::WrappedReference(_) = &carrier {
        if let Some(reversed) = wrapper_reversed {
            let (offset, _) = sab::payload_token(bytes, record, stream_width, 4)
                .ok_or_else(|| CodecError::malformed("pcurve has no wrapper reversal"))?;
            if !matches!(bytes.get(offset), Some(0x0a | 0x0b)) {
                return Err(CodecError::malformed("pcurve wrapper reversal is invalid"));
            }
            AsmEditSet::patch_boolean_at(bytes, offset, reversed)?;
        }
        patch_ref_pcurve_contract(bytes, stream_width, record, uv_offset)?;
    }
    if let PcurvePatchCarrier::Pcurve(_) = &carrier {
        if let Some(reversed) = wrapper_reversed {
            let (offset, _) =
                sab::payload_token(bytes, record, stream_width, 4).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "pcurve record {} lacks wrapper-reversal carrier",
                        record.index
                    ))
                })?;
            if !matches!(bytes.get(offset), Some(0x0a | 0x0b)) {
                return Err(CodecError::malformed(format_args!(
                    "pcurve record {} has a non-boolean wrapper-reversal carrier",
                    record.index
                )));
            }
            AsmEditSet::patch_boolean_at(bytes, offset, reversed)?;
        }
        if bytes.get(scope.end) != Some(&0x10) {
            return Err(CodecError::malformed(format_args!(
                "pcurve record {} lacks the exp_par_cur close",
                record.index
            )));
        }
        let suffix_start = record.chunk_len().checked_sub(6).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "pcurve record {} lacks its native metadata suffix",
                record.index
            ))
        })?;
        let suffix_offsets = (suffix_start..record.chunk_len())
            .map(|index| {
                sab::payload_token(bytes, record, stream_width, index)
                    .map(|(offset, _)| offset)
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "pcurve record {} has an incomplete native metadata suffix",
                            record.index
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(flags) = native_tail_flags {
            for (offset, flag) in suffix_offsets[..4].iter().zip(flags) {
                if !matches!(bytes.get(*offset), Some(0x0a | 0x0b)) {
                    return Err(CodecError::malformed(format_args!(
                        "pcurve record {} has an incomplete native boolean tail",
                        record.index
                    )));
                }
                AsmEditSet::patch_boolean_at(bytes, *offset, flag)?;
            }
        } else {
            for offset in &suffix_offsets[..4] {
                if !matches!(bytes.get(*offset), Some(0x0a | 0x0b)) {
                    return Err(CodecError::malformed(format_args!(
                        "pcurve record {} has an incomplete native boolean tail",
                        record.index
                    )));
                }
            }
        }
        if let Some(translation) = uv_offset {
            for (offset, value) in suffix_offsets[4..].iter().zip(translation) {
                if bytes.get(*offset) != Some(&0x06) {
                    return Err(CodecError::malformed(format_args!(
                        "pcurve record {} has an incomplete UV offset",
                        record.index
                    )));
                }
                let at = offset
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("ASM UV offset overflows".into()))?;
                AsmEditSet::patch_f64_payload(bytes, at, value)?;
            }
        }
    }
    if let Some(tolerance) = edit.fit_tolerance() {
        let tolerance_tag = scope
            .start
            .checked_add(layout.control_end())
            .ok_or_else(|| CodecError::Malformed("ASM fit-tolerance offset overflows".into()))?;
        if bytes.get(tolerance_tag) != Some(&0x06) {
            return Err(CodecError::NotImplemented(format!(
                "pcurve record {} has no writable fit-tolerance carrier",
                record.index
            )));
        }
        let at = tolerance_tag
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASM fit-tolerance offset overflows".into()))?;
        AsmEditSet::patch_f64_payload(bytes, at, tolerance)?;
    }
    for (point, offsets) in nurbs
        .control_points()
        .iter()
        .zip(layout.control_value_offsets())
    {
        for (value, offset) in [point.u, point.v].into_iter().zip(offsets) {
            let at = scope
                .start
                .checked_add(offset)
                .ok_or_else(|| CodecError::Malformed("ASM control offset overflows".into()))?;
            AsmEditSet::patch_f64_payload(bytes, at, value)?;
        }
    }
    if let Some(weights) = nurbs.weights() {
        for (weight, offset) in weights.iter().zip(layout.weight_value_offsets()) {
            let at = scope
                .start
                .checked_add(offset)
                .ok_or_else(|| CodecError::Malformed("ASM weight offset overflows".into()))?;
            AsmEditSet::patch_f64_payload(bytes, at, weight.get())?;
        }
    }
    Ok(())
}

fn patch_ref_pcurve_contract(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    uv_offset: Option<[f64; 2]>,
) -> Result<(), CodecError> {
    let Some(translation) = uv_offset else {
        return Ok(());
    };
    let start = record
        .chunk_len()
        .checked_sub(2)
        .ok_or_else(|| CodecError::malformed("pcurve has no UV offset"))?;
    for (index, value) in (start..record.chunk_len()).zip(translation) {
        let (offset, _) =
            sab::payload_token(bytes, record, stream_width, index).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "ref-form pcurve record {} lacks UV-offset field {index}",
                    record.index
                ))
            })?;
        if bytes.get(offset) != Some(&0x06) {
            return Err(CodecError::malformed(format_args!(
                "ref-form pcurve record {} UV-offset field {index} is not a double",
                record.index
            )));
        }
        let at = offset
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASM UV offset overflows".into()))?;
        AsmEditSet::patch_f64_payload(bytes, at, value)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::AsmEditSet;
    use crate::kernel_header::RefWidth;

    #[test]
    fn an_edit_finds_the_record_that_the_decode_takes_for_its_index() {
        use crate::sab::Token;
        use crate::test_support::sab::record;

        let edits = AsmEditSet::from_framed(
            vec![
                record(2, "face", vec![Token::Long(7)]),
                record(1, "edge", vec![Token::Long(8)]),
                record(2, "face", vec![Token::Long(9)]),
            ],
            RefWidth::Four,
        );
        let found = edits.record(2).expect("record of the index");
        assert_eq!(found.tokens.as_slice(), [Token::Long(9)]);
    }

    #[test]
    fn an_edit_of_an_unstamped_intersection_writes_only_the_bounds_that_it_states() {
        use crate::sab::Record;
        use crate::test_support::sab::{token_bytes, tokens};
        use cadmpeg_core::CodecError;
        use cadmpeg_ir::geometry::intersection_curves::{
            IntcurveSupportContext, IntcurveSupportSide,
        };
        use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;

        let width = RefWidth::Four;
        let text = |low: &str| {
            format!(
                "F {{ surfintcur nubs L1 E0 L2 0. L1 1. L1 0. 0. 0. 1. 0. 0. 0.001 \
                 null_surface null_surface nullbs nullbs T {low} F }}"
            )
        };
        let stored = token_bytes(&tokens(&text("0.")), width);
        let record = Record {
            index: 1,
            name: "intcurve-curve".into(),
            tokens: tokens(&text("0.")).into(),
            offset: 0,
            len: stored.len(),
        };
        let edits = AsmEditSet::from_framed(vec![record.clone()], width);
        let patched = |range| {
            let context = IntcurveSupportContext::try_new(
                std::array::from_fn(|_| IntcurveSupportSide::new()),
                range,
                std::array::from_fn(|_| Vec::new()),
            )
            .expect("an ordered interval");
            let definition = ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: None,
            };
            let mut bytes = stored.clone();
            edits
                .patch_procedural_curve_definition(&mut bytes, &record, &definition)
                .map(|()| bytes)
        };
        assert_eq!(
            patched([0.25, 1.0]).expect("an edit of the stated end"),
            token_bytes(&tokens(&text("0.25")), width)
        );
        assert!(matches!(
            patched([0.25, 0.75]),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn a_helix_patch_keeps_a_stored_zero_axis_under_its_stated_normal() {
        use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
        use cadmpeg_ir::math::{Point3, Vector3};

        let vector = |out: &mut Vec<u8>, tag: u8, values: [f64; 3]| {
            out.push(tag);
            for value in values {
                out.extend_from_slice(&value.to_le_bytes());
            }
        };
        let double = |out: &mut Vec<u8>, value: f64| {
            out.push(0x06);
            out.extend_from_slice(&value.to_le_bytes());
        };
        let record_bytes = |axis: [f64; 3]| {
            let mut bytes = vec![0x0f, 0x0d, 13];
            bytes.extend_from_slice(b"helix_int_cur");
            bytes.push(0x04);
            bytes.extend_from_slice(&22_800_i32.to_le_bytes());
            bytes.push(0x0a);
            double(&mut bytes, 0.0);
            bytes.push(0x0a);
            double(&mut bytes, 0.5);
            vector(&mut bytes, 0x13, [0.1, 0.2, 0.3]);
            vector(&mut bytes, 0x14, [-0.5, 0.0, 0.0]);
            vector(&mut bytes, 0x14, [0.0, 0.0, 0.5]);
            vector(&mut bytes, 0x14, [0.0, 0.0, 0.0]);
            double(&mut bytes, 0.0);
            vector(&mut bytes, 0x14, axis);
            bytes.push(0x10);
            bytes
        };
        let definition = |minor: Vector3, axis: Vector3| {
            HelixCurveConstruction::try_new(
                [0.0, 0.75],
                HelixFrame {
                    center: Point3::new(1.0, 2.0, 3.0),
                    major: Vector3::new(-5.0, 0.0, 0.0),
                    minor,
                    pitch: Vector3::new(0.0, 0.0, 0.0),
                    axis,
                },
                0.0,
                None,
            )
            .unwrap()
        };
        let forward = Vector3::new(0.0, 0.0, 5.0);
        let reversed = Vector3::new(0.0, 0.0, -5.0);
        for (stored_axis, record_reversed, minor, axis, written_axis) in [
            (
                [0.0; 3],
                false,
                forward,
                Vector3::new(0.0, 1.0, 0.0),
                [0.0; 3],
            ),
            (
                [0.0; 3],
                true,
                reversed,
                Vector3::new(0.0, 1.0, 0.0),
                [0.0; 3],
            ),
            (
                [0.0; 3],
                false,
                reversed,
                Vector3::new(0.0, 1.0, 0.0),
                [0.0, 1.0, 0.0],
            ),
            (
                [0.0; 3],
                false,
                forward,
                Vector3::new(0.0, 0.0, 1.0),
                [0.0, 0.0, 1.0],
            ),
            (
                [0.0, -1.0, 0.0],
                false,
                forward,
                Vector3::new(0.0, 1.0, 0.0),
                [0.0, 1.0, 0.0],
            ),
        ] {
            let mut bytes = record_bytes(stored_axis);
            let tokens = if record_reversed {
                vec![crate::sab::Token::True, crate::sab::Token::SubtypeOpen]
            } else {
                Vec::new()
            };
            let record = crate::sab::Record {
                index: 0,
                name: "intcurve-curve".into(),
                tokens: tokens.into(),
                offset: 0,
                len: bytes.len(),
            };
            let mut fields = super::FieldWriter::new(&mut bytes, &record, RefWidth::Four).unwrap();
            super::patch_helix_definition(&mut fields, &definition(minor, axis)).unwrap();
            let tokens = crate::nurbs::toks::lex_test_span(&bytes, RefWidth::Four).unwrap();
            let (written, _) = crate::nurbs::proc_curve::helix_definition(&tokens).unwrap();
            assert_eq!(<[f64; 3]>::from(written.axis), written_axis);
            assert_eq!(written.angle_range[1], 0.75);
        }
    }

    #[test]
    fn edit_framing_uses_default_subtype_depth_limit() {
        fn stream(depth: usize) -> Vec<u8> {
            let mut bytes = b"ASM BinaryFile4".to_vec();
            bytes.resize(crate::layout::asmheader_binaryfile4::LEN, 0);
            bytes.extend_from_slice(&[7, 0, 7, 0, 7, 0]);
            for _ in 0..3 {
                bytes.push(6);
                bytes.extend_from_slice(&1.0_f64.to_le_bytes());
            }
            bytes.extend_from_slice(&[0x0d, 1, b'x']);
            bytes.extend(std::iter::repeat_n(0x0f, depth));
            bytes.extend(std::iter::repeat_n(0x10, depth));
            bytes.push(0x11);
            bytes
        }

        assert_eq!(
            AsmEditSet::frame(&stream(1))
                .expect("one subtype fits the default policy")
                .records()
                .len(),
            1
        );
        assert!(matches!(
            AsmEditSet::frame(&stream(257)),
            Err(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
        ));
    }

    #[test]
    fn edit_framing_accepts_acis_binary_header() {
        let mut bytes = b"ACIS BinaryFile".to_vec();
        bytes.resize(crate::layout::acisheader_binaryfile4::LEN, 0);
        bytes[crate::layout::acisheader_binaryfile4::SAVE_FORMAT_VERSION
            ..crate::layout::acisheader_binaryfile4::SAVE_FORMAT_VERSION + 4]
            .copy_from_slice(&700_u32.to_le_bytes());
        bytes.extend_from_slice(&[7, 0, 7, 0, 7, 0]);
        for _ in 0..3 {
            bytes.push(6);
            bytes.extend_from_slice(&1.0_f64.to_le_bytes());
        }
        bytes.extend_from_slice(&[0x0d, 1, b'x', 0x11]);
        assert_eq!(
            AsmEditSet::frame(&bytes)
                .expect("ACIS binary header frames cleanly")
                .records()
                .len(),
            1
        );
    }

    #[test]
    fn double_field_retains_current_payload_bits_and_checks_its_actual_tag() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = vec![0x0d, 1, b'x', 0x06];
            bytes.extend_from_slice(&1.0_f64.to_le_bytes());
            bytes.push(0x11);
            let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).unwrap();
            let edits = AsmEditSet::from_framed(records.clone(), width);
            for expected in [
                0.0_f64,
                -0.0,
                -2.5,
                f64::INFINITY,
                f64::from_bits(0x7ff8_0000_0000_0042),
            ] {
                bytes[4..12].copy_from_slice(&expected.to_le_bytes());
                let (offset, actual) = edits
                    .required_payload_double(&bytes, &records[0], 0)
                    .unwrap();
                assert_eq!(offset, 3);
                assert_eq!(actual.to_bits(), expected.to_bits());
            }
            assert!(edits
                .required_payload_double(&bytes, &records[0], 1)
                .unwrap_err()
                .to_string()
                .contains("lacks payload field 1"));
            bytes[3] = 0x17;
            assert!(edits
                .required_payload_double(&bytes, &records[0], 0)
                .unwrap_err()
                .to_string()
                .contains("is not tag 0x06"));
            bytes[3] = 0x06;
            assert!(edits
                .required_payload_double(&bytes[..11], &records[0], 0)
                .is_err());
        }
    }

    #[test]
    fn an_integer_edit_that_does_not_fit_names_asm_and_not_one_product() {
        let range = AsmEditSet::patch_layout_integer(&mut [0_u8; 8], 0, RefWidth::Four, i64::MAX)
            .expect_err("a four-byte field cannot store i64::MAX")
            .to_string();
        assert!(range.contains("ASM"), "{range}");
        assert!(!range.contains("F3D"), "{range}");

        let missing = AsmEditSet::patch_tagged_integer_at(&mut [0_u8; 8], 0, RefWidth::Four, 1)
            .expect_err("a zero byte is not an integer carrier")
            .to_string();
        assert!(missing.contains("ASM"), "{missing}");
        assert!(!missing.contains("F3D"), "{missing}");

        let truncated = AsmEditSet::patch_layout_integer(&mut [0_u8; 2], 0, RefWidth::Four, 1)
            .expect_err("four bytes do not fit in two")
            .to_string();
        assert!(!truncated.contains("F3D"), "{truncated}");
        assert!(truncated.contains("truncated"), "{truncated}");

        let mut written = [0_u8; 4];
        AsmEditSet::patch_layout_integer(&mut written, 0, RefWidth::Four, 0x0102_0304)
            .expect("a four-byte field stores this value");
        assert_eq!(written, 0x0102_0304_i32.to_le_bytes());
    }

    #[test]
    fn vector_field_keeps_its_components_and_rejects_the_wrong_tag() {
        let mut bytes = vec![0x0d, 1, b'x', 0x14];
        for value in [1.0_f64, 2.0, 3.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x11);
        let records =
            crate::test_support::sab::frame(&bytes, 0, bytes.len(), RefWidth::Four).unwrap();
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Four);
        let (offset, value) = edits
            .required_payload_vector(&bytes, &records[0], 0)
            .unwrap();
        assert_eq!((offset, value), (3, [1.0, 2.0, 3.0]));
        bytes[3] = 0x06;
        assert!(edits
            .required_payload_vector(&bytes, &records[0], 0)
            .unwrap_err()
            .to_string()
            .contains("is not tag 0x14"));
    }

    #[test]
    fn sense_and_boolean_fields_write_the_native_byte_or_name_the_token() {
        use cadmpeg_ir::topology::Sense;

        let mut bytes = vec![0x0d, 1, b'x', 0x0b, 0x11];
        let records =
            crate::test_support::sab::frame(&bytes, 0, bytes.len(), RefWidth::Four).unwrap();
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Four);
        edits
            .patch_boolean_field(&mut bytes, &records[0], 0, true)
            .unwrap();
        assert_eq!(bytes[3], 0x0a);
        edits
            .patch_sense_field(&mut bytes, &records[0], 0, Sense::Forward)
            .unwrap();
        assert_eq!(bytes[3], 0x0b);
        // A one-byte token that is not a boolean. A wider tag does not fit, so
        // the field is missing rather than the wrong kind.
        bytes[3] = 0x0f;
        assert!(edits
            .patch_boolean_field(&mut bytes, &records[0], 0, true)
            .unwrap_err()
            .to_string()
            .contains("is not a boolean token"));
        assert!(edits
            .patch_sense_field(&mut bytes, &records[0], 0, Sense::Reversed)
            .unwrap_err()
            .to_string()
            .contains("is not a sense token"));
    }

    fn projection_fixture(width: RefWidth, early_close: bool) -> (Vec<u8>, crate::sab::Record) {
        fn integer(bytes: &mut Vec<u8>, tag: u8, value: i64, width: RefWidth) {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..width.bytes()]);
        }
        fn double(bytes: &mut Vec<u8>, value: f64) {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        fn curve(bytes: &mut Vec<u8>, width: RefWidth, dimensions: usize) {
            bytes.extend_from_slice(crate::nurbs::reader::NUBS_MARKER);
            for (tag, value) in [(0x04, 1), (0x15, 0), (0x04, 2)] {
                integer(bytes, tag, value, width);
            }
            for knot in [0.0, 1.0] {
                double(bytes, knot);
                integer(bytes, 0x04, 1, width);
            }
            for pole in [0.0, 1.0] {
                for _ in 0..dimensions {
                    double(bytes, pole);
                }
            }
        }
        let mut bytes = b"\x0f\x0d\x0cproj_int_cur".to_vec();
        for _ in 0..2 {
            bytes.extend_from_slice(b"\x0d\x05plane");
            for (tag, values) in [
                (0x13, [0.0_f64; 3]),
                (0x14, [0.0, 0.0, 1.0]),
                (0x14, [1.0, 0.0, 0.0]),
            ] {
                bytes.push(tag);
                for value in values {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
            bytes.push(0x0b);
        }
        curve(&mut bytes, width, 2);
        curve(&mut bytes, width, 2);
        double(&mut bytes, -2.0);
        double(&mut bytes, 3.0);
        for values in [vec![0.25], vec![], vec![0.5, 0.75]] {
            integer(
                &mut bytes,
                0x04,
                i64::try_from(values.len()).expect("test value fits"),
                width,
            );
            for value in values {
                double(&mut bytes, value);
            }
        }
        bytes.push(0x0a);
        curve(&mut bytes, width, 3);
        bytes.push(0x0b);
        if !early_close {
            double(&mut bytes, -1.0);
            double(&mut bytes, 1.0);
            bytes.extend_from_slice(b"\x07\x05surf1");
        }
        bytes.push(0x10);
        let record = crate::sab::Record {
            index: 0,
            name: "intcurve".into(),
            tokens: Vec::new().into(),
            offset: 0,
            len: bytes.len(),
        };
        (bytes, record)
    }

    fn sideless_context(
        discontinuities: [Vec<f64>; 3],
    ) -> cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext {
        use cadmpeg_ir::geometry::intersection_curves::{
            IntcurveSupportContext, IntcurveSupportSide,
        };
        IntcurveSupportContext::try_new(
            std::array::from_fn(|_| IntcurveSupportSide::new()),
            [4.0, 5.0],
            discontinuities,
        )
        .unwrap()
    }

    fn ranged_surf2_tail(
        range: [f64; 2],
    ) -> cadmpeg_ir::geometry::surface_curves::ProjectionTail<cadmpeg_ir::scalar::FiniteReal> {
        use cadmpeg_ir::geometry::surface_curves::{ProjectionRole, ProjectionTail};
        ProjectionTail::Ranged {
            flag: true,
            parameter_range: range.map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).unwrap()),
            role: ProjectionRole::Surf2,
        }
    }

    #[test]
    fn projection_tail_form_rejection_preserves_all_bytes() {
        use cadmpeg_ir::geometry::surface_curves::ProjectionTail;
        for width in [RefWidth::Four, RefWidth::Eight] {
            for early_close in [false, true] {
                let (mut bytes, record) = projection_fixture(width, early_close);
                let context = sideless_context([vec![0.1], vec![], vec![0.2, 0.3]]);
                let tail = if early_close {
                    ranged_surf2_tail([0.0, 2.0])
                } else {
                    ProjectionTail::EarlyClose { flag: true }
                };
                let before = bytes.clone();
                let mut fields = super::FieldWriter::new(&mut bytes, &record, width).unwrap();
                let error = super::patch_projection_definition(&mut fields, &context, false, &tail)
                    .unwrap_err();
                assert!(matches!(error, cadmpeg_core::CodecError::NotImplemented(_)));
                assert_eq!(bytes, before);
            }
        }
    }

    #[test]
    fn incomplete_projection_context_preserves_ranged_tail_bytes() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            let (mut bytes, record) = projection_fixture(width, false);
            let context = sideless_context(std::array::from_fn(|_| Vec::new()));
            let tail = ranged_surf2_tail([7.0, 8.0]);
            let before = bytes.clone();
            let mut fields = super::FieldWriter::new(&mut bytes, &record, width).unwrap();
            let error = super::patch_projection_definition(&mut fields, &context, false, &tail)
                .unwrap_err();
            assert!(
                matches!(error, cadmpeg_core::CodecError::Malformed(ref message) if message == "projection context is incomplete")
            );
            assert_eq!(bytes, before);
        }
    }

    #[test]
    fn byte_payload_patch_rejects_truncation_and_overflow_without_writing() {
        for (offset, skip) in [(2, 0), (usize::MAX, 0), (usize::MAX, 1)] {
            let mut bytes = [0x11; 5];
            let before = bytes;
            let error = AsmEditSet::patch_bytes_at(&mut bytes, offset, skip, b"surf2").unwrap_err();
            assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
            assert_eq!(bytes, before);
        }
    }

    #[test]
    fn ascii_field_patch_preserves_the_token_length_and_surrounding_bytes() {
        let mut bytes = b"\x0d\x01x\x07\x05surf1\x11".to_vec();
        let records =
            crate::test_support::sab::frame(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Eight);
        edits
            .patch_ascii_field(&mut bytes, &records[0], 0, "surf2")
            .unwrap();
        assert_eq!(bytes, b"\x0d\x01x\x07\x05surf2\x11");
        let before = bytes.clone();
        assert!(edits
            .patch_ascii_field(&mut bytes, &records[0], 0, "longer")
            .is_err());
        assert_eq!(bytes, before);
    }

    #[test]
    fn truecolor_field_patch_preserves_all_unsigned_bits_and_carrier_widths() {
        for (tag, width, payload_width) in [
            (0x04, RefWidth::Four, 4),
            (0x04, RefWidth::Eight, 8),
            (0x17, RefWidth::Four, 8),
            (0x17, RefWidth::Eight, 8),
        ] {
            let mut bytes = vec![0x0d, 1, b'x', tag];
            bytes.extend_from_slice(&[0; 8][..payload_width]);
            bytes.push(0x11);
            let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).unwrap();
            let edits = AsmEditSet::from_framed(records.clone(), width);
            edits
                .patch_truecolor_field(&mut bytes, &records[0], 0, u32::MAX)
                .unwrap();
            assert_eq!(&bytes[..4], &[0x0d, 1, b'x', tag]);
            assert_eq!(
                &bytes[4..4 + payload_width],
                &u64::from(u32::MAX).to_le_bytes()[..payload_width]
            );
            assert_eq!(bytes.last(), Some(&0x11));
        }
    }

    #[test]
    fn procedural_writer_returns_malformed_for_a_truncated_framed_record() {
        let original = b"\x0d\x08intcurve\x11";
        let records =
            crate::test_support::sab::frame(original, 0, original.len(), RefWidth::Eight).unwrap();
        let mut truncated = original[..original.len() - 1].to_vec();
        let before = truncated.clone();
        let Err(error) = super::FieldWriter::new(&mut truncated, &records[0], RefWidth::Eight)
        else {
            panic!("the record is truncated");
        };
        assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
        assert!(error.to_string().contains("beyond the 10 the stream holds"));
        assert_eq!(truncated, before);
    }

    #[test]
    fn intcurve_uv_cache_admits_only_the_intcurve_cache_edit() {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::math::Point2;
        let mut original = vec![0x0d, 8];
        original.extend_from_slice(b"intcurve");
        original.extend_from_slice(crate::nurbs::reader::NUBS_MARKER);
        for (tag, value) in [(0x04, 1i64), (0x15, 0), (0x04, 2)] {
            original.push(tag);
            original.extend_from_slice(&value.to_le_bytes());
        }
        for knot in [0.0f64, 1.0] {
            original.push(0x06);
            original.extend_from_slice(&knot.to_le_bytes());
            original.push(0x04);
            original.extend_from_slice(&1i64.to_le_bytes());
        }
        for component in [0.0f64, 0.0, 1.0, 1.0] {
            original.push(0x06);
            original.extend_from_slice(&component.to_le_bytes());
        }
        original.push(0x11);
        let records =
            crate::test_support::sab::frame(&original, 0, original.len(), RefWidth::Eight).unwrap();
        let geometry = PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)],
            None,
            false,
        )
        .unwrap();
        let base = super::InlinePcurveEdit::IntcurveCache {
            native_geometry: &geometry,
            periodic: None,
            fit_tolerance: None,
        };
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Eight);
        edits
            .patch_pcurve(
                &mut original.clone(),
                &records[0],
                super::PcurveEdit::Inline(base),
            )
            .unwrap();
        for (wrapper_reversed, native_tail_flags, uv_offset) in [
            (Some(true), None, None),
            (None, Some([true; 4]), None),
            (None, None, Some([2.0, 3.0])),
        ] {
            let edit = super::InlinePcurveEdit::PcurveWrapper {
                native_geometry: &geometry,
                periodic: None,
                wrapper_reversed,
                native_tail_flags,
                uv_offset,
                fit_tolerance: None,
            };
            let mut bytes = original.clone();
            assert!(matches!(
                edits.patch_pcurve(&mut bytes, &records[0], super::PcurveEdit::Inline(edit)),
                Err(cadmpeg_core::CodecError::Malformed(_))
            ));
            assert_eq!(bytes, original);
        }
    }

    #[test]
    fn transform_patch_writes_the_translation_in_centimetres() {
        let mut bytes = vec![0x0d, 9];
        bytes.extend_from_slice(b"transform");
        for _ in 0..4 {
            bytes.push(0x14);
            bytes.extend_from_slice(&[0; 24]);
        }
        bytes.push(0x06);
        bytes.extend_from_slice(&1.0f64.to_le_bytes());
        bytes.push(0x11);
        let records =
            crate::test_support::sab::frame(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Eight);
        let transform = cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 30.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        edits
            .patch_transform(&mut bytes, &records[0], transform)
            .unwrap();
        let offset = edits
            .required_payload_field(&bytes, &records[0], 3, 0x14)
            .unwrap();
        let native = cadmpeg_core::decode::View::f64_le_at(&bytes, offset + 1).unwrap();
        assert!((native - 3.0).abs() <= f64::EPSILON);
    }

    #[test]
    fn a_double_payload_holds_one_zero() {
        for (stored, value, written) in [
            (1.0_f64, -0.0_f64, 0.0_f64),
            (1.0, 0.0, 0.0),
            (-0.0, 0.0, -0.0),
            (0.0, -0.0, 0.0),
            (-0.0, 2.0, 2.0),
        ] {
            let mut bytes = stored.to_le_bytes();
            AsmEditSet::patch_f64_payload(&mut bytes, 0, value).expect("double payload");
            assert_eq!(bytes, written.to_le_bytes(), "{stored} takes {value}");
        }
    }

    fn spline_record(directions: u32) -> (Vec<u8>, Vec<crate::sab::Record>) {
        use crate::test_support::carrier::{put_double, put_int, put_name};
        let width = RefWidth::Eight;
        let mut bytes = Vec::new();
        put_name(&mut bytes, "spline");
        bytes.extend_from_slice(crate::nurbs::reader::NUBS_MARKER);
        for _ in 0..directions {
            put_int(&mut bytes, width, 0x04, 1);
        }
        let enums = if directions == 1 { 1 } else { 4 };
        for _ in 0..enums {
            put_int(&mut bytes, width, 0x15, 0);
        }
        for _ in 0..directions {
            put_int(&mut bytes, width, 0x04, 2);
        }
        for _ in 0..directions {
            for knot in [0.0, 1.0] {
                put_double(&mut bytes, knot);
                put_int(&mut bytes, width, 0x04, 1);
            }
        }
        for pole in 0..2_u32.pow(directions) {
            for coordinate in [f64::from(pole % 2), f64::from(pole / 2), 0.0] {
                put_double(&mut bytes, coordinate);
            }
        }
        bytes.push(0x11);
        let records =
            crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).expect("one record");
        (bytes, records)
    }

    fn row(count: u32) -> Vec<super::Point3> {
        (0..count)
            .map(|pole| super::Point3::new(f64::from(pole), 0.0, 0.0))
            .collect()
    }

    #[test]
    fn a_curve_edit_keeps_the_shape_of_its_spline_block() {
        let (bytes, records) = spline_record(1);
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Eight);
        let patch = |degree, knots: Vec<f64>, poles, weights| {
            let curve = super::NurbsCurve::from_lanes(degree, knots, row(poles), weights, false)
                .expect("degree, knots and control points agree");
            let edit = super::NurbsCurveEdit {
                curve: &curve,
                periodic: None,
            };
            edits
                .patch_nurbs_curve(
                    &mut bytes.clone(),
                    &records[0],
                    edit,
                    super::CacheTarget::Solved,
                )
                .map_err(|error| error.to_string())
        };
        let refused = |result: Result<(), String>, message: &str| {
            let error = result.expect_err(message);
            assert!(error.contains(message), "{error}");
        };
        patch(1, vec![0.0, 0.0, 2.0, 2.0], 2, None).expect("the shape of the block");
        refused(
            patch(1, vec![0.0, 0.5, 1.0, 1.0], 2, None),
            "edit changes the distinct-knot count",
        );
        refused(
            patch(0, vec![0.0, 0.0, 1.0], 2, None),
            "NURBS degree 0 is outside [1, 20]",
        );
        refused(
            patch(1, vec![0.0, 0.0, 1.0, 1.0], 2, Some(vec![1.0, 1.0])),
            "edit changes the rational form of spline record 0",
        );
        refused(
            patch(1, vec![0.0, 0.0, 1.0, 1.0, 1.0], 3, None),
            "edit changes the control-point count of spline record 0",
        );
    }

    #[test]
    fn a_surface_edit_keeps_the_shape_of_its_spline_block() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
        let unit = || (1, vec![0.0, 0.0, 1.0, 1.0], 2);
        let (bytes, records) = spline_record(2);
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Eight);
        let patch = |u: (u32, Vec<f64>, u32), v: (u32, Vec<f64>, u32), weights| {
            let surface = super::NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(u.0, u.1, false),
                NurbsSurfaceAxis::new(v.0, v.1, false),
                NurbsSurfaceLanes::new((0..u.2).map(|_| row(v.2)).collect(), weights),
                false,
            )
            .expect("degrees, knots and control grid agree");
            let edit = super::NurbsSurfaceEdit {
                surface: &surface,
                periodic: None,
            };
            edits
                .patch_nurbs_surface(&mut bytes.clone(), &records[0], edit, None)
                .map_err(|error| error.to_string())
        };
        patch(unit(), (1, vec![0.0, 0.0, 2.0, 2.0], 2), None).expect("the shape of the block");
        let refused = |result: Result<(), String>, message: &str| {
            let error = result.expect_err(message);
            assert!(error.contains(message), "{error}");
        };
        let more_knots = || (1, vec![0.0, 0.5, 1.0, 1.0], 2);
        let no_degree = || (0, vec![0.0, 0.0, 1.0], 2);
        let more_poles = || (1, vec![0.0, 0.0, 1.0, 1.0, 1.0], 3);
        for (u, v) in [(more_knots(), unit()), (unit(), more_knots())] {
            refused(patch(u, v, None), "edit changes the distinct-knot count");
        }
        for (u, v) in [(no_degree(), unit()), (unit(), no_degree())] {
            refused(patch(u, v, None), "NURBS degree 0 is outside [1, 20]");
        }
        refused(
            patch(more_poles(), unit(), None),
            "edit changes the u control-point count of spline record 0",
        );
        refused(
            patch(unit(), more_poles(), None),
            "edit changes the v control-point count of spline record 0",
        );
        refused(
            patch(unit(), unit(), Some(vec![vec![1.0; 2]; 2])),
            "edit changes the rational form of spline record 0",
        );
    }

    #[test]
    fn frame_refuses_truncated_sab_stream() {
        let mut bytes = Vec::from(b"ASM BinaryFile4".as_slice());
        for value in [21_800_u32, 0, 2, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ASM", "218.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(b"\x0d\x04body\x0c");
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        bytes.push(0x11);
        bytes.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
        let Err(err) = super::AsmEditSet::frame(&bytes) else {
            panic!("edit must refuse truncated stream");
        };
        assert!(
            matches!(err, cadmpeg_core::CodecError::Malformed(ref msg) if msg.contains("truncated")),
            "{err:?}"
        );
    }

    /// A `pcurve` that is the only user of a subtype definition may write that
    /// definition. Two `pcurve` records that name the same definition must not.
    #[test]
    fn a_shared_pcurve_subtype_is_not_edited_in_place() {
        use crate::test_support::carrier::{put_int, put_name};
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::math::Point2;

        fn curve_block(width: RefWidth) -> Vec<u8> {
            let mut block = crate::nurbs::reader::NUBS_MARKER.to_vec();
            put_int(&mut block, width, 0x04, 1);
            put_int(&mut block, width, 0x15, 0);
            put_int(&mut block, width, 0x04, 2);
            for knot in [0.0_f64, 1.0] {
                block.push(0x06);
                block.extend_from_slice(&knot.to_le_bytes());
                put_int(&mut block, width, 0x04, 1);
            }
            for component in [0.0_f64, 0.0, 1.0, 1.0] {
                block.push(0x06);
                block.extend_from_slice(&component.to_le_bytes());
            }
            block
        }

        fn definition(width: RefWidth) -> Vec<u8> {
            let mut bytes = Vec::new();
            put_name(&mut bytes, "spline");
            bytes.push(0x0f);
            put_name(&mut bytes, "exp_par_cur");
            bytes.extend_from_slice(&curve_block(width));
            bytes.push(0x10);
            bytes.push(0x11);
            bytes
        }

        fn pcurve_ref(width: RefWidth) -> Vec<u8> {
            let mut bytes = Vec::new();
            put_name(&mut bytes, "pcurve");
            put_int(&mut bytes, width, 0x0c, -1);
            put_int(&mut bytes, width, 0x04, -1);
            put_int(&mut bytes, width, 0x0c, -1);
            put_int(&mut bytes, width, 0x04, 0);
            bytes.push(0x0b);
            bytes.push(0x0f);
            put_name(&mut bytes, "ref");
            put_int(&mut bytes, width, 0x04, 0);
            bytes.push(0x10);
            bytes.push(0x11);
            bytes
        }

        let moved = PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(2.0, 1.0)],
            None,
            false,
        )
        .expect("degree, knots and control points agree");
        let edit = super::PcurveEdit::Inline(super::InlinePcurveEdit::PcurveWrapper {
            native_geometry: &moved,
            periodic: None,
            wrapper_reversed: None,
            native_tail_flags: None,
            uv_offset: None,
            fit_tolerance: None,
        });

        for width in [RefWidth::Four, RefWidth::Eight] {
            let mut sole = definition(width);
            sole.extend(pcurve_ref(width));
            let sole_records =
                crate::test_support::sab::frame(&sole, 0, sole.len(), width).expect("two records");
            assert_eq!(sole_records.len(), 2);
            AsmEditSet::from_framed(sole_records.clone(), width)
                .patch_pcurve(&mut sole, &sole_records[1], edit)
                .expect("the only reference writes the definition");

            let mut shared = definition(width);
            shared.extend(pcurve_ref(width));
            shared.extend(pcurve_ref(width));
            let before = shared.clone();
            let records = crate::test_support::sab::frame(&shared, 0, shared.len(), width)
                .expect("three records");
            assert_eq!(records.len(), 3);
            let error = AsmEditSet::from_framed(records.clone(), width)
                .patch_pcurve(&mut shared, &records[1], edit)
                .expect_err("a shared subtype stays unchanged");
            assert!(
                error.to_string().contains("shares subtype definition 0"),
                "{error}"
            );
            assert_eq!(shared, before);
        }
    }
}
