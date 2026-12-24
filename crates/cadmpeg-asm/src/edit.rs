// SPDX-License-Identifier: Apache-2.0
//! Apply fixed-width edits to a framed ASM SAB stream.

use std::mem::discriminant;

use crate::kernel_header::RefWidth;
use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{ParameterInterval, Sense};
use cadmpeg_ir::transform::Transform;

use crate::asm_header;
use crate::nurbs::reader::KnotLayout;
use crate::nurbs::reader::{LEN_TO_MM, MAX_NURBS_DEGREE};

/// Native lengths per canonical millimeter.
const LENGTH_PER_MILLIMETRE: FiniteReal = match FiniteReal::new(1.0 / LEN_TO_MM) {
    Some(scale) => scale,
    None => panic!("the native length unit must be a finite nonzero millimeter count"),
};
use crate::sab::{self, Record};
use cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload;
use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext;
use cadmpeg_ir::geometry::procedural_curves::CompoundComponent;
use cadmpeg_ir::geometry::surface_curves::{ProjectionTail, SurfaceCurveFamily};
use cadmpeg_ir::ids::CurveId;

/// Framing and fixed-width write context for one ASM record stream.
///
/// The context owns the framed record table and the stream-wide integer width.
/// Callers retain format-specific edit selection and pass each selected record
/// to the typed field writers.
pub struct AsmEditSet {
    positions: std::sync::OnceLock<crate::brep::FastMap<usize, usize>>,
    senses: std::sync::OnceLock<crate::brep::FastMap<i64, u8>>,
    definitions: std::sync::OnceLock<Vec<(usize, usize, String)>>,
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
        let header = asm_header::parse(bytes)
            .ok_or_else(|| CodecError::Malformed("active BREP has no SAB record stream".into()))?;
        let start = header
            .record_stream_start(bytes)
            .ok_or_else(|| CodecError::Malformed("active BREP has no SAB record stream".into()))?;
        let limit = header.solved_record_limit(bytes).unwrap_or(bytes.len());
        let ref_width = header.width;
        let records =
            sab::frame(&ctx, bytes, start, limit, ref_width, None).map_err(|failure| {
                failure.into_codec_error(&ctx, |error| {
                    CodecError::malformed(format_args!("cannot frame active BREP: {error}"))
                })
            })?;
        Ok(Self::from_framed(records, ref_width))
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

    /// Find one solved record by its record-table index.
    pub fn record(&self, index: usize) -> Option<&Record> {
        self.positions
            .get_or_init(|| {
                let mut map = crate::brep::FastMap::default();
                for (pos, record) in self.records.iter().enumerate() {
                    map.entry(record.index).or_insert(pos);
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

    /// Locate the value token of one payload field.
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

    /// Locate one double payload and retain its decoded value.
    pub fn required_payload_double(
        &self,
        bytes: &[u8],
        record: &Record,
        index: usize,
    ) -> Result<(usize, f64), CodecError> {
        let (offset, token) = Self::payload_field(bytes, record, self.ref_width, index)?;
        let sab::Token::Double(value) = token else {
            return Err(CodecError::malformed(format_args!(
                "{} record {} payload field {index} is not tag 0x06",
                record.head(),
                record.index
            )));
        };
        Ok((offset, value))
    }

    /// Locate one vector payload and retain its decoded components.
    pub fn required_payload_vector(
        &self,
        bytes: &[u8],
        record: &Record,
        index: usize,
    ) -> Result<(usize, [f64; 3]), CodecError> {
        let (offset, token) = Self::payload_field(bytes, record, self.ref_width, index)?;
        let sab::Token::Vector3(value) = token else {
            return Err(CodecError::malformed(format_args!(
                "{} record {} payload field {index} is not tag 0x14",
                record.head(),
                record.index
            )));
        };
        Ok((offset, value))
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
        Self::patch_layout_integer(bytes, offset + 1, self.ref_width, value)
    }

    /// Replace one boolean sense token without changing its field position.
    pub fn patch_sense_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        index: usize,
        sense: Sense,
    ) -> Result<(), CodecError> {
        let (offset, _) = Self::payload_field(bytes, record, self.ref_width, index)?;
        if !matches!(bytes.get(offset), Some(0x0a | 0x0b)) {
            return Err(CodecError::malformed(format_args!(
                "{} record {} payload field {index} is not a sense token",
                record.head(),
                record.index
            )));
        }
        Self::patch_native_bool(bytes, offset, sense == Sense::Reversed)
    }

    /// Replace one boolean token without changing its field position.
    pub fn patch_boolean_field(
        &self,
        bytes: &mut [u8],
        record: &Record,
        index: usize,
        value: bool,
    ) -> Result<(), CodecError> {
        let (offset, _) =
            sab::payload_token(bytes, record, self.ref_width, index).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{} record {} lacks boolean field {index}",
                    record.head(),
                    record.index
                ))
            })?;
        Self::patch_boolean_at(bytes, offset, value).map_err(|_| {
            CodecError::malformed(format_args!(
                "{} record {} payload field {index} is not a boolean token",
                record.head(),
                record.index
            ))
        })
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
        let encoded_length = usize::from(bytes.get(offset + 1).copied().ok_or_else(|| {
            CodecError::malformed(format_args!("{} record string is truncated", record.head()))
        })?);
        if value.len() != encoded_length || !value.is_ascii() {
            return Err(CodecError::NotImplemented(format!(
                "{} record {} string edit must retain its encoded ASCII length",
                record.head(),
                record.index
            )));
        }
        Self::patch_bytes_at(bytes, offset, 2, value.as_bytes())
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
        Self::patch_bytes_at(bytes, offset, 1 + length_width, encoded.as_bytes())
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
        let end = offset
            .checked_add(payload.len())
            .ok_or_else(|| CodecError::Malformed("native byte payload offset overflows".into()))?;
        let target = bytes
            .get_mut(offset..end)
            .ok_or_else(|| CodecError::Malformed("native byte payload is truncated".into()))?;
        target.copy_from_slice(payload);
        Ok(())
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
                "F3D NURBS integer edit exceeds BinaryFile4 range".into(),
            ));
        }
        let end = offset
            .checked_add(width.bytes())
            .ok_or_else(|| CodecError::Malformed("ASM integer payload offset overflows".into()))?;
        let target = bytes.get_mut(offset..end).ok_or_else(|| {
            CodecError::Malformed("F3D NURBS integer payload is truncated".into())
        })?;
        target.copy_from_slice(&value.to_le_bytes()[..width.bytes()]);
        Ok(())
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
                "F3D tagged integer carrier is missing".into(),
            ));
        }
        Self::patch_layout_integer(bytes, tag_offset + 1, width, value)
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
        let end = tag
            .checked_add(9)
            .ok_or_else(|| CodecError::Malformed("ASM tagged integer offset overflows".into()))?;
        bytes
            .get_mut(tag + 1..end)
            .ok_or_else(|| CodecError::Malformed("ASM tagged integer is truncated".into()))?
            .copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    /// Replace one little-endian `f64` payload. A number has one zero
    /// (cadir-v11.md §2.5): a payload that stores `value` keeps the sign of
    /// its zero, and any other takes no negative zero.
    pub fn patch_f64_payload(
        bytes: &mut [u8],
        offset: usize,
        value: f64,
    ) -> Result<(), CodecError> {
        let end = offset.checked_add(8).ok_or_else(|| {
            CodecError::Malformed("native double payload offset overflows".into())
        })?;
        let payload = bytes
            .get_mut(offset..end)
            .ok_or_else(|| CodecError::Malformed("native double payload is truncated".into()))?;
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
        let target = bytes
            .get_mut(offset)
            .ok_or_else(|| CodecError::Malformed("native boolean payload is truncated".into()))?;
        *target = native_bool(value);
        Ok(())
    }

    /// Replace little-endian `f64` payloads relative to one record offset.
    pub fn patch_f64_payloads(
        bytes: &mut [u8],
        record_offset: usize,
        patches: impl IntoIterator<Item = (usize, f64)>,
    ) -> Result<(), CodecError> {
        for (offset, value) in patches {
            let at = record_offset.checked_add(offset).ok_or_else(|| {
                CodecError::Malformed("native double payload offset overflows".into())
            })?;
            Self::patch_f64_payload(bytes, at, value)?;
        }
        Ok(())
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
        let mut runs: Vec<(f64, usize)> = Vec::new();
        for knot in knots {
            if let Some((value, count)) = runs.last_mut() {
                if *value == *knot {
                    *count += 1;
                    continue;
                }
            }
            runs.push((*knot, 1));
        }
        if runs.len() != layout.value_offsets.len() {
            return Err(CodecError::NotImplemented(
                "NURBS edit changes the distinct-knot count".into(),
            ));
        }
        for (ordinal, ((value, expanded_count), value_offset)) in
            runs.into_iter().zip(&layout.value_offsets).enumerate()
        {
            let endpoint_extra =
                usize::from(ordinal == 0 || ordinal + 1 == layout.value_offsets.len());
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

    /// Replace the degree of a spline block. A reader refuses a block whose
    /// degree is outside the range that this function takes.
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
        // The decoder states the support contexts of a reversed cache on `-t`;
        // the record stores them on the subtype parameter.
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
        match definition {
            ProceduralCurveDefinition::Helix(helix) => {
                patch_helix_definition(bytes, self.ref_width, record, helix)
            }
            ProceduralCurveDefinition::VectorOffset(definition_payload) => {
                let parameter_range = definition_payload.parameter_range();
                let offset = definition_payload.offset();
                patch_vector_offset_definition(
                    bytes,
                    self.ref_width,
                    record,
                    parameter_range.endpoints(),
                    offset.get(),
                )
            }
            ProceduralCurveDefinition::Subset(definition_payload) => {
                let parameter_range = definition_payload.parameter_range();
                patch_subset_definition(bytes, self.ref_width, record, parameter_range.endpoints())
            }
            ProceduralCurveDefinition::Compound(compound) => {
                let parameters = compound.parameters();
                let components = compound.components();
                patch_compound_definition(bytes, self.ref_width, record, parameters, components)
            }
            ProceduralCurveDefinition::TwoSidedOffset(definition_payload) => {
                let context = definition_payload.context();
                let discontinuity_flag = definition_payload.discontinuity_flag();
                let offsets = definition_payload.offsets();
                patch_two_sided_offset_definition(
                    bytes,
                    self.ref_width,
                    record,
                    context,
                    *discontinuity_flag,
                    offsets.get(),
                )
            }
            ProceduralCurveDefinition::SurfaceOffset(definition_payload) => {
                let context = definition_payload.context();
                let discontinuity_flag = definition_payload.discontinuity_flag();
                patch_surface_offset_definition(
                    bytes,
                    self.ref_width,
                    record,
                    SurfaceOffsetFields {
                        context,
                        discontinuity_flag,
                        base_u_range: definition_payload.base_u_range(),
                        base_v_range: definition_payload.base_v_range(),
                        base_range: definition_payload.base_range(),
                        distance: definition_payload.distance(),
                        shift: definition_payload.shift(),
                        scale: definition_payload.scale(),
                    },
                )
            }
            ProceduralCurveDefinition::Spring(definition_payload) => {
                patch_spring_definition(bytes, self.ref_width, record, definition_payload)
            }
            ProceduralCurveDefinition::Projection(definition_payload) => {
                let context = definition_payload.context();
                let discontinuity_flag = definition_payload.discontinuity_flag();
                let tail = definition_payload.tail();
                patch_projection_definition(
                    bytes,
                    self.ref_width,
                    record,
                    context,
                    *discontinuity_flag,
                    tail,
                )
            }
            ProceduralCurveDefinition::Intersection { context, asm, .. } => {
                let Some(asm) = asm else {
                    return Err(CodecError::Malformed(
                        "intersection has no ASM record".into(),
                    ));
                };
                patch_intersection_definition(
                    bytes,
                    self.ref_width,
                    record,
                    context,
                    asm.discontinuity_flag,
                )
            }
            ProceduralCurveDefinition::ThreeSurfaceIntersection(definition_payload) => {
                let context = definition_payload.context();
                let selector = definition_payload.selector();
                patch_three_surface_intersection_definition(
                    bytes,
                    self.ref_width,
                    record,
                    context,
                    *selector,
                )
            }
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
                patch_surface_curve_definition(bytes, self.ref_width, record, family)
            }
            ProceduralCurveDefinition::Silhouette(definition_payload) => {
                patch_silhouette_definition(bytes, self.ref_width, record, definition_payload)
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
        let record_bytes = record.bytes_in(bytes)?;
        let layout = crate::nurbs::proc_curve::extrusion_patch_layout(record_bytes, self.ref_width)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "spline record {} lacks writable extrusion fields",
                    record.index
                ))
            })?;
        Self::patch_f64_payloads(
            bytes,
            record.offset,
            layout
                .parameter_interval
                .into_iter()
                .zip(parameter_interval),
        )?;
        for (base, values) in [
            (
                layout.direction,
                [
                    direction.x / LEN_TO_MM,
                    direction.y / LEN_TO_MM,
                    direction.z / LEN_TO_MM,
                ],
            ),
            (
                layout.native_position,
                [
                    native_position.x / LEN_TO_MM,
                    native_position.y / LEN_TO_MM,
                    native_position.z / LEN_TO_MM,
                ],
            ),
        ] {
            Self::patch_vector_payload(bytes, record.offset + base, values)?;
        }
        Ok(())
    }

    /// Apply the two rolling-ball radii to their solved spline carrier.
    pub fn patch_blend_radii(
        &self,
        bytes: &mut [u8],
        record: &Record,
        radii: [f64; 2],
    ) -> Result<(), CodecError> {
        let record_bytes = record.bytes_in(bytes)?;
        let layout =
            crate::nurbs::proc_curve::rolling_ball_patch_layout(record_bytes, self.ref_width)
                .transpose()?
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "spline record {} lacks a writable rolling-ball radius pair",
                        record.index
                    ))
                })?;
        Self::patch_f64_payloads(
            bytes,
            record.offset,
            layout
                .radii
                .into_iter()
                .zip(radii)
                .map(|(offset, radius)| (offset, radius / LEN_TO_MM)),
        )
    }

    /// Apply the solved procedural-surface fit tolerance.
    pub fn patch_procedural_surface_fit(
        &self,
        bytes: &mut [u8],
        record: &Record,
        tolerance: f64,
    ) -> Result<(), CodecError> {
        let layout = crate::nurbs::core::solved_surface_patch_layout(
            record.bytes_in(bytes)?,
            self.ref_width,
        );
        Self::patch_cache_fit(
            bytes,
            record,
            layout.map(|layout| layout.end()),
            ("spline", "surface"),
            tolerance,
        )
    }

    /// Apply the solved procedural-curve fit tolerance.
    pub fn patch_procedural_curve_fit(
        &self,
        bytes: &mut [u8],
        record: &Record,
        tolerance: f64,
    ) -> Result<(), CodecError> {
        let layout =
            crate::nurbs::core::solved_curve_patch_layout(record.bytes_in(bytes)?, self.ref_width);
        Self::patch_cache_fit(
            bytes,
            record,
            layout.map(|layout| layout.end()),
            ("intcurve", "curve"),
            tolerance,
        )
    }

    /// Write the fit tolerance that follows a solved cache ending at
    /// `cache_end`.
    fn patch_cache_fit(
        bytes: &mut [u8],
        record: &Record,
        cache_end: Option<usize>,
        (head, cache): (&str, &str),
        tolerance: f64,
    ) -> Result<(), CodecError> {
        let end = cache_end.ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{head} record {} has no solved {cache} cache",
                record.index
            ))
        })?;
        if record.bytes_in(bytes)?.get(end) != Some(&0x06) {
            return Err(CodecError::NotImplemented(format!(
                "{head} record {} has no writable fit-tolerance carrier",
                record.index
            )));
        }
        Self::patch_f64_payload(bytes, record.offset + end + 1, tolerance / LEN_TO_MM)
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
                cadmpeg_ir::math::multiply_divide(
                    translation_x,
                    LENGTH_PER_MILLIMETRE,
                    FiniteReal::ONE,
                )
                .ok_or_else(|| CodecError::malformed("native transform translation is non-finite"))?
                .get(),
                cadmpeg_ir::math::multiply_divide(
                    translation_y,
                    LENGTH_PER_MILLIMETRE,
                    FiniteReal::ONE,
                )
                .ok_or_else(|| CodecError::malformed("native transform translation is non-finite"))?
                .get(),
                cadmpeg_ir::math::multiply_divide(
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
            Self::patch_vector_payload(bytes, offset + 1, vector)?;
        }
        let scale = self.required_payload_field(bytes, record, 4, 0x06)?;
        Self::patch_f64_payload(bytes, scale + 1, transform.rows()[3][3])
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

fn patch_helix_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    definition: &cadmpeg_ir::geometry::helix::HelixCurveConstruction,
) -> Result<(), CodecError> {
    let angle_range = definition.angle_range();
    let center = definition.center().as_raw();
    let major = definition.major();
    let minor = definition.minor();
    let pitch = definition.pitch();
    let apex_factor = definition.apex_factor();
    let axis = definition.axis();

    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::helix_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "procedural curve record {} lacks writable helix fields",
                record.index
            ))
        })?;
    AsmEditSet::patch_f64_payloads(
        bytes,
        record.offset,
        layout.angle_range.into_iter().zip(angle_range.get()),
    )?;
    for (offset, value) in layout.frame_vectors.into_iter().zip([
        [
            center.x / LEN_TO_MM,
            center.y / LEN_TO_MM,
            center.z / LEN_TO_MM,
        ],
        [
            major.x / LEN_TO_MM,
            major.y / LEN_TO_MM,
            major.z / LEN_TO_MM,
        ],
        [
            minor.x / LEN_TO_MM,
            minor.y / LEN_TO_MM,
            minor.z / LEN_TO_MM,
        ],
        [
            pitch.x / LEN_TO_MM,
            pitch.y / LEN_TO_MM,
            pitch.z / LEN_TO_MM,
        ],
    ]) {
        AsmEditSet::patch_vector_payload(bytes, record.offset + offset, value)?;
    }
    let apex_at = record.offset + layout.apex_factor;
    AsmEditSet::patch_f64_payload(bytes, apex_at, apex_factor.get())?;
    let axis_at = record.offset + layout.axis;
    // A reversed record states the normal of its stored frame, which is the
    // opposite of the normal of the definition's frame.
    let sign = if crate::brep::geometry::record_reversed(record) {
        -1.0
    } else {
        1.0
    };
    let stated_axis = crate::nurbs::proc_curve::helix_radial_plane_normal(major.get(), minor.get())
        .map(|normal| <[f64; 3]>::from(normal).map(|component| sign * component));
    let axis = [axis.x, axis.y, axis.z];
    let axis_is_stated_normal = stated_axis == Some(axis);
    let stores_zero_axis = View::f64s_le_at(bytes, axis_at) == Some([0.0; 3]);
    if !(stores_zero_axis && axis_is_stated_normal) {
        AsmEditSet::patch_vector_payload(bytes, axis_at, axis)?;
    }
    Ok(())
}

fn patch_vector_offset_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    parameter_range: [f64; 2],
    offset: Vector3,
) -> Result<(), CodecError> {
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::vector_offset_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| {
        CodecError::malformed(format_args!(
            "vector-offset record {} lacks writable construction fields",
            record.index
        ))
    })?;
    AsmEditSet::patch_f64_payloads(
        bytes,
        record.offset,
        layout.parameter_range.into_iter().zip(parameter_range),
    )?;
    AsmEditSet::patch_vector_payload(
        bytes,
        record.offset + layout.offset,
        [
            offset.x / LEN_TO_MM,
            offset.y / LEN_TO_MM,
            offset.z / LEN_TO_MM,
        ],
    )?;
    Ok(())
}

fn patch_subset_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    parameter_range: [f64; 2],
) -> Result<(), CodecError> {
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::subset_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "subset record {} lacks writable construction fields",
                record.index
            ))
        })?;
    AsmEditSet::patch_f64_payloads(
        bytes,
        record.offset,
        layout.parameter_range.into_iter().zip(parameter_range),
    )?;
    Ok(())
}

fn patch_compound_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    parameters: &[FiniteReal],
    components: &[CompoundComponent<CurveId, FiniteReal>],
) -> Result<(), CodecError> {
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::compound_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "compound record {} lacks writable parameter arrays",
                record.index
            ))
        })?;
    if layout.parameters.len() != parameters.len()
        || layout.component_parameters.len() != components.len()
    {
        return Err(CodecError::NotImplemented(
            "compound edit changes native parameter cardinality".into(),
        ));
    }
    AsmEditSet::patch_f64_payloads(
        bytes,
        record.offset,
        layout
            .parameters
            .into_iter()
            .chain(layout.component_parameters)
            .zip(
                parameters
                    .iter()
                    .map(|value| value.get())
                    .chain(components.iter().map(|item| item.parameter.get())),
            ),
    )?;
    Ok(())
}

fn patch_two_sided_offset_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    context: &IntcurveSupportContext,
    discontinuity_flag: bool,
    offsets: [f64; 2],
) -> Result<(), CodecError> {
    let Some(lanes) = context.discontinuities() else {
        return Err(CodecError::Malformed(
            "two-sided offset layout is malformed".into(),
        ));
    };
    let record_bytes = record.bytes_in(bytes)?;
    let layout =
        crate::nurbs::proc_curve::two_sided_offset_patch_layout(record_bytes, stream_width)
            .filter(|layout| {
                layout
                    .discontinuities
                    .iter()
                    .map(Vec::len)
                    .eq(lanes.iter().map(Vec::len))
            })
            .ok_or_else(|| CodecError::Malformed("two-sided offset layout is malformed".into()))?;
    for (at, value) in layout
        .parameter_range
        .into_iter()
        .zip(context.parameter_range().endpoints())
    {
        AsmEditSet::patch_f64_payload(bytes, record.offset + at, value)?;
    }
    for (locations, values) in layout.discontinuities.iter().zip(lanes) {
        for (at, value) in locations.iter().zip(values) {
            AsmEditSet::patch_f64_payload(bytes, record.offset + *at, value.get())?;
        }
    }
    AsmEditSet::patch_native_bool(
        bytes,
        record.offset + layout.discontinuity_flag,
        discontinuity_flag,
    )?;
    for (at, value) in layout.offsets.into_iter().zip(offsets) {
        AsmEditSet::patch_f64_payload(bytes, record.offset + at, value / LEN_TO_MM)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct SurfaceOffsetFields<'a> {
    context: &'a IntcurveSupportContext,
    discontinuity_flag: &'a bool,
    base_u_range: &'a ParameterInterval,
    base_v_range: &'a ParameterInterval,
    base_range: &'a ParameterInterval,
    distance: FiniteReal,
    shift: FiniteReal,
    scale: FiniteReal,
}

fn patch_intcurve_context(
    bytes: &mut [u8],
    record: &Record,
    parameter_range: [usize; 2],
    discontinuities: [Vec<usize>; 3],
    flag: Option<(usize, bool)>,
    context: &IntcurveSupportContext,
    label: &str,
) -> Result<(), CodecError> {
    let Some(lanes) = context.discontinuities() else {
        return Err(CodecError::malformed(format_args!(
            "{label} context states no discontinuities"
        )));
    };
    if discontinuities
        .iter()
        .map(Vec::len)
        .ne(lanes.iter().map(Vec::len))
    {
        return Err(CodecError::malformed(format_args!(
            "{label} context is incomplete"
        )));
    }
    AsmEditSet::patch_f64_payloads(
        bytes,
        record.offset,
        parameter_range
            .into_iter()
            .chain(discontinuities.into_iter().flatten())
            .zip(
                context
                    .parameter_range()
                    .endpoints()
                    .into_iter()
                    .chain(lanes.iter().flatten().map(|value| value.get())),
            ),
    )?;
    if let Some((offset, value)) = flag {
        AsmEditSet::patch_native_bool(bytes, record.offset + offset, value)?;
    }
    Ok(())
}

fn patch_surface_offset_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    fields: SurfaceOffsetFields<'_>,
) -> Result<(), CodecError> {
    let SurfaceOffsetFields {
        context,
        discontinuity_flag,
        base_u_range,
        base_v_range,
        base_range,
        distance,
        shift,
        scale,
    } = fields;

    let base_u_range = base_u_range.endpoints();
    let base_v_range = base_v_range.endpoints();
    let base_range = base_range.endpoints();
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::surface_offset_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| CodecError::Malformed("surface-offset construction is malformed".into()))?;
    patch_intcurve_context(
        bytes,
        record,
        layout.parameter_range,
        layout.discontinuities,
        Some((layout.discontinuity_flag, *discontinuity_flag)),
        context,
        "surface-offset",
    )?;
    AsmEditSet::patch_f64_payloads(
        bytes,
        record.offset,
        layout
            .base_u_range
            .into_iter()
            .chain(layout.base_v_range)
            .chain(layout.base_range)
            .chain([layout.distance, layout.shift, layout.scale])
            .zip(
                base_u_range
                    .iter()
                    .copied()
                    .chain(base_v_range.iter().copied())
                    .chain(base_range.iter().copied().chain([
                        distance.get() / LEN_TO_MM,
                        shift.get(),
                        scale.get(),
                    ])),
            ),
    )?;
    Ok(())
}

fn patch_spring_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    definition: &SpringCurvePayload,
) -> Result<(), CodecError> {
    let context = definition.support_context();
    let layout = definition.layout();
    let discontinuity_flag = match layout {
        cadmpeg_ir::geometry::surface_curves::SpringLayout::ContextFirst {
            discontinuity_flag,
            ..
        } => *discontinuity_flag,
        cadmpeg_ir::geometry::surface_curves::SpringLayout::CacheFirst { .. } => false,
    };
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::spring_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| CodecError::Malformed("spring construction is malformed".into()))?;
    patch_intcurve_context(
        bytes,
        record,
        layout.parameter_range,
        layout.discontinuities,
        Some((layout.discontinuity_flag, discontinuity_flag)),
        context,
        "spring",
    )?;

    AsmEditSet::patch_tagged_integer_at(
        bytes,
        record.offset + layout.direction,
        stream_width,
        *definition.direction(),
    )?;
    Ok(())
}

fn patch_projection_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    context: &IntcurveSupportContext,
    discontinuity_flag: bool,
    tail: &ProjectionTail<FiniteReal>,
) -> Result<(), CodecError> {
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::projection_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| CodecError::Malformed("projection construction is malformed".into()))?;
    let Some(lanes) = context.discontinuities() else {
        return Err(CodecError::Malformed(
            "projection context is incomplete".into(),
        ));
    };
    if layout
        .discontinuities
        .iter()
        .map(Vec::len)
        .ne(lanes.iter().map(Vec::len))
    {
        return Err(CodecError::Malformed(
            "projection context is incomplete".into(),
        ));
    }
    match (&layout.tail, tail) {
        (
            crate::nurbs::proc_curve::ProjectionTailPatchLayout::EarlyClose { flag: offset },
            cadmpeg_ir::geometry::surface_curves::ProjectionTail::EarlyClose { flag },
        ) => AsmEditSet::patch_native_bool(bytes, record.offset + offset, *flag)?,
        (
            crate::nurbs::proc_curve::ProjectionTailPatchLayout::Ranged {
                flag: flag_offset,
                parameter_range: range_offsets,
                role: role_range,
            },
            cadmpeg_ir::geometry::surface_curves::ProjectionTail::Ranged {
                flag,
                parameter_range,
                role,
            },
        ) => {
            AsmEditSet::patch_native_bool(bytes, record.offset + flag_offset, *flag)?;
            AsmEditSet::patch_f64_payloads(
                bytes,
                record.offset,
                range_offsets
                    .iter()
                    .zip(parameter_range)
                    .map(|(offset, value)| (*offset, value.get())),
            )?;
            role_range.write(&mut bytes[record.offset..], *role)?;
        }
        _ => {
            return Err(CodecError::NotImplemented(
                "projection edit cannot change native tail form".into(),
            ));
        }
    }

    patch_intcurve_context(
        bytes,
        record,
        layout.parameter_range,
        layout.discontinuities,
        Some((layout.discontinuity_flag, discontinuity_flag)),
        context,
        "projection",
    )?;
    Ok(())
}

fn patch_intersection_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    context: &IntcurveSupportContext,
    discontinuity_flag: bool,
) -> Result<(), CodecError> {
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::intersection_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| CodecError::Malformed("intersection construction is malformed".into()))?;
    patch_intcurve_context(
        bytes,
        record,
        layout.parameter_range,
        layout.discontinuities,
        Some((layout.discontinuity_flag, discontinuity_flag)),
        context,
        "intersection",
    )?;

    Ok(())
}

fn patch_three_surface_intersection_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    context: &IntcurveSupportContext,
    selector: i64,
) -> Result<(), CodecError> {
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::three_surface_patch_layout(record_bytes, stream_width)
        .ok_or_else(|| {
        CodecError::Malformed("three-surface construction is malformed".into())
    })?;
    patch_intcurve_context(
        bytes,
        record,
        layout.parameter_range,
        layout.discontinuities,
        None,
        context,
        "three-surface intersection",
    )?;

    AsmEditSet::patch_tagged_integer_at(
        bytes,
        record.offset + layout.selector,
        stream_width,
        selector,
    )?;
    Ok(())
}

fn patch_surface_curve_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    family: &SurfaceCurveFamily,
) -> Result<(), CodecError> {
    let context = family.context();
    let record_bytes = record.bytes_in(bytes)?;
    let layout = crate::nurbs::proc_curve::surface_curve_patch_layout(
        record_bytes,
        stream_width,
        family.kind(),
    )
    .ok_or_else(|| CodecError::Malformed("surface-curve construction is malformed".into()))?;
    patch_intcurve_context(
        bytes,
        record,
        layout.parameter_range,
        layout.discontinuities,
        None,
        context,
        "surface-curve",
    )?;

    Ok(())
}

fn patch_silhouette_definition(
    bytes: &mut [u8],
    stream_width: RefWidth,
    record: &sab::Record,
    construction: &cadmpeg_ir::geometry::curve_payloads::SilhouetteCurveConstruction,
) -> Result<(), CodecError> {
    let silhouette = construction.silhouette();
    let light_direction = *construction.light_direction();
    let draft_factor = match silhouette {
        cadmpeg_ir::geometry::surface_curves::SilhouetteKind::Standard {}
        | cadmpeg_ir::geometry::surface_curves::SilhouetteKind::Parametric {} => None,
        cadmpeg_ir::geometry::surface_curves::SilhouetteKind::Taper { draft_factor } => {
            Some(draft_factor.get())
        }
    };
    let record_bytes = record.bytes_in(bytes)?;
    let layout =
        crate::nurbs::proc_curve::silhouette_patch_layout(record_bytes, stream_width, silhouette)
            .ok_or_else(|| CodecError::Malformed("silhouette construction is malformed".into()))?;
    AsmEditSet::patch_vector_payload(
        bytes,
        record.offset + layout.light_direction,
        [light_direction.x, light_direction.y, light_direction.z],
    )?;
    if let Some(draft_factor) = draft_factor {
        let draft_offset = layout
            .draft_factor
            .ok_or_else(|| CodecError::Malformed("silhouette draft factor is missing".into()))?;
        let draft_offset = record.offset + draft_offset;
        AsmEditSet::patch_f64_payload(bytes, draft_offset, draft_factor)?;
    }
    Ok(())
}

/// Refuse an edit for which the stored spline block of `record` has no room.
fn refuse_shape_change(record: &sab::Record, what: &str, changed: bool) -> Result<(), CodecError> {
    if changed {
        return Err(CodecError::NotImplemented(format!(
            "edit changes the {what} of spline record {}",
            record.index
        )));
    }
    Ok(())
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
        AsmEditSet::patch_degree(bytes, record.offset + offset, stream_width, degree)?;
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
            let at = record.offset + offset;
            let value = if periodic { 2i64 } else { 0i64 };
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
                AsmEditSet::patch_f64_payload(bytes, record.offset + offset, value)?;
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
                AsmEditSet::patch_f64_payload(bytes, record.offset + offset, value)?;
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
    let degree_at = record.offset + layout.degree_value_offset;
    AsmEditSet::patch_degree(bytes, degree_at, stream_width, curve.degree())?;
    AsmEditSet::patch_knot_structure(
        bytes,
        record.offset,
        &layout.knots,
        curve.knots(),
        stream_width,
    )?;
    if let Some(periodic) = edit.periodic {
        let periodic = if periodic { 2i64 } else { 0i64 };
        let periodic_at = record.offset + layout.periodic_value_offset;
        AsmEditSet::patch_layout_integer(bytes, periodic_at, stream_width, periodic)?;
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
        AsmEditSet::patch_f64_payload(bytes, record.offset + offset, value)?;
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
                    let definitions = edits.definitions.get_or_init(|| {
                        let mut definitions = Vec::new();
                        for (pos, owner) in edits.records.iter().enumerate() {
                            let mut chunk = 0;
                            for (at, token) in owner.tokens.iter().enumerate() {
                                if matches!(token, sab::Token::SubtypeOpen) {
                                    if let Some(
                                        sab::Token::Ident(name) | sab::Token::SubIdent(name),
                                    ) = owner.tokens.get(at + 1)
                                    {
                                        if name != "ref" {
                                            definitions.push((pos, chunk, name.to_string()));
                                        }
                                    }
                                }
                                chunk += usize::from(!token.is_payload_ident());
                            }
                        }
                        definitions
                    });
                    let scope = definitions
                        .get(index)
                        .and_then(|(pos, chunk, name)| {
                            sab::payload_subtype_range(
                                bytes,
                                &edits.records[*pos],
                                *chunk,
                                stream_width,
                                name,
                            )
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
    let at = scope.start + layout.degree_value_offset;
    AsmEditSet::patch_degree(bytes, at, stream_width, nurbs.degree())?;
    AsmEditSet::patch_knot_structure(
        bytes,
        scope.start,
        &layout.knots,
        nurbs.knots(),
        stream_width,
    )?;
    if let Some(periodic) = edit.periodic() {
        let value = if periodic { 2i64 } else { 0i64 };
        let at = scope.start + layout.periodic_value_offset;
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
        // Chunk space, because `payload_token` indexes value tokens.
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
                AsmEditSet::patch_f64_payload(bytes, *offset + 1, value)?;
            }
        }
    }
    if let Some(tolerance) = edit.fit_tolerance() {
        if bytes.get(scope.start + layout.control_end()) != Some(&0x06) {
            return Err(CodecError::NotImplemented(format!(
                "pcurve record {} has no writable fit-tolerance carrier",
                record.index
            )));
        }
        let at = scope.start + layout.control_end() + 1;
        AsmEditSet::patch_f64_payload(bytes, at, tolerance)?;
    }
    for (point, offsets) in nurbs
        .control_points()
        .iter()
        .zip(layout.control_value_offsets())
    {
        for (value, offset) in [point.u, point.v].into_iter().zip(offsets) {
            let at = scope.start + offset;
            AsmEditSet::patch_f64_payload(bytes, at, value)?;
        }
    }
    if let Some(weights) = nurbs.weights() {
        for (weight, offset) in weights.iter().zip(layout.weight_value_offsets()) {
            let at = scope.start + offset;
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
        AsmEditSet::patch_f64_payload(bytes, offset + 1, value)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::AsmEditSet;
    use crate::kernel_header::RefWidth;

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
            let layout =
                crate::nurbs::proc_curve::helix_patch_layout(&bytes, RefWidth::Four).unwrap();
            super::patch_helix_definition(
                &mut bytes,
                RefWidth::Four,
                &record,
                &definition(minor, axis),
            )
            .unwrap();
            assert_eq!(
                cadmpeg_core::decode::View::f64s_le_at(&bytes, layout.axis),
                Some(written_axis)
            );
            assert_eq!(
                cadmpeg_core::decode::View::f64_le_at(&bytes, layout.angle_range[1]),
                Some(0.75)
            );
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

    /// A support context on `[4, 5]` with no surface and no pcurve.
    fn sideless_context(
        discontinuities: [Vec<f64>; 3],
    ) -> cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext {
        use cadmpeg_ir::geometry::intersection_curves::{
            IntcurveSupportContext, IntcurveSupportSide,
        };
        IntcurveSupportContext::try_new(
            std::array::from_fn(|_| IntcurveSupportSide {
                surface: None,
                pcurve: None,
            }),
            [4.0, 5.0],
            discontinuities,
        )
        .unwrap()
    }

    /// A ranged projection tail on the second surface.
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
                let error = super::patch_projection_definition(
                    &mut bytes, width, &record, &context, false, &tail,
                )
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
            let error = super::patch_projection_definition(
                &mut bytes, width, &record, &context, false, &tail,
            )
            .unwrap_err();
            assert!(
                matches!(error, cadmpeg_core::CodecError::Malformed(ref message) if message == "projection context is incomplete")
            );
            assert_eq!(bytes, before);
        }
    }

    #[test]
    fn ascii_field_patch_rejects_a_truncated_payload() {
        let original = b"\x0d\x01x\x07\x05surf1\x11";
        let records =
            crate::test_support::sab::frame(original, 0, original.len(), RefWidth::Eight).unwrap();
        let edits = AsmEditSet::from_framed(records.clone(), RefWidth::Eight);
        let mut bytes = original[..7].to_vec();
        let before = bytes.clone();
        let error = edits
            .patch_ascii_field(&mut bytes, &records[0], 0, "surf2")
            .unwrap_err();
        assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
        assert_eq!(bytes, before);
    }

    #[test]
    fn truecolor_field_patch_rejects_truncated_payloads() {
        for (tag, width, payload_width) in [
            (0x17, RefWidth::Eight, 8),
            (0x04, RefWidth::Four, 4),
            (0x04, RefWidth::Eight, 8),
        ] {
            let mut original = vec![0x0d, 1, b'x', tag];
            original.extend_from_slice(&[0; 8][..payload_width]);
            original.push(0x11);
            let records =
                crate::test_support::sab::frame(&original, 0, original.len(), width).unwrap();
            let edits = AsmEditSet::from_framed(records.clone(), width);
            let mut bytes = original[..4].to_vec();
            let before = bytes.clone();
            let error = edits
                .patch_truecolor_field(&mut bytes, &records[0], 0, 1)
                .unwrap_err();
            assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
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
    fn native_bool_patch_rejects_a_truncated_record_without_writing() {
        let original = b"\x0d\x08intcurve\x0b\x11";
        let records =
            crate::test_support::sab::frame(original, 0, original.len(), RefWidth::Eight).unwrap();
        let offset =
            AsmEditSet::required_payload_field_at(original, &records[0], RefWidth::Eight, 0, 0x0b)
                .unwrap();
        let mut truncated = original[..offset].to_vec();
        let before = truncated.clone();
        let error = AsmEditSet::patch_native_bool(&mut truncated, offset, true).unwrap_err();
        assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
        assert!(error.to_string().contains("truncated"));
        assert_eq!(truncated, before);
    }

    #[test]
    fn procedural_writer_returns_malformed_for_a_truncated_framed_record() {
        let original = b"\x0d\x08intcurve\x11";
        let records =
            crate::test_support::sab::frame(original, 0, original.len(), RefWidth::Eight).unwrap();
        let mut truncated = original[..original.len() - 1].to_vec();
        let before = truncated.clone();
        let error = super::patch_subset_definition(
            &mut truncated,
            RefWidth::Eight,
            &records[0],
            [0.0, 1.0],
        )
        .unwrap_err();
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
    fn tagged_i64_replaces_only_the_selected_payload() {
        let mut bytes = vec![0; 27];
        bytes[9] = 0x0c;
        bytes[18] = 0x04;

        AsmEditSet::patch_tagged_i64(&mut bytes, 0, 1, 0x0c, -7).expect("tagged reference");
        AsmEditSet::patch_tagged_i64(&mut bytes, 0, 2, 0x04, 42).expect("tagged integer");

        assert_eq!(&bytes[10..18], &(-7i64).to_le_bytes());
        assert_eq!(&bytes[19..27], &42i64.to_le_bytes());
        assert_eq!(bytes[9], 0x0c);
        assert_eq!(bytes[18], 0x04);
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

    #[test]
    fn vector_payload_is_three_consecutive_doubles() {
        let mut bytes = [0u8; 24];
        AsmEditSet::patch_vector_payload(&mut bytes, 0, [1.5, -2.0, 3.25]).expect("vector payload");

        assert_eq!(&bytes[0..8], &1.5f64.to_le_bytes());
        assert_eq!(&bytes[8..16], &(-2.0f64).to_le_bytes());
        assert_eq!(&bytes[16..24], &3.25f64.to_le_bytes());
    }

    #[test]
    fn layout_integer_rejects_binary_file4_overflow() {
        let mut bytes = [0u8; 4];
        let error = AsmEditSet::patch_layout_integer(
            &mut bytes,
            0,
            RefWidth::Four,
            i64::from(i32::MAX) + 1,
        )
        .expect_err("overflow must fail");

        assert!(error.to_string().contains("BinaryFile4 range"));
    }

    /// A record of one polynomial spline block of degree one with the knots
    /// zero and one in each of its `directions`.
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
}
