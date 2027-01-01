// SPDX-License-Identifier: Apache-2.0
//! Presentation layers of the `Shared Objects` stream (`ironcad.md` §1.7).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::LayerId;
use cadmpeg_ir::presentation::PresentationLayer;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};
use crate::frame;
use crate::placement::{marked_text, CLASS_TAIL, NAME_MARKER};
use crate::units::ascii_string;

pub(crate) const SHARED_OBJECTS: &str = "Shared Objects";

/// Layer object class GUID `{3DE2D03F-922D-11CF-AC2E-00A024581E5C}`.
const LAYER_CLASS_GUID: [u8; 16] = [
    0x3f,
    0xd0,
    0xe2,
    0x3d,
    CLASS_TAIL[0],
    CLASS_TAIL[1],
    CLASS_TAIL[2],
    CLASS_TAIL[3],
    CLASS_TAIL[4],
    CLASS_TAIL[5],
    CLASS_TAIL[6],
    CLASS_TAIL[7],
    CLASS_TAIL[8],
    CLASS_TAIL[9],
    CLASS_TAIL[10],
    CLASS_TAIL[11],
];

const LAYER_HEADER_TAG: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayerRecord {
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) visible: bool,
}

/// Extracts presentation layers from `Shared Objects` into
/// `ir.model.presentation_layers` under the remaining optional budget. The
/// other drafting style records of the stream (line types, hatch patterns, and
/// dimension/text/table styles) stay charged.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    project_for(ctx, snapshot, container::DocumentKind::Scene, ir, spare)
}

pub(crate) fn project_for(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    kind: container::DocumentKind,
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    container::partial_stream_for(ctx, snapshot, SHARED_OBJECTS, kind, spare, |stream| {
        let payload = if frame::is_framed(stream.window()) {
            match container::unframed(ctx, stream)? {
                Ok(decoded) => decoded.payload,
                Err(reason) => return Ok(Err(reason)),
            }
        } else {
            stream
        };
        let layers = parse_layers(payload.window());
        if layers.is_empty() {
            return Ok(Err("it holds no presentation layer that reads".to_owned()));
        }
        let Some(bytes) = layers.iter().try_fold(0_u64, |acc, layer| {
            acc.checked_add(u64_from_index(layer.name.len()))?
                .checked_add(u64_from_index(
                    layer.description.as_ref().map_or(0, String::len),
                ))
        }) else {
            return Ok(Err(
                "the presentation layer byte length overflows".to_owned()
            ));
        };
        if let Err(limit) = ctx.admit_optional(
            bytes,
            u64_from_index(layers.len()),
            "admit IronCAD presentation layers",
        ) {
            return Ok(Err(container::unheld(&limit, "the presentation layers")));
        }
        for (index, layer) in layers.into_iter().enumerate() {
            let id = LayerId::mint(format!("ironcad:presentation:layer#{index}"))
                .map_err(CodecError::malformed)?;
            ir.model.presentation_layers.push(PresentationLayer {
                description: layer.description,
                visible: Some(layer.visible),
                ..PresentationLayer::new(id, layer.name)
            });
        }
        Ok(Ok(()))
    })
}

pub(crate) fn parse_layers(bytes: &[u8]) -> Vec<LayerRecord> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(found) = find_from(bytes, &LAYER_CLASS_GUID, at) {
        let Some(body) = found.checked_add(LAYER_CLASS_GUID.len()) else {
            break;
        };
        if let Some((layer, end)) = parse_layer_at(bytes, body) {
            out.push(layer);
            at = end;
        } else {
            at = body;
        }
    }
    out
}

fn parse_layer_at(bytes: &[u8], body: usize) -> Option<(LayerRecord, usize)> {
    // Modern form: 12-byte header (u32 ver, u32 0, u32 0), UTF-16LE marked strings.
    let marker_at = body.checked_add(12)?;
    let marker_end = marker_at.checked_add(NAME_MARKER.len())?;
    if bytes.get(marker_at..marker_end) == Some(NAME_MARKER.as_slice())
        && View::u32_le_at(bytes, body.checked_add(4)?)? == 0
        && View::u32_le_at(bytes, body.checked_add(8)?)? == 0
    {
        let (name, cur) = marked_text(bytes, marker_at)?;
        let (desc, cur) = marked_text(bytes, cur)?;
        return finish_layer(bytes, cur, name, desc);
    }
    // Legacy form: 8-byte header (u32, 0), length-prefixed ASCII strings.
    if View::u32_le_at(bytes, body.checked_add(4)?)? == 0 {
        let mut cur = body.checked_add(8)?;
        let name = ascii_string(bytes, &mut cur)?;
        let desc = ascii_string(bytes, &mut cur)?;
        return finish_layer(bytes, cur, name, desc);
    }
    None
}

fn finish_layer(
    bytes: &[u8],
    cur: usize,
    name: String,
    desc: String,
) -> Option<(LayerRecord, usize)> {
    if View::u32_le_at(bytes, cur)? != LAYER_HEADER_TAG {
        return None;
    }
    let visible = View::u32_le_at(bytes, cur.checked_add(4)?)?;
    if visible > 1 {
        return None;
    }
    if View::u32_le_at(bytes, cur.checked_add(8)?)? != 0 {
        return None;
    }
    let end = cur.checked_add(16)?;
    bytes.get(cur.checked_add(12)?..end)?;
    let description = (!desc.is_empty()).then_some(desc);
    Some((
        LayerRecord {
            name,
            description,
            visible: visible != 0,
        },
        end,
    ))
}

#[cfg(test)]
mod tests {
    use super::{parse_layers, LayerRecord, LAYER_CLASS_GUID};
    use crate::test_support::name;

    fn modern_layer(label: &str, desc: &str, visible: bool) -> Vec<u8> {
        let mut out = LAYER_CLASS_GUID.to_vec();
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&name(label));
        out.extend_from_slice(&name(desc));
        out.extend_from_slice(&4_u32.to_le_bytes());
        out.extend_from_slice(&u32::from(visible).to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 255, 0]);
        out
    }

    fn legacy_layer(ordinal: u32, label: &str, desc: &str, visible: bool) -> Vec<u8> {
        let mut out = LAYER_CLASS_GUID.to_vec();
        out.extend_from_slice(&ordinal.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.push(u8::try_from(label.len()).unwrap());
        out.extend_from_slice(label.as_bytes());
        out.push(u8::try_from(desc.len()).unwrap());
        out.extend_from_slice(desc.as_bytes());
        out.extend_from_slice(&4_u32.to_le_bytes());
        out.extend_from_slice(&u32::from(visible).to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 200, 0]);
        out
    }

    #[test]
    fn a_layer_name_of_more_than_254_units_has_a_long_count() {
        let label = "n".repeat(300);
        let mut layer = modern_layer("x", "Primary", true);
        let at = LAYER_CLASS_GUID.len() + 12;
        let mut long = crate::placement::NAME_MARKER.to_vec();
        long.push(0xff);
        long.extend_from_slice(&300_u16.to_le_bytes());
        long.extend(label.encode_utf16().flat_map(u16::to_le_bytes));
        layer.splice(at..at + name("x").len(), long);
        let layers = parse_layers(&layer);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].name, label);
    }

    #[test]
    fn modern_and_legacy_layer_records_parse_visibility_and_description() {
        let payload = [
            modern_layer("Base", "Primary", true),
            modern_layer("HiddenNotes", "Hidden", false),
            legacy_layer(1, "Base", "Primary", true),
            legacy_layer(2, "BOM", "", true),
        ]
        .concat();
        assert_eq!(
            parse_layers(&payload),
            [
                LayerRecord {
                    name: "Base".into(),
                    description: Some("Primary".into()),
                    visible: true,
                },
                LayerRecord {
                    name: "HiddenNotes".into(),
                    description: Some("Hidden".into()),
                    visible: false,
                },
                LayerRecord {
                    name: "Base".into(),
                    description: Some("Primary".into()),
                    visible: true,
                },
                LayerRecord {
                    name: "BOM".into(),
                    description: None,
                    visible: true,
                },
            ]
        );
    }
}
