// SPDX-License-Identifier: Apache-2.0
//! Point clouds.
//!
//! A point cloud is scanned points kept in the design as a reference. In a
//! container its points are a `SCPNTS01` blob named by `points_blob`: the
//! magic, the point count and a colour flag (u64 little-endian each), then
//! x, y, z per point (f32) and, when flagged, r, g, b per point (u8). In
//! plain JSON `points` and `colors` hold the same bytes as base64. The points
//! are millimetres from the cloud's `origin`, and the cloud's `transform` is
//! a rigid move of them into the design. The neutral cloud holds the points
//! placed in the design. Segments, triangles, file properties, filters, and
//! display settings stay in the retained `point_clouds` section.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{IdentityKey, PointCloudId, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use crate::history::make;
use crate::loss::SolidcraftLossCode;
use crate::package::Package;
use crate::section::{record_key, SectionOutcome};

const MAGIC: &[u8; 8] = b"SCPNTS01";
// resource-cap: MAX_POINTS = 2
const MAX_POINTS: usize = 20_000_000;

struct Raw {
    positions: Vec<[f32; 3]>,
    /// One colour for each point, or none. `None` for colours that do not read.
    colors: Option<Vec<Color>>,
}

/// The number of points whose coordinates take `bytes` bytes.
fn point_count(bytes: usize) -> Option<usize> {
    let count = bytes.checked_div(12)?;
    (bytes.is_multiple_of(12) && count <= MAX_POINTS).then_some(count)
}

fn blob(bytes: &[u8]) -> Option<Raw> {
    let mut view = View::over_retained(bytes);
    if view.take(MAGIC.len())? != MAGIC {
        return None;
    }
    let count = usize::try_from(view.u64_le()?)
        .ok()
        .filter(|count| *count <= MAX_POINTS)?;
    let colored = match view.u64_le()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let coordinates = count.checked_mul(12)?;
    let rest = coordinates.checked_add(if colored { count.checked_mul(3)? } else { 0 })?;
    if view.remaining() != rest {
        return None;
    }
    let positions = positions(view.take(coordinates)?)?;
    Some(Raw {
        positions,
        colors: colors(view.unread(), if colored { count } else { 0 }),
    })
}

fn positions(bytes: &[u8]) -> Option<Vec<[f32; 3]>> {
    point_count(bytes.len())?;
    let mut out = Vec::new();
    let mut view = View::over_retained(bytes);
    while view.remaining() > 0 {
        let point = [view.f32_le()?, view.f32_le()?, view.f32_le()?];
        if !point.iter().all(|coordinate| coordinate.is_finite()) {
            return None;
        }
        out.push(point);
    }
    Some(out)
}

/// The `count` colours that `bytes` holds in full.
fn colors(bytes: &[u8], count: usize) -> Option<Vec<Color>> {
    if bytes.len() != count.checked_mul(3)? {
        return None;
    }
    bytes
        .chunks_exact(3)
        .map(|rgb| {
            let [r, g, b] = *rgb else {
                return None;
            };
            let [r, g, b] = [r, g, b].map(|channel| f64::from(channel) / 255.0);
            Color::new(r, g, b, 1.0)
        })
        .collect()
}

/// The points in the design: moved by the cloud's `origin`, then by its
/// `transform`.
fn placed(record: &Value, points: &[[f32; 3]]) -> Option<Vec<FinitePoint3>> {
    let origin = vector(record.get("origin"))?;
    let transform = match record.get("transform") {
        None | Some(Value::Null) => Transform::identity(),
        Some(rows) => make::affine(make::matrix(rows)?)?,
    };
    points
        .iter()
        .map(|point| {
            let [ox, oy, oz] = origin;
            let [px, py, pz] = *point;
            let [x, y, z] = [ox + f64::from(px), oy + f64::from(py), oz + f64::from(pz)];
            transform.apply_point(Point3::new(x, y, z))
        })
        .collect()
}

pub(crate) fn base64(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let mut check = cadmpeg_ir::part21::lex::Base64Check::default();
    for byte in text.bytes() {
        check.push(byte).ok()?;
    }
    check.finish().ok()?;
    let mut out = Vec::new();
    let mut bits = 0_u32;
    let mut held = 0_u8;
    for byte in text.bytes().filter(|byte| *byte != b'=') {
        let digit = match byte {
            b'A'..=b'Z' => byte.checked_sub(b'A')?,
            b'a'..=b'z' => byte.checked_sub(b'a')?.checked_add(26)?,
            b'0'..=b'9' => byte.checked_sub(b'0')?.checked_add(52)?,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits.checked_shl(6)? | u32::from(digit);
        held = held.checked_add(6)?;
        if held >= 8 {
            held = held.checked_sub(8)?;
            let shifted = bits.checked_shr(u32::from(held))?;
            out.push(u8::try_from(shifted & 0xff).ok()?);
        }
    }
    Some(out)
}

fn raw<'a>(
    ctx: &DecodeContext<'a>,
    package: Option<&Package<'a>>,
    record: &Value,
) -> Result<Option<Raw>, CodecError> {
    if let Some(name) = record.get("points_blob").and_then(Value::as_str) {
        let Some(package) = package else {
            return Ok(None);
        };
        let member = package.readable_member(ctx, name)?;
        return Ok(member.and_then(|member| blob(member.window())));
    }
    let bytes = |field: &str| record.get(field).and_then(Value::as_str).and_then(base64);
    Ok(bytes("points")
        .and_then(|bytes| positions(&bytes))
        .map(|positions| Raw {
            colors: match record.get("colors") {
                None | Some(Value::Null) => Some(Vec::new()),
                Some(text) if text == "" => Some(Vec::new()),
                Some(_) => bytes("colors").and_then(|bytes| colors(&bytes, positions.len())),
            },
            positions,
        }))
}

fn vector(value: Option<&Value>) -> Option<[f64; 3]> {
    let value = value?;
    let at = |index: usize, key: &str| {
        match value.as_array() {
            Some(array) => array.get(index),
            None => value.get(key),
        }?
        .as_f64()
    };
    Some([at(0, "x")?, at(1, "y")?, at(2, "z")?])
}

pub(crate) fn clouds<'a>(
    ctx: &DecodeContext<'a>,
    package: Option<&Package<'a>>,
    document: &serde_json::Map<String, Value>,
    ir: &mut CadIr,
) -> Result<SectionOutcome, CodecError> {
    let namespace = cadmpeg_ir::identity_namespace!("solidcraft", "design", "point-cloud");
    let root = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "product"),
        IdentityKey::encode_segment("0"),
    );
    let (mut outcome, records) = SectionOutcome::of(document, "point_clouds");
    for (index, record) in records.iter().enumerate() {
        outcome.expect_fields(
            record,
            &[
                "id",
                "name",
                "origin",
                "transform",
                "points_blob",
                "points",
                "colors",
            ],
        );
        let key = record_key(index, record);
        let name = record.get("name").and_then(Value::as_str).unwrap_or("");
        let mut lose = |what: &str| {
            outcome.unread = true;
            outcome
                .losses
                .push(SolidcraftLossCode::DocumentSectionUndecoded.note(format!(
                    "{what} of cloud {name:?} do not decode, so they stay in the retained section"
                )));
        };
        let Some(raw) = raw(ctx, package, record)? else {
            lose("the points");
            continue;
        };
        ctx.charge_entities(u64_from_index(raw.positions.len()), "decode point cloud")?;
        let Some(positions) = placed(record, &raw.positions) else {
            lose("the origin and transform");
            continue;
        };
        let colors = raw.colors.unwrap_or_else(|| {
            lose("the colors");
            Vec::new()
        });
        ir.model.point_clouds.push(PointCloud {
            name: NonBlankString::new(name),
            positions,
            colors,
            ..PointCloud::new(
                PointCloudId::compose(&namespace, IdentityKey::encode_segment(&key)),
                root.clone(),
            )
        });
        outcome.read_blob(record, "points_blob");
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_and_base64_decode_to_the_same_points() {
        let mut bytes = Vec::from(*MAGIC);
        bytes.extend_from_slice(&2_u64.to_le_bytes());
        bytes.extend_from_slice(&1_u64.to_le_bytes());
        for value in [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[255, 0, 0, 0, 255, 0]);
        let raw = blob(&bytes).unwrap();
        assert_eq!(raw.positions, [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
        let colors =
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(|[r, g, b]| Color::new(r, g, b, 1.0).unwrap());
        assert_eq!(raw.colors.unwrap(), colors);
        assert_eq!(base64("AQID").unwrap(), [1, 2, 3]);
        assert_eq!(base64("AQI=").unwrap(), [1, 2]);
        assert!(blob(&bytes[..bytes.len() - 1]).is_none());
        assert!(base64("A*ID").is_none());
    }

    #[test]
    fn a_cloud_holds_whole_points_up_to_the_limit() {
        assert_eq!(point_count(24), Some(2));
        assert_eq!(point_count(25), None);
        assert_eq!(point_count(12 * MAX_POINTS), Some(MAX_POINTS));
        assert_eq!(point_count(12 * MAX_POINTS + 12), None);
    }
}
