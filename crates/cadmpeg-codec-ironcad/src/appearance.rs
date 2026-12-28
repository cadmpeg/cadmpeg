// SPDX-License-Identifier: Apache-2.0
//! `SmartPaint` material appearances from `Public Access Data` (`ironcad.md` §3.4).

use std::collections::BTreeMap;

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};

pub(crate) const PUBLIC_ACCESS_DATA: &str = "Public Access Data";

/// `SmartPaint` surface-finish GUID `{00028F53-0000-0000-C000-000000000046}`.
const SMARTPAINT_GUID: [u8; 16] = [
    0x53, 0x8f, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

const DATA_RECORD_MARKER: [u8; 4] = [0xfc, 0xff, 0xff, 0xff];
const SMARTPAINT_RECORD_LEN: usize = 297;

// Offsets inside a 297-byte SmartPaint record (starting at SMARTPAINT_GUID).
const DIFFUSE_RGB_OFFSET: usize = 20;
const SHININESS_OFFSET: usize = 92;
const DIFFUSE_INTENSITY_OFFSET: usize = 100;
const SPECULAR_INTENSITY_OFFSET: usize = 108;
const TRANSPARENCY_OFFSET: usize = 116;
const IOR_OFFSET: usize = 140;

// resource-cap: MAX_TREE_DEPTH = 1
const MAX_TREE_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SmartPaint {
    pub(crate) color: Color,
    pub(crate) shininess: Option<FiniteReal>,
    pub(crate) diffuse_intensity: Option<FiniteReal>,
    pub(crate) specular_intensity: Option<FiniteReal>,
    pub(crate) ior: Option<FiniteReal>,
}

/// Extracts part-result `SmartPaint` appearances from `Public Access Data` and
/// binds each part's decoded bodies to its `SmartPaint` appearance when the part
/// count matches `result_bodies`. The display facet caches of the stream stay
/// charged.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    result_bodies: &[Vec<BodyId>],
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    container::partial_stream(ctx, snapshot, PUBLIC_ACCESS_DATA, spare, |stream| {
        let binding_count: usize = result_bodies.iter().map(Vec::len).sum();
        if binding_count == 0 {
            return Ok(Err(
                "no part result has a body for its appearances".to_owned()
            ));
        }
        let payload = match container::unframed(ctx, stream)? {
            Ok(decoded) => decoded.payload,
            Err(reason) => return Ok(Err(reason)),
        };
        let Some(paints) = parse_part_paints(payload.window()) else {
            return Ok(Err("its node tree does not read".to_owned()));
        };
        if paints.len() != result_bodies.len() {
            return Ok(Err(format!(
                "it holds {} part appearance(s) for {} part result(s)",
                paints.len(),
                result_bodies.len()
            )));
        }
        let mut unique: Vec<SmartPaint> = Vec::new();
        let mut part_appearance_index: Vec<usize> = Vec::with_capacity(paints.len());
        for paint in paints {
            if let Some(existing) = unique.iter().position(|other| other == &paint) {
                part_appearance_index.push(existing);
            } else {
                part_appearance_index.push(unique.len());
                unique.push(paint);
            }
        }
        let entities = u64_from_index(unique.len() + binding_count);
        if let Err(limit) = ctx.admit_optional(0, entities, "admit IronCAD SmartPaint appearances")
        {
            return Ok(Err(container::unheld(&limit, "the appearances")));
        }
        bind(unique, &part_appearance_index, result_bodies, ir);
        Ok(Ok(()))
    })
}

/// States the appearances `paints` and binds the bodies of each part result to
/// the one that `of_part` names.
fn bind(paints: Vec<SmartPaint>, of_part: &[usize], result_bodies: &[Vec<BodyId>], ir: &mut CadIr) {
    let appearance_ids: Vec<AppearanceId> = paints
        .into_iter()
        .enumerate()
        .map(|(index, paint)| {
            let id = AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("ironcad", "model", "appearance"),
                u64_from_index(index),
            );
            let mut properties = BTreeMap::new();
            for (name, value) in [
                ("shininess", paint.shininess),
                ("diffuse_intensity", paint.diffuse_intensity),
                ("specular_intensity", paint.specular_intensity),
                ("ior", paint.ior),
            ] {
                if let (Some(key), Some(val)) = (NonBlankString::new(name), value) {
                    properties.insert(key, val);
                }
            }
            let mut appearance =
                Appearance::of_color(id.clone(), "IronCAD SmartPaint", paint.color);
            appearance.properties = properties;
            ir.model.appearances.push(appearance);
            id
        })
        .collect();

    let mut binding_ordinal = 0usize;
    for (bodies, &app_idx) in result_bodies.iter().zip(of_part) {
        let appearance_id = &appearance_ids[app_idx];
        for body_id in bodies {
            let id = AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("ironcad", "model", "appearance-binding"),
                u64_from_index(binding_ordinal),
            );
            binding_ordinal += 1;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                id,
                AppearanceTarget::Body(body_id.clone()),
                appearance_id.clone(),
            ));
        }
    }
}

/// Walks the `u64`-length node tree of `Public Access Data` and returns the
/// `SmartPaint` material of each part result record in stored order.
pub(crate) fn parse_part_paints(payload: &[u8]) -> Option<Vec<SmartPaint>> {
    let root_len = usize::try_from(View::u64_le_at(payload, 0)?).ok()?;
    if root_len < 8 || root_len.checked_add(SMARTPAINT_RECORD_LEN)? != payload.len() {
        return None;
    }
    if payload.get(root_len..root_len + SMARTPAINT_GUID.len()) != Some(SMARTPAINT_GUID.as_slice()) {
        return None;
    }
    let mut part_paints = Vec::new();
    let _has_record = walk_node(payload, 8, root_len, 0, false, &mut part_paints)?;
    Some(part_paints)
}

fn walk_node(
    payload: &[u8],
    mut pos: usize,
    end: usize,
    depth: usize,
    inside_part: bool,
    part_paints: &mut Vec<SmartPaint>,
) -> Option<bool> {
    if depth >= MAX_TREE_DEPTH {
        return None;
    }
    let mut after_nonempty_node = false;
    let mut has_record = false;
    while pos < end {
        if pos + 8 <= end {
            let w0 = View::u32_le_at(payload, pos)?;
            let w1 = View::u32_le_at(payload, pos + 4)?;
            let node_len = usize::try_from(w0).ok()?;
            if w1 == 0 && node_len >= 8 && pos.checked_add(node_len)? <= end {
                let child_end = pos + node_len;
                let child_has = walk_node(
                    payload,
                    pos + 8,
                    child_end,
                    depth + 1,
                    inside_part,
                    part_paints,
                )?;
                if child_has {
                    has_record = true;
                    after_nonempty_node = true;
                } else {
                    after_nonempty_node = false;
                }
                pos = child_end;
                continue;
            }
        }
        if payload.get(pos..pos + 4) == Some(DATA_RECORD_MARKER.as_slice()) {
            let sp = find_from(payload, &SMARTPAINT_GUID, pos)?;
            let rec_end = sp.checked_add(SMARTPAINT_RECORD_LEN)?;
            if rec_end > end {
                return None;
            }
            if after_nonempty_node && !inside_part {
                part_paints.push(parse_smartpaint(payload, sp)?);
            }
            has_record = true;
            after_nonempty_node = false;
            pos = rec_end;
        } else if payload.get(pos..pos + SMARTPAINT_GUID.len()) == Some(SMARTPAINT_GUID.as_slice())
        {
            // Scene-level ambient SmartPaint record at the end of the root node.
            pos = end;
        } else {
            return None;
        }
    }
    Some(has_record)
}

fn parse_smartpaint(payload: &[u8], at: usize) -> Option<SmartPaint> {
    payload.get(at..at + SMARTPAINT_RECORD_LEN)?;
    let r = View::f64_le_at(payload, at + DIFFUSE_RGB_OFFSET)?;
    let g = View::f64_le_at(payload, at + DIFFUSE_RGB_OFFSET + 8)?;
    let b = View::f64_le_at(payload, at + DIFFUSE_RGB_OFFSET + 16)?;
    let transparency = View::f64_le_at(payload, at + TRANSPARENCY_OFFSET)?;
    let color = Color::new(r, g, b, transparency)?.invert_alpha();
    let shininess = View::f64_le_at(payload, at + SHININESS_OFFSET).and_then(FiniteReal::new);
    let diffuse_intensity =
        View::f64_le_at(payload, at + DIFFUSE_INTENSITY_OFFSET).and_then(FiniteReal::new);
    let specular_intensity =
        View::f64_le_at(payload, at + SPECULAR_INTENSITY_OFFSET).and_then(FiniteReal::new);
    let ior = View::f64_le_at(payload, at + IOR_OFFSET).and_then(FiniteReal::new);
    Some(SmartPaint {
        color,
        shininess,
        diffuse_intensity,
        specular_intensity,
        ior,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        parse_part_paints, DATA_RECORD_MARKER, DIFFUSE_INTENSITY_OFFSET, DIFFUSE_RGB_OFFSET,
        IOR_OFFSET, SHININESS_OFFSET, SMARTPAINT_GUID, SMARTPAINT_RECORD_LEN,
        SPECULAR_INTENSITY_OFFSET, TRANSPARENCY_OFFSET,
    };
    use crate::test_support::node;

    fn smartpaint(rgb: [f64; 3], transparency: f64, shininess: f64, ior: f64) -> Vec<u8> {
        let mut out = vec![0_u8; SMARTPAINT_RECORD_LEN];
        out[..16].copy_from_slice(&SMARTPAINT_GUID);
        for (i, channel) in rgb.into_iter().enumerate() {
            out[DIFFUSE_RGB_OFFSET + i * 8..DIFFUSE_RGB_OFFSET + (i + 1) * 8]
                .copy_from_slice(&channel.to_le_bytes());
        }
        out[SHININESS_OFFSET..SHININESS_OFFSET + 8].copy_from_slice(&shininess.to_le_bytes());
        out[DIFFUSE_INTENSITY_OFFSET..DIFFUSE_INTENSITY_OFFSET + 8]
            .copy_from_slice(&0.8_f64.to_le_bytes());
        out[SPECULAR_INTENSITY_OFFSET..SPECULAR_INTENSITY_OFFSET + 8]
            .copy_from_slice(&0.9_f64.to_le_bytes());
        out[TRANSPARENCY_OFFSET..TRANSPARENCY_OFFSET + 8]
            .copy_from_slice(&transparency.to_le_bytes());
        out[IOR_OFFSET..IOR_OFFSET + 8].copy_from_slice(&ior.to_le_bytes());
        out
    }

    fn data_record(rgb: [f64; 3]) -> Vec<u8> {
        let mut out = DATA_RECORD_MARKER.to_vec();
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&smartpaint(rgb, 0.0, 150.0, 1.5));
        out
    }

    #[test]
    fn part_result_smartpaint_colors_extract_in_order_skipping_feature_records() {
        let part0 = [
            node(&[node(&[node(&[])]), data_record([0.1, 0.2, 0.3])]),
            data_record([0.9, 0.8, 0.7]),
        ]
        .concat();
        let part1 = [
            node(&[node(&[node(&[])]), data_record([0.4, 0.5, 0.6])]),
            data_record([0.2, 0.3, 0.8]),
        ]
        .concat();
        let root = node(&[part0, part1, smartpaint([0.2, 0.2, 0.2], 0.0, 10.0, 1.0)]);
        let payload = [root, smartpaint([1.0, 0.0, 0.0], 0.0, 10.0, 1.0)].concat();
        let paints = parse_part_paints(&payload).unwrap();
        assert_eq!(paints.len(), 2);
        assert!((paints[0].color.r.get() - 0.9).abs() < 1e-12);
        assert!((paints[1].color.b.get() - 0.8).abs() < 1e-12);
        assert_eq!(paints[0].shininess.unwrap().get(), 150.0);
        assert_eq!(paints[0].ior.unwrap().get(), 1.5);
    }
}
