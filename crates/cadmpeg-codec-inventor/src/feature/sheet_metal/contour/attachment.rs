// SPDX-License-Identifier: Apache-2.0
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{work_units, DecodeContext};
use cadmpeg_core::CodecError;

use super::{attachment_edges, AttachmentEdges};
use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::sheet_metal::flange::FlangeKind;
use crate::feature::sheet_metal::open_history;
use crate::feature::FeatureInventory;
use crate::feature::{
    edge_selection::historical::{self, EdgeKey},
    history_states::{Cut, History, StateReader, Walked},
};

// resource-cap: MAX_ATTACHMENT_WORK = 4
const MAX_ATTACHMENT_WORK: usize = 1 << 21;

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    document: &crate::rse::RseInventory<'_>,
    history: &History<'_>,
    inventory: &FeatureInventory,
) -> Result<HashMap<(String, u32), AttachmentEdges>, CodecError> {
    let mut resolved = HashMap::new();
    let plates = inventory
        .features
        .iter()
        .filter(|plate| {
            plate.slot_is_set(12)
                && inventory.sheet_metal_flanges.iter().any(|flange| {
                    FlangeKind::of(flange) == Some(FlangeKind::Contour)
                        && flange.identity.segment_token == plate.identity.segment_token
                        && flange
                            .children
                            .references()
                            .first()
                            .and_then(|reference| reference.record_ordinal())
                            == Some(plate.identity.record_ordinal)
                })
        })
        .collect::<Vec<_>>();
    if plates.is_empty() {
        return Ok(resolved);
    }
    let Some(open) = open_history::read(ctx, document, history)? else {
        return Ok(resolved);
    };
    let properties = crate::record_identity::record_index(&inventory.properties);
    let mut signatures = HashMap::<(String, u32), Vec<(i64, Option<EdgeGeometry>)>>::new();
    let mut ambiguous = HashSet::new();
    let walked = open.walk_selected_states(
        ctx,
        0,
        MAX_ATTACHMENT_WORK,
        |ordinal, work| {
            if !work.charge_by(work_units(plates.len())) {
                return Err(Cut::Bounded);
            }
            let candidates = plates
                .iter()
                .copied()
                .filter(|plate| {
                    candidate(
                        open.chain
                            .index
                            .first
                            .get(&plate.header.source_index)
                            .copied(),
                        ordinal,
                    )
                })
                .collect::<Vec<_>>();
            Ok((!candidates.is_empty()).then_some(candidates))
        },
        |state_ref, versions, selected, candidates| {
            for plate in candidates {
                let token = plate.identity.segment_token.as_str();
                if !open.selectors.contains_key(token) {
                    continue;
                }
                let Some(mut attachment) = attachment_edges(
                    plate,
                    |reference| {
                        properties
                            .get(&(token, reference.record_ordinal()?))?
                            .as_ref()
                            .copied()
                    },
                    |item, source| selected_owner(selected.get(&EdgeKey::new(item, source)?)?),
                ) else {
                    continue;
                };
                let key = (token.to_owned(), plate.identity.record_ordinal);
                if ambiguous.contains(&key) {
                    continue;
                }
                for edge in &mut attachment.edges {
                    edge.sample = EdgeKey::new(edge.item, edge.selector_source)
                        .and_then(|key| Some(selected.get(&key)?.geometry.clone()));
                }
                let signature = attachment
                    .edges
                    .iter()
                    .map(|edge| Some((*versions.get(&edge.entity_index)?, edge.sample.clone())))
                    .collect::<Option<Vec<_>>>();
                let Some(signature) = signature else {
                    continue;
                };
                if signatures.get(&key).is_some_and(|previous| {
                    previous.len() != signature.len()
                        || !previous.iter().zip(&signature).all(|((lr, lg), (rr, rg))| {
                            lr == rr
                                && match (lg, rg) {
                                    (Some(a), Some(b)) => a.same_as(b),
                                    (None, None) => true,
                                    _ => false,
                                }
                        })
                }) {
                    resolved.remove(&key);
                    ambiguous.insert(key);
                    continue;
                }
                signatures.insert(key.clone(), signature);
                for edge in &mut attachment.edges {
                    edge.revision = versions.get(&edge.entity_index).copied();
                }
                attachment.state = Some(state_ref);
                resolved.insert(key, attachment);
            }
        },
    )?;
    if walked == Some(Walked::Bounded) {
        open.chain
            .note_cut(StateReader::ContourAttachments, plates.len());
        resolved.clear();
    }
    Ok(resolved)
}

pub(super) fn selected_owner(edge: &historical::SelectedEdge) -> Option<i64> {
    (edge.owners == 1).then_some(edge.owner)
}

fn candidate(first_output: Option<u32>, ordinal: u32) -> bool {
    open_history::before_state(first_output) == Some(ordinal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    #[test]
    fn missing_first_output_skips_state_instead_of_scanning_all() {
        assert!(!candidate(None, 0));
        assert!(candidate(Some(2), 1));
        assert!(!candidate(Some(2), 0));
    }

    #[test]
    fn signature_comparison_uses_geometry_tolerance() {
        let geom = |end_x: f64| EdgeGeometry {
            start: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("start"),
            end: FinitePoint3::new(Point3::new(end_x, 0.0, 0.0)).expect("end"),
            interior: FinitePoint3::new(Point3::new(end_x * 0.5, 0.0, 0.0)).expect("mid"),
            tangent: UnitVector3::X_AXIS,
        };
        let same = |a: &[(i64, Option<EdgeGeometry>)], b: &[(i64, Option<EdgeGeometry>)]| {
            a.len() == b.len()
                && a.iter().zip(b).all(|((lr, lg), (rr, rg))| {
                    lr == rr
                        && match (lg, rg) {
                            (Some(x), Some(y)) => x.same_as(y),
                            (None, None) => true,
                            _ => false,
                        }
                })
        };
        assert!(same(
            &[(7, Some(geom(10.0)))],
            &[(7, Some(geom(10.0 + 1.0e-12)))],
        ));
        assert!(!same(&[(7, Some(geom(10.0)))], &[(8, Some(geom(10.0)))]));
    }
}
