// SPDX-License-Identifier: Apache-2.0
//! The host-supplied values that parameterize one emitted XT stream.

use cadmpeg_ir::topology::BodyKind;

/// The schema token an emitted stream declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaDiscriminant {
    /// `SCH_SW_32001_11000`, declared for a scope that contains a sheet body.
    SchSw32001,
    /// `SCH_SW_33103_11000`, declared for all-solid scopes and sketch-profile streams.
    SchSw33103,
}

/// The values a host supplies for one emitted XT stream.
///
/// The emitter takes the schema token, scales, markers, terminator, colour
/// attribute family, and product label from this profile. `product_label`
/// prefixes the refusal messages.
#[derive(Debug, Clone, Copy)]
pub struct EmitterProfile<'a> {
    /// Schema token and the two schema-dependent record discriminants.
    pub schema: SchemaDiscriminant,
    /// Scale from IR units to native metres.
    pub length_scale: f64,
    /// BODY `resolution_size` in native metres.
    pub body_resolution_size: f64,
    /// BODY `resolution_linear` in native metres.
    pub body_linear_resolution: f64,
    /// First-of-type byte written before each typed node's fields, or none.
    pub first_use_marker: Option<u8>,
    /// Bytes appended after the body, or none when the stream omits the terminator.
    pub terminator: Option<[u8; 4]>,
    /// Body kinds the emitter refuses to write as a solid lump.
    pub refused_body_kinds: &'a [BodyKind],
    /// Attribute family name of the face-colour KEY node.
    pub color_attribute_family: &'a str,
    /// Attribute family code of the face-colour `ATTRIB_DEF` node.
    pub color_attribute_code: u32,
    /// Host product name used as the refusal-message prefix.
    pub product_label: &'a str,
    /// Curve-id prefix of host-derived seam curves the emitter omits, or none.
    pub derived_seam_curve_prefix: Option<&'a str>,
    /// Whether an edge on a line states its range in a `TRIMMED_CURVE`; an
    /// edge that does not is bounded by its vertices alone.
    pub line_edge_trims: bool,
}
