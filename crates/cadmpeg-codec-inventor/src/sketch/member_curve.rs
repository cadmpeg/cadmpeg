// SPDX-License-Identifier: Apache-2.0
//! Planar curve members of a sketch: the record grammar and its retained values.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

use super::stored_curve::{stored_curve, width, StoredCurve};
use super::{PmDcSketchEntityKind, PmDcSketchEntityPayload};
use crate::pmdc::{content_header, reference_list, PmDcReferenceList};
use crate::reader::Cursor;

pub(super) const TYPE: [u8; 16] = [
    0x46, 0x73, 0x7b, 0x31, 0xd3, 0x11, 0x7c, 0x7a, 0x60, 0x00, 0x1c, 0xb3, 0xd1, 0xc1, 0xfb, 0xb0,
];

/// Body kind of a curve stored in the record.
const KIND_CURVE: u32 = 4;
/// Body kind of a curve stored as a reference value.
const KIND_REFERENCE: u32 = 5;
/// Marker of a type-2 list.
const LIST_MARKER: u32 = 0x3000_0002;

/// A planar curve member. The curve rule that selects a neutral curve from the
/// stored values is not resolved, so the record stays native.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct MemberCurveRecord {
    pub(crate) points: PmDcReferenceList,
    pub(crate) auxiliary: Vec<PmDcReferenceList>,
    state: u32,
    body: MemberCurveBody,
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "body", rename_all = "snake_case")]
enum MemberCurveBody {
    /// Body kind 5: one u32 value and no curve lanes.
    Reference { value: u32 },
    /// Body kind 4: one curve.
    Curve(Box<StoredCurve<[FiniteReal; 2]>>),
}

/// The auxiliary lists: one type-2 list, or a u32 gate pair. Gate `0, 0`
/// stores no list. Gate `1, 0` stores one or two type-2 lists.
fn auxiliary_lists(cursor: &mut Cursor<'_>) -> Result<Vec<PmDcReferenceList>, CodecError> {
    let mut lists = Vec::new();
    if cursor.peek_u32("member curve auxiliary marker")? == LIST_MARKER {
        lists.push(reference_list(cursor, 2, "member curve auxiliary list")?);
        return Ok(lists);
    }
    let gate = [
        cursor.u32("member curve list gate 0")?,
        cursor.u32("member curve list gate 1")?,
    ];
    match gate {
        [0, 0] => {}
        [1, 0] => {
            lists.push(reference_list(cursor, 2, "member curve auxiliary list")?);
            if cursor.peek_u32("member curve auxiliary marker")? == LIST_MARKER {
                lists.push(reference_list(cursor, 2, "member curve auxiliary list")?);
            }
        }
        _ => {
            return Err(CodecError::NotImplemented(
                "Inventor member curve list gate is not 0, 0 or 1, 0".into(),
            ))
        }
    }
    Ok(lists)
}

pub(crate) fn parse(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcSketchEntityPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("member curve entity flags")?;
    let sketch = cursor.reference("member curve sketch reference")?;
    let points = reference_list(&mut cursor, 2, "member curve point list")?;
    let auxiliary = auxiliary_lists(&mut cursor)?;
    let kind = cursor.u32("member curve body kind")?;
    let state = cursor.u32("member curve state")?;
    let body = match kind {
        KIND_REFERENCE => MemberCurveBody::Reference {
            value: cursor.u32("member curve reference value")?,
        },
        KIND_CURVE => {
            let curve = stored_curve(ctx, &mut cursor)?;
            width(&mut cursor)?;
            MemberCurveBody::Curve(Box::new(curve))
        }
        _ => {
            return Err(CodecError::NotImplemented(
                "Inventor member curve body kind is not 4 or 5".into(),
            ))
        }
    };
    cursor.finish("member curve")?;
    Ok(PmDcSketchEntityPayload {
        save_version_major: version,
        header,
        entity_flags,
        sketch,
        kind: PmDcSketchEntityKind::MemberCurve {
            data: Box::new(MemberCurveRecord {
                points,
                auxiliary,
                state,
                body,
            }),
        },
    })
}

impl MemberCurveRecord {
    pub(super) fn native_loss_code(&self) -> crate::loss::InventorLossCode {
        match &self.body {
            MemberCurveBody::Curve(curve)
                if !curve.weights.is_empty() && curve.weights.len() != curve.poles.len() =>
            {
                crate::loss::InventorLossCode::SketchMemberCurveWeightsNative
            }
            _ => crate::loss::InventorLossCode::SketchMemberCurveNative,
        }
    }

    /// Why the record stays native.
    pub(super) fn native_reason(&self) -> &'static str {
        match &self.body {
            MemberCurveBody::Reference { .. } => {
                "curve is stored as a reference value whose referent is unresolved"
            }
            MemberCurveBody::Curve(curve)
                if !curve.weights.is_empty() && curve.weights.len() != curve.poles.len() =>
            {
                "curve weight and pole counts differ; weight association remains unresolved"
            }
            MemberCurveBody::Curve(_) => {
                "curve knot, weight, and pole lanes require an exact curve rule"
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
