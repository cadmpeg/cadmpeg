// SPDX-License-Identifier: Apache-2.0
//! Boolean targets from owner records and cutout operands (§12.2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::body_count::BodyEffect;
use cadmpeg_ir::design::feature::BooleanField;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{Boolean, Targets};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::Exactness;

use super::{creates_body, effect, targets_of};
use crate::body_records::{design_records, DesignBody};
use crate::extents::{create_body, extrude_profile_shift, named_of_class, slot, FieldMarks};
use crate::feature_list::{feature_id, part_functions, Listed};
use crate::layout::cutout_target_slot;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{picked_bodies, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::extrusion_profiles;

#[derive(Debug, PartialEq, Eq)]
enum Operand {
    Empty,
    Bodies(BTreeSet<u32>),
    Unread,
}

fn operand(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> (Operand, bool) {
    let read = || -> Option<(Operand, bool)> {
        let profiles = extrusion_profiles(cluster, types, object, end).ok()?;
        let shift = extrude_profile_shift(profiles.len())?;
        let after = shift.checked_add(cutout_target_slot::TARGET)?;
        let id = slot(object, end, after).ok()?;
        let operand = if id == 0 {
            Operand::Empty
        } else {
            let proxy = named_of_class(cluster, types, id, "target body", PROXY_CLASS).ok()?;
            Operand::Bodies(picked_bodies(proxy.bytes)?)
        };
        Some((operand, shift > 0))
    };
    read().unwrap_or((Operand::Unread, false))
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    marks: &mut FieldMarks,
) {
    let records = design_records(cluster, types);
    let operands = part_functions(cluster, types, listed, |name| name == "JMCutoutFunction")
        .map(|(id, _, object, end)| (id, operand(cluster, types, &object, end)))
        .collect::<BTreeMap<_, _>>();
    for (at, entry) in listed.iter().enumerate() {
        let Some(feature) = ir
            .design
            .features
            .iter_mut()
            .find(|f| f.id == feature_id(entry.object))
        else {
            continue;
        };
        let operation = &mut feature.definition.operation;
        if records
            .as_ref()
            .is_some_and(|records| creates_recorded_body(entry, records))
        {
            create_body(operation);
            // The stored body creator record states what the order alone
            // would only suggest.
            if operation.boolean() == BooleanField::Stated(&Boolean::NewBody) {
                if let Some(field) = operation.boolean_field_path() {
                    marks.push((feature.id.clone(), field, Exactness::Derived));
                }
            }
        }
        let Some(targets) =
            targets_of(operation).filter(|targets| targets.as_ref().is_none_or(unread))
        else {
            continue;
        };
        let operand = operands.get(&entry.object).map(|(operand, _)| operand);
        let reading = records
            .as_ref()
            .and_then(|records| reading(listed, at, records, operand));
        if let Some((selected, assumed)) = reading {
            *targets = Some(selected);
            let shifted = operands
                .get(&entry.object)
                .is_some_and(|(_, shifted)| *shifted);
            if assumed || shifted {
                losses.push(SolidEdgeLossCode::FeatureBooleanTargetAssumed.note(format!(
                    "feature object {:#x}: body records are assumed to name the targets of this \
                     feature kind, retain bodies across later merges, or include a selected \
                     unchanged body or a shifted multi-profile target slot",
                    entry.object
                )));
            }
        } else if operand.is_some() || records.is_some() {
            losses.push(SolidEdgeLossCode::FeatureBooleanTargetUnread.note(format!(
                "feature object {:#x}: the target operand and body records do not establish \
                 bodies that exist before the feature",
                entry.object
            )));
        }
    }
}

fn unread(targets: &Targets) -> bool {
    matches!(targets, Targets::Selected(selection)
        if matches!(selection.picks, Picks::Unread) && selection.native.is_none())
}

fn creates_recorded_body(entry: &Listed, records: &[DesignBody]) -> bool {
    creates_body(entry)
        && records
            .iter()
            .any(|body| body.creator == Some(entry.object))
}

fn reading(
    listed: &[Listed],
    at: usize,
    records: &[DesignBody],
    operand: Option<&Operand>,
) -> Option<(Targets, bool)> {
    let entry = listed.get(at)?;
    if entry.suppressed != Some(false) || operand == Some(&Operand::Unread) {
        return None;
    }
    let holders = records
        .iter()
        .filter(|body| body.features.contains(&entry.object))
        .collect::<Vec<_>>();
    if holders.is_empty() {
        return None;
    }
    let (bodies, assumed) = if let Some(Operand::Bodies(picked)) = operand {
        let holding = holders
            .iter()
            .map(|body| body.body)
            .collect::<Option<BTreeSet<_>>>()?;
        let bodies = records
            .iter()
            .filter(|body| body.body.is_some_and(|id| picked.contains(&id)))
            .collect::<Vec<_>>();
        let identified = bodies
            .iter()
            .filter_map(|body| body.body)
            .collect::<BTreeSet<_>>();
        if bodies.len() != picked.len() || identified != *picked || !holding.is_subset(picked) {
            return None;
        }
        (bodies, holding != *picked)
    } else {
        let effects = listed
            .get(at.checked_add(1)?..)?
            .iter()
            .filter(|entry| !creates_recorded_body(entry, records))
            .map(effect)
            .collect::<Vec<_>>();
        if effects.contains(&BodyEffect::Unknown) {
            return None;
        }
        (
            holders,
            operand.is_none() || effects.contains(&BodyEffect::MayMergeOrRemove),
        )
    };
    let earlier = listed.get(..at)?;
    let picks = bodies
        .iter()
        .map(|body| {
            let creator = body.creator.filter(|creator| {
                earlier
                    .iter()
                    .any(|entry| entry.object == *creator && creates_body(entry))
            })?;
            Some(Picked {
                native: body.body.map(|id| NativeName {
                    codec: cadmpeg_ir::codec_id!("solidedge"),
                    value: NativeNameValue::Integers(vec![i64::from(id)]),
                }),
                ..Picked::new(PickTarget::FeatureResult(feature_id(creator)))
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((
        Targets::Selected(Selection::named(Anchor::Input, picks).ok()?),
        assumed,
    ))
}
