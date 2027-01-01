// SPDX-License-Identifier: Apache-2.0
//! Stored faces and body boxes of older open protrusions (§6.7).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::covers_full_turn;
use cadmpeg_ir::scalar::FinitePoint3;

use super::{Angle, Dimension, Length, Limit, Object, Point3, ProfileRun, Span, EPS_FULL_TURN};
use crate::layout::{older_body_box_long as long, older_body_box_short as short};
use crate::loss::SolidEdgeLossCode;
use crate::slots::vec3_at;
use crate::units::MM_PER_M;

pub(super) fn extrusion_ends(span: Option<&Span<Length>>) -> Option<usize> {
    amount(span?).map(|_| 2)
}

pub(super) fn revolution_ends(span: Option<&Span<Angle>>) -> Option<usize> {
    let angle = amount(span?)?.get().abs();
    Some(if covers_full_turn(angle, EPS_FULL_TURN) {
        0
    } else {
        2
    })
}

fn amount<T>(span: &Span<T>) -> Option<&T> {
    let dimension = match span {
        Span::Symmetric { amount, .. } => amount.as_ref()?,
        Span::Between { end, .. } => match end.as_ref() {
            Limit::Amount(value) => value,
            _ => return None,
        },
    };
    match dimension {
        Dimension::Literal(value) => Some(value),
        _ => None,
    }
}

/// Retain each readable result of the older feature.
pub(super) fn state(
    object: &Object<'_>,
    run: &ProfileRun<'_>,
    ends: Option<usize>,
    target: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) {
    let sides = run.geometry.iter().try_fold(0_usize, |count, profile| {
        count.checked_add(profile.curves.len())
    });
    let expected = sides.and_then(|sides| sides.checked_add(ends?));
    let listed = crate::proxy::listed_faces(object.bytes);
    let closure = expected.is_some() && expected == listed;
    if closure {
        if let Some(token) = NonBlankString::new("earlier-faces".to_owned()) {
            target.insert(
                cadmpeg_ir::codec_name!("solidedge:open-profile-closure"),
                NativeOption::Text(Dimension::Literal(token)),
            );
            losses.push(SolidEdgeLossCode::FeatureOpenProfileClosureAssumed.note(format!(
                "feature object {:#x}: the listed faces account for the profile curves and ends; faces of the earlier body are assumed to close the profile on its stated side",
                object.id
            )));
        }
    } else {
        let reason = if ends.is_none() {
            "the extent has no finite amount for an end-face count"
        } else if listed.is_none() {
            "the stored face list does not read"
        } else {
            "the listed face count differs from the profile curves and ends"
        };
        losses.push(SolidEdgeLossCode::FeatureOpenProfileClosureUnread.note(format!(
            "feature object {:#x}: {reason}; open-profile closure stays unresolved; the feature keeps its profiles, side and extent",
            object.id
        )));
    }
    if let Some([low, high]) = corners(object) {
        target.insert(
            cadmpeg_ir::codec_name!("solidedge:body-box-min"),
            NativeOption::Point(low),
        );
        target.insert(
            cadmpeg_ir::codec_name!("solidedge:body-box-max"),
            NativeOption::Point(high),
        );
        losses.push(SolidEdgeLossCode::FeatureBodyBoxAssumed.note(format!(
            "feature object {:#x}: the terminal box is assumed to enclose the body after the feature",
            object.id
        )));
    }
}

fn corners(object: &Object<'_>) -> Option<[FinitePoint3; 2]> {
    let bytes = object.bytes;
    let framed = |len: usize, prefix: &[u8], suffix: &[u8]| {
        let start = bytes.len().checked_sub(len)?;
        let block = bytes.get(start..)?;
        (block.starts_with(prefix) && block.ends_with(suffix)).then_some(start)
    };
    let (low, high) =
        if let Some(start) = framed(long::LEN, &long::PREFIX_VALUE, &long::SUFFIX_VALUE) {
            (
                start.checked_add(long::LOW)?,
                start.checked_add(long::HIGH)?,
            )
        } else {
            let start = framed(short::LEN, &short::PREFIX_VALUE, &short::SUFFIX_VALUE)?;
            (
                start.checked_add(short::LOW)?,
                start.checked_add(short::HIGH)?,
            )
        };
    let (low, high) = (vec3_at(bytes, low)?, vec3_at(bytes, high)?);
    if low.x >= high.x || low.y >= high.y || low.z >= high.z {
        return None;
    }
    let point = |v: cadmpeg_ir::math::Vector3| {
        FinitePoint3::new(Point3::new(v.x * MM_PER_M, v.y * MM_PER_M, v.z * MM_PER_M))
    };
    Some([point(low)?, point(high)?])
}
