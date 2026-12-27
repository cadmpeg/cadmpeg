// SPDX-License-Identifier: Apache-2.0
//! The host-supplied values that parameterize one emitted XT stream.

use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::topology::{BodyKind, Color};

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
    /// Whether a face without a colour of its own is written with the colour
    /// it shows from its body or product definition. A host that stores the
    /// body colour outside the transmit stream leaves such a face uncoloured.
    pub inherited_face_colours: bool,
    /// Host product name used as the refusal-message prefix.
    pub product_label: &'a str,
    /// Curve-id prefix of host-derived seam curves the emitter omits, or none.
    pub derived_seam_curve_prefix: Option<&'a str>,
    /// Whether an edge on a line states its range in a `TRIMMED_CURVE`; an
    /// edge that does not is bounded by its vertices alone.
    pub line_edge_trims: bool,
    /// Whether a FIN states the parameter-space curve of a coedge whose edge
    /// states a 3D curve and no tolerance. Parasolid gives a curve only to the
    /// FINs of an EDGE with a tolerance.
    pub exact_edge_pcurves: bool,
}

impl EmitterProfile<'_> {
    pub(super) fn face_colour(&self, display: &DisplayIndex<'_>, id: &FaceId) -> Option<Color> {
        if self.inherited_face_colours {
            display.color(id)
        } else {
            display.stated(id).and_then(|look| look.color)
        }
    }

    /// The faces of `ir` whose written colour attribute does not state the
    /// opacity of their colour.
    #[must_use]
    pub fn faces_without_opacity(&self, ir: &CadIr) -> Vec<String> {
        let display = DisplayIndex::of(ir);
        ir.geometry
            .faces
            .iter()
            .filter(|face| {
                self.face_colour(&display, &face.id)
                    .is_some_and(|color| color.a() < 1.0)
            })
            .map(|face| face.id.to_string())
            .collect()
    }
}
