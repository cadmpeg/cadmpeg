// SPDX-License-Identifier: Apache-2.0
//! Planar curve members of a sketch: the record grammar and its retained values.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

use super::spline::{verify_endpoint_points, EPS_SPLINE_END_ON_POLE_CM};
use super::stored_curve::{stored_curve, width, StoredCurve};
use super::{PmDcSketchEntity, PmDcSketchEntityKind, PmDcSketchEntityPayload};
use crate::pmdc::{content_header, reference_list, PmDcReferenceList};
use crate::reader::Cursor;

pub(crate) mod referent;

pub(super) use referent::resolve_referents;
use referent::Referent;

pub(super) const TYPE: [u8; 16] = [
    0x46, 0x73, 0x7b, 0x31, 0xd3, 0x11, 0x7c, 0x7a, 0x60, 0x00, 0x1c, 0xb3, 0xd1, 0xc1, 0xfb, 0xb0,
];

const KIND_CURVE: u32 = 4;
const KIND_REFERENCE: u32 = 5;
const LIST_MARKER: u32 = 0x3000_0002;

/// A planar curve member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct MemberCurveRecord {
    pub(crate) points: PmDcReferenceList,
    pub(crate) auxiliary: Vec<PmDcReferenceList>,
    state: u32,
    body: MemberCurveBody,
    /// The curve that a reference body names. The native record states the key.
    #[serde(skip)]
    referent: Option<Referent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "body", rename_all = "snake_case")]
enum MemberCurveBody {
    /// Body kind 5: the entity key of a spline curve record in the kernel
    /// carrier of the segment.
    Reference { value: u32 },
    /// Body kind 4: one curve.
    Curve(Box<StoredCurve<[FiniteReal; 2]>>),
}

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
    if version == 16 && cursor.remaining() == 9 {
        let state = cursor.u32("member curve state")?;
        if state != 1 {
            return Err(CodecError::NotImplemented(
                "Inventor segment-major-16 member curve state is not 1".into(),
            ));
        }
        let tag = cursor.u8("member curve reference tag")?;
        if tag != 0 {
            return Err(CodecError::NotImplemented(
                "Inventor segment-major-16 member curve tag is not 0".into(),
            ));
        }
        let value = cursor.u32("member curve reference value")?;
        cursor.finish("member curve")?;
        return Ok(PmDcSketchEntityPayload {
            save_version_major: version,
            header,
            entity_flags,
            sketch,
            kind: PmDcSketchEntityKind::MemberCurve {
                data: Box::new(MemberCurveRecord {
                    points,
                    auxiliary: Vec::new(),
                    state,
                    body: MemberCurveBody::Reference { value },
                    referent: None,
                }),
            },
        });
    }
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
                referent: None,
            }),
        },
    })
}

impl MemberCurveRecord {
    fn clamped_polynomial_curve(
        &self,
        entity: &PmDcSketchEntity,
        entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    ) -> Option<PcurveNurbs> {
        if self.state != 0 {
            return None;
        }
        let MemberCurveBody::Curve(curve) = &self.body else {
            return None;
        };
        if curve.form != 1 || curve.values != [1, 1] || curve.terminal_value != FiniteReal::ZERO {
            return None;
        }
        let [first, last] = self.points.references() else {
            return None;
        };
        let nurbs = curve.domain_curve().ok()?;
        let poles = [*curve.poles.first()?, *curve.poles.last()?];
        verify_endpoint_points(
            entity,
            [*first, *last],
            poles,
            nurbs.periodic(),
            EPS_SPLINE_END_ON_POLE_CM,
            entities,
        )
        .ok()?;
        Some(nurbs)
    }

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

    pub(super) fn native_reason(&self) -> &'static str {
        match &self.body {
            MemberCurveBody::Reference { .. } => {
                "the kernel carrier has no planar curve with the stored key that ends at the stored points"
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

pub(crate) fn resolved_curve(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<PcurveNurbs> {
    if entity.identity.type_id != crate::record_identity::RecordTypeId::from_bytes(TYPE) {
        return None;
    }
    let PmDcSketchEntityKind::MemberCurve { data } = &entity.kind else {
        return None;
    };
    data.clamped_polynomial_curve(entity, entities)
        .or_else(|| data.referenced_curve(entity, entities))
}

pub(super) fn native_reason(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<&'static str> {
    let PmDcSketchEntityKind::MemberCurve { data } = &entity.kind else {
        return None;
    };
    resolved_curve(entity, entities)
        .is_none()
        .then(|| data.native_reason())
}

#[cfg(test)]
pub(crate) mod tests;
