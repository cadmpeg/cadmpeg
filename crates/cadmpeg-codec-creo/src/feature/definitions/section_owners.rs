// SPDX-License-Identifier: Apache-2.0
//! Section ownership through stored datum-table references.

use std::collections::{BTreeMap, BTreeSet};

use super::{DefinitionIdentity, FeatureDefinition};
use crate::feature::rows::{FeatureGeometryTable, FeatureRow};
use crate::loss::CreoLossCode;
use cadmpeg_ir::report::loss::LossNote;

fn feature_array(body: &[u8]) -> Option<()> {
    let tail = body.strip_prefix(b"feat_defs_")?;
    let name_end = tail.iter().position(|byte| *byte == 0)?;
    (!tail.get(..name_end)?.is_empty() && tail.get(..name_end)?.iter().all(u8::is_ascii_digit))
        .then_some(())?;
    let mut view = cadmpeg_core::decode::View::over_retained(tail.get(name_end.checked_add(1)?..)?);
    if matches!(view.unread().first(), Some(0xf1..=0xf3)) {
        view.skip(1)?;
    }
    let header = crate::psb::array_header(&mut view, crate::psb::complete_compact).ok()?;
    (header.count.get() > 0).then_some(())?;
    crate::psb::expect(&mut view, &[0xe3])?;
    if view.unread().starts_with(b"\xe0\x01id\0") {
        crate::psb::expect(&mut view, b"\xe0\x01id\0")?;
        let (id, end) = crate::psb::packed_compact_int(view.unread(), 0)?;
        (id != 0).then_some(())?;
        view.skip(end)?;
        crate::psb::expect(
            &mut view,
            b"\xe0\x01symbol_key\0\xf6\xe0\x01model_type\0\x02",
        )?;
    } else {
        crate::psb::expect(&mut view, &[crate::psb::token::ENTITY_REF])?;
        crate::psb::complete_compact(&mut view)?;
        let (id, end) = crate::psb::packed_compact_int(view.unread(), 0)?;
        (id != 0).then_some(())?;
        view.skip(end)?;
        crate::psb::expect(&mut view, &[0xf6, 2])?;
    }
    Some(())
}

pub(crate) fn reconcile(
    mut definitions: Vec<FeatureDefinition>,
    replays: &[FeatureDefinition],
    tables: &[FeatureGeometryTable],
    rows: &[FeatureRow],
    losses: &mut Vec<LossNote>,
) -> Vec<FeatureDefinition> {
    let mut owners = BTreeMap::<u32, BTreeSet<u32>>::new();
    for table in tables {
        for plane in table.kind.datum_ids().into_iter().flatten() {
            owners.entry(*plane).or_default().insert(table.feature_id);
        }
    }
    let planes = definitions
        .iter()
        .chain(replays)
        .filter_map(|definition| definition.section_3d.as_ref()?.sketch_plane_entity_id)
        .collect::<BTreeSet<_>>();
    let mut moves = BTreeMap::new();
    for (index, definition) in definitions.iter().enumerate() {
        let wrapper = feature_array(&definition.body).is_some();
        if !wrapper && !definition.body.starts_with(b"\xe0\x01feat_id\0") {
            continue;
        }
        let Some(stated) = definition.identity.owner_feature_id() else {
            continue;
        };
        let Some(plane) = definition
            .section_3d
            .as_ref()
            .and_then(|section| section.sketch_plane_entity_id)
        else {
            continue;
        };
        let Some(candidates) = owners.get(&plane) else {
            continue;
        };
        if candidates.contains(&stated) || candidates.len() != 1 {
            continue;
        }
        let Some(owner) = candidates.first().copied() else {
            continue;
        };
        let single_section = |feature| {
            let mut forms = rows
                .iter()
                .filter(|row| row.feature_id == feature)
                .map(FeatureRow::feature_form);
            let Some(Some(form @ (1 | 2))) = forms.next() else {
                return false;
            };
            forms.all(|other| other == Some(form))
        };
        if !wrapper
            && (!single_section(stated)
                || !single_section(owner)
                || !planes.iter().any(|other| {
                    *other != plane && owners.get(other).is_some_and(|ids| ids.contains(&stated))
                }))
        {
            continue;
        }
        moves.insert(index, (stated, plane, owner, wrapper));
    }
    let claims = definitions
        .iter()
        .enumerate()
        .filter(|(_, definition)| definition.section_3d.is_some())
        .filter_map(|(index, definition)| {
            let owner = moves
                .get(&index)
                .map(|(_, _, owner, _)| *owner)
                .or(definition.identity.owner_feature_id())?;
            Some((index, owner))
        })
        .collect::<Vec<_>>();
    for (index, definition) in definitions.iter_mut().enumerate() {
        let Some(&(stated, plane, owner, wrapper)) = moves.get(&index) else {
            continue;
        };
        let taken = wrapper
            && claims
                .iter()
                .any(|(other, claimed)| *other != index && *claimed == owner);
        definition.identity = if wrapper {
            DefinitionIdentity::Parsed {
                schema_id: definition.identity.schema_id(),
                owner_feature_id: (!taken).then_some(owner),
            }
        } else {
            // The stated number named the wrong feature, so the corrected owner
            // identifies the record from here on.
            DefinitionIdentity::BoundOwner {
                schema_id: None,
                owner_feature_id: owner,
            }
        };
        let consequence = if taken {
            "; that feature already has its own section, so this record keeps no owner"
        } else {
            ""
        };
        losses.push(CreoLossCode::SectionOwnerInferred.note(format!(
            "assumption: section at {} uses datum {plane} of feature {owner}; its enclosing feat_id names {stated}{consequence}",
            definition.offset
        )).with_entity(crate::identity::text(&crate::identity::MODEL_FEATURE, owner)));
    }
    definitions
}

#[cfg(test)]
mod tests;
