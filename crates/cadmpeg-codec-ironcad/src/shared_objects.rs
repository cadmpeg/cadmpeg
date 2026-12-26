// SPDX-License-Identifier: Apache-2.0
//! Presentation layers of the `Shared Objects` stream (`ironcad.md` §1.7).

use std::collections::BTreeSet;

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::LayerId;
use cadmpeg_ir::presentation::PresentationLayer;
use cadmpeg_ir::CadIr;

use crate::frame;
use crate::placement::{CLASS_TAIL, NAME_MARKER};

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
/// `ir.model.presentation_layers` under the remaining optional budget. Other
/// drafting style records in `Shared Objects` (line types, hatch patterns, and
/// dimension/text/table styles) remain reported by `scene_streams`.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(SHARED_OBJECTS) else {
        return Ok(());
    };
    if entry.logical_size() == 0 || entry.chain_error().is_some() {
        return Ok(());
    }
    let Ok(stream) = ctx.run_part(|| snapshot.open_part(ctx, entry))? else {
        return Ok(());
    };
    let payload = if frame::is_framed(stream.window()) {
        match ctx.run_part(|| frame::payload(ctx, stream))? {
            Ok(decoded) => decoded.payload,
            Err(_) => return Ok(()),
        }
    } else {
        stream
    };
    let layers = parse_layers(payload.window());
    if layers.is_empty() {
        return Ok(());
    }
    let Some(bytes) = layers.iter().try_fold(0_u64, |acc, layer| {
        acc.checked_add(u64_from_index(layer.name.len()))?
            .checked_add(u64_from_index(
                layer.description.as_ref().map_or(0, String::len),
            ))
    }) else {
        return Ok(());
    };
    if ctx
        .admit_optional(
            bytes,
            u64_from_index(layers.len()),
            "admit IronCAD presentation layers",
        )
        .is_err()
    {
        return Ok(());
    }
    for (index, layer) in layers.into_iter().enumerate() {
        let id = LayerId::mint(format!("ironcad:presentation:layer#{index}"))
            .map_err(CodecError::malformed)?;
        ir.model.presentation_layers.push(PresentationLayer {
            id,
            name: layer.name,
            parent: None,
            description: layer.description,
            visible: Some(layer.visible),
            items: BTreeSet::new(),
            native_ref: None,
        });
    }
    Ok(())
}

pub(crate) fn parse_layers(bytes: &[u8]) -> Vec<LayerRecord> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(found) = find_from(bytes, &LAYER_CLASS_GUID, at) {
        let body = found + LAYER_CLASS_GUID.len();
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
    if bytes.get(body + 12..body + 12 + NAME_MARKER.len()) == Some(NAME_MARKER.as_slice())
        && View::u32_le_at(bytes, body + 4)? == 0
        && View::u32_le_at(bytes, body + 8)? == 0
    {
        let (name, cur) = read_utf16_marked(bytes, body + 12)?;
        let (desc, cur) = read_utf16_marked(bytes, cur)?;
        return finish_layer(bytes, cur, name, desc);
    }
    // Legacy form: 8-byte header (u32 1, u32 0), length-prefixed ASCII strings.
    if View::u32_le_at(bytes, body)? == 1 && View::u32_le_at(bytes, body + 4)? == 0 {
        let (name, cur) = read_ascii_string(bytes, body + 8)?;
        let (desc, cur) = read_ascii_string(bytes, cur)?;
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
    let visible = View::u32_le_at(bytes, cur + 4)?;
    if visible > 1 {
        return None;
    }
    if View::u32_le_at(bytes, cur + 8)? != 0 {
        return None;
    }
    bytes.get(cur + 12..cur + 16)?;
    let description = (!desc.is_empty()).then_some(desc);
    Some((
        LayerRecord {
            name,
            description,
            visible: visible != 0,
        },
        cur + 16,
    ))
}

fn read_utf16_marked(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    if bytes.get(at..at + NAME_MARKER.len()) != Some(NAME_MARKER.as_slice()) {
        return None;
    }
    let count = usize::from(*bytes.get(at + NAME_MARKER.len())?);
    let start = at + NAME_MARKER.len() + 1;
    let end = start.checked_add(count.checked_mul(2)?)?;
    bytes.get(start..end)?;
    let units: Vec<u16> = (0..count)
        .map(|i| View::u16_le_at(bytes, start + 2 * i))
        .collect::<Option<_>>()?;
    let text = String::from_utf16(&units).ok()?;
    text.chars().all(|c| !c.is_control()).then_some((text, end))
}

fn read_ascii_string(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let len = usize::from(*bytes.get(at)?);
    let start = at + 1;
    let end = start.checked_add(len)?;
    let raw = bytes.get(start..end)?;
    if !raw
        .iter()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
    {
        return None;
    }
    let text = std::str::from_utf8(raw).ok()?.to_owned();
    Some((text, end))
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

    fn legacy_layer(label: &str, desc: &str, visible: bool) -> Vec<u8> {
        let mut out = LAYER_CLASS_GUID.to_vec();
        out.extend_from_slice(&1_u32.to_le_bytes());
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
    fn modern_and_legacy_layer_records_parse_visibility_and_description() {
        let payload = [
            modern_layer("Base", "Primary", true),
            modern_layer("HiddenNotes", "Hidden", false),
            legacy_layer("BOM", "", true),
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
                    name: "BOM".into(),
                    description: None,
                    visible: true,
                },
            ]
        );
    }
}
