// SPDX-License-Identifier: Apache-2.0
//! Curve admission and retained curve-construction operands.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::report::loss::LossNote;

use super::{curve_ends, CurveEnds, PmDcSketchEntity, PmDcSketchEntityKind, SketchInventory};
use crate::loss::InventorLossCode;
use crate::rse::RseInventory;

pub(crate) fn is_non_geometric(entity: &PmDcSketchEntity) -> bool {
    matches!(
        entity.kind,
        PmDcSketchEntityKind::Polygon { .. }
            | PmDcSketchEntityKind::BlockInstance { .. }
            | PmDcSketchEntityKind::BlockMember { .. }
    )
}

pub(super) fn is_curve(entity: &PmDcSketchEntity) -> bool {
    !is_non_geometric(entity) && !matches!(entity.kind, PmDcSketchEntityKind::Point { .. })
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
        _ => super::operand_references(&constraint.kind)
            .into_iter()
            .any(|(_, reference)| non_geometric(reference)),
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
        PmDcSketchEntityKind::MemberCurve { .. } => {
            super::member_curve::native_reason(entity, entities)
        }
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

#[cfg(test)]
pub(crate) fn native_losses(entities: &[PmDcSketchEntity]) -> Vec<LossNote> {
    native_loss_notes(entities, &HashSet::new())
}

/// The losses of the entity records that no neutral statement covers.
/// `stated` holds the native identifiers of the records without a curve that
/// the projection states. It is `None` for a decode that does not project the
/// design and so cannot tell which of these records are native.
pub(crate) fn native_losses_of(
    inventory: &SketchInventory,
    stated: Option<&HashSet<String>>,
) -> Vec<LossNote> {
    let mut established = super::polygon::classify(inventory).entities;
    established.extend(
        inventory
            .entities
            .iter()
            .filter(|entity| {
                is_non_geometric(entity)
                    && stated.is_none_or(|stated| stated.contains(&entity.id()))
            })
            .map(|entity| {
                (
                    entity.identity.segment_token.as_str(),
                    entity.identity.record_ordinal,
                )
            }),
    );
    native_loss_notes(&inventory.entities, &established)
}

fn native_loss_notes(
    entities: &[PmDcSketchEntity],
    established: &HashSet<(&str, u32)>,
) -> Vec<LossNote> {
    let sources = if entities.iter().any(|entity| {
        matches!(
            entity.kind,
            PmDcSketchEntityKind::Spline { .. } | PmDcSketchEntityKind::MemberCurve { .. }
        )
    }) {
        crate::record_identity::record_index(entities)
    } else {
        HashMap::new()
    };
    let mut counts = BTreeMap::new();
    let mut fitted = 0usize;
    for entity in entities {
        if established.contains(&(
            entity.identity.segment_token.as_str(),
            entity.identity.record_ordinal,
        )) {
            continue;
        }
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
            let count = counts
                .entry((code, entity.identity.type_id.as_str(), reason))
                .or_insert(0_usize);
            if let Some(next) = count.checked_add(1) {
                *count = next;
            }
        } else if matches!(&entity.kind, PmDcSketchEntityKind::MemberCurve { data }
            if data.meets_its_ends_by_fit(entity, &sources))
        {
            if let Some(next) = fitted.checked_add(1) {
                fitted = next;
            }
        }
    }
    let fitted = (fitted > 0).then(|| {
        InventorLossCode::SketchMemberCurveFitted.note(format!(
            "{fitted} sketch curve(s) are kernel spline curves that meet their stored end points only within their fit tolerance; the sketch states the kernel curve."
        ))
    });
    counts
        .into_iter()
        .map(|((code, record_type, reason), count)| {
            code.note(format!(
                "Retained {count} Inventor sketch entity record(s) of type {record_type}: {reason}."
            ))
        })
        .chain(fitted)
        .collect()
}

pub(crate) fn member_losses(
    inventory: &SketchInventory,
    document: &RseInventory<'_>,
    projected_text_members: &[(String, u32)],
    projected_text_count: usize,
) -> Vec<LossNote> {
    let projected_text_keys = projected_text_members
        .iter()
        .map(|(token, ordinal)| (token.as_str(), *ordinal))
        .collect::<HashSet<_>>();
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
        .filter(|key| !known.contains(key) && !projected_text_keys.contains(key))
        .collect::<HashSet<_>>();
    let mut losses = super::box_member::role_losses(&inventory.text_members);
    losses.extend(super::text::style_loss(projected_text_count));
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
                let table = segment.record_table()?;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MemberLossKey {
    Box,
    Group,
    Other([u8; 16]),
}

pub(super) fn member_loss_counts<'a>(
    unresolved: &HashSet<(&str, u32)>,
    admitted: &HashSet<(&str, u32)>,
    records: impl IntoIterator<Item = (&'a str, u32, [u8; 16])>,
) -> Vec<LossNote> {
    let mut counts = BTreeMap::new();
    let mut seen = HashSet::new();
    for (token, ordinal, record_type) in records {
        if unresolved.contains(&(token, ordinal)) {
            seen.insert((token, ordinal));
            let key = if super::box_member::is_box_member_type(record_type)
                && admitted.contains(&(token, ordinal))
            {
                MemberLossKey::Box
            } else if super::group_member::is_group_member_type(record_type)
                && admitted.contains(&(token, ordinal))
            {
                MemberLossKey::Group
            } else {
                MemberLossKey::Other(record_type)
            };
            let count = counts.entry(key).or_insert(0_usize);
            if let Some(next) = count.checked_add(1) {
                *count = next;
            }
        }
    }
    let mut losses = counts
        .into_iter()
        .map(|(key, count)| match key {
            MemberLossKey::Box => super::box_member::member_loss(count),
            MemberLossKey::Group => super::group_member::member_loss(count),
            MemberLossKey::Other(record_type) if super::text::is_text_member_type(record_type) => {
                super::text::member_loss(record_type, count)
            }
            MemberLossKey::Other(record_type) => InventorLossCode::SketchMemberNative.note(format!(
                "Retained {count} Inventor sketch member record(s) of type {}: byte grammar and curve operands remain unresolved.",
                crate::pmdc::type_id_string(record_type),
            )),
        })
        .collect::<Vec<_>>();
    let missing = unresolved.iter().filter(|key| !seen.contains(*key)).count();
    losses.extend(
        InventorLossCode::SketchMemberNative.counted(missing, |missing| {
            format!(
            "Retained {missing} Inventor sketch member reference(s) whose source record is absent."
        )
        }),
    );
    losses
}

const NO_PARAMETER: u32 = 16;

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

pub(crate) fn midpoint_loss(count: usize) -> Option<LossNote> {
    InventorLossCode::SketchMidpointCurveNative.counted(count, |count| format!(
        "Retained {count} Inventor midpoint relation(s): control values or curve locus semantics remain unresolved."
    ))
}

#[cfg(test)]
mod tests;
