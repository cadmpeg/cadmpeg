// SPDX-License-Identifier: Apache-2.0
//! Curve admission and retained curve-construction operands.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::report::loss::LossNote;

use super::{curve_ends, CurveEnds, PmDcSketchEntity, PmDcSketchEntityKind, SketchInventory};
use crate::loss::InventorLossCode;
use crate::rse::{RecordFrameState, RseInventory, SegmentBulkState};

pub(crate) fn is_non_geometric(entity: &PmDcSketchEntity) -> bool {
    matches!(
        entity.kind,
        PmDcSketchEntityKind::Polygon { .. }
            | PmDcSketchEntityKind::BlockInstance { .. }
            | PmDcSketchEntityKind::BlockMember { .. }
    )
}

pub(crate) fn relation_stays_native(
    constraint: &super::PmDcSketchConstraint,
    mut non_geometric: impl FnMut(crate::pmdc::PmDcReference) -> bool,
) -> bool {
    use super::PmDcSketchConstraintKind as Kind;
    match constraint.kind {
        Kind::PolygonRelation { .. } | Kind::PolygonControl { .. } | Kind::BlockGroup { .. } => {
            true
        }
        Kind::CircleParameter { .. } => false,
        Kind::CircleCenter {
            entity: first,
            center: second,
        }
        | Kind::Midpoint {
            entity: first,
            point: second,
            ..
        }
        | Kind::SplinePoint {
            spline: first,
            point: second,
        }
        | Kind::Coincident { first, second }
        | Kind::Parallel { first, second, .. }
        | Kind::Perpendicular { first, second, .. }
        | Kind::Tangent { first, second, .. }
        | Kind::HorizontalDistance { first, second, .. }
        | Kind::VerticalDistance { first, second, .. }
        | Kind::EqualRadius { first, second }
        | Kind::EqualLength { first, second }
        | Kind::Distance { first, second, .. }
        | Kind::Angle { first, second, .. }
        | Kind::HorizontalAlignment { first, second }
        | Kind::VerticalAlignment { first, second }
        | Kind::Collinear { first, second, .. } => [first, second].into_iter().any(non_geometric),
        Kind::Horizontal { entity, .. }
        | Kind::Vertical { entity, .. }
        | Kind::Radius { entity, .. }
        | Kind::Diameter { entity, .. }
        | Kind::Fix { entity } => non_geometric(entity),
        Kind::Symmetric {
            first,
            second,
            axis,
        } => [first, second, axis].into_iter().any(non_geometric),
        Kind::EqualDistance { first, second } => first.into_iter().chain(second).any(non_geometric),
    }
}

pub(crate) fn closed_ellipse(entity: &PmDcSketchEntity) -> bool {
    entity.identity.type_id == crate::record_identity::RecordTypeId::from_bytes(super::ELLIPSE_TYPE)
        && matches!(&entity.kind, PmDcSketchEntityKind::Ellipse { points, state: 1, .. }
        if curve_ends(points) == Some(CurveEnds::Closed))
}

/// Whether the record is an ellipse piece: state 0 with two endpoint point
/// references. The piece runs counterclockwise from the first point to the
/// second on the stored ellipse.
pub(crate) fn bounded_ellipse(entity: &PmDcSketchEntity) -> bool {
    entity.identity.type_id == crate::record_identity::RecordTypeId::from_bytes(super::ELLIPSE_TYPE)
        && matches!(&entity.kind, PmDcSketchEntityKind::Ellipse { points, state: 0, .. }
        if matches!(curve_ends(points), Some(CurveEnds::Bounded(_, _))))
}

fn native_reason(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<&'static str> {
    match &entity.kind {
        PmDcSketchEntityKind::Polygon { .. } => Some(
            "polygon control value and complete ordered boundary remain unresolved",
        ),
        PmDcSketchEntityKind::BlockInstance { .. } => Some(
            "block instance control value and group construction remain unresolved",
        ),
        PmDcSketchEntityKind::BlockMember { .. } => Some(
            "block member link retains instance membership; placed member curves have separate identities",
        ),
        PmDcSketchEntityKind::Spline { .. } => super::spline::native_reason(entity, entities),
        PmDcSketchEntityKind::MemberCurve { data } => Some(data.native_reason()),
        PmDcSketchEntityKind::Ellipse { .. }
            if !closed_ellipse(entity) && !bounded_ellipse(entity) =>
        {
            Some("ellipse state and endpoints require a directed trim rule")
        }
        PmDcSketchEntityKind::Point { .. }
        | PmDcSketchEntityKind::Line { .. }
        | PmDcSketchEntityKind::Circle { .. }
        | PmDcSketchEntityKind::Ellipse { .. } => None,
    }
}

pub(crate) fn native_losses(entities: &[PmDcSketchEntity]) -> Vec<LossNote> {
    let sources = if entities
        .iter()
        .any(|entity| matches!(entity.kind, PmDcSketchEntityKind::Spline { .. }))
    {
        cadmpeg_core::decode::unique_index(entities.iter().map(|entity| {
            (
                (
                    entity.identity.segment_token.as_str(),
                    entity.identity.record_ordinal,
                ),
                entity,
            )
        }))
    } else {
        HashMap::new()
    };
    let mut counts = BTreeMap::new();
    for entity in entities {
        if let Some(reason) = native_reason(entity, &sources) {
            let code = match entity.kind {
                PmDcSketchEntityKind::Spline { .. } => InventorLossCode::SketchSplineCurveNative,
                PmDcSketchEntityKind::MemberCurve { ref data } => data.native_loss_code(),
                PmDcSketchEntityKind::Ellipse { .. } => InventorLossCode::SketchEllipseCurveNative,
                PmDcSketchEntityKind::Point { .. }
                | PmDcSketchEntityKind::Line { .. }
                | PmDcSketchEntityKind::Circle { .. }
                | PmDcSketchEntityKind::Polygon { .. }
                | PmDcSketchEntityKind::BlockInstance { .. }
                | PmDcSketchEntityKind::BlockMember { .. } => InventorLossCode::SketchCurveNative,
            };
            *counts
                .entry((code, entity.identity.type_id.as_str(), reason))
                .or_insert(0usize) += 1;
        }
    }
    counts
        .into_iter()
        .map(|((code, record_type, reason), count)| {
            code.note(format!(
                "Retained {count} Inventor sketch entity record(s) of type {record_type}: {reason}."
            ))
        })
        .collect()
}

pub(crate) fn member_losses(
    inventory: &SketchInventory,
    document: &RseInventory<'_>,
) -> Vec<LossNote> {
    let known = inventory
        .entities
        .iter()
        .map(|entity| &entity.identity)
        .chain(
            inventory
                .constraints
                .iter()
                .map(|constraint| &constraint.identity),
        )
        .map(|identity| (identity.segment_token.as_str(), identity.record_ordinal))
        .collect::<HashSet<_>>();
    let unresolved = inventory
        .sketches
        .iter()
        .flat_map(|sketch| {
            sketch
                .entities
                .references()
                .iter()
                .filter_map(move |reference| {
                    Some((
                        sketch.identity.segment_token.as_str(),
                        reference.record_ordinal()?,
                    ))
                })
        })
        .filter(|key| !known.contains(key))
        .collect::<HashSet<_>>();
    let mut losses = super::box_member::role_losses(&inventory.text_members);
    if unresolved.is_empty() {
        return losses;
    }
    let admitted = inventory
        .text_members
        .iter()
        .map(|member| (member.segment_token.as_str(), member.record_ordinal))
        .collect::<HashSet<_>>();
    losses.extend(member_loss_counts(
        &unresolved,
        &admitted,
        document
            .segments
            .iter()
            .filter_map(|segment| {
                let SegmentBulkState::Framed(bulk) = &segment.bulk else {
                    return None;
                };
                let RecordFrameState::Framed(table) = &bulk.records else {
                    return None;
                };
                Some(table.records.iter().map(move |record| {
                    (
                        segment.pair.token.key().as_str(),
                        record.ordinal,
                        record.type_id,
                    )
                }))
            })
            .flatten(),
    ));
    losses
}

pub(super) fn member_loss_counts<'a>(
    unresolved: &HashSet<(&str, u32)>,
    admitted: &HashSet<(&str, u32)>,
    records: impl IntoIterator<Item = (&'a str, u32, [u8; 16])>,
) -> Vec<LossNote> {
    let mut counts = BTreeMap::new();
    let mut box_members = 0usize;
    let mut seen = HashSet::new();
    for (token, ordinal, record_type) in records {
        if unresolved.contains(&(token, ordinal)) {
            seen.insert((token, ordinal));
            if super::box_member::is_box_member_type(record_type)
                && admitted.contains(&(token, ordinal))
            {
                box_members += 1;
            } else {
                *counts.entry(record_type).or_insert(0usize) += 1;
            }
        }
    }
    let mut losses = Vec::new();
    if box_members != 0 {
        losses.push(super::box_member::member_loss(box_members));
    }
    losses.extend(counts.into_iter().map(|(record_type, count)| {
        if super::text::is_text_member_type(record_type) {
            return super::text::member_loss(record_type, count);
        }
        InventorLossCode::SketchMemberNative.note(format!(
            "Retained {count} Inventor sketch member record(s) of type {}: byte grammar and curve operands remain unresolved.",
            crate::pmdc::type_id_string(record_type),
        ))
    }));
    let missing = unresolved.iter().filter(|key| !seen.contains(*key)).count();
    if missing != 0 {
        losses.push(InventorLossCode::SketchMemberNative.note(format!(
            "Retained {missing} Inventor sketch member reference(s) whose source record is absent."
        )));
    }
    losses
}

/// The unqualified constraint-header word assumed to name no parameter.
const NO_PARAMETER: u32 = 16;

/// Whether a constraint-header parameter reference names no parameter.
fn names_no_parameter(parameter: super::PmDcReference) -> bool {
    parameter.index() == 0 || (!parameter.qualified() && parameter.index() == NO_PARAMETER)
}

pub(crate) fn midpoint_supported(
    constraint: &super::PmDcSketchConstraint,
    planar: Option<&PlanarCurve>,
) -> bool {
    let super::PmDcSketchConstraintKind::Midpoint { value, .. } = constraint.kind else {
        return false;
    };
    let value_matches = if constraint.save_version_major < 20 {
        value.is_none()
    } else {
        value == Some(0)
    };
    value_matches
        && constraint.header.parameter.is_some_and(names_no_parameter)
        && crate::pmdc::record_version_supported(constraint.save_version_major)
        && constraint.identity.type_id
            == crate::record_identity::RecordTypeId::from_bytes(super::MIDPOINT_TYPE)
        && super::constraint_maps_supported(constraint)
        && matches!(
            planar,
            Some(PlanarCurve::Line { .. } | PlanarCurve::Arc { .. })
        )
}

pub(crate) fn relation_losses(inventory: &SketchInventory) -> Vec<LossNote> {
    if !inventory.constraints.iter().any(|constraint| {
        matches!(
            constraint.kind,
            super::PmDcSketchConstraintKind::Midpoint { .. }
        )
    }) {
        return Vec::new();
    }
    let sources = cadmpeg_core::decode::unique_index(inventory.entities.iter().map(|source| {
        (
            (
                source.identity.segment_token.as_str(),
                source.identity.record_ordinal,
            ),
            source,
        )
    }));
    let mut losses = Vec::new();
    let mut native_count = 0usize;
    for constraint in &inventory.constraints {
        let super::PmDcSketchConstraintKind::Midpoint { entity, .. } = constraint.kind else {
            continue;
        };
        let curve = entity
            .record_ordinal()
            .and_then(|ordinal| sources.get(&(constraint.identity.segment_token.as_str(), ordinal)))
            .and_then(Option::as_ref)
            .and_then(|source| super::read_geometry(source, &sources));
        if curve
            .as_ref()
            .is_none_or(|curve| !midpoint_supported(constraint, curve.planar.as_ref()))
        {
            native_count += 1;
        } else if constraint
            .header
            .parameter
            .is_some_and(|parameter| !parameter.qualified() && parameter.index() == NO_PARAMETER)
        {
            losses.push(InventorLossCode::SketchMidpointParameterAssumed.note(
                "Read the unqualified midpoint constraint-header parameter word 16 as naming no parameter. See DE-03."
            ));
        }
    }
    if native_count != 0 {
        losses.push(InventorLossCode::SketchMidpointCurveNative.note(format!(
            "Retained {native_count} Inventor midpoint relation(s): control values or curve locus semantics remain unresolved."
        )));
    }
    losses
}

#[cfg(test)]
mod tests;
