// SPDX-License-Identifier: Apache-2.0
//! The bends proxy of an unfold (`docs/formats/solidedge.md` §15.6): a
//! `CLSID_JMTopologyProxy` of 1410 bytes that selects the two cylindrical layer
//! faces of one bend. Each layer face is a group of four edge records: arc,
//! straight edge, arc, straight edge.
//!
//! Stored lengths are metres; the values returned are metres.

use cadmpeg_core::decode::View;

use crate::layout::{bend_arc, bend_group_marker, bend_line, bend_proxy};

/// Proxy offsets of the two groups.
const GROUP_STARTS: [usize; 2] = [bend_proxy::FIRST_GROUP, bend_proxy::SECOND_GROUP];
/// Edge records of a layer-face group.
const GROUP_EDGES: usize = 4;
/// Two radii or two lengths of one group agree within this distance, in metres.
const EPS_SAME_LENGTH: f64 = 1e-9;
/// Two bend angles agree within this distance, in radians.
const EPS_SAME_ANGLE: f64 = 1e-9;

/// The bend a bends proxy selects, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct BendFaces {
    /// The length of the straight edges of both layer faces.
    pub(super) width: f64,
    /// The smaller radius of the two layer faces.
    pub(super) inside_radius: f64,
    /// The larger radius of the two layer faces.
    pub(super) outside_radius: f64,
    /// The bend angle: the end angle of each arc minus its start angle, in
    /// radians.
    pub(super) angle: f64,
    /// The number of the bend in the model state before the feature.
    pub(super) number: u32,
}

/// The arc radius, the straight-edge length and the arc span of a layer-face
/// group that starts at `at`. `None` where the group does not hold the edges of a
/// cylindrical layer face.
fn layer_face(bytes: &[u8], at: usize) -> Option<(f64, f64, f64)> {
    if View::u32_le_at(bytes, at)? != bend_group_marker::OPENING_VALUE
        || usize::try_from(View::u32_le_at(
            bytes,
            at.checked_add(bend_group_marker::COUNT)?,
        )?)
        .ok()?
            != GROUP_EDGES
        || View::u16_le_at(bytes, at.checked_add(bend_group_marker::CLOSING)?)?
            != bend_group_marker::CLOSING_VALUE
    {
        return None;
    }
    let mut radii = [0.0_f64; 2];
    let mut lengths = [0.0_f64; 2];
    let mut spans = [0.0_f64; 2];
    let mut next = at.checked_add(bend_group_marker::LEN)?;
    for ((radius, length), span) in radii
        .iter_mut()
        .zip(lengths.iter_mut())
        .zip(spans.iter_mut())
    {
        if *bytes.get(next)? != bend_arc::KIND_VALUE {
            return None;
        }
        let vector = next.checked_add(bend_arc::RADIUS_VECTOR)?;
        let mut sum = 0.0_f64;
        for axis in 0..3_usize {
            let value = View::f64_le_at(bytes, vector.checked_add(axis * 8)?)?;
            sum += value * value;
        }
        *radius = sum.sqrt();
        let start = View::f64_le_at(bytes, next.checked_add(bend_arc::START_ANGLE)?)?;
        let end = View::f64_le_at(bytes, next.checked_add(bend_arc::END_ANGLE)?)?;
        *span = end - start;
        next = next.checked_add(bend_arc::LEN)?;
        if *bytes.get(next)? != bend_line::KIND_VALUE {
            return None;
        }
        *length = View::f64_le_at(bytes, next.checked_add(bend_line::LENGTH)?)?;
        next = next.checked_add(bend_line::LEN)?;
    }
    let same = |a: f64, b: f64| (a - b).abs() <= EPS_SAME_LENGTH;
    if !same(radii[0], radii[1])
        || !same(lengths[0], lengths[1])
        || (spans[0] - spans[1]).abs() > EPS_SAME_ANGLE
    {
        return None;
    }
    Some((radii[0], lengths[0], spans[0]))
}

/// The bend a bends proxy of an unfold selects. `None` where the proxy is not
/// of 1410 bytes, a group does not hold the four edges of a cylindrical layer
/// face, the two groups state different widths or angles or the same radius, or a
/// value is not finite and positive, or the bend angle is a full turn or more.
pub(super) fn bend_faces(bytes: &[u8]) -> Option<BendFaces> {
    if bytes.len() != bend_proxy::LEN {
        return None;
    }
    let (first_radius, first_width, first_angle) = layer_face(bytes, GROUP_STARTS[0])?;
    let (second_radius, second_width, second_angle) = layer_face(bytes, GROUP_STARTS[1])?;
    let valid = |value: f64| value.is_finite() && value > 0.0;
    let consistent = valid(first_radius)
        && valid(second_radius)
        && valid(first_width)
        && valid(first_angle)
        && first_angle < std::f64::consts::TAU
        && (first_angle - second_angle).abs() <= EPS_SAME_ANGLE
        && (first_width - second_width).abs() <= EPS_SAME_LENGTH
        && (first_radius - second_radius).abs() > EPS_SAME_LENGTH;
    if !consistent {
        return None;
    }
    Some(BendFaces {
        number: View::u32_le_at(bytes, bend_proxy::NUMBER)?,
        width: first_width,
        inside_radius: first_radius.min(second_radius),
        outside_radius: first_radius.max(second_radius),
        angle: first_angle,
    })
}
