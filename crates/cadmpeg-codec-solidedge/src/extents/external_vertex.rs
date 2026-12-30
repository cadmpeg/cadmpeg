// SPDX-License-Identifier: Apache-2.0
//! The stored point and names of an external key-point limit (§6.2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;

use super::{slot, FeatureSlots};
use crate::layout::{external_text, external_vertex_record, key_point_extent};
use crate::loss::SolidEdgeLossCode;
use crate::slots::{named, vec3_at};
use crate::units::MM_PER_M;

pub(super) const CLASS: &str = "CLSID_JExtRefObject";
const UNIT: usize = 2;
const KEYS: [&str; 3] = [
    "key-point-source-document",
    "key-point-source-occurrence",
    "key-point-own-occurrence",
];

pub(super) struct Link(Option<[NonBlankString; 3]>);

pub(super) fn point(bytes: &[u8]) -> Option<Vector3> {
    let at = crate::proxy::lone_geometry_at(bytes)?;
    let record = bytes.get(at..at.checked_add(external_vertex_record::LEN)?)?;
    vec3_at(record, external_vertex_record::POINT).map(|point| point.scale(MM_PER_M))
}

fn text(bytes: &[u8], at: usize) -> Option<(NonBlankString, usize)> {
    let units = View::u32_le_at(bytes, at.checked_add(external_text::UNITS)?)?;
    let start = at.checked_add(external_text::LEN)?;
    let end = start.checked_add(usize::try_from(units).ok()?.checked_mul(UNIT)?)?;
    let units = bytes
        .get(start..end)?
        .chunks_exact(UNIT)
        .map(|unit| View::u16_le_at(unit, 0))
        .collect::<Option<Vec<_>>>()?;
    Some((NonBlankString::new(String::from_utf16(&units).ok()?)?, end))
}

fn names(bytes: &[u8]) -> Option<[NonBlankString; 3]> {
    let at = crate::proxy::lone_geometry_at(bytes)?.checked_add(external_vertex_record::LEN)?;
    let (document, at) = text(bytes, at)?;
    let (source, at) = text(bytes, at)?;
    let (own, at) = text(bytes, at)?;
    (at == bytes.len()).then_some([document, source, own])
}

pub(super) fn read(slots: &FeatureSlots<'_, '_>, after: usize) -> Option<Link> {
    let (extent, _) = slots.named(after, "key point extent").ok()?;
    let vertex = slot(&extent, 0, key_point_extent::VERTEX).ok()?;
    let (vertex, class) = named(slots.cluster, slots.types, vertex, "limiting vertex").ok()?;
    (class == CLASS).then(|| Link(names(vertex.bytes)))
}

impl Link {
    pub(super) fn loss(&self, feature: u32) -> LossNote {
        let names = if self.0.is_some() {
            "the native options name the source document and both occurrences"
        } else {
            "the three link texts are unread; their native options are absent"
        };
        SolidEdgeLossCode::FeatureExternalVertexAssumed.note(format!(
            "feature object {feature:#x}: the stored point is assumed to be the linked vertex \
             position in the receiving part frame; an edit of the source document does not \
             move the limit; {names}"
        ))
    }

    pub(super) fn options(self, prefix: &str) -> BTreeMap<CodecName, NativeOption> {
        KEYS.into_iter()
            .zip(self.0.into_iter().flatten())
            .filter_map(|(key, name)| {
                Some((
                    CodecName::new(
                        &cadmpeg_ir::codec_id!("solidedge"),
                        &format!("{prefix}{key}"),
                    )?,
                    NativeOption::Text(Dimension::Literal(name)),
                ))
            })
            .collect()
    }
}
